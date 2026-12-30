use crate::atomic_write_file;
use crate::MemGuard;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

const DEFAULT_HISTORY_PAGE_LIMIT: usize = 200;
pub const TURN_HISTORY_RECORD_TOO_LARGE: &str = "turn_history_record_too_large";
const TURN_PAGE_BYTES: usize = 2 * 1024 * 1024;
// A historical action can carry both per-call and net evidence. Only one
// such record is decoded on a slow-path page, never a whole turn.
const MAX_EDIT_RECORD_BYTES: usize =
    2 * crate::file_edits::MAX_EDITS_PAYLOAD_BYTES + TURN_PAGE_BYTES;
const MAX_SESSION_INDEX_RECORD_BYTES: usize = 1024 * 1024;

/// Old stored files have no `mcp_selection_customized`; such Sessions never
/// followed a MEM default and must not be rewritten by later default changes.
fn legacy_session_owns_its_mcp_selection() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StoredSession {
    pub session_id: String,
    pub display_name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub user_system_prompt: String,
    /// The role's additional system prompt this Agent was given when its team
    /// was created (set once at creation, never edited afterwards). A separate
    /// source from the role's built-in duties: Core renders it after them in
    /// its own slot, and it is pushed only while the Agent is a confirmed
    /// member of a valid team.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub role_system_prompt: String,
    #[serde(default, skip_serializing_if = "ExternalAccessSettings::is_default")]
    pub external_access: ExternalAccessSettings,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_endpoint_id: Option<String>,
    /// Ordered failover chain of model endpoint ids. The first entry is the
    /// currently applied endpoint (mirrored into `model_endpoint_id`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub model_endpoint_ids: Vec<String>,
    /// Session-only reasoning selection. It never mutates a shared endpoint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort_override: Option<String>,
    /// Per-endpoint session reasoning selections keyed by endpoint id.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub endpoint_reasoning_efforts: BTreeMap<String, String>,
    /// Per-endpoint explicit "allow automatic adjustment" opt-outs keyed by
    /// endpoint id. Absent means on (default): the `reason_effort` tool is
    /// offered; a `false` entry hides it and a model-issued adjustment is not
    /// honoured.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub endpoint_reasoning_auto_adjust: BTreeMap<String, bool>,
    /// Per-endpoint session input-token window overrides keyed by endpoint id.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub endpoint_max_input_tokens: BTreeMap<String, u32>,
    /// Usage/telemetry dashboard reset boundary (ms since epoch).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub telemetry_reset_at_ms: Option<i64>,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
    pub current_dir: String,
    pub profile: StoredSessionProfile,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env_overrides: Option<BTreeMap<String, String>>,
    #[serde(default)]
    pub mcp_server_ids: Vec<String>,
    /// Set once the Session chooses its own MCP servers. Before that it follows
    /// the MEM default. Absent in old files: those Sessions predate the default
    /// layer and keep exactly what they had instead of inheriting retroactively,
    /// so the field must not default to "follows the default" when deserializing.
    #[serde(default = "legacy_session_owns_its_mcp_selection")]
    pub mcp_selection_customized: bool,
    pub state: StoredSessionState,
    pub last_turn_id: Option<String>,
    pub raw_chat_history_path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_id: Option<String>,
    /// The team this Agent is being created for, while the team manifest
    /// does not name it yet. The manifest is the authority: a start that
    /// finds this marker and no manifest entry discards the Agent (it never
    /// was a member), one that finds the entry treats it as a member and
    /// clears the marker. Never inferred from the name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team_pending: Option<String>,
    #[serde(default)]
    pub ordinal: u32,
    /// Per-file resident instruction selection (sorted candidate paths).
    /// `None` keeps every discovered ecosystem instruction file resident,
    /// preserving the pre-selection loading behavior.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work_instruction_selected_files: Option<Vec<String>>,
}

pub const LEGACY_BASH_APPROVAL_ENV: &str = "TIMEM_BASH_APPROVAL";
pub const LEGACY_BASH_APPROVAL_NOTICE: &str = "legacy_bash_approval_retired";
const LEGACY_BASH_APPROVAL_MARKER: &str = ".legacy-bash-approval-retired";

pub fn is_explicit_legacy_ask(value: &str) -> bool {
    value.trim().eq_ignore_ascii_case("ask")
}

impl StoredSession {
    pub fn has_legacy_bash_ask(&self) -> bool {
        std::iter::once(&self.env)
            .chain(self.env_overrides.as_ref())
            .filter_map(|env| env.get(LEGACY_BASH_APPROVAL_ENV))
            .any(|value| is_explicit_legacy_ask(value))
    }

    fn normalize_retired_startup_settings(&mut self, remove_bash_approval: bool) -> bool {
        let mut changed = false;
        for env in std::iter::once(&mut self.env).chain(self.env_overrides.as_mut()) {
            if remove_bash_approval
                || !env
                    .get(LEGACY_BASH_APPROVAL_ENV)
                    .is_some_and(|value| is_explicit_legacy_ask(value))
            {
                changed |= env.remove(LEGACY_BASH_APPROVAL_ENV).is_some();
            }
            if let Some(value) = env.get_mut("TIMEM_WORK_INSTRUCTIONS") {
                if is_explicit_legacy_ask(value) {
                    *value = "silent".into();
                    changed = true;
                }
            }
        }
        changed
    }
}

/// Saved Feishu audience. Absence in pre-scope records means private only.
///
/// `PrivateAndGroup` is the one-group shape every Host understands and the
/// shape a one-group audience is still written in; `PrivateAndGroups` lists
/// two or more groups. Both name exact chat IDs — there is no wildcard, so a
/// group created later is admitted only once the user selects and saves it.
/// The list is canonical: sorted by ASCII ID and free of duplicates, so an
/// audience compares equal to itself whatever order the IDs were chosen in,
/// and an order-only change is no change of authority. Deserialization
/// canonicalizes what it reads (a list in any order) and rejects a duplicate
/// or an invalid ID, so a corrupt record never loads as a broader audience.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum FeishuScope {
    #[default]
    PrivateOnly,
    PrivateAndGroup {
        chat_id: String,
    },
    PrivateAndGroups {
        chat_ids: GroupIds,
    },
}

/// The chat IDs of a multi-group audience, serialized as the bare list and
/// canonicalized when read: sorted, without duplicates, every ID
/// well-formed, and at least two (one group is the `PrivateAndGroup`
/// shape). Unsorted input is canonicalized; a duplicate or an invalid ID is
/// refused rather than silently narrowed. A list past the per-binding bound
/// is read (and reported by the Host as `feishu_group_limit`, which the
/// wire can tell apart from a malformed scope) but is never valid, so it is
/// neither saved nor admitted. A newtype with its own `Deserialize`,
/// because `deserialize_with` on a field of an internally tagged variant
/// does not receive the field's value.
#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(transparent)]
pub struct GroupIds(Vec<String>);

impl<'de> Deserialize<'de> for GroupIds {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let ids = Vec::<String>::deserialize(deserializer)?;
        if ids.len() > MAX_FEISHU_GROUPS_PER_BINDING {
            // Over the bound: read as sent, normalized in no way (a
            // duplicate stays a duplicate, so nothing narrows into a valid
            // smaller scope), never valid (see `FeishuScope::valid`), never
            // saved; the Host answers `feishu_group_limit`.
            return Ok(Self(ids));
        }
        let canonical = FeishuScope::canonicalize(&ids).ok_or_else(|| {
            serde::de::Error::custom("private_and_groups needs distinct valid oc_ chat IDs")
        })?;
        if canonical.len() < 2 {
            return Err(serde::de::Error::custom(
                "private_and_groups needs two or more chat IDs; one group is private_and_group",
            ));
        }
        Ok(Self(canonical))
    }
}

impl std::ops::Deref for GroupIds {
    type Target = [String];
    fn deref(&self) -> &[String] {
        &self.0
    }
}

impl GroupIds {
    pub fn into_vec(self) -> Vec<String> {
        self.0
    }
}

/// The most groups one binding may select. A bound by structure: the Host
/// answers `feishu_group_limit` beyond it, and a saved list never grows past
/// it, so the verification of one save stays within its time budget.
pub const MAX_FEISHU_GROUPS_PER_BINDING: usize = 200;

impl FeishuScope {
    fn is_private(&self) -> bool {
        *self == Self::PrivateOnly
    }

    /// The single group of a one-group audience. `None` for a private
    /// audience and for a multi-group one: a caller that needs every group
    /// uses `groups()`, and a caller that must answer for exactly one group
    /// must not treat the first of several as "the" group.
    pub fn group_id(&self) -> Option<&str> {
        match self {
            Self::PrivateOnly => None,
            Self::PrivateAndGroup { chat_id } => Some(chat_id),
            Self::PrivateAndGroups { .. } => None,
        }
    }

    /// Every group this audience admits, in canonical order.
    pub fn groups(&self) -> &[String] {
        match self {
            Self::PrivateOnly => &[],
            Self::PrivateAndGroup { chat_id } => std::slice::from_ref(chat_id),
            Self::PrivateAndGroups { chat_ids } => chat_ids,
        }
    }

    /// Whether `chat_id` is one of this audience's exact groups.
    pub fn contains_group(&self, chat_id: &str) -> bool {
        self.groups().iter().any(|saved| saved == chat_id)
    }

    /// The canonical audience over exactly these groups: `None` for an
    /// empty list, a duplicate or an invalid ID, or more groups than one
    /// binding may hold; one group is the one-group shape, more the list.
    pub fn from_groups<I, S>(groups: I) -> Option<Self>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let ids: Vec<String> = groups
            .into_iter()
            .map(|id| id.as_ref().to_owned())
            .collect();
        let count = ids.len();
        let mut canonical = Self::canonicalize(&ids)?;
        if count == 1 {
            return Some(Self::PrivateAndGroup {
                chat_id: canonical.pop()?,
            });
        }
        Some(Self::PrivateAndGroups {
            chat_ids: GroupIds(canonical),
        })
    }

    /// `groups` in canonical order, or `None` when it is not a valid
    /// selection at all (empty, duplicate, malformed, over the bound).
    fn canonicalize(groups: &[String]) -> Option<Vec<String>> {
        if groups.is_empty() || groups.len() > MAX_FEISHU_GROUPS_PER_BINDING {
            return None;
        }
        let mut sorted = groups.to_vec();
        sorted.sort();
        sorted.dedup();
        if sorted.len() != groups.len() || !sorted.iter().all(|id| Self::valid_group_id(id)) {
            return None;
        }
        Some(sorted)
    }

    /// Whether this scope is over the per-binding group bound: read from the
    /// wire or disk, but never valid, and reported by the Host as
    /// `feishu_group_limit` rather than as a malformed scope.
    pub fn over_group_limit(&self) -> bool {
        matches!(self, Self::PrivateAndGroups { chat_ids } if chat_ids.len() > MAX_FEISHU_GROUPS_PER_BINDING)
    }

    pub fn valid(&self) -> bool {
        match self {
            Self::PrivateOnly => true,
            Self::PrivateAndGroup { chat_id } => Self::valid_group_id(chat_id),
            Self::PrivateAndGroups { chat_ids } => {
                chat_ids.len() >= 2
                    && chat_ids.len() <= MAX_FEISHU_GROUPS_PER_BINDING
                    && Self::canonicalize(chat_ids) == Some(chat_ids.to_vec())
            }
        }
    }

    pub fn valid_group_id(id: &str) -> bool {
        id.strip_prefix("oc_").is_some_and(|tail| {
            !tail.is_empty()
                && tail.len() <= 128
                && tail
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
        })
    }
}

/// One managed Feishu binding of an Agent: a local `lark-cli` profile and the
/// App ID it was verified to be. A profile names the binding; the App ID is
/// what `feishu_app_in_use` compares across Agents.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FeishuBinding {
    pub profile: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_id: Option<String>,
    #[serde(default, skip_serializing_if = "FeishuScope::is_private")]
    pub scope: FeishuScope,
    /// Host-verified presentation metadata, never used to grant access.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_name: Option<String>,
    /// Display names of a multi-group audience's groups, by chat ID. Like
    /// `group_name`, presentation only and never authority: a name is
    /// dropped when its ID is not in the audience, and the projection shows
    /// the ID where no name is known. Kept out of `same_authority`, so a
    /// renamed group does not revoke a connection.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub group_names: BTreeMap<String, String>,
}

