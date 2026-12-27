use agent_core::MemGuard;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

pub const MAX_SESSION_GROUPS: usize = 64;
pub const MAX_SESSION_GROUP_NAME_CHARS: usize = 80;
const MAX_SESSION_GROUP_ID_BYTES: usize = 160;
/// Bound on the base part of `session_groups.json` — everything a record
/// from before roles carried (`id`, `name`, `system_prompt`, the v1
/// fields) — applied on both load and save. The save rejects with
/// `session_group_store_too_large` instead of writing an unloadable file.
/// A file written by an older build within this bound is therefore always
/// loadable, and a newer build never refuses data the older one accepted.
const MAX_SESSION_GROUP_FILE_BYTES: u64 = 512 * 1024;
/// Bound on the part roles added to the same file: `version`, `members`
/// and `next_index` of every record. Bounded on its own so that a store
/// full of legitimate old prompts (the base bound above) can still be
/// mapped: the mapping adds its own bytes, never eats the base's. The
/// whole file is still bounded (base + roster), read and written alike.
const MAX_SESSION_GROUP_ROSTER_BYTES: u64 = 1024 * 1024;

/// The bytes of the roles-era fields of one stored record (`version`,
/// `members`, `next_index`); the base is the record without them, encoded
/// exactly as the file is (pretty), so an older build's own bound on the
/// base compares like for like.
fn split_record_bytes(record: &serde_json::Value) -> (usize, usize) {
    let whole = serde_json::to_vec_pretty(record)
        .map(|bytes| bytes.len())
        .unwrap_or(usize::MAX);
    let mut base = record.clone();
    if let serde_json::Value::Object(map) = &mut base {
        map.remove("version");
        map.remove("members");
        map.remove("next_index");
    }
    let base_bytes = serde_json::to_vec_pretty(&base)
        .map(|bytes| bytes.len())
        .unwrap_or(usize::MAX);
    (base_bytes, whole.saturating_sub(base_bytes))
}

/// Load-side bound: the whole file, as base plus roster, so every file the
/// save accepts is one the load reads.
fn file_within_bounds(len: u64) -> bool {
    len <= MAX_SESSION_GROUP_FILE_BYTES + MAX_SESSION_GROUP_ROSTER_BYTES
}
/// Upper bound on active (non-archived) members of one team, admin included,
/// judged on the result of a mixed add/remove. Existing teams above it are
/// never truncated and may still shed members.
pub const MAX_TEAM_ACTIVE_MEMBERS: usize = 24;
/// The on-disk record version this binary writes. A record without
/// `version` is a pre-roles team (v1) that the user must map once; a record
/// with a higher version is left untouched and refused, never migrated.
pub const SESSION_GROUP_VERSION: u32 = 2;

pub use agent_core::TeamRole;

/// `"<label>-<index>"`, the member name the product shows (the role enum,
/// its display label and its wire spelling live in Core: one definition).
/// `"<label>-<index>"`, the member name the product shows.
pub fn member_name(role: TeamRole, index: u32) -> String {
    format!("{}-{}", role.display_name(), index)
}

/// One member of a team. The manifest (`session_groups.json`) is the
/// authority for identity, role, index and display name; a member's
/// `session.json` carries a derived copy of the name that is reconciled
/// from the manifest on restore.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamMember {
    pub session_id: String,
    /// `"<label>-<index>"` for a mapped member; absent while the team is
    /// still awaiting the user's role mapping (then the Session's own
    /// `display_name` is shown).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<TeamRole>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index: Option<u32>,
    #[serde(default)]
    pub archived: bool,
}

/// A team. `version` is `None` for a record written before roles existed:
/// such a team is kept byte-for-byte on disk until the user confirms a
/// mapping (`session_group_roles_confirm`), and none of its members may
/// work in the meantime. `legacy` holds the untouched v1 JSON object so
/// saving another team never rewrites or upgrades this one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionGroup {
    pub id: String,
    pub name: String,
    /// `None` until the user has confirmed the role mapping; then
    /// `SESSION_GROUP_VERSION`.
    pub version: Option<u32>,
    pub members: Vec<TeamMember>,
    /// Next index per role. Never reused: an archived member keeps its
    /// number and a later member of the same role gets the next one.
    pub next_index: BTreeMap<TeamRole, u32>,
    /// Team-wide system prompt, kept from the previous model: a separate
    /// section of every member's system prompt. Blank means none.
    pub system_prompt: String,
    /// The v1 record as stored (`lead_session_id`, `lead_unled_legacy`,
    /// original names...), written back verbatim while `version` is `None`.
    pub legacy: Option<serde_json::Value>,
    /// A record whose `version` is above what this binary knows. Refused
    /// closed: not migrated, not modified, not allowed to work.
    pub unsupported_version: Option<u32>,
    /// Set only in memory when the session index was repaired on this start
    /// while this team still awaits its mapping: a member record may have
    /// been dropped, so the team must not be treated as empty (deletable)
    /// until a start finds the index clean. Not persisted.
    pub members_unverified: bool,
    /// Set only in memory while a team edit (create or add) has registered
    /// its draft so member Agents can be created, but has not written the
    /// manifest yet. A draft is neither listed nor published: a client only
    /// ever sees a team before the edit or whole after it. Not persisted.
    pub draft: bool,
}

