use agent_core::MemGuard;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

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
        map.remove("roles");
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
pub use agent_core::TeamRole;

/// The on-disk record version of a team whose roles are all built-in: the
/// shape every existing build reads. A record without `version` is a
/// pre-roles team (v1) that the user must map once; a record with a higher
/// version is left untouched and refused, never migrated. A team that
/// defines its own roles is written as [`SESSION_GROUP_VERSION_CUSTOM_ROLES`].
pub const SESSION_GROUP_VERSION: u32 = 2;
/// The record version of a team that carries custom roles. An older build
/// sees a version above the one it knows and keeps the record verbatim
/// (`unsupported_version`, refused closed) — the same path a pre-roles team
/// takes, so a downgrade never rewrites or loses a custom-role team.
pub const SESSION_GROUP_VERSION_CUSTOM_ROLES: u32 = 3;
/// Upper bound on the custom roles one team may define.
pub const MAX_TEAM_CUSTOM_ROLES: usize = 8;
/// Bound on a custom role's name (the label the roster prints per member).
pub const MAX_TEAM_CUSTOM_ROLE_NAME_CHARS: usize = 24;
/// Bound on one custom role's duty text: the roster prints it to every
/// member on every request, so it is one short line, not a paragraph.
pub const MAX_TEAM_CUSTOM_ROLE_DUTY_BYTES: usize = 200;
/// Bound on every custom role's duty text of one team together, so one
/// team cannot grow every member's prompt without limit.
pub const MAX_TEAM_CUSTOM_ROLE_DUTIES_TOTAL_BYTES: usize = 1024;
/// Bound on a custom role's stable id.
pub const MAX_TEAM_CUSTOM_ROLE_ID_BYTES: usize = 64;
/// Prefix of a custom role's wire key (`custom:<id>`).
pub const CUSTOM_ROLE_KEY_PREFIX: &str = "custom:";

/// The wire spelling of each built-in role: exactly what the enum's serde
/// name has always been, so a stored or projected built-in role is byte for
/// byte what it was before custom roles existed.
fn builtin_role_name(role: TeamRole) -> &'static str {
    match role {
        TeamRole::Admin => "admin",
        TeamRole::Aesthetic => "aesthetic",
        TeamRole::Worker => "worker",
        TeamRole::Quality => "quality",
    }
}

fn builtin_role_from_name(name: &str) -> Option<TeamRole> {
    TeamRole::LIST
        .into_iter()
        .find(|role| builtin_role_name(*role) == name)
}

/// Key of a member's role inside its team: a built-in role's wire name
/// (`admin`, `aesthetic`, `worker`, `quality`) or `custom:<id>` for a role
/// the team defined. It is the one authority a member's role is stored and
/// projected as; the built-in spelling is unchanged, so no existing record
/// or client payload moves.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct TeamRoleKey(String);

impl TeamRoleKey {
    pub fn builtin(role: TeamRole) -> Self {
        Self(builtin_role_name(role).to_string())
    }

    /// The key of a team-defined role, from its stable id.
    pub fn custom(id: &str) -> Self {
        Self(format!("{CUSTOM_ROLE_KEY_PREFIX}{id}"))
    }

    /// Parses a stored or projected key; `None` for anything this build
    /// does not define (callers fail closed rather than guess).
    pub fn parse(text: &str) -> Option<Self> {
        if builtin_role_from_name(text).is_some() {
            return Some(Self(text.to_string()));
        }
        let id = text.strip_prefix(CUSTOM_ROLE_KEY_PREFIX)?;
        validate_team_custom_role_id(id).ok()?;
        Some(Self(text.to_string()))
    }

    /// The built-in role this key names, if it names one. A custom role is
    /// never a built-in role: nothing in the product may read admin rights,
    /// a runtime role prompt or a built-in duty off a custom key.
    pub fn builtin_role(&self) -> Option<TeamRole> {
        builtin_role_from_name(&self.0)
    }

    /// The stable id of the team-defined role this key names.
    pub fn custom_role_id(&self) -> Option<&str> {
        self.0.strip_prefix(CUSTOM_ROLE_KEY_PREFIX)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn is_admin(&self) -> bool {
        self.builtin_role() == Some(TeamRole::Admin)
    }
}

impl From<TeamRole> for TeamRoleKey {
    fn from(role: TeamRole) -> Self {
        Self::builtin(role)
    }
}

/// A role a team defines itself, alongside the four built-in roles: a stable
/// id, the name the product shows, and one line of duty that every member
/// reads in the team block. It carries no prompt and grants nothing: a
/// member of a custom role is an ordinary member, and nothing in the
/// product reads a right, a built-in duty or a role prompt off it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TeamCustomRole {
    pub id: String,
    pub name: String,
    pub duty: String,
}