impl FeishuBinding {
    pub fn private(profile: String, app_id: Option<String>) -> Self {
        Self {
            profile,
            app_id,
            scope: FeishuScope::PrivateOnly,
            group_name: None,
            group_names: BTreeMap::new(),
        }
    }

    pub fn same_authority(&self, other: &Self) -> bool {
        self.profile == other.profile && self.app_id == other.app_id && self.scope == other.scope
    }

    /// Replace the audience and keep only the presentation that still
    /// describes it: a single name only for the single shape, list names
    /// only for IDs the new audience names. Authority never depends on
    /// these; this only keeps the record internally consistent.
    pub fn set_scope(&mut self, scope: FeishuScope) {
        // Every name the old audience verified, by ID, whichever shape held it.
        let mut names = std::mem::take(&mut self.group_names);
        let single = self.scope.group_id().map(str::to_owned);
        if let (Some(old), Some(name)) = (single, self.group_name.take()) {
            names.entry(old).or_insert(name);
        }
        match &scope {
            FeishuScope::PrivateOnly => {}
            FeishuScope::PrivateAndGroup { chat_id } => {
                self.group_name = names.remove(chat_id.as_str());
            }
            FeishuScope::PrivateAndGroups { chat_ids } => {
                names.retain(|id, _| chat_ids.contains(id));
                self.group_names = names;
            }
        }
        self.scope = scope;
    }

    /// Record the names the Host verified for exactly the current audience
    /// (keys outside it are ignored), in the shape the audience uses.
    pub fn set_group_names(&mut self, names: BTreeMap<String, String>) {
        match &self.scope {
            FeishuScope::PrivateOnly => {}
            FeishuScope::PrivateAndGroup { chat_id } => {
                self.group_name = names.get(chat_id).cloned();
            }
            FeishuScope::PrivateAndGroups { chat_ids } => {
                self.group_names = names
                    .into_iter()
                    .filter(|(id, _)| chat_ids.contains(id))
                    .collect();
            }
        }
    }

    /// The display name of `chat_id` if the Host verified one.
    pub fn name_of(&self, chat_id: &str) -> Option<&str> {
        self.group_names
            .get(chat_id)
            .map(String::as_str)
            .or_else(|| {
                if self.scope.group_id() == Some(chat_id) {
                    self.group_name.as_deref()
                } else {
                    None
                }
            })
    }

    pub fn profile_valid(&self) -> bool {
        !self.profile.is_empty()
            && self.profile.len() <= 128
            && self.profile.trim() == self.profile
            && !self.profile.chars().any(char::is_control)
    }

    /// Whether the presentation fields agree with the audience: names only
    /// where there is a group, a single name only for the single shape, and
    /// list names only for IDs the audience actually names.
    fn names_valid(&self) -> bool {
        let valid_name = |name: &String| {
            !name.is_empty() && name.chars().count() <= 128 && !name.chars().any(char::is_control)
        };
        match &self.scope {
            FeishuScope::PrivateOnly => self.group_name.is_none() && self.group_names.is_empty(),
            FeishuScope::PrivateAndGroup { .. } => {
                self.group_names.is_empty() && self.group_name.as_ref().is_none_or(valid_name)
            }
            FeishuScope::PrivateAndGroups { chat_ids } => {
                self.group_name.is_none()
                    && self
                        .group_names
                        .iter()
                        .all(|(id, name)| chat_ids.contains(id) && valid_name(name))
            }
        }
    }
}

/// Byte budget of the whole binding list of one Agent. Saved settings are
/// bounded by structure, not by a business count: the Host caps running
/// gateways separately and reports every binding that does not run.
pub const MAX_FEISHU_BINDINGS_BYTES: usize = 16 * 1024;
/// Byte budget of every display name in one Agent's binding list.
pub const MAX_FEISHU_GROUP_NAMES_BYTES: usize = 16 * 1024;

impl FeishuBinding {
    /// Serialized size of this binding's authority: what grants access, and
    /// the only part counted against `MAX_FEISHU_BINDINGS_BYTES`.
    fn authority_bytes(&self) -> Option<usize> {
        serde_json::to_vec(&serde_json::json!({
            "profile": self.profile,
            "app_id": self.app_id,
            "scope": self.scope,
        }))
        .ok()
        .map(|v| v.len())
    }

    /// Serialized size of this binding's display names (`group_name` and
    /// `group_names`), the only part counted against the names budget.
    fn names_bytes(&self) -> Option<usize> {
        serde_json::to_vec(&serde_json::json!({
            "group_name": self.group_name,
            "group_names": self.group_names,
        }))
        .ok()
        .map(|v| v.len())
    }
}

/// External request access of one Agent. `feishu_profile`/`feishu_app_id` are
/// the single-binding fields every Host understands; `feishu_bindings` lists
/// additional bindings beyond the first so older Hosts still see the primary
/// one. The Host reads both and treats the legacy pair as binding zero.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct ExternalAccessSettings {
    pub general_enabled: Option<bool>,
    pub feishu_profile: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feishu_app_id: Option<String>,
    #[serde(default, skip_serializing_if = "FeishuScope::is_private")]
    pub feishu_scope: FeishuScope,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feishu_group_name: Option<String>,
    /// Multi-group display names of the first binding (see
    /// `FeishuBinding::group_names`); presentation only.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub feishu_group_names: BTreeMap<String, String>,
    /// Additional bindings; empty or absent means single-binding data.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub feishu_bindings: Vec<FeishuBinding>,
    /// File permissions are separate from text access and default to denied.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub general_attachments_enabled: bool,
    /// Profiles whose Feishu connection the user had and lost: the Host sets
    /// a profile here when its connection succeeds and keeps it across an
    /// unexpected exit, so the client may ask to reconnect only for these.
    /// A binding that never connected, one the user removed or re-identified,
    /// and records written before this field existed are absent: they may be
    /// connected by hand but are never asked for automatically. Host-only:
    /// a client's settings update never writes this list; it is derived from
    /// the saved bindings (see `retain_reconnect`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub feishu_reconnect: Vec<String>,
}

impl ExternalAccessSettings {
    /// The reconnect intent this Agent keeps when its bindings become
    /// `next`: every profile that still exists with the same App ID and audience. A
    /// removed or re-identified binding loses the intent (the user chose
    /// that); a binding kept as it was keeps it. Bounded by the binding
    /// count and free of duplicates, like the binding list itself.
    pub fn retain_reconnect(saved: &Self, next: &Self) -> Vec<String> {
        saved
            .feishu_reconnect
            .iter()
            .filter(|profile| {
                saved
                    .feishu_binding(profile)
                    .zip(next.feishu_binding(profile))
                    .is_some_and(|(old, new)| old.same_authority(&new))
            })
            .cloned()
            .collect()
    }

    /// Whether `profile` is a saved binding the user had connected.
    pub fn reconnect_requested(&self, profile: &str) -> bool {
        self.feishu_reconnect.iter().any(|saved| saved == profile)
    }

    fn is_default(&self) -> bool {
        self == &Self::default()
    }

    /// Every saved Feishu binding in a stable order: the legacy pair first,
    /// then the additional list. Duplicates (corrupt data) collapse to the
    /// first occurrence so a profile never maps to two gateways.
    pub fn feishu_bindings(&self) -> Vec<FeishuBinding> {
        let mut all: Vec<FeishuBinding> = Vec::with_capacity(1 + self.feishu_bindings.len());
        if self.feishu_profile.is_some() || self.feishu_app_id.is_some() {
            all.push(FeishuBinding {
                profile: self.feishu_profile.clone().unwrap_or_default(),
                app_id: self.feishu_app_id.clone(),
                scope: self.feishu_scope.clone(),
                group_name: self.feishu_group_name.clone(),
                group_names: self.feishu_group_names.clone(),
            });
        }
        for binding in &self.feishu_bindings {
            if !all.iter().any(|b| b.profile == binding.profile) {
                all.push(binding.clone());
            }
        }
        all
    }

    /// Normalize a binding list into the stored shape: the first binding goes
    /// to the legacy pair, the rest to `feishu_bindings`. Empty input clears
    /// both. Returns `Err` on an invalid, duplicated or over-limit list.
    pub fn from_feishu_bindings<I>(bindings: I) -> Result<Self, &'static str>
    where
        I: IntoIterator<Item = FeishuBinding>,
    {
        let mut settings = Self::default();
        // One serialized entry per binding is what `feishu_bindings_bytes`
        // counts; accumulate instead of re-serializing the growing list.
        let mut bytes = 0usize;
        for binding in bindings {
            if !binding.profile_valid() {
                return Err("feishu_profile_invalid");
            }
            if !binding.scope.valid() || !binding.names_valid() {
                return Err("feishu_group_invalid");
            }
            if settings.feishu_binding(&binding.profile).is_some() {
                return Err("feishu_duplicate_binding");
            }
            bytes = bytes.saturating_add(binding.authority_bytes().unwrap_or(usize::MAX));
            if bytes > MAX_FEISHU_BINDINGS_BYTES {
                return Err("feishu_bindings_limit");
            }
            if settings.feishu_profile.is_none() {
                settings.feishu_profile = Some(binding.profile);
                settings.feishu_app_id = binding.app_id;
                settings.feishu_scope = binding.scope;
                settings.feishu_group_name = binding.group_name;
                settings.feishu_group_names = binding.group_names;
            } else {
                settings.feishu_bindings.push(binding);
            }
        }
        settings.feishu_bindings.shrink_to_fit();
        settings.trim_group_names();
        Ok(settings)
    }

    /// Presentation never refuses a save: when the display names exceed
    /// their budget, the names are dropped (the projection shows the ID)
    /// while every binding and every chat ID stays exactly as requested.
    /// Deterministic: later bindings lose their names first.
    fn trim_group_names(&mut self) {
        while self.feishu_group_names_bytes().is_none() {
            // Later bindings lose their names first; within a binding the
            // single name goes before the list, the list from its end.
            let mut dropped = false;
            for binding in self.feishu_bindings.iter_mut().rev() {
                if binding.group_name.take().is_some() {
                    dropped = true;
                    break;
                }
                if binding.group_names.pop_last().is_some() {
                    dropped = true;
                    break;
                }
            }
            if !dropped {
                // The legacy first binding holds what is left.
                dropped = self.feishu_group_names.pop_last().is_some();
                if !dropped {
                    dropped = self.feishu_group_name.take().is_some();
                }
            }
            // Nothing left to drop yet still over budget cannot happen
            // (the authority budget would have refused first); never spin.
            if !dropped {
                break;
            }
        }
    }

    /// Serialized size of every binding's authority, `None` when it exceeds
    /// the budget. Pure Core bound: a corrupt or hostile record never grows
    /// the Session index record without limit. Reads use this; writers
    /// accumulate. Display names are bounded separately by
    /// `feishu_group_names_bytes`.
    pub fn feishu_bindings_bytes(&self) -> Option<usize> {
        let mut bytes = 0usize;
        for binding in self.feishu_bindings() {
            bytes = bytes.saturating_add(binding.authority_bytes().unwrap_or(usize::MAX));
        }
        (bytes <= MAX_FEISHU_BINDINGS_BYTES).then_some(bytes)
    }

    /// Serialized size of every display name, `None` over the names budget.
    pub fn feishu_group_names_bytes(&self) -> Option<usize> {
        let mut bytes = 0usize;
        for binding in self.feishu_bindings() {
            bytes = bytes.saturating_add(binding.names_bytes().unwrap_or(usize::MAX));
        }
        (bytes <= MAX_FEISHU_GROUP_NAMES_BYTES).then_some(bytes)
    }

    /// The number of saved bindings, legacy pair included.
    pub fn feishu_binding_count(&self) -> usize {
        usize::from(self.feishu_profile.is_some()) + self.feishu_bindings.len()
    }