impl SessionGroup {
    pub fn migration_required(&self) -> bool {
        self.version.is_none()
    }

    pub fn active_members(&self) -> impl Iterator<Item = &TeamMember> {
        self.members.iter().filter(|member| !member.archived)
    }

    pub fn admin(&self) -> Option<&TeamMember> {
        self.members
            .iter()
            .find(|member| !member.archived && member.role == Some(TeamRole::Admin))
    }

    pub fn member(&self, session_id: &str) -> Option<&TeamMember> {
        self.members
            .iter()
            .find(|member| member.session_id == session_id)
    }

    /// The pre-selection for the mapping dialog: the v1 lead, if it is
    /// still a member; otherwise none. Read-only, never written back.
    pub fn legacy_preselected_admin(&self) -> Option<String> {
        self.legacy
            .as_ref()
            .and_then(|value| value.get("lead_session_id"))
            .and_then(|value| value.as_str())
            .filter(|lead| self.members.iter().any(|member| &member.session_id == lead))
            .map(str::to_string)
    }

    pub fn is_empty(&self) -> bool {
        self.members.is_empty()
    }
}

/// Wire shape of a team. The prompt is never carried (see `SessionGroup`);
/// members are listed with their current role and index (`null` while the
/// team awaits its mapping) so the client renders one authoritative list.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SessionGroupSummary {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub has_system_prompt: bool,
    /// `1` for a team still awaiting its role mapping, else the stored
    /// version. A version above what this Host knows is reported as is.
    pub version: u32,
    pub migration_required: bool,
    pub members: Vec<TeamMemberSummary>,
    /// Kept one release for older clients; always `false` now.
    #[serde(default)]
    pub needs_lead: bool,
    /// For a mapped team: the admin's Session id. For a team awaiting its
    /// mapping: the pre-roles lead, if still a member, pre-selected as the
    /// admin in the mapping dialog. Absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lead_session_id: Option<String>,
    /// Kept one release for older clients; always `false` now.
    #[serde(default)]
    pub lead_unled_legacy: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TeamMemberSummary {
    pub session_id: String,
    /// The name to show: the manifest name once mapped, else the Session's
    /// own current display name (filled in by the Host).
    pub display_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<TeamRole>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index: Option<u32>,
    #[serde(default)]
    pub archived: bool,
}

impl From<SessionGroup> for SessionGroupSummary {
    fn from(group: SessionGroup) -> Self {
        Self::from(&group)
    }
}

impl From<&SessionGroup> for SessionGroupSummary {
    fn from(group: &SessionGroup) -> Self {
        Self {
            id: group.id.clone(),
            name: group.name.clone(),
            has_system_prompt: !group.system_prompt.is_empty(),
            version: group.version.unwrap_or(1),
            migration_required: group.migration_required(),
            members: group
                .members
                .iter()
                .map(|member| TeamMemberSummary {
                    session_id: member.session_id.clone(),
                    display_name: member.display_name.clone().unwrap_or_default(),
                    role: member.role,
                    index: member.index,
                    archived: member.archived,
                })
                .collect(),
            needs_lead: false,
            lead_session_id: group
                .admin()
                .map(|member| member.session_id.clone())
                .or_else(|| group.legacy_preselected_admin()),
            lead_unled_legacy: false,
        }
    }
}

/// One element of the on-disk array, as written by this binary. Any other
/// object (a v1 team, a newer record, a corrupt one) is branched on its
/// `version` field before this shape is tried, never by shape alone.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct StoredSessionGroup {
    id: String,
    name: String,
    version: u32,
    #[serde(default)]
    members: Vec<TeamMember>,
    #[serde(default)]
    next_index: BTreeMap<TeamRole, u32>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    system_prompt: String,
}