pub fn validate_team_custom_role_id(id: &str) -> Result<(), String> {
    let valid = !id.is_empty()
        && id.len() <= MAX_TEAM_CUSTOM_ROLE_ID_BYTES
        && id
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-'));
    valid
        .then_some(())
        .ok_or_else(|| "session_group_role_id_invalid".to_string())
}

/// The role's own display label: the built-in role's product name, or the
/// team-defined role's name. The label and the member's index make the
/// member's product name (`<label>-<index>`).
/// Any line break, whatever the encoding: the ASCII ones (control characters
/// too), the C1 next line, and the Unicode line and paragraph separators —
/// text printed into a prompt or a roster line may never start a line of its
/// own.
fn contains_line_break(text: &str) -> bool {
    text.chars().any(|ch| {
        matches!(
            ch,
            '\n' | '\r' | '\u{000B}' | '\u{000C}' | '\u{0085}' | '\u{2028}' | '\u{2029}'
        )
    })
}

pub fn validate_team_custom_role_name(name: &str) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("session_group_role_name_required".into());
    }
    if name.chars().count() > MAX_TEAM_CUSTOM_ROLE_NAME_CHARS {
        return Err("session_group_role_name_too_long".into());
    }
    if name.chars().any(char::is_control) {
        return Err("session_group_role_name_contains_control_character".into());
    }
    if contains_line_break(name) {
        return Err("session_group_role_name_invalid".into());
    }
    // The name is printed to every member of the team (in the roster and in
    // every member's own name): it may not carry a prompt boundary, the same
    // rule every other user text placed in a prompt obeys.
    if agent_core::validate_user_system_prompt(name).is_err() {
        return Err("session_group_role_name_invalid".into());
    }
    // A custom role may not wear a built-in role's key or display name:
    // otherwise a reader (a person or the model) could not tell a built-in
    // role from a team-defined one by what the product prints.
    let lowered = name.to_lowercase();
    let reserved = TeamRole::LIST.into_iter().any(|role| {
        lowered == builtin_role_name(role) || lowered == role.display_name().to_lowercase()
    });
    if reserved {
        return Err("session_group_role_name_reserved".into());
    }
    Ok(())
}

/// One line of duty, printable to every member in the team block: single
/// line, bounded, no control character and no prompt boundary that could
/// restructure the prompt it is rendered into.
pub fn validate_team_custom_role_duty(duty: &str) -> Result<(), String> {
    let duty = duty.trim();
    if duty.is_empty() {
        return Err("session_group_role_duty_required".into());
    }
    if duty.len() > MAX_TEAM_CUSTOM_ROLE_DUTY_BYTES {
        return Err("session_group_role_duty_too_long".into());
    }
    if contains_line_break(duty) || duty.chars().any(char::is_control) {
        return Err("session_group_role_duty_invalid".into());
    }
    if agent_core::validate_user_system_prompt(duty).is_err() {
        return Err("session_group_role_duty_invalid".into());
    }
    Ok(())
}

/// Structural invariants of one team's custom roles: bounded count, valid
/// unique ids, valid unique names (a built-in name is reserved) and bounded
/// duty text whose total stays within the team's budget.
pub fn validate_team_custom_roles(roles: &[TeamCustomRole]) -> Result<(), String> {
    if roles.len() > MAX_TEAM_CUSTOM_ROLES {
        return Err("session_group_role_limit_reached".into());
    }
    let mut ids = BTreeSet::new();
    let mut names = BTreeSet::new();
    let mut duties = 0usize;
    for role in roles {
        validate_team_custom_role_id(&role.id)?;
        if !ids.insert(role.id.as_str()) {
            return Err("session_group_role_id_duplicate".into());
        }
        validate_team_custom_role_name(&role.name)?;
        if !names.insert(role.name.trim().to_lowercase()) {
            return Err("session_group_role_name_duplicate".into());
        }
        validate_team_custom_role_duty(&role.duty)?;
        duties = duties.saturating_add(role.duty.trim().len());
    }
    if duties > MAX_TEAM_CUSTOM_ROLE_DUTIES_TOTAL_BYTES {
        return Err("session_group_role_duty_too_long".into());
    }
    Ok(())
}