    /// The saved binding whose profile is `profile`, legacy shape or not.
    pub fn feishu_binding(&self, profile: &str) -> Option<FeishuBinding> {
        if self.feishu_profile.as_deref() == Some(profile) {
            return Some(FeishuBinding {
                profile: profile.to_owned(),
                app_id: self.feishu_app_id.clone(),
                scope: self.feishu_scope.clone(),
                group_name: self.feishu_group_name.clone(),
                group_names: self.feishu_group_names.clone(),
            });
        }
        self.feishu_bindings
            .iter()
            .find(|b| b.profile == profile)
            .cloned()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct StoredSessionProfile {
    pub model: String,
    pub api_protocol: String,
    pub response_protocol: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum StoredSessionState {
    Ready,
    Interrupted,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ChatHistoryRecord {
    Message {
        role: ChatHistoryRole,
        turn_id: String,
        created_at_ms: i64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kind: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        command_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        delivery_state: Option<ChatCommandDeliveryState>,
        /// Structured identity of the mail this entry renders, for interfaces
        /// that draw a sender/recipients card. Evidence only: no copy of the
        /// body (the `content` already carries it), names are the Host's
        /// snapshot at delivery time so a replay shows the same card as the
        /// live event, and `None` on every record written before the field
        /// existed (interfaces must not infer participants from the text).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mail_card: Option<StoredMailCard>,
        content: String,
    },
    Event {
        role: ChatHistoryRole,
        turn_id: String,
        created_at_ms: i64,
        kind: ChatHistoryEventKind,
        content: String,
        #[serde(flatten)]
        extra: BTreeMap<String, Value>,
    },
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ChatCommandDeliveryState {
    Recorded,
    CoreAccepted,
}

/// One participant of a mail as the Host could prove it when the entry was
/// written. `name` is the Agent display name at that moment; `None` when the
/// id did not resolve locally (cross-instance, deleted), and interfaces show
/// the raw id rather than guessing.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StoredMailParty {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default)]
    pub status: StoredMailStatus,
}

/// What the Host could prove about one party. `Accepted` only for a recipient
/// whose delivery this Host performed or observed; never inferred from a
/// planned recipient list, the body text or the team roster.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum StoredMailStatus {
    Accepted,
    Failed,
    /// Missing on the wire: never read as accepted.
    #[default]
    Unknown,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum StoredMailDirection {
    In,
    Out,
}

/// The mail a `ChatHistoryRecord::Message` renders. Persisted on the same
/// record as the body so reload, reconnect and the live event draw one card;
/// `mail_id` is the spool id and is what makes two identical bodies in one
/// turn distinguishable.
///
/// `opened_turn` is set by the Host at the one moment an incoming card
/// becomes a Turn's input (the Turn opened for that mail). A mail that joined
/// a Turn already running, an outgoing card, a receipt or a user-typed
/// `[mailbox]` line never carries it. Absent on old records and means false;
/// false is never written, so an old binary reading a new record sees the
/// shape it already knows.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StoredMailCard {
    pub version: u8,
    pub direction: StoredMailDirection,
    pub mail_id: String,
    pub sender: StoredMailParty,
    pub recipients: Vec<StoredMailParty>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub opened_turn: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

impl ChatHistoryRecord {
    pub fn created_at_ms(&self) -> i64 {
        match self {
            ChatHistoryRecord::Message { created_at_ms, .. }
            | ChatHistoryRecord::Event { created_at_ms, .. } => *created_at_ms,
        }
    }

    pub fn turn_id(&self) -> &str {
        match self {
            ChatHistoryRecord::Message { turn_id, .. }
            | ChatHistoryRecord::Event { turn_id, .. } => turn_id,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ChatHistoryRole {
    User,
    Assistant,
    System,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ChatHistoryEventKind {
    FreeTalk,
    Progress,
    Action,
    ActionResult,
    #[serde(alias = "context_compact")]
    ContextCompress,
    Repair,
    /// Legacy `core.sub_answer` records from before the tool was removed.
    /// Kept so existing raw history keeps deserializing; no new records.
    SubAnswer,
    RuntimeNotice,
    Stats,
    Attachment,
    /// Command delivery tracking written by the web host. Historic rows carry
    /// a duplicated trailing `kind` key whose last value wins during
    /// deserialization, so those rows land in this variant too.
    CommandDelivery,
}

/// Value tier of one chat-history record for conversation eviction ordering.
///
/// Dialogue is the user-visible conversation surface (user submissions and
/// assistant final answers). Recovery keeps records whose semantics are not
/// clearly disposable, so tiered eviction never removes them automatically.
/// Process is the tool/work trail that dominates storage and is always the
/// first thing eviction reclaims.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatHistoryTier {
    Dialogue,
    Recovery,
    Process,
}

/// Classifies one history record for tiered conversation eviction. Malformed
/// lines never reach this function: parse failures are retained as-is.
pub fn conversation_record_tier(record: &ChatHistoryRecord) -> ChatHistoryTier {
    match record {
        ChatHistoryRecord::Message { role, .. } => match role {
            ChatHistoryRole::User | ChatHistoryRole::Assistant => ChatHistoryTier::Dialogue,
            ChatHistoryRole::System => ChatHistoryTier::Process,
        },
        ChatHistoryRecord::Event { kind, .. } => match kind {
            ChatHistoryEventKind::FreeTalk | ChatHistoryEventKind::Attachment => {
                ChatHistoryTier::Recovery
            }
            _ => ChatHistoryTier::Process,
        },
    }
}

/// Returns true when the JSONL line holds dialogue-tier content (user
/// submissions and assistant final answers). Malformed lines are not
/// dialogue, so usage scanners treat them as non-dialogue storage.
pub fn chat_history_line_is_dialogue(line: &str) -> bool {
    parse_chat_history_record_line(line)
        .map(|record| conversation_record_tier(&record) == ChatHistoryTier::Dialogue)
        .unwrap_or(false)
}

fn temporary_event_time(record: &ChatHistoryRecord) -> Option<i64> {
    match record {
        ChatHistoryRecord::Event {
            created_at_ms,
            kind:
                ChatHistoryEventKind::Action
                | ChatHistoryEventKind::ActionResult
                | ChatHistoryEventKind::ContextCompress
                | ChatHistoryEventKind::Repair
                | ChatHistoryEventKind::RuntimeNotice
                | ChatHistoryEventKind::CommandDelivery,
            ..
        } => Some(*created_at_ms),
        _ => None,
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChatHistoryPage {
    pub records: Vec<ChatHistoryRecord>,
    pub before_cursor: Option<String>,
    pub has_more: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionIndexRecovery {
    pub sessions: Vec<StoredSession>,
    pub invalid_records: usize,
    /// First retained corrupt artifact, kept for source compatibility.
    pub backup_path: Option<PathBuf>,
    /// Every corrupt artifact retained during this recovery pass.
    pub backup_paths: Vec<PathBuf>,
}

impl SessionIndexRecovery {
    pub fn repaired(&self) -> bool {
        !self.backup_paths.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionResumeNotice {
    pub history_path: PathBuf,
    pub current_dir: PathBuf,
    /// Local time label captured when the runtime restarted, so the notice
    /// reports the restart moment even if the next turn starts much later.
    pub restarted_at: String,
    /// Set when the pre-restart history ended with an active memo; the
    /// runtime-held memo did not survive the restart.
    pub previous_active_memo: Option<String>,
}

impl SessionResumeNotice {
    pub fn render(&self) -> String {
        format!(
            "Runtime restarted at {} (local time). Previous runtime/job state may be stale. If the user asks to continue or recover prior work, first inspect this Session's recent history below; use raw_chat search when more transcript context is needed, and scratch search/read when a prior checkpoint may exist. Before acting, verify the current cwd, files, and processes instead of assuming old runtime state is still valid. Ask the user whether to resume previous work if you are not sure.{}\n\n{}\n\nCurrent cwd: {}",
            self.restarted_at,
            self.previous_active_memo
                .as_deref()
                .map(|memo| format!(
                    "\nPrevious active memo is deleted by runtime: {{ {memo} }}.\nYou need to recreate memo if necessary."
                ))
                .unwrap_or_default(),
            chat_history_prompt_format_hint(&self.history_path),
            self.current_dir.display()
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionMetadataCommit {
    Durable,
    DirectorySyncFailed,
}

#[derive(Debug, Clone)]
pub struct SessionStore {
    root: PathBuf,
    history_indexes: Arc<Mutex<BTreeMap<PathBuf, HistoryIndex>>>,
    temporary_event_summaries: Arc<Mutex<BTreeMap<PathBuf, TemporaryEventSummary>>>,
    index_lock: Arc<Mutex<()>>,
    guard: MemGuard,
}

#[derive(Debug, Clone)]
struct HistoryIndex {
    file_len: u64,
    modified_at_ms: Option<u128>,
    entries: Vec<HistoryIndexEntry>,
}

#[derive(Debug, Clone)]
struct HistoryIndexEntry {
    byte_offset: u64,
    byte_len: u64,
    turn_id: String,
    is_restart_notice: bool,
}

fn is_history_restart_notice(record: &ChatHistoryRecord) -> bool {
    matches!(record, ChatHistoryRecord::Message { role: ChatHistoryRole::System, kind: Some(kind), .. } if kind == "runtime_restart")
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
struct TemporaryEventSummary {
    file_len: u64,
    min_created_at_ms: Option<i64>,
}

impl SessionStore {
    pub fn new(root: impl AsRef<Path>) -> Self {
        let root = root.as_ref().to_path_buf();
        Self {
            guard: MemGuard::for_memory_domain(&root, "session-index"),
            root,
            history_indexes: Arc::new(Mutex::new(BTreeMap::new())),
            temporary_event_summaries: Arc::new(Mutex::new(BTreeMap::new())),
            index_lock: Arc::new(Mutex::new(())),
        }
    }

    /// Cold launch only, under the Web/Shell workspace lease. The caller
    /// prints the notice before normalizing its cached source. An existing
    /// link or special file is not a marker; do not read or replace it.
    pub fn claim_legacy_bash_approval_notice(&self, explicit_ask: bool) -> std::io::Result<bool> {
        if !explicit_ask {
            return Ok(false);
        }
        let path = self.root.join(LEGACY_BASH_APPROVAL_MARKER);
        match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.is_file() && metadata.len() == 2 => {
                let mut options = fs::OpenOptions::new();
                options.read(true);
                #[cfg(unix)]
                {
                    use std::os::unix::fs::OpenOptionsExt;
                    options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
                }
                let file = options.open(&path)?;
                if file.metadata()?.is_file() {
                    let mut bytes = Vec::with_capacity(3);
                    file.take(3).read_to_end(&mut bytes)?;
                    if bytes == b"1\n" {
                        return Ok(false);
                    }
                }
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "invalid legacy approval marker",
                ));
            }
            Ok(_) => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "invalid legacy approval marker",
                ))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        atomic_write_file(&path, b"1\n")?;
        Ok(true)
    }

    /// Only mutate the two retired settings, leaving every other field and
    /// timestamp intact. Keep explicit ask evidence if the marker failed.
    pub fn migrate_retired_startup_settings(
        &self,
        session: &mut StoredSession,
        remove_bash_approval: bool,
    ) -> Result<(), String> {
        if !std::iter::once(&session.env)
            .chain(session.env_overrides.as_ref())
            .any(|env| {
                env.get(LEGACY_BASH_APPROVAL_ENV)
                    .is_some_and(|value| remove_bash_approval || !is_explicit_legacy_ask(value))
                    || env
                        .get("TIMEM_WORK_INSTRUCTIONS")
                        .is_some_and(|value| is_explicit_legacy_ask(value))
            })
        {
            return Ok(());
        }
        let mut updated = session.clone();
        if updated.normalize_retired_startup_settings(remove_bash_approval) {
            self.write_session_metadata(&updated, |path, _| {
                // This migration owns only two keys. Preserve even fields this
                // version cannot deserialize when it rewrites the record.
                let bytes =
                    fs::read(path).map_err(|_| "session_metadata_read_failed".to_string())?;
                let mut raw: Value = serde_json::from_slice(&bytes)
                    .map_err(|_| "session_metadata_parse_failed".to_string())?;
                raw["env"] = serde_json::to_value(&updated.env)
                    .map_err(|_| "session_record_serialize_failed".to_string())?;
                if let Some(overrides) = &updated.env_overrides {
                    raw["env_overrides"] = serde_json::to_value(overrides)
                        .map_err(|_| "session_record_serialize_failed".to_string())?;
                }
                let mut payload = serde_json::to_vec_pretty(&raw)
                    .map_err(|_| "session_record_serialize_failed".to_string())?;
                payload.push(b'\n');
                atomic_write_file(path, &payload)
                    .map_err(|_| "session_metadata_write_failed".to_string())?;
                restrict_session_path_permissions(path, false)
            })?;
            *session = updated;
        }
        Ok(())
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn sessions_dir(&self) -> PathBuf {
        self.root.join("sessions")
    }

    pub fn index_path(&self) -> PathBuf {
        self.sessions_dir().join("index.jsonl")
    }

    pub fn layout_marker_path(&self) -> PathBuf {
        self.sessions_dir().join(".metadata-v2")
    }

    pub fn metadata_path_for_session(&self, session_id: &str) -> PathBuf {
        self.sessions_dir()
            .join(sanitize_session_path_component(session_id))
            .join("session.json")
    }

    pub fn history_path_for_session(&self, session_id: &str) -> PathBuf {
        history_path_in(&self.sessions_dir(), session_id)
    }

    /// Persisted dynamic prompt context snapshot for one session. Written by
    /// the Web Host on graceful shutdown and consumed on session restore.
    pub fn prompt_context_path_for_session(&self, session_id: &str) -> PathBuf {
        self.sessions_dir()
            .join(sanitize_session_path_component(session_id))
            .join("prompt_context.json")
    }

    pub fn upsert_session(&self, session: &StoredSession) -> Result<(), String> {
        self.write_session_metadata(session, |path, payload| {
            atomic_write_file(path, payload)
                .map_err(|_| "session_metadata_write_failed".to_string())?;
            restrict_session_path_permissions(path, false)
        })
    }

    /// Separates refusal to replace metadata from an installed record whose
    /// directory sync failed. The latter is already visible in this process;
    /// the route owner applies it and reports the durability warning.
    pub fn replace_session_metadata(
        &self,
        session: &StoredSession,
    ) -> Result<SessionMetadataCommit, String> {
        self.write_session_metadata(session, |path, payload| {
            let replacement = crate::atomic_replace_file(path, payload, true)
                .map_err(|_| "session_metadata_write_failed".to_string())?;
            Ok(if replacement.directory_sync.is_ok() {
                SessionMetadataCommit::Durable
            } else {
                SessionMetadataCommit::DirectorySyncFailed
            })
        })
    }

    fn write_session_metadata<T>(
        &self,
        session: &StoredSession,
        replace: impl FnOnce(&Path, &[u8]) -> Result<T, String>,
    ) -> Result<T, String> {
        validate_session_id(&session.session_id)?;
        self.ensure_metadata_v2()?;
        let path = self.metadata_path_for_session(&session.session_id);
        let guard = MemGuard::for_memory_domain(
            &self.root,
            format!(
                "session-data-{}",
                sanitize_session_path_component(&session.session_id)
            ),
        );
        guard.with_write(|| {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).map_err(|_| "session_dir_create_failed".to_string())?;
                restrict_session_path_permissions(parent, true)?;
            }
            let mut payload = serde_json::to_vec_pretty(session)
                .map_err(|_| "session_record_serialize_failed".to_string())?;
            payload.push(b'\n');
            replace(&path, &payload)
        })?
    }

    fn ensure_metadata_v2(&self) -> Result<(), String> {
        if self.layout_marker_path().exists() {
            return Ok(());
        }
        let _index_lock = self
            .index_lock
            .lock()
            .map_err(|_| "session_index_lock_poisoned".to_string())?;
        self.guard.with_write(|| {
            if self.layout_marker_path().exists() {
                return Ok(());
            }
            fs::create_dir_all(self.sessions_dir())
                .map_err(|_| "session_dir_create_failed".to_string())?;
            restrict_session_path_permissions(&self.sessions_dir(), true)?;
            let sessions = self.list_legacy_sessions_unlocked()?;
            for session in sessions {
                let path = self.metadata_path_for_session(&session.session_id);
                if let Some(parent) = path.parent() {
                    fs::create_dir_all(parent)
                        .map_err(|_| "session_dir_create_failed".to_string())?;
                    restrict_session_path_permissions(parent, true)?;
                }
                let mut payload = serde_json::to_vec_pretty(&session)
                    .map_err(|_| "session_record_serialize_failed".to_string())?;
                payload.push(b'\n');
                crate::atomic_write_file(&path, &payload)
                    .map_err(|_| "session_metadata_write_failed".to_string())?;
                restrict_session_path_permissions(&path, false)?;
            }
            crate::atomic_write_file(&self.layout_marker_path(), b"2\n")
                .map_err(|_| "session_layout_marker_write_failed".to_string())?;
            restrict_session_path_permissions(&self.layout_marker_path(), false)?;
            if self.index_path().exists() {
                let archived = self.sessions_dir().join("index.v1.jsonl");
                if !archived.exists() {
                    fs::rename(self.index_path(), archived)
                        .map_err(|_| "session_index_archive_failed".to_string())?;
                } else {
                    fs::remove_file(self.index_path())
                        .map_err(|_| "session_index_archive_failed".to_string())?;
                }
            }
            Ok(())
        })?
    }
    pub fn list_sessions(&self) -> Result<Vec<StoredSession>, String> {
        if self.layout_marker_path().exists() {
            self.list_metadata_sessions_unlocked()
        } else {
            self.list_legacy_sessions_unlocked()
        }
    }

    /// Loads the restore index and repairs malformed JSONL records without
    /// discarding valid sessions. The exact original file is retained beside
    /// the index before the repaired replacement is installed.
    pub fn list_sessions_resilient(&self) -> Result<SessionIndexRecovery, String> {
        if self.layout_marker_path().exists() {
            let _index_lock = self
                .index_lock
                .lock()
                .map_err(|_| "session_index_lock_poisoned".to_string())?;
            return self
                .guard
                .with_write(|| self.recover_metadata_sessions_unlocked())?;
        }
        let recovery = match self.list_legacy_sessions_unlocked() {
            Ok(sessions) => SessionIndexRecovery {
                sessions,
                invalid_records: 0,
                backup_path: None,
                backup_paths: Vec::new(),
            },
            Err(error) if error == "session_record_parse_failed" => {
                let _index_lock = self
                    .index_lock
                    .lock()
                    .map_err(|_| "session_index_lock_poisoned".to_string())?;
                self.guard
                    .with_write(|| self.repair_session_index_unlocked())??
            }
            Err(error) => return Err(error),
        };
        self.ensure_metadata_v2()?;
        Ok(recovery)
    }

    fn repair_session_index_unlocked(&self) -> Result<SessionIndexRecovery, String> {
        // Another process may have repaired the index while this caller waited
        // for the cross-process memory guard.
        if let Ok(sessions) = self.list_legacy_sessions_unlocked() {
            return Ok(SessionIndexRecovery {
                sessions,
                invalid_records: 0,
                backup_path: None,
                backup_paths: Vec::new(),
            });
        }
        let path = self.index_path();
        let file =
            fs::File::open(&path).map_err(|_| "session_index_recovery_read_failed".to_string())?;
        let mut reader = BufReader::new(file);
        let mut sessions = Vec::new();
        let mut invalid_records = 0usize;
        while let Some(line) = read_bounded_jsonl_record(
            &mut reader,
            MAX_SESSION_INDEX_RECORD_BYTES,
            "session_index_recovery_read_failed",
        )? {
            if line.oversized {
                invalid_records = invalid_records.saturating_add(1);
                continue;
            }
            if line.bytes.iter().all(|byte| byte.is_ascii_whitespace()) {
                continue;
            }
            match serde_json::from_slice::<StoredSession>(&line.bytes) {
                Ok(session) => sessions.push(session),
                Err(_) => invalid_records = invalid_records.saturating_add(1),
            }
        }
        sessions.sort_by(|left, right| {
            right
                .updated_at_ms
                .cmp(&left.updated_at_ms)
                .then_with(|| left.session_id.cmp(&right.session_id))
        });
        let mut seen_session_ids = BTreeSet::new();
        sessions.retain(|session| {
            if seen_session_ids.insert(session.session_id.clone()) {
                true
            } else {
                invalid_records = invalid_records.saturating_add(1);
                false
            }
        });
        if invalid_records == 0 {
            return Err("session_index_recovery_not_needed".to_string());
        }
        let suffix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let backup_path = self
            .sessions_dir()
            .join(format!("index.jsonl.session-index-corrupt-backup-{suffix}"));
        copy_file_synced(&path, &backup_path, "session_index_backup")?;
        self.write_sessions_unlocked(&sessions)?;
        Ok(SessionIndexRecovery {
            sessions,
            invalid_records,
            backup_path: Some(backup_path.clone()),
            backup_paths: vec![backup_path],
        })
    }

    fn recover_metadata_sessions_unlocked(&self) -> Result<SessionIndexRecovery, String> {
        let mut sessions = Vec::new();
        let mut backup_paths = Vec::new();
        let entries = match fs::read_dir(self.sessions_dir()) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(SessionIndexRecovery {
                    sessions,
                    invalid_records: 0,
                    backup_path: None,
                    backup_paths,
                });
            }
            Err(_) => return Err("session_dir_read_failed".to_string()),
        };
        for entry in entries {
            let entry = entry.map_err(|_| "session_dir_read_failed".to_string())?;
            let file_type = entry
                .file_type()
                .map_err(|_| "session_dir_read_failed".to_string())?;
            if !file_type.is_dir() || entry.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            let path = entry.path().join("session.json");
            if !path.exists() {
                continue;
            }
            let parsed = fs::read(&path)
                .map_err(|_| "session_metadata_read_failed".to_string())
                .and_then(|bytes| {
                    serde_json::from_slice::<StoredSession>(&bytes)
                        .map_err(|_| "session_metadata_parse_failed".to_string())
                })
                .and_then(|session| {
                    if self.metadata_path_for_session(&session.session_id) == path {
                        Ok(session)
                    } else {
                        Err("session_metadata_id_mismatch".to_string())
                    }
                });
            match parsed {
                Ok(session) => sessions.push(session),
                Err(error)
                    if matches!(
                        error.as_str(),
                        "session_metadata_parse_failed" | "session_metadata_id_mismatch"
                    ) =>
                {
                    let suffix = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_nanos();
                    let backup = path.with_file_name(format!(
                        "session.json.session-metadata-corrupt-backup-{suffix}"
                    ));
                    fs::rename(&path, &backup)
                        .map_err(|_| "session_metadata_quarantine_failed".to_string())?;
                    restrict_session_path_permissions(&backup, false)?;
                    backup_paths.push(backup);
                }
                Err(error) => return Err(error),
            }
        }
        sessions.sort_by(|left, right| {
            right
                .updated_at_ms
                .cmp(&left.updated_at_ms)
                .then_with(|| left.session_id.cmp(&right.session_id))
        });
        Ok(SessionIndexRecovery {
            sessions,
            invalid_records: backup_paths.len(),
            backup_path: backup_paths.first().cloned(),
            backup_paths,
        })
    }

    fn list_metadata_sessions_unlocked(&self) -> Result<Vec<StoredSession>, String> {
        let mut sessions = Vec::new();
        let entries = match fs::read_dir(self.sessions_dir()) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(sessions),
            Err(_) => return Err("session_dir_read_failed".to_string()),
        };
        for entry in entries {
            let entry = entry.map_err(|_| "session_dir_read_failed".to_string())?;
            let file_type = entry
                .file_type()
                .map_err(|_| "session_dir_read_failed".to_string())?;
            if !file_type.is_dir() || entry.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            let path = entry.path().join("session.json");
            if !path.exists() {
                continue;
            }
            let bytes = fs::read(&path).map_err(|_| "session_metadata_read_failed".to_string())?;
            let session = serde_json::from_slice::<StoredSession>(&bytes)
                .map_err(|_| "session_metadata_parse_failed".to_string())?;
            if self.metadata_path_for_session(&session.session_id) != path {
                return Err("session_metadata_id_mismatch".to_string());
            }
            sessions.push(session);
        }
        sessions.sort_by(|left, right| {
            right
                .updated_at_ms
                .cmp(&left.updated_at_ms)
                .then_with(|| left.session_id.cmp(&right.session_id))
        });
        Ok(sessions)
    }

    fn list_legacy_sessions_unlocked(&self) -> Result<Vec<StoredSession>, String> {
        let path = self.index_path();
        if !path.exists() {
            return Ok(Vec::new());
        }
        let file = fs::File::open(path).map_err(|_| "session_index_open_failed")?;
        let mut reader = BufReader::new(file);
        let mut sessions = Vec::new();
        let mut session_ids = BTreeSet::new();
        while let Some(line) = read_bounded_jsonl_record(
            &mut reader,
            MAX_SESSION_INDEX_RECORD_BYTES,
            "session_index_read_failed",
        )? {
            if line.oversized || line.bytes.iter().all(|byte| byte.is_ascii_whitespace()) {
                if line.oversized {
                    return Err("session_record_parse_failed".to_string());
                }
                continue;
            }
            let session = serde_json::from_slice::<StoredSession>(&line.bytes)
                .map_err(|_| "session_record_parse_failed")?;
            if !session_ids.insert(session.session_id.clone()) {
                return Err("session_record_parse_failed".to_string());
            }
            sessions.push(session);
        }
        sessions.sort_by(|left, right| {
            right
                .updated_at_ms
                .cmp(&left.updated_at_ms)
                .then_with(|| left.session_id.cmp(&right.session_id))
        });
        Ok(sessions)
    }

    pub fn load_session(&self, session_id: &str) -> Result<Option<StoredSession>, String> {
        if self.layout_marker_path().exists() {
            validate_session_id(session_id)?;
            let path = self.metadata_path_for_session(session_id);
            return match fs::read(path) {
                Ok(bytes) => serde_json::from_slice(&bytes)
                    .map(Some)
                    .map_err(|_| "session_metadata_parse_failed".to_string()),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(_) => Err("session_metadata_read_failed".to_string()),
            };
        }
        Ok(self
            .list_legacy_sessions_unlocked()?
            .into_iter()
            .find(|session| session.session_id == session_id))
    }

    pub fn delete_session(&self, session_id: &str) -> Result<(), String> {
        self.ensure_metadata_v2()?;
        validate_session_id(session_id)?;
        let history_path = self.history_path_for_session(session_id);
        let session_dir = history_path
            .parent()
            .ok_or_else(|| "session_data_path_invalid".to_string())?;
        let deleted_dir = self.sessions_dir().join(format!(
            ".deleted-{}-{}-{}",
            sanitize_session_path_component(session_id),
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let session_guard = MemGuard::for_memory_domain(
            &self.root,
            format!(
                "session-data-{}",
                sanitize_session_path_component(session_id)
            ),
        );
        let renamed = session_guard.with_write(|| {
            if !self.metadata_path_for_session(session_id).exists() {
                return Err("session_not_found".to_string());
            }
            self.history_indexes
                .lock()
                .map_err(|_| "chat_history_index_poisoned".to_string())?
                .remove(&history_path);
            fs::rename(session_dir, &deleted_dir)
                .map_err(|_| "session_data_remove_failed".to_string())?;
            Ok::<_, String>(true)
        })??;
        if renamed {
            fs::remove_dir_all(deleted_dir)
                .map_err(|_| "session_data_remove_failed".to_string())?;
        }
        Ok(())
    }

    fn write_sessions_unlocked(&self, sessions: &[StoredSession]) -> Result<(), String> {
        let index_path = self.index_path();
        let temporary = index_path.with_extension("jsonl.tmp");
        let mut options = OpenOptions::new();
        options.create(true).write(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let result = (|| {
            let mut file = options
                .open(&temporary)
                .map_err(|_| "session_index_open_failed")?;
            for session in sessions {
                let line = serde_json::to_string(session)
                    .map_err(|_| "session_record_serialize_failed")?;
                writeln!(file, "{line}").map_err(|_| "session_index_write_failed")?;
            }
            file.sync_all().map_err(|_| "session_index_sync_failed")?;
            fs::rename(&temporary, &index_path).map_err(|_| "session_index_replace_failed")?;
            restrict_session_path_permissions(&index_path, false)?;
            #[cfg(unix)]
            fs::File::open(self.sessions_dir())
                .and_then(|directory| directory.sync_all())
                .map_err(|_| "session_index_dir_sync_failed")?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        result
    }

    pub fn append_history_record(
        &self,
        session_id: &str,
        record: &ChatHistoryRecord,
    ) -> Result<(), String> {
        let path = self.history_path_for_session(session_id);
        let summary_path = temporary_event_summary_path(&path);
        let mut bytes = serde_json::to_vec(record)
            .map_err(|_| "chat_history_record_serialize_failed".to_string())?;
        bytes.push(b'\n');
        MemGuard::for_memory_domain(
            &self.root,
            format!(
                "session-data-{}",
                sanitize_session_path_component(session_id)
            ),
        )
        .with_write(|| {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).map_err(|_| "chat_history_dir_create_failed")?;
            }
            let before_len = fs::metadata(&path)
                .map(|metadata| metadata.len())
                .unwrap_or(0);
            let mut options = OpenOptions::new();
            options.create(true).append(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = options
                .open(&path)
                .map_err(|_| "chat_history_open_failed")?;
            file.write_all(&bytes)
                .map_err(|_| "chat_history_write_failed".to_string())?;
            let metadata = file
                .metadata()
                .map_err(|_| "chat_history_open_failed".to_string())?;
            let file_len = metadata.len();
            let modified_at_ms = metadata
                .modified()
                .ok()
                .and_then(|value| value.duration_since(UNIX_EPOCH).ok())
                .map(|value| value.as_millis());
            let mut indexes = self
                .history_indexes
                .lock()
                .map_err(|_| "chat_history_index_poisoned".to_string())?;
            if let Some(index) = indexes
                .get_mut(&path)
                .filter(|index| index.file_len == before_len)
            {
                index.entries.push(HistoryIndexEntry {
                    byte_offset: before_len,
                    byte_len: bytes.len() as u64,
                    turn_id: record.turn_id().to_string(),
                    is_restart_notice: is_history_restart_notice(record),
                });
                index.file_len = file_len;
                index.modified_at_ms = modified_at_ms;
            } else {
                indexes.remove(&path);
            }
            drop(indexes);

            let temporary_time = temporary_event_time(record);
            let mut summaries = self
                .temporary_event_summaries
                .lock()
                .map_err(|_| "chat_history_summary_poisoned".to_string())?;
            let existing = summaries
                .get(&path)
                .copied()
                .or_else(|| read_temporary_event_summary(&summary_path));
            let summary =
                if let Some(mut summary) = existing.filter(|value| value.file_len == before_len) {
                    summary.file_len = file_len;
                    if let Some(created_at_ms) = temporary_time {
                        summary.min_created_at_ms = Some(
                            summary
                                .min_created_at_ms
                                .map_or(created_at_ms, |current| current.min(created_at_ms)),
                        );
                    }
                    summary
                } else if before_len == 0 {
                    TemporaryEventSummary {
                        file_len,
                        min_created_at_ms: temporary_time,
                    }
                } else {
                    // Unknown pre-existing history is repaired by the low-frequency
                    // retention pass; do not scan it on the append path.
                    summaries.remove(&path);
                    let _ = fs::remove_file(&summary_path);
                    return Ok::<(), String>(());
                };
            write_temporary_event_summary(&summary_path, summary)?;
            summaries.insert(path.clone(), summary);
            Ok(())
        })
        .map_err(|error| error.to_string())??;
        Ok(())
    }

    pub fn delete_history_message(
        &self,
        session_id: &str,
        turn_id: &str,
        role: ChatHistoryRole,
        role_index: usize,
    ) -> Result<ChatHistoryRecord, String> {
        let turn_id = turn_id.trim();
        if turn_id.is_empty() {
            return Err("turn_id_required".to_string());
        }
        MemGuard::for_memory_domain(
            &self.root,
            format!(
                "session-data-{}",
                sanitize_session_path_component(session_id)
            ),
        )
        .with_write(|| {
            self.delete_history_message_unlocked(session_id, turn_id, role, role_index)
        })?
    }

    fn delete_history_message_unlocked(
        &self,
        session_id: &str,
        turn_id: &str,
        role: ChatHistoryRole,
        role_index: usize,
    ) -> Result<ChatHistoryRecord, String> {
        let path = self.history_path_for_session(session_id);
        if !path.exists() {
            return Err("chat_message_not_found".to_string());
        }
        let parent = path
            .parent()
            .ok_or_else(|| "chat_history_path_invalid".to_string())?;
        let temporary = parent.join("raw_chat_history.jsonl.tmp");
        let source = fs::File::open(&path).map_err(|_| "chat_history_open_failed")?;
        let mut options = OpenOptions::new();
        options.create(true).write(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut target = options
            .open(&temporary)
            .map_err(|_| "chat_history_open_failed")?;
        let mut matching_index = 0usize;
        let mut deleted = None;
        for line in BufReader::new(source).lines() {
            let line = line.map_err(|_| "chat_history_read_failed")?;
            let parsed = parse_chat_history_record_line(&line);
            let matches_target = parsed.as_ref().is_some_and(|record| {
                matches!(
                    record,
                    ChatHistoryRecord::Message {
                        role: record_role,
                        turn_id: record_turn_id,
                        ..
                    } if *record_role == role && record_turn_id == turn_id
                )
            });
            if matches_target {
                if matching_index == role_index && deleted.is_none() {
                    deleted = parsed;
                    matching_index = matching_index.saturating_add(1);
                    continue;
                }
                matching_index = matching_index.saturating_add(1);
            }
            writeln!(target, "{line}").map_err(|_| "chat_history_write_failed".to_string())?;
        }
        let Some(deleted) = deleted else {
            let _ = fs::remove_file(&temporary);
            return Err("chat_message_not_found".to_string());
        };
        target
            .sync_all()
            .map_err(|_| "chat_history_sync_failed".to_string())?;
        fs::rename(&temporary, &path).map_err(|_| "chat_history_replace_failed".to_string())?;
        restrict_session_path_permissions(&path, false)?;
        #[cfg(unix)]
        fs::File::open(parent)
            .and_then(|directory| directory.sync_all())
            .map_err(|_| "chat_history_dir_sync_failed".to_string())?;
        self.history_indexes
            .lock()
            .map_err(|_| "chat_history_index_poisoned")?
            .remove(&path);
        invalidate_persisted_history_index(&path);
        self.temporary_event_summaries
            .lock()
            .map_err(|_| "chat_history_summary_poisoned")?
            .remove(&path);
        let _ = fs::remove_file(temporary_event_summary_path(&path));
        Ok(deleted)
    }

    /// Removes temporary chat-history events older than `cutoff_ms` while preserving
    /// every user/assistant message, durable event kinds, and malformed lines. The
    /// replacement is installed atomically.
    pub fn prune_temporary_history_events_before(
        &self,
        session_id: &str,
        cutoff_ms: i64,
    ) -> Result<usize, String> {
        validate_session_id(session_id)?;
        let path = self.history_path_for_session(session_id);
        let summary_path = temporary_event_summary_path(&path);
        MemGuard::for_memory_domain(
            &self.root,
            format!(
                "session-data-{}",
                sanitize_session_path_component(session_id)
            ),
        )
        .with_write(|| {
            let file_len = fs::metadata(&path)
                .map(|metadata| metadata.len())
                .unwrap_or(0);
            let cached_summary = self
                .temporary_event_summaries
                .lock()
                .map_err(|_| "chat_history_summary_poisoned".to_string())?
                .get(&path)
                .copied();
            let summary = cached_summary.or_else(|| read_temporary_event_summary(&summary_path));
            if let Some(summary) = summary.filter(|summary| {
                summary.file_len == file_len
                    && summary
                        .min_created_at_ms
                        .is_none_or(|created_at_ms| created_at_ms >= cutoff_ms)
            }) {
                self.temporary_event_summaries
                    .lock()
                    .map_err(|_| "chat_history_summary_poisoned".to_string())?
                    .insert(path.clone(), summary);
                return Ok(0);
            }
            if !path.exists() {
                let summary = TemporaryEventSummary {
                    file_len: 0,
                    min_created_at_ms: None,
                };
                write_temporary_event_summary(&summary_path, summary)?;
                self.temporary_event_summaries
                    .lock()
                    .map_err(|_| "chat_history_summary_poisoned".to_string())?
                    .insert(path.clone(), summary);
                return Ok(0);
            }
            let parent = path
                .parent()
                .ok_or_else(|| "chat_history_path_invalid".to_string())?;
            let temporary = parent.join(format!(
                "raw_chat_history.jsonl.retention.tmp-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos()
            ));
            let source = fs::File::open(&path).map_err(|_| "chat_history_open_failed")?;
            let mut options = OpenOptions::new();
            options.create_new(true).write(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut target = options
                .open(&temporary)
                .map_err(|_| "chat_history_open_failed")?;
            let result: Result<(usize, Option<i64>, u64), String> = (|| {
                let mut removed = 0usize;
                let mut min_created_at_ms = None;
                for line in BufReader::new(source).lines() {
                    let line = line.map_err(|_| "chat_history_read_failed".to_string())?;
                    if let Some(created_at_ms) = parse_chat_history_record_line(&line)
                        .as_ref()
                        .and_then(temporary_event_time)
                    {
                        if created_at_ms < cutoff_ms {
                            removed = removed.saturating_add(1);
                            continue;
                        }
                        min_created_at_ms = Some(
                            min_created_at_ms
                                .map_or(created_at_ms, |current: i64| current.min(created_at_ms)),
                        );
                    }
                    writeln!(target, "{line}")
                        .map_err(|_| "chat_history_write_failed".to_string())?;
                }
                if removed == 0 {
                    drop(target);
                    fs::remove_file(&temporary)
                        .map_err(|_| "chat_history_temp_remove_failed".to_string())?;
                    return Ok((0, min_created_at_ms, file_len));
                }
                target
                    .sync_all()
                    .map_err(|_| "chat_history_sync_failed".to_string())?;
                fs::rename(&temporary, &path)
                    .map_err(|_| "chat_history_replace_failed".to_string())?;
                restrict_session_path_permissions(&path, false)?;
                #[cfg(unix)]
                fs::File::open(parent)
                    .and_then(|directory| directory.sync_all())
                    .map_err(|_| "chat_history_dir_sync_failed".to_string())?;
                let retained_len = fs::metadata(&path)
                    .map(|metadata| metadata.len())
                    .map_err(|_| "chat_history_open_failed".to_string())?;
                Ok((removed, min_created_at_ms, retained_len))
            })();
            if result.is_err() {
                let _ = fs::remove_file(&temporary);
            }
            let (removed, min_created_at_ms, retained_len) = result?;
            let summary = TemporaryEventSummary {
                file_len: retained_len,
                min_created_at_ms,
            };
            write_temporary_event_summary(&summary_path, summary)?;
            self.temporary_event_summaries
                .lock()
                .map_err(|_| "chat_history_summary_poisoned".to_string())?
                .insert(path.clone(), summary);
            if removed > 0 {
                self.history_indexes
                    .lock()
                    .map_err(|_| "chat_history_index_poisoned".to_string())?
                    .remove(&path);
                invalidate_persisted_history_index(&path);
            }
            Ok(removed)
        })
        .map_err(|error| error.to_string())?
    }

    /// Removes oldest complete contiguous Turn groups until at least
    /// `bytes_to_remove` bytes have been reclaimed. Malformed lines are retained.
    pub fn prune_oldest_history_turns(
        &self,
        session_id: &str,
        bytes_to_remove: u64,
    ) -> Result<u64, String> {
        validate_session_id(session_id)?;
        if bytes_to_remove == 0 {
            return Ok(0);
        }
        self.prune_history_turns_with(session_id, Some(bytes_to_remove), None)
    }

    /// Removes every complete Turn block archived before `before_ms`
    /// (exclusive). This is the ordered primitive used by rolling eviction:
    /// callers derive the cutoff from the globally oldest block still present in
    /// another archive, so old blocks are always deleted before new ones.
    pub fn prune_history_turns_before(
        &self,
        session_id: &str,
        before_ms: i64,
    ) -> Result<u64, String> {
        validate_session_id(session_id)?;
        self.prune_history_turns_with(session_id, None, Some(before_ms))
    }

    /// Removes oldest process-tier records line-by-line until at least
    /// `bytes_to_remove` bytes have been reclaimed. Unlike turn-block pruning
    /// this works at single-record granularity: dialogue and recovery records
    /// and malformed lines are always retained, so a turn keeps its
    /// user/assistant content while its process trail is archived away first.
    pub fn prune_process_records_oldest(
        &self,
        session_id: &str,
        bytes_to_remove: u64,
    ) -> Result<u64, String> {
        validate_session_id(session_id)?;
        if bytes_to_remove == 0 {
            return Ok(0);
        }
        let path = self.history_path_for_session(session_id);
        let reclaimed = MemGuard::for_memory_domain(
            &self.root,
            format!(
                "session-data-{}",
                sanitize_session_path_component(session_id)
            ),
        )
        .with_write(|| {
            if !path.exists() {
                return Ok::<u64, String>(0);
            }
            let bytes = fs::read(&path).map_err(|_| "chat_history_read_failed".to_string())?;
            let classify = |raw: &[u8]| -> Option<i64> {
                std::str::from_utf8(raw)
                    .ok()
                    .map(str::trim_end)
                    .and_then(parse_chat_history_record_line)
                    .filter(|record| conversation_record_tier(record) == ChatHistoryTier::Process)
                    .map(|record| record.created_at_ms())
            };
            let mut records: Vec<(usize, Vec<u8>, Option<i64>)> = Vec::new();
            let mut start = 0usize;
            for (index, byte) in bytes.iter().enumerate() {
                if *byte != b'\n' {
                    continue;
                }
                let raw = bytes[start..=index].to_vec();
                let created_at_ms = classify(&raw);
                records.push((records.len(), raw, created_at_ms));
                start = index + 1;
            }
            if start < bytes.len() {
                let raw = bytes[start..].to_vec();
                let created_at_ms = classify(&raw);
                records.push((records.len(), raw, created_at_ms));
            }
            let mut candidates: Vec<(i64, usize, u64)> = records
                .iter()
                .filter_map(|(index, raw, created_at_ms)| {
                    created_at_ms.map(|value| (value, *index, raw.len() as u64))
                })
                .collect();
            candidates.sort_by_key(|left| (left.0, left.1));
            let mut remove = BTreeSet::new();
            let mut reclaimed = 0u64;
            for (_, index, size) in candidates {
                if reclaimed >= bytes_to_remove {
                    break;
                }
                reclaimed = reclaimed.saturating_add(size);
                remove.insert(index);
            }
            if remove.is_empty() {
                return Ok(0);
            }
            let retained = records
                .into_iter()
                .filter_map(|(index, raw, _)| (!remove.contains(&index)).then_some(raw))
                .collect::<Vec<_>>();
            let retained_bytes = retained.into_iter().flatten().collect::<Vec<_>>();
            atomic_write_file(&path, &retained_bytes)
                .map_err(|_| "chat_history_replace_failed".to_string())?;
            Ok(reclaimed)
        })??;
        self.history_indexes
            .lock()
            .map_err(|_| "chat_history_index_poisoned".to_string())?
            .remove(&path);
        invalidate_persisted_history_index(&path);
        self.temporary_event_summaries
            .lock()
            .map_err(|_| "chat_history_summary_poisoned".to_string())?
            .remove(&path);
        let _ = fs::remove_file(temporary_event_summary_path(&path));
        Ok(reclaimed)
    }

    /// Archive time of the oldest complete Turn block in this session. `None`
    /// means the file has no complete block yet (or does not exist).
    pub fn oldest_history_turn_ms(&self, session_id: &str) -> Result<Option<i64>, String> {
        validate_session_id(session_id)?;
        let path = self.history_path_for_session(session_id);
        let file = match fs::File::open(&path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err("chat_history_read_failed".to_string()),
        };
        let mut reader = BufReader::new(file);
        let mut first_turn: Option<String> = None;
        let mut archive_ms: Option<i64> = None;
        while let Some(record) =
            read_bounded_jsonl_record(&mut reader, 2 * 1024 * 1024, "chat_history_read_failed")?
        {
            if record.oversized {
                continue;
            }
            let Ok(text) = std::str::from_utf8(&record.bytes) else {
                continue;
            };
            let Some(parsed) = parse_chat_history_record_line(text.trim_end()) else {
                continue;
            };
            match first_turn.as_deref() {
                None => {
                    first_turn = Some(parsed.turn_id().to_string());
                    archive_ms = Some(parsed.created_at_ms());
                }
                Some(turn) if turn == parsed.turn_id() => {
                    archive_ms = Some(archive_ms.unwrap_or(i64::MIN).max(parsed.created_at_ms()));
                }
                Some(_) => break,
            }
        }
        Ok(archive_ms)
    }

    fn prune_history_turns_with(
        &self,
        session_id: &str,
        bytes_to_remove: Option<u64>,
        before_ms: Option<i64>,
    ) -> Result<u64, String> {
        let path = self.history_path_for_session(session_id);
        let removed = MemGuard::for_memory_domain(
            &self.root,
            format!(
                "session-data-{}",
                sanitize_session_path_component(session_id)
            ),
        )
        .with_write(|| {
            if !path.exists() {
                return Ok::<u64, String>(0);
            }
            let bytes = fs::read(&path).map_err(|_| "chat_history_read_failed".to_string())?;
            let mut records: Vec<(Vec<u8>, Option<String>, Option<i64>)> = Vec::new();
            let mut start = 0usize;
            for (index, byte) in bytes.iter().enumerate() {
                if *byte != b'\n' {
                    continue;
                }
                let raw = bytes[start..=index].to_vec();
                let parsed = std::str::from_utf8(&raw)
                    .ok()
                    .map(str::trim_end)
                    .and_then(parse_chat_history_record_line)
                    .map(|record| (record.turn_id().to_string(), record.created_at_ms()));
                records.push(match parsed {
                    Some((turn, created_at_ms)) => (raw, Some(turn), Some(created_at_ms)),
                    None => (raw, None, None),
                });
                start = index + 1;
            }
            if start < bytes.len() {
                let raw = bytes[start..].to_vec();
                let parsed = std::str::from_utf8(&raw)
                    .ok()
                    .map(str::trim_end)
                    .and_then(parse_chat_history_record_line)
                    .map(|record| (record.turn_id().to_string(), record.created_at_ms()));
                records.push(match parsed {
                    Some((turn, created_at_ms)) => (raw, Some(turn), Some(created_at_ms)),
                    None => (raw, None, None),
                });
            }
            let mut groups: Vec<(usize, usize, u64, bool, Option<i64>)> = Vec::new();
            let mut index = 0usize;
            while index < records.len() {
                let group_start = index;
                let turn = records[index].1.clone();
                let mut archive_ms = records[index].2;
                index += 1;
                while index < records.len() && turn.is_some() && records[index].1 == turn {
                    archive_ms = archive_ms.max(records[index].2);
                    index += 1;
                }
                let size = records[group_start..index]
                    .iter()
                    .map(|(raw, _, _)| raw.len() as u64)
                    .sum();
                groups.push((group_start, index, size, turn.is_some(), archive_ms));
            }
            let mut reclaimed = 0u64;
            let mut remove = BTreeSet::new();
            for (group_start, group_end, size, removable, archive_ms) in groups {
                let selected = match (bytes_to_remove, before_ms) {
                    (Some(limit), _) => reclaimed < limit,
                    (None, Some(cutoff)) => archive_ms.is_some_and(|value| value < cutoff),
                    (None, None) => false,
                };
                if !selected || !removable {
                    continue;
                }
                reclaimed = reclaimed.saturating_add(size);
                remove.extend(group_start..group_end);
            }
            if remove.is_empty() {
                return Ok(0);
            }
            let retained = records
                .into_iter()
                .enumerate()
                .filter_map(|(index, (raw, _, _))| (!remove.contains(&index)).then_some(raw))
                .collect::<Vec<_>>();
            let retained_bytes = retained.into_iter().flatten().collect::<Vec<_>>();
            atomic_write_file(&path, &retained_bytes)
                .map_err(|_| "chat_history_replace_failed".to_string())?;
            Ok(reclaimed)
        })??;
        self.history_indexes
            .lock()
            .map_err(|_| "chat_history_index_poisoned".to_string())?
            .remove(&path);
        invalidate_persisted_history_index(&path);
        self.temporary_event_summaries
            .lock()
            .map_err(|_| "chat_history_summary_poisoned".to_string())?
            .remove(&path);
        let _ = fs::remove_file(temporary_event_summary_path(&path));
        Ok(removed)
    }

    pub fn read_history_page(
        &self,
        session_id: &str,
        before_cursor: Option<&str>,
        turn_limit: usize,
    ) -> Result<ChatHistoryPage, String> {
        let path = self.history_path_for_session(session_id);
        let index = self.history_index_for_path(&path)?;
        read_history_page_from_index(&path, &index, before_cursor, turn_limit)
    }

    /// One bounded history page whose window ends at `turn_id`: the page holds
    /// `turn_limit` turns ending with the requested one, in the same
    /// cursor/has_more shape as [`Self::read_history_page`]. Restored sessions
    /// only carry the newest turns, so a chat-library jump to an older Turn
    /// needs to load the history around it without paging from the tail.
    /// `Ok(None)` means the session has no record for that Turn.
    pub fn read_history_page_ending_at_turn(
        &self,
        session_id: &str,
        turn_id: &str,
        turn_limit: usize,
    ) -> Result<Option<ChatHistoryPage>, String> {
        validate_session_id(session_id)?;
        let path = self.history_path_for_session(session_id);
        let index = self.history_index_for_path(&path)?;
        let Some(end) = index
            .entries
            .iter()
            .rposition(|entry| entry.turn_id == turn_id)
        else {
            return Ok(None);
        };
        read_history_page_from_index(&path, &index, Some(&(end + 1).to_string()), turn_limit)
            .map(Some)
    }

    /// Read one bounded page of a turn's records without scanning other payloads.
    pub fn read_turn_history_page(
        &self,
        session_id: &str,
        turn_id: &str,
        offset: usize,
    ) -> Result<(Vec<ChatHistoryRecord>, Option<usize>), String> {
        validate_session_id(session_id)?;
        let path = self.history_path_for_session(session_id);
        let index = self.history_index_for_path(&path)?;
        let entries: Vec<_> = index
            .entries
            .iter()
            .filter(|entry| entry.turn_id == turn_id)
            .collect();
        if offset >= entries.len() {
            return Ok((Vec::new(), None));
        }
        let mut file = fs::File::open(path).map_err(|_| "chat_history_open_failed")?;
        let mut records = Vec::new();
        let mut bytes_read = 0usize;
        let mut wire_bytes = 2usize; // [] replaces the JSONL framing
        let mut next = offset;
        for entry in entries.iter().skip(offset).take(64) {
            if entry.byte_len > (TURN_PAGE_BYTES - bytes_read) as u64 && !records.is_empty() {
                // A normal row that fits a fresh page must never lose detail.
                break;
            }
            if entry.byte_len > MAX_EDIT_RECORD_BYTES as u64 {
                return Err(TURN_HISTORY_RECORD_TOO_LARGE.into());
            }
            let len = entry.byte_len as usize;
            file.seek(SeekFrom::Start(entry.byte_offset))
                .map_err(|_| "chat_history_read_failed")?;
            let mut bytes = vec![0; len];
            file.read_exact(&mut bytes)
                .map_err(|_| "chat_history_read_failed")?;
            let line = String::from_utf8(bytes).map_err(|_| "chat_history_read_failed")?;
            let mut record = parse_chat_history_record_line(&line)
                .filter(|record| record.turn_id() == turn_id)
                .ok_or("chat_history_read_failed")?;
            drop(line);
            // Legacy lines can have different escaping, aliases or no trailing
            // newline. The index bounds reads, not the serialized records array.
            let encoded = json_byte_len(&record)? + usize::from(!records.is_empty());
            if wire_bytes + encoded > TURN_PAGE_BYTES {
                if !records.is_empty() {
                    break;
                }
                preview_oversized_edit_record(&mut record, wire_bytes + encoded)?;
                records.push(record);
                next += 1;
                break;
            }
            if len > TURN_PAGE_BYTES {
                // A noncanonical line can already fit after normalization.
                records.push(record);
                next += 1;
                break;
            }
            wire_bytes += encoded;
            records.push(record);
            bytes_read += len;
            next += 1;
        }
        Ok((records, (next < entries.len()).then_some(next)))
    }

    fn history_index_for_path(&self, path: &Path) -> Result<HistoryIndex, String> {
        if !path.exists() {
            return Ok(HistoryIndex {
                file_len: 0,
                modified_at_ms: None,
                entries: Vec::new(),
            });
        }
        let metadata = fs::metadata(path).map_err(|_| "chat_history_open_failed")?;
        let file_len = metadata.len();
        let modified_at_ms = metadata
            .modified()
            .ok()
            .and_then(|value| value.duration_since(UNIX_EPOCH).ok())
            .map(|value| value.as_millis());
        if let Some(existing) = self
            .history_indexes
            .lock()
            .map_err(|_| "chat_history_index_poisoned")?
            .get(path)
            .filter(|index| index.file_len == file_len && index.modified_at_ms == modified_at_ms)
            .cloned()
        {
            return Ok(existing);
        }

        let index = build_history_index(path, file_len, modified_at_ms)?;
        self.history_indexes
            .lock()
            .map_err(|_| "chat_history_index_poisoned")?
            .insert(path.to_path_buf(), index.clone());
        Ok(index)
    }
}

/// Measure escaped wire bytes without allocating another copy of a large diff.
fn json_byte_len(value: &impl Serialize) -> Result<usize, String> {
    #[derive(Default)]
    struct Counter(usize);
    impl Write for Counter {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0 += bytes.len();
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut counter = Counter::default();
    serde_json::to_writer(&mut counter, value).map_err(|_| "chat_history_read_failed")?;
    Ok(counter.0)
}

/// Preserve the original record and row order. Like the file-edit producer,
/// prefer complete small diffs over fragments the UI cannot display.
fn preview_oversized_edit_record(
    record: &mut ChatHistoryRecord,
    mut used: usize,
) -> Result<(), String> {
    use crate::file_edits::{SKIP_BUDGET, TURN_LEDGER_MAX_ENTRIES};
    use TURN_HISTORY_RECORD_TOO_LARGE as TOO_LARGE;
    let ChatHistoryRecord::Event { extra, .. } = record else {
        return Err(TOO_LARGE.into());
    };
    if extra
        .get("source")
        .is_some_and(|source| source != "core_topic")
    {
        return Err(TOO_LARGE.into());
    }
    let topic = extra.get_mut("payload").ok_or(TOO_LARGE)?;
    let is_action = match topic["topic"]["name"].as_str() {
        Some(crate::CORE_TOPIC_ACTION) => true,
        Some(crate::CORE_TOPIC_MODEL_RESPONSE) => false,
        _ => return Err(TOO_LARGE.into()),
    };
    let payload = topic
        .get_mut("payload")
        .and_then(Value::as_object_mut)
        .ok_or(TOO_LARGE)?;
    let mut candidates = Vec::new();
    for (key, value) in payload {
        if key != "turn_edits" && !(is_action && key == "edits") {
            continue;
        }
        let Some(rows) = value.as_array_mut() else {
            continue;
        };
        if rows.len() > TURN_LEDGER_MAX_ENTRIES {
            return Err(TOO_LARGE.into());
        }
        for row in rows {
            if let Some(diff) = row["diff"].as_str() {
                candidates.push((json_byte_len(&diff)?, row));
            }
        }
    }
    candidates.sort_by_key(|(size, _)| *size);
    for (diff_bytes, row) in candidates.into_iter().rev() {
        if used <= TURN_PAGE_BYTES {
            break;
        }
        row["diff"] = Value::Null;
        // Account for the original row without serializing the large diff again.
        used -= json_byte_len(row)? - b"null".len() + diff_bytes;
        row["truncated"] = Value::Bool(true);
        row["skip_reason"] = Value::from(SKIP_BUDGET);
        used += json_byte_len(row)?;
    }
    if used > TURN_PAGE_BYTES {
        return Err(TOO_LARGE.into());
    }
    Ok(())
}

fn temporary_event_summary_path(history_path: &Path) -> PathBuf {
    history_path.with_file_name("raw_chat_history.retention.json")
}

fn read_temporary_event_summary(path: &Path) -> Option<TemporaryEventSummary> {
    let bytes = fs::read(path).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn write_temporary_event_summary(
    path: &Path,
    summary: TemporaryEventSummary,
) -> Result<(), String> {
    let mut bytes = serde_json::to_vec(&summary)
        .map_err(|_| "chat_history_summary_serialize_failed".to_string())?;
    bytes.push(b'\n');
    atomic_write_file(path, &bytes).map_err(|_| "chat_history_summary_write_failed".to_string())
}

struct BoundedJsonlRecord {
    bytes: Vec<u8>,
    oversized: bool,
}

fn read_bounded_jsonl_record(
    reader: &mut impl BufRead,
    max_bytes: usize,
    read_error: &str,
) -> Result<Option<BoundedJsonlRecord>, String> {
    let mut bytes = Vec::new();
    let mut oversized = false;
    let mut saw_data = false;
    loop {
        let buffer = reader.fill_buf().map_err(|_| read_error.to_string())?;
        if buffer.is_empty() {
            return if saw_data {
                Ok(Some(BoundedJsonlRecord { bytes, oversized }))
            } else {
                Ok(None)
            };
        }
        saw_data = true;
        let consumed = buffer
            .iter()
            .position(|byte| *byte == b'\n')
            .map(|index| index + 1)
            .unwrap_or(buffer.len());
        let content_len = if buffer.get(consumed.saturating_sub(1)) == Some(&b'\n') {
            consumed - 1
        } else {
            consumed
        };
        if !oversized {
            let remaining = max_bytes.saturating_sub(bytes.len());
            let keep = content_len.min(remaining);
            bytes.extend_from_slice(&buffer[..keep]);
            if keep < content_len {
                oversized = true;
            }
        }
        let finished = buffer.get(consumed.saturating_sub(1)) == Some(&b'\n');
        reader.consume(consumed);
        if finished {
            return Ok(Some(BoundedJsonlRecord { bytes, oversized }));
        }
    }
}

fn copy_file_synced(source: &Path, target: &Path, label: &str) -> Result<(), String> {
    let mut source_file = fs::File::open(source).map_err(|_| format!("{label}_read_failed"))?;
    let mut options = OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut target_file = options
        .open(target)
        .map_err(|_| format!("{label}_open_failed"))?;
    std::io::copy(&mut source_file, &mut target_file)
        .and_then(|_| target_file.sync_all())
        .map_err(|_| format!("{label}_write_failed"))?;
    #[cfg(unix)]
    if let Some(parent) = target.parent() {
        fs::File::open(parent)
            .and_then(|directory| directory.sync_all())
            .map_err(|_| format!("{label}_dir_sync_failed"))?;
    }
    Ok(())
}

#[cfg(unix)]
fn restrict_session_path_permissions(path: &Path, directory: bool) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;

    let mode = if directory { 0o700 } else { 0o600 };
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
        .map_err(|_| "session_permissions_update_failed".to_string())
}

#[cfg(not(unix))]
fn restrict_session_path_permissions(_path: &Path, _directory: bool) -> Result<(), String> {
    Ok(())
}

#[derive(Serialize, Deserialize)]
struct PersistedHistoryIndex {
    indexed_len: u64,
    #[serde(default)]
    entries: Vec<PersistedHistoryIndexEntry>,
}

#[derive(Serialize, Deserialize)]
struct PersistedHistoryIndexEntry {
    o: u64,
    l: u64,
    t: String,
    #[serde(default)]
    r: bool,
}

fn persisted_history_index_path(history_path: &Path) -> PathBuf {
    history_path.with_file_name("raw_chat_history.index.json")
}

pub(crate) fn invalidate_persisted_history_index(history_path: &Path) {
    let _ = fs::remove_file(persisted_history_index_path(history_path));
}

/// Loads a persisted index checkpoint and validates that the covered prefix
/// really ends on a complete line boundary of the current history file.
fn load_persisted_history_index(
    history_path: &Path,
    file_len: u64,
) -> Option<(u64, Vec<HistoryIndexEntry>)> {
    let bytes = fs::read(persisted_history_index_path(history_path)).ok()?;
    let persisted: PersistedHistoryIndex = serde_json::from_slice(&bytes).ok()?;
    let indexed_len = persisted.indexed_len;
    if indexed_len > file_len {
        return None;
    }
    if indexed_len == 0 {
        return Some((0, Vec::new()));
    }
    let mut file = fs::File::open(history_path).ok()?;
    file.seek(SeekFrom::Start(indexed_len - 1)).ok()?;
    let mut boundary = [0u8; 1];
    file.read_exact(&mut boundary).ok()?;
    if boundary[0] != b'\n' {
        return None;
    }
    let entries = persisted
        .entries
        .into_iter()
        .map(|entry| HistoryIndexEntry {
            byte_offset: entry.o,
            byte_len: entry.l,
            turn_id: entry.t,
            is_restart_notice: entry.r,
        })
        .collect::<Vec<_>>();
    if let Some(last) = entries.last() {
        if last.byte_offset.saturating_add(last.byte_len) > indexed_len {
            return None;
        }
    }
    Some((indexed_len, entries))
}

/// Scans history lines from `start_offset` to EOF, returning the index
/// entries plus the byte offset reached (the new indexed length).
fn scan_history_lines_from(
    history_path: &Path,
    start_offset: u64,
) -> Result<(Vec<HistoryIndexEntry>, u64), String> {
    let file = fs::File::open(history_path).map_err(|_| "chat_history_open_failed")?;
    let mut reader = BufReader::new(file);
    if start_offset > 0 {
        reader
            .seek(SeekFrom::Start(start_offset))
            .map_err(|_| "chat_history_read_failed")?;
    }
    let mut byte_offset = start_offset;
    let mut entries = Vec::new();
    let mut line = String::new();
    loop {
        line.clear();
        let byte_len = reader
            .read_line(&mut line)
            .map_err(|_| "chat_history_read_failed")?;
        if byte_len == 0 {
            break;
        }
        if let Some(record) = (!line.trim().is_empty())
            .then(|| parse_chat_history_record_line(&line))
            .flatten()
        {
            entries.push(HistoryIndexEntry {
                byte_offset,
                byte_len: byte_len as u64,
                turn_id: record.turn_id().to_string(),
                is_restart_notice: is_history_restart_notice(&record),
            });
        }
        byte_offset = byte_offset.saturating_add(byte_len as u64);
    }
    Ok((entries, byte_offset))
}

fn persist_history_index(history_path: &Path, indexed_len: u64, entries: &[HistoryIndexEntry]) {
    let persisted = PersistedHistoryIndex {
        indexed_len,
        entries: entries
            .iter()
            .map(|entry| PersistedHistoryIndexEntry {
                o: entry.byte_offset,
                l: entry.byte_len,
                t: entry.turn_id.clone(),
                r: entry.is_restart_notice,
            })
            .collect(),
    };
    let bytes = match serde_json::to_vec(&persisted) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!(
                "[chat_history_index_warning] chat_history_index_serialize_failed path={:?} reason={error}",
                history_path
            );
            return;
        }
    };
    if let Err(error) = atomic_write_file(&persisted_history_index_path(history_path), &bytes) {
        eprintln!(
            "[chat_history_index_warning] chat_history_index_persist_failed path={:?} reason={error}",
            history_path
        );
    }
}

fn build_history_index(
    path: &Path,
    file_len: u64,
    modified_at_ms: Option<u128>,
) -> Result<HistoryIndex, String> {
    // Restarting the process drops the in-memory index cache; rescanning the
    // whole file (hundreds of MB in long-lived memories) line by line is what
    // makes the session area load slowly on the first connect. Reuse the
    // persisted checkpoint and only scan the appended tail.
    let (mut indexed_len, mut entries) =
        load_persisted_history_index(path, file_len).unwrap_or((0, Vec::new()));
    if indexed_len < file_len {
        let (new_entries, scanned_len) = scan_history_lines_from(path, indexed_len)?;
        entries.extend(new_entries);
        indexed_len = scanned_len;
    }
    let index = HistoryIndex {
        file_len,
        modified_at_ms,
        entries,
    };
    persist_history_index(path, indexed_len, &index.entries);
    Ok(index)
}

fn read_history_page_from_index(
    path: &Path,
    index: &HistoryIndex,
    before_cursor: Option<&str>,
    turn_limit: usize,
) -> Result<ChatHistoryPage, String> {
    let turn_limit = if turn_limit == 0 {
        DEFAULT_HISTORY_PAGE_LIMIT
    } else {
        turn_limit
    };
    let requested_end = before_cursor
        .map(|cursor| {
            cursor
                .parse::<usize>()
                .map_err(|_| "invalid_history_cursor")
        })
        .transpose()?;
    let end = requested_end
        .unwrap_or(index.entries.len())
        .min(index.entries.len());
    let start = page_start_index(&index.entries, end, turn_limit);
    if index.entries.is_empty() && !path.exists() {
        return Ok(ChatHistoryPage {
            records: Vec::new(),
            before_cursor: None,
            has_more: false,
        });
    }
    let mut file = fs::File::open(path).map_err(|_| "chat_history_open_failed")?;
    let mut records = Vec::with_capacity(end.saturating_sub(start));
    for entry in &index.entries[start..end] {
        file.seek(SeekFrom::Start(entry.byte_offset))
            .map_err(|_| "chat_history_read_failed")?;
        let mut bytes = vec![0; entry.byte_len as usize];
        file.read_exact(&mut bytes)
            .map_err(|_| "chat_history_read_failed")?;
        let line = String::from_utf8(bytes).map_err(|_| "chat_history_read_failed")?;
        if let Some(record) = parse_chat_history_record_line(&line) {
            // Collapse only adjacent structured restart markers; keep raw offsets intact.
            if is_history_restart_notice(&record)
                && records.last().is_some_and(is_history_restart_notice)
            {
                records.pop();
            }
            records.push(record);
        }
    }
    Ok(ChatHistoryPage {
        records,
        before_cursor: (start > 0).then(|| start.to_string()),
        has_more: start > 0,
    })
}

fn page_start_index(entries: &[HistoryIndexEntry], end: usize, limit: usize) -> usize {
    let mut start = end;
    let mut turn_count = 0usize;
    while start > 0 && turn_count < limit {
        let turn_id = &entries[start - 1].turn_id;
        let mut turn_start = start - 1;
        while turn_start > 0 && entries[turn_start - 1].turn_id == *turn_id {
            turn_start -= 1;
        }
        let counts_as_turn = entries[turn_start..start]
            .iter()
            .any(|entry| !entry.is_restart_notice);
        start = turn_start;
        if counts_as_turn {
            turn_count = turn_count.saturating_add(1);
        }
    }
    start
}

pub fn read_history_page_from_path(
    path: &Path,
    before_cursor: Option<&str>,
    turn_limit: usize,
) -> Result<ChatHistoryPage, String> {
    // Share page boundaries with the cached reader, including legacy restart notices.
    if !path.exists() {
        return Ok(ChatHistoryPage {
            records: Vec::new(),
            before_cursor: None,
            has_more: false,
        });
    }
    let metadata = fs::metadata(path).map_err(|_| "chat_history_open_failed")?;
    let index = build_history_index(path, metadata.len(), None)?;
    read_history_page_from_index(path, &index, before_cursor, turn_limit)
}

pub fn read_all_history_records(path: &Path) -> Result<Vec<ChatHistoryRecord>, String> {
    if !path.exists() {
        return Ok(Vec::new());
    }
    let file = fs::File::open(path).map_err(|_| "chat_history_open_failed")?;
    let mut records = Vec::new();
    for line in BufReader::new(file).lines() {
        let line = line.map_err(|_| "chat_history_read_failed")?;
        if line.trim().is_empty() {
            continue;
        }
        if let Some(record) = parse_chat_history_record_line(&line) {
            records.push(record);
        }
    }
    Ok(records)
}

/// Parses one JSONL history line, including legacy duplicate-key rows.
pub fn parse_chat_history_record_line(line: &str) -> Option<ChatHistoryRecord> {
    match serde_json::from_str::<ChatHistoryRecord>(line) {
        Ok(record) => Some(record),
        // Historic writer bugs produced duplicated JSON keys (e.g. a trailing
        // `kind`). Strict parsing rejects duplicates while `Value` parsing
        // keeps the last one, so route those rows through the tolerant path
        // instead of losing them as malformed forever.
        Err(_) => serde_json::from_str::<serde_json::Value>(line)
            .ok()
            .and_then(|value| serde_json::from_value::<ChatHistoryRecord>(value).ok()),
    }
}

pub fn chat_history_prompt_format_hint(path: &Path) -> String {
    let message = ChatHistoryRecord::Message {
        role: ChatHistoryRole::User,
        turn_id: "...".to_string(),
        created_at_ms: 123,
        kind: None,
        command_id: None,
        delivery_state: None,
        mail_card: None,
        content: "...".to_string(),
    };
    let event = ChatHistoryRecord::Event {
        role: ChatHistoryRole::System,
        turn_id: "...".to_string(),
        created_at_ms: 123,
        kind: ChatHistoryEventKind::ActionResult,
        content: "...".to_string(),
        extra: BTreeMap::new(),
    };
    format!(
        "Refer to chat history when necessary:\npath: {}\nformat: JSONL, one record per line.\nrecord types:\n- {}\n- {}\nMessage records may include optional kind for user entries: task, supplement, approval, or queued_interrupted.\nqueued_interrupted marks queued input that was never dispatched into a Core Turn; never resume it as a task.\nAdditional event fields may appear depending on kind.",
        path.display(),
        serde_json::to_string(&message).expect("chat history message example serializes"),
        serde_json::to_string(&event).expect("chat history event example serializes")
    )
}

pub fn new_stored_session(
    session_id: impl Into<String>,
    display_name: impl Into<String>,
    current_dir: impl AsRef<Path>,
    profile: StoredSessionProfile,
    history_path: impl AsRef<Path>,
) -> StoredSession {
    let now = now_ms();
    StoredSession {
        user_system_prompt: String::new(),
        role_system_prompt: String::new(),
        external_access: Default::default(),
        model_endpoint_id: None,
        model_endpoint_ids: Vec::new(),
        reasoning_effort_override: None,
        endpoint_reasoning_efforts: BTreeMap::new(),
        endpoint_reasoning_auto_adjust: BTreeMap::new(),
        endpoint_max_input_tokens: BTreeMap::new(),
        telemetry_reset_at_ms: None,
        session_id: session_id.into(),
        display_name: display_name.into(),
        created_at_ms: now,
        updated_at_ms: now,
        current_dir: current_dir.as_ref().display().to_string(),
        profile,
        env: BTreeMap::new(),
        env_overrides: Some(BTreeMap::new()),
        mcp_server_ids: Vec::new(),
        mcp_selection_customized: false,
        state: StoredSessionState::Ready,
        last_turn_id: None,
        raw_chat_history_path: history_path.as_ref().display().to_string(),
        group_id: None,
        team_pending: None,
        ordinal: 0,
        work_instruction_selected_files: None,
    }
}

pub(crate) fn validate_session_id(value: &str) -> Result<(), String> {
    let valid = !value.is_empty()
        && value.len() <= 160
        && value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_'));
    valid
        .then_some(())
        .ok_or_else(|| "session_id_invalid".to_string())
}

pub(crate) fn history_path_in(sessions_dir: &Path, session_id: &str) -> PathBuf {
    sessions_dir
        .join(sanitize_session_path_component(session_id))
        .join("raw_chat_history.jsonl")
}

pub(crate) fn sanitize_session_path_component(value: &str) -> String {
    let sanitized = value
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_') {
                ch
            } else {
                '_'
            }
        })
        .collect::<String>();
    if sanitized.is_empty() {
        "session".to_string()
    } else {
        sanitized
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

#[cfg(test)]
#[path = "../tests/unit/external_access_settings_tests.rs"]
mod external_access_settings_tests;