impl From<&SessionGroup> for StoredSessionGroup {
    fn from(group: &SessionGroup) -> Self {
        Self {
            id: group.id.clone(),
            name: group.name.clone(),
            version: group.version.unwrap_or(SESSION_GROUP_VERSION),
            members: group.members.clone(),
            next_index: group.next_index.clone(),
            system_prompt: group.system_prompt.clone(),
        }
    }
}

impl Serialize for SessionGroup {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        SessionGroupSummary::from(self).serialize(serializer)
    }
}

/// A client sends back a team it read (team reorder): identity only, every
/// other field is the Host's. The result is a bare, mapped, memberless
/// group used only to compare ids and names against the stored ones.
impl<'de> Deserialize<'de> for SessionGroup {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Wire {
            id: String,
            name: String,
        }
        let wire = Wire::deserialize(deserializer)?;
        let mut group = new_session_group(wire.id, wire.name);
        group.version = None;
        group.legacy = Some(serde_json::json!({ "id": group.id, "name": group.name }));
        Ok(group)
    }
}

/// A fresh index table: every role at zero (the next allocated index is 1).
pub fn empty_next_index() -> BTreeMap<TeamRole, u32> {
    next_index_all_zero()
}

fn next_index_all_zero() -> BTreeMap<TeamRole, u32> {
    [
        TeamRole::Admin,
        TeamRole::Aesthetic,
        TeamRole::Worker,
        TeamRole::Quality,
    ]
    .into_iter()
    .map(|role| (role, 0))
    .collect()
}

fn next_index_from(stored: &BTreeMap<TeamRole, u32>) -> BTreeMap<TeamRole, u32> {
    // Every role is present so a later allocation never has to insert.
    let mut out = next_index_all_zero();
    for (role, index) in stored {
        out.insert(*role, *index);
    }
    out
}

impl SessionGroup {
    /// Bumps `next_index` so it is at least one past every member's index.
    pub fn repair_next_index(&mut self) {
        for member in &self.members {
            if let (Some(role), Some(index)) = (member.role, member.index) {
                let next = self.next_index.entry(role).or_insert(0);
                if *next <= index {
                    *next = index.saturating_add(1);
                }
            }
        }
        for role in [
            TeamRole::Admin,
            TeamRole::Aesthetic,
            TeamRole::Worker,
            TeamRole::Quality,
        ] {
            self.next_index.entry(role).or_insert(0);
        }
    }

    /// Allocates the next index for `role` (never reused) without inserting
    /// a member; the caller inserts the member with the returned index.
    pub fn allocate_index(&mut self, role: TeamRole) -> u32 {
        self.repair_next_index();
        let next = self.next_index.entry(role).or_insert(0);
        let index = (*next).max(1);
        *next = index.saturating_add(1);
        index
    }
}

pub fn new_session_group(id: String, name: String) -> SessionGroup {
    SessionGroup {
        id,
        name,
        version: Some(SESSION_GROUP_VERSION),
        members: Vec::new(),
        next_index: next_index_all_zero(),
        system_prompt: String::new(),
        legacy: None,
        unsupported_version: None,
        members_unverified: false,
        draft: false,
    }
}

pub fn session_groups_path(memory_dir: &Path) -> PathBuf {
    memory_dir.join("session_groups.json")
}

pub fn normalize_session_group_name(name: &str) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("session_group_name_required".into());
    }
    if name.chars().count() > MAX_SESSION_GROUP_NAME_CHARS {
        return Err("session_group_name_too_long".into());
    }
    if name.chars().any(char::is_control) {
        return Err("session_group_name_contains_control_character".into());
    }
    Ok(name.to_string())
}

pub fn validate_session_group_id(id: &str) -> Result<(), String> {
    let valid = !id.is_empty()
        && id.len() <= MAX_SESSION_GROUP_ID_BYTES
        && id
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-'));
    valid
        .then_some(())
        .ok_or_else(|| "session_group_id_invalid".into())
}