/// `"<label>-<index>"`, the member name the product shows (the role enum,
/// its display label and its wire spelling live in Core: one definition).
pub fn member_name(role_label: &str, index: u32) -> String {
    format!("{role_label}-{index}")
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
    pub role: Option<TeamRoleKey>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index: Option<u32>,
    /// The role's display label as of the member's last role change: for an
    /// active member the current name of its role (it follows a rename), for
    /// an archived member the name the role carried when the member left
    /// (the archived row keeps a readable label after the role itself is
    /// removed). Absent on records written before role edits; the projection
    /// then falls back to the role's current name, else to the member's own
    /// display name. Never an authority: identity stays the role key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role_name: Option<String>,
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
    /// The roles this team defines itself, in the order the product lists
    /// them. Empty for a team of built-in roles only, which is what every
    /// record written before custom roles carries.
    pub roles: Vec<TeamCustomRole>,
    /// Next index per role. Never reused: an archived member keeps its
    /// number and a later member of the same role gets the next one.
    pub next_index: BTreeMap<TeamRoleKey, u32>,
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
        self.members.iter().find(|member| {
            !member.archived && member.role.as_ref().is_some_and(TeamRoleKey::is_admin)
        })
    }

    /// The record version this team is written as: a team that defines its
    /// own roles needs the newer shape, every other team keeps the one an
    /// older build already reads.
    pub fn stored_version(&self) -> u32 {
        if self.roles.is_empty() {
            SESSION_GROUP_VERSION
        } else {
            SESSION_GROUP_VERSION_CUSTOM_ROLES
        }
    }

    /// The version projected to a client and written to disk: `1` while the
    /// team still awaits its mapping, else the record's own version, never
    /// below the one its roles need (a team that defines roles is version 3
    /// from the moment it exists, not only after a restart).
    pub fn record_version(&self) -> u32 {
        match self.version {
            None => 1,
            Some(version) => version.max(self.stored_version()),
        }
    }

    /// The label the product shows for `role_key`: the built-in role's
    /// display name, or the team-defined role's name. `None` when the key
    /// names a role this team does not define (a torn record, refused
    /// closed by the store validation).
    pub fn role_label(&self, role_key: &TeamRoleKey) -> Option<&str> {
        match role_key.builtin_role() {
            Some(role) => Some(role.display_name()),
            None => role_key
                .custom_role_id()
                .and_then(|id| self.roles.iter().find(|role| role.id == id))
                .map(|role| role.name.as_str()),
        }
    }

    /// The label the product shows for this member's role: its role's
    /// current name while the team still defines the role (an active member
    /// is shown under a renamed role's new name at once, so an archived one
    /// is too); for an archived member of a role since removed, the label
    /// kept on the member. A record from before role edits carries no kept
    /// label: the member's own display name (`<label>-<index>`) yields it,
    /// so an archived row never shows an empty role.
    pub fn member_role_name<'a>(&'a self, member: &'a TeamMember) -> Option<&'a str> {
        let key = member.role.as_ref()?;
        self.role_label(key)
            .or(member.role_name.as_deref())
            .or_else(|| {
                member
                    .display_name
                    .as_deref()
                    .and_then(|name| name.rsplit_once('-'))
                    .map(|(label, _)| label)
            })
    }

    /// The order the product lists a role in: the built-in roles first in
    /// their own order, then the team-defined roles in definition order.
    pub fn role_rank(&self, role_key: &TeamRoleKey) -> usize {
        match role_key.builtin_role() {
            Some(role) => TeamRole::LIST
                .iter()
                .position(|candidate| *candidate == role)
                .unwrap_or(usize::MAX),
            None => {
                TeamRole::LIST.len()
                    + role_key
                        .custom_role_id()
                        .and_then(|id| self.roles.iter().position(|role| role.id == id))
                        .unwrap_or(usize::MAX - TeamRole::LIST.len())
            }
        }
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
    /// The roles this team defines itself, in definition order. Never
    /// carries a member's work guidance: that text lives only in the
    /// member's own prompt and is never projected.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub roles: Vec<TeamCustomRole>,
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
    pub role: Option<TeamRoleKey>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index: Option<u32>,
    /// The label to show for `role`: the role's current name for an active
    /// member, the kept label for an archived member of a role since
    /// removed. Absent for a member without a role (a team awaiting its
    /// mapping). Clients read this first and fall back to `roles[]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role_name: Option<String>,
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
            version: group.record_version(),
            migration_required: group.migration_required(),
            roles: group.roles.clone(),
            members: group
                .members
                .iter()
                .map(|member| TeamMemberSummary {
                    role_name: group.member_role_name(member).map(str::to_string),
                    session_id: member.session_id.clone(),
                    display_name: member.display_name.clone().unwrap_or_default(),
                    role: member.role.clone(),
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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    roles: Vec<TeamCustomRole>,
    #[serde(default)]
    members: Vec<TeamMember>,
    #[serde(default)]
    next_index: BTreeMap<TeamRoleKey, u32>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    system_prompt: String,
}

impl From<&SessionGroup> for StoredSessionGroup {
    fn from(group: &SessionGroup) -> Self {
        Self {
            id: group.id.clone(),
            name: group.name.clone(),
            version: group.record_version(),
            roles: group.roles.clone(),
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
pub fn empty_next_index() -> BTreeMap<TeamRoleKey, u32> {
    next_index_all_zero()
}

fn next_index_all_zero() -> BTreeMap<TeamRoleKey, u32> {
    TeamRole::LIST
        .into_iter()
        .map(|role| (TeamRoleKey::builtin(role), 0))
        .collect()
}

fn next_index_from(stored: &BTreeMap<TeamRoleKey, u32>) -> BTreeMap<TeamRoleKey, u32> {
    // Every built-in role is present so a later allocation never has to
    // insert; a team-defined role's key comes from the stored record.
    let mut out = next_index_all_zero();
    for (role, index) in stored {
        out.insert(role.clone(), *index);
    }
    out
}

impl SessionGroup {
    /// Bumps `next_index` so it is at least one past every member's index.
    pub fn repair_next_index(&mut self) {
        for member in &self.members {
            if let (Some(role), Some(index)) = (member.role.as_ref(), member.index) {
                let next = self.next_index.entry(role.clone()).or_insert(0);
                if *next <= index {
                    *next = index.saturating_add(1);
                }
            }
        }
        for role in TeamRole::LIST {
            self.next_index
                .entry(TeamRoleKey::builtin(role))
                .or_insert(0);
        }
    }

    /// Allocates the next index for `role` (never reused) without inserting
    /// a member; the caller inserts the member with the returned index.
    /// A team-defined role gets its own counter, like a built-in one.
    pub fn allocate_index(&mut self, role: &TeamRoleKey) -> u32 {
        self.repair_next_index();
        let next = self.next_index.entry(role.clone()).or_insert(0);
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
        roles: Vec::new(),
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
        validate_team_custom_roles(&group.roles)?;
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
        let custom_ids: BTreeSet<&str> = group.roles.iter().map(|role| role.id.as_str()).collect();
        let mut admins = 0usize;
        let mut seen_index = BTreeSet::new();
        for member in group.active_members() {
            let (Some(role), Some(index)) = (member.role.as_ref(), member.index) else {
                return Err("session_group_member_unmapped".into());
            };
            // A member's role must name a built-in role or a role this very
            // team defines: a key that names nothing is refused closed, never
            // read as an ordinary member. `parse` restores the key's
            // invariant (serde reads the newtype's raw text).
            let Some(role) = TeamRoleKey::parse(role.as_str()) else {
                return Err("session_group_member_role_unknown".into());
            };
            if let Some(id) = role.custom_role_id() {
                if !custom_ids.contains(id) {
                    return Err("session_group_member_role_unknown".into());
                }
            }
            let role = &role;
            if index == 0 {
                return Err("session_group_member_invalid".into());
            }
            if !seen_index.insert((role.clone(), index)) {
                return Err("session_group_member_index_duplicate".into());
            }
            if role.is_admin() {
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

/// What a start found wrong with one MEM file it could not read as written,
/// kept so the Host can tell the user and the file can be found again.
/// `file` and `backup_path` are the user's own paths (shown verbatim so they
/// can be copied); `reason` is the loader's stable code, never file content.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemFileDiagnostic {
    pub file: PathBuf,
    pub backup_path: Option<PathBuf>,
    pub reason: String,
}

/// A corrupt teams file is moved aside (never deleted) and the store is
/// read as empty, so the product still starts and the user can be told.
/// The file is renamed to `<name>.corrupt-backup-<timestamp>` beside the
/// original; the rename is atomic within the directory.
fn quarantine_corrupt_teams_file(path: &Path) -> Option<PathBuf> {
    let suffix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let backup = path.with_file_name(format!(
        "{}.corrupt-backup-{suffix}",
        path.file_name()?.to_str()?
    ));
    match fs::rename(path, &backup) {
        Ok(()) => {
            // A rename keeps the file's mode: an unreadable file (0o000)
            // must not stay unreadable as a backup, or the user cannot
            // restore from it by hand. The owner gets it back, nobody else.
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(&backup, fs::Permissions::from_mode(0o600));
            }
            Some(backup)
        }
        Err(_) => None,
    }
}

/// Reads the store. A v1 record (no `version`) is loaded with its members
/// taken from the Sessions' `group_id` (passed in by the Host, which owns
/// the Session table) and its raw JSON kept for verbatim round-trip. A
/// record with a higher `version` is kept as an unsupported group: it is
/// never migrated or modified, and its members are refused closed.
///
/// A file that is not JSON at all, or that cannot be read, is not a store
/// this build refuses to start on: it is moved aside and the store is read
/// as empty, and the start reports it through `diagnostic`. The teams are
/// gone from the product until the user restores the backup, but every
/// member Agent still exists (the Session index is separate) and is
/// restored as an independent Agent by the Host. A store that is readable
/// but structurally invalid (a torn record, two owners of one Session) is
/// still refused closed: that is a defect to look at, not a damaged file.
/// The store without the damage report: what tests and tools read.
#[allow(dead_code)]
pub fn load_session_groups(
    memory_dir: &Path,
    members_by_group: &dyn Fn(&str) -> Vec<(String, String)>,
) -> Result<Vec<SessionGroup>, String> {
    load_session_groups_with_diagnostic(memory_dir, members_by_group).map(|(groups, _)| groups)
}

/// [`load_session_groups`] with the damage it had to set aside, if any.
pub fn load_session_groups_with_diagnostic(
    memory_dir: &Path,
    members_by_group: &dyn Fn(&str) -> Vec<(String, String)>,
) -> Result<(Vec<SessionGroup>, Option<MemFileDiagnostic>), String> {
    let path = session_groups_path(memory_dir);
    let metadata = match fs::metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok((Vec::new(), None))
        }
        Err(_) => return Err("session_group_store_metadata_failed".into()),
    };
    if !metadata.is_file() || !file_within_bounds(metadata.len()) {
        return Err("session_group_store_invalid".into());
    }
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        // Unreadable (permissions, I/O): set aside if the directory allows
        // a rename, so a later save cannot land on a file whose content is
        // unknown; the teams are read as empty for this start either way.
        Err(_) => {
            let backup_path = quarantine_corrupt_teams_file(&path);
            eprintln!(
                "[timem_web_warning] session_group_store_unreadable_quarantined file={} backup={}",
                path.display(),
                backup_path
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "none".into())
            );
            return Ok((
                Vec::new(),
                Some(MemFileDiagnostic {
                    file: path,
                    backup_path,
                    reason: "session_group_store_read_failed".into(),
                }),
            ));
        }
    };
    let records = match serde_json::from_slice::<Vec<serde_json::Value>>(&bytes) {
        Ok(records) => records,
        Err(_) => {
            let backup_path = quarantine_corrupt_teams_file(&path);
            eprintln!(
                "[timem_web_warning] session_group_store_corruption_quarantined file={} backup={}",
                path.display(),
                backup_path
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "none".into())
            );
            return Ok((
                Vec::new(),
                Some(MemFileDiagnostic {
                    file: path,
                    backup_path,
                    reason: "session_group_store_parse_failed".into(),
                }),
            ));
        }
    };
    let mut groups = Vec::with_capacity(records.len());
    for record in records {
        groups.push(session_group_from_record(record, members_by_group)?);
    }
    validate_session_groups(&groups)?;
    Ok((groups, None))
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
        Some(version)
            if version == u64::from(SESSION_GROUP_VERSION)
                || version == u64::from(SESSION_GROUP_VERSION_CUSTOM_ROLES) =>
        {
            let stored: StoredSessionGroup = serde_json::from_value(record)
                .map_err(|_| "session_group_store_invalid".to_string())?;
            // A record written as the built-in-only version cannot carry
            // custom roles: that would be a shape no writer produces, so it
            // is refused instead of silently rewritten as the newer version.
            if stored.version == SESSION_GROUP_VERSION && !stored.roles.is_empty() {
                return Err("session_group_store_invalid".into());
            }
            let mut group = SessionGroup {
                id: stored.id,
                name: stored.name,
                version: Some(stored.version),
                members: stored.members,
                roles: stored.roles,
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
                role_name: None,
                archived: false,
            })
            .collect(),
        roles: Vec::new(),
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

#[cfg(test)]
#[path = "../tests/unit/session_groups_tests.rs"]
mod tests;