/// Structural invariants of the whole store. Member counts are not checked
/// here: a team that is already above the cap (migrated from the previous
/// model) stays valid and may shed members; the cap is judged only on the
/// result of an add.
pub fn validate_session_groups(groups: &[SessionGroup]) -> Result<(), String> {
    if groups.len() > MAX_SESSION_GROUPS {
        return Err("session_group_limit_reached".into());
    }
    let mut ids = BTreeSet::new();
    let mut names = BTreeSet::new();
    let mut session_owners = BTreeSet::new();
    for group in groups {
        if group.unsupported_version.is_some() {
            continue;
        }
        validate_session_group_id(&group.id)?;
        normalize_session_group_name(&group.name)?;
        if !ids.insert(group.id.as_str()) {
            return Err("session_group_id_duplicate".into());
        }
        if !names.insert(group.name.to_lowercase()) {
            return Err("session_group_name_duplicate".into());
        }
        agent_core::validate_user_system_prompt(&group.system_prompt)
            .map_err(|_| "session_group_system_prompt_invalid".to_string())?;
        // A Session belongs to at most one team across the whole store.
        for member in &group.members {
            if member.session_id.is_empty() || member.session_id.len() > MAX_SESSION_GROUP_ID_BYTES
            {
                return Err("session_group_member_invalid".into());
            }
            if !session_owners.insert(member.session_id.as_str()) {
                return Err("session_group_member_in_two_teams".into());
            }
        }
        if group.version.is_none() {
            continue;
        }
        let mut admins = 0usize;
        let mut seen_index = BTreeSet::new();
        for member in group.active_members() {
            let (Some(role), Some(index)) = (member.role, member.index) else {
                return Err("session_group_member_unmapped".into());
            };
            if index == 0 {
                return Err("session_group_member_invalid".into());
            }
            if !seen_index.insert((role, index)) {
                return Err("session_group_member_index_duplicate".into());
            }
            if role == TeamRole::Admin {
                admins += 1;
            }
        }
        match admins {
            0 if !group.is_empty() => return Err("session_group_admin_missing".into()),
            0 | 1 => {}
            _ => return Err("session_group_admin_count_fixed".into()),
        }
    }
    Ok(())
}

/// Normalised team prompt for storage: blank-only text is stored as empty
/// (= no team prompt). Rejects text the Core would refuse to place in a
/// prompt instead of silently truncating it.
pub fn normalize_session_group_system_prompt(text: &str) -> Result<String, String> {
    agent_core::validate_user_system_prompt(text).map_err(str::to_string)?;
    Ok(if text.trim().is_empty() {
        String::new()
    } else {
        text.to_string()
    })
}

/// Reads the store. A v1 record (no `version`) is loaded with its members
/// taken from the Sessions' `group_id` (passed in by the Host, which owns
/// the Session table) and its raw JSON kept for verbatim round-trip. A
/// record with a higher `version` is kept as an unsupported group: it is
/// never migrated or modified, and its members are refused closed.
pub fn load_session_groups(
    memory_dir: &Path,
    members_by_group: &dyn Fn(&str) -> Vec<(String, String)>,
) -> Result<Vec<SessionGroup>, String> {
    let path = session_groups_path(memory_dir);
    let metadata = match fs::metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => return Err("session_group_store_metadata_failed".into()),
    };
    if !metadata.is_file() || !file_within_bounds(metadata.len()) {
        return Err("session_group_store_invalid".into());
    }
    let bytes = fs::read(path).map_err(|_| "session_group_store_read_failed".to_string())?;
    let records = serde_json::from_slice::<Vec<serde_json::Value>>(&bytes)
        .map_err(|_| "session_group_store_parse_failed".to_string())?;
    let mut groups = Vec::with_capacity(records.len());
    for record in records {
        groups.push(session_group_from_record(record, members_by_group)?);
    }
    validate_session_groups(&groups)?;
    Ok(groups)
}

/// Branches on the `version` field first, so a newer record is never read
/// as this binary's shape and a corrupt v2 record is refused instead of
/// being mistaken for a pre-roles team.
fn session_group_from_record(
    record: serde_json::Value,
    members_by_group: &dyn Fn(&str) -> Vec<(String, String)>,
) -> Result<SessionGroup, String> {
    // Only an absent `version` means a pre-roles record. A present one
    // must be a positive integer: anything else (null, a string, zero, a
    // negative or fractional number) is a corrupt store, refused rather
    // than treated as legacy and overwritten.
    let version = match record.get("version") {
        None => None,
        Some(serde_json::Value::Null) => return Err("session_group_store_invalid".into()),
        Some(value) => match value.as_u64().filter(|version| *version >= 1) {
            Some(version) => Some(version),
            None => return Err("session_group_store_invalid".into()),
        },
    };
    match version {
        None => legacy_group_from_record(record, members_by_group, None),
        Some(version) if version == u64::from(SESSION_GROUP_VERSION) => {
            let stored: StoredSessionGroup = serde_json::from_value(record)
                .map_err(|_| "session_group_store_invalid".to_string())?;
            let mut group = SessionGroup {
                id: stored.id,
                name: stored.name,
                version: Some(stored.version),
                members: stored.members,
                next_index: next_index_from(&stored.next_index),
                system_prompt: stored.system_prompt,
                legacy: None,
                unsupported_version: None,
                members_unverified: false,
                draft: false,
            };
            group.repair_next_index();
            Ok(group)
        }
        Some(version) => {
            let version = u32::try_from(version).map_err(|_| "session_group_store_invalid")?;
            legacy_group_from_record(record, members_by_group, Some(version))
        }
    }
}

/// A record this binary does not own: pre-roles (`unsupported` is `None`)
/// or written by a newer build (`Some(version)`). Its raw JSON is kept so
/// a save of any other team writes it back untouched; its members come from
/// the Sessions' `group_id`, unmapped.
fn legacy_group_from_record(
    record: serde_json::Value,
    members_by_group: &dyn Fn(&str) -> Vec<(String, String)>,
    unsupported: Option<u32>,
) -> Result<SessionGroup, String> {
    let invalid = || "session_group_store_invalid".to_string();
    let id = record
        .get("id")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(invalid)?
        .to_string();
    let name = record
        .get("name")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(invalid)?
        .to_string();
    let system_prompt = record
        .get("system_prompt")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("")
        .to_string();
    Ok(SessionGroup {
        id: id.clone(),
        name,
        version: unsupported,
        members: members_by_group(&id)
            .into_iter()
            .map(|(session_id, display_name)| TeamMember {
                session_id,
                display_name: Some(display_name),
                role: None,
                index: None,
                archived: false,
            })
            .collect(),
        next_index: next_index_all_zero(),
        system_prompt,
        legacy: Some(record),
        unsupported_version: unsupported,
        members_unverified: false,
        draft: false,
    })
}

pub fn save_session_groups(memory_dir: &Path, groups: &[SessionGroup]) -> Result<(), String> {
    // An in-flight draft is never written: the file only ever holds teams
    // that exist.
    let groups: Vec<&SessionGroup> = groups.iter().filter(|group| !group.draft).collect();
    let groups: Vec<SessionGroup> = groups.into_iter().cloned().collect();
    let groups = groups.as_slice();
    validate_session_groups(groups)?;
    let path = session_groups_path(memory_dir);
    let guard = MemGuard::for_memory_domain(memory_dir, "session-groups");
    guard.with_write(|| {
        let stored = groups
            .iter()
            .map(|group| match (&group.legacy, group.unsupported_version) {
                // Not ours to rewrite: a v1 team keeps its exact record
                // (so the user's pending pre-selection survives any save of
                // another team), and a newer record is left untouched.
                (Some(value), _) => Ok(serde_json::to_value(value)
                    .map_err(|_| "session_group_store_serialize_failed".to_string())?),
                (None, _) => serde_json::to_value(StoredSessionGroup::from(group))
                    .map_err(|_| "session_group_store_serialize_failed".to_string()),
            })
            .collect::<Result<Vec<serde_json::Value>, String>>()?;
        // Two budgets, each bounded: the base (what an older build reads)
        // stays within its own bound, the roles-era fields have theirs.
        // A store an older build accepted is never refused here.
        let mut base_bytes = 0u64;
        let mut roster_bytes = 0u64;
        for record in &stored {
            let (base, roster) = split_record_bytes(record);
            base_bytes = base_bytes.saturating_add(base as u64);
            roster_bytes = roster_bytes.saturating_add(roster as u64);
        }
        if base_bytes > MAX_SESSION_GROUP_FILE_BYTES
            || roster_bytes > MAX_SESSION_GROUP_ROSTER_BYTES
        {
            return Err("session_group_store_too_large".to_string());
        }
        let mut payload = serde_json::to_vec_pretty(&stored)
            .map_err(|_| "session_group_store_serialize_failed".to_string())?;
        payload.push(b'\n');
        if !file_within_bounds(payload.len() as u64) {
            return Err("session_group_store_too_large".to_string());
        }
        agent_core::atomic_write_file(&path, &payload)
            .map_err(|_| "session_group_store_write_failed".to_string())
    })?
}
