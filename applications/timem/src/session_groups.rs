use agent_core::MemGuard;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

pub const MAX_SESSION_GROUPS: usize = 64;
pub const MAX_SESSION_GROUP_NAME_CHARS: usize = 80;
const MAX_SESSION_GROUP_ID_BYTES: usize = 160;
/// Bound on `session_groups.json` applied on both load and save, so every
/// file this binary writes is one it can read back. 64 teams at the 8 KiB
/// prompt bound already exceed it; the save rejects with
/// `session_group_store_too_large` instead of writing an unloadable file.
const MAX_SESSION_GROUP_FILE_BYTES: u64 = 512 * 1024;

/// A team. On disk (`session_groups.json`) the record carries the team-wide
/// prompt; on the wire it never does: snapshots and `session_groups_updated`
/// list every team, so serialising the prompt here would hand every team's
/// text to every client and every replay. The prompt is read and written only
/// through the dedicated `session_group_system_prompt_*` commands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionGroup {
    pub id: String,
    pub name: String,
    /// Team-wide system prompt: a separate section of every member's system
    /// prompt on each model request. Absent in stores written before the
    /// field existed; validated on load so a corrupt value cannot reach a
    /// prompt. Blank means "no team prompt".
    pub system_prompt: String,
    /// The team lead by stable Session id. `None` while the team has no lead
    /// (empty team, or a non-empty team whose lead left and whose members
    /// have not yet chosen a new one). The Host alone clears it (a lead that
    /// leaves); a client may only set it to a current member.
    pub lead_session_id: Option<String>,
    /// True only for a team that already existed without a lead when this
    /// binary first read the store. Such a team is asked to choose on entry
    /// (not on every screen); any membership change that leaves a non-empty
    /// team without a lead clears this flag so the choice becomes immediate.
    pub lead_unled_legacy: bool,
}

/// Wire shape of a team: identity only, plus whether a team prompt exists so
/// the UI can mark it without reading it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SessionGroupSummary {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub has_system_prompt: bool,
    /// The lead by stable Session id; absent when the team has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lead_session_id: Option<String>,
    /// Derived by the Host from membership, never stored: a non-empty team
    /// without a lead. The client asks for a choice; the Host still verifies
    /// membership and the previous value when the choice arrives.
    #[serde(default)]
    pub needs_lead: bool,
    /// A pre-existing team that had no lead before leads existed: ask on
    /// entry rather than immediately.
    #[serde(default)]
    pub lead_unled_legacy: bool,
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
            lead_session_id: group.lead_session_id.clone(),
            // Membership is not known here; the Host fills this in.
            needs_lead: false,
            lead_unled_legacy: group.lead_unled_legacy,
        }
    }
}

/// The on-disk record: the full team including its prompt. Separate from the
/// wire shape so persisting never depends on the narrow projection.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct StoredSessionGroup {
    id: String,
    name: String,
    /// Absent in stores written before team prompts existed, and omitted
    /// while empty so a team without a prompt round-trips byte-for-byte and
    /// an older binary still understands the file.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    system_prompt: String,
    /// Absent in stores written before leads existed; omitted while none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    lead_session_id: Option<String>,
    /// Always written. A record from before leads existed has no such field
    /// and deserialises to `true`: that team predates leads and, if it also
    /// has no lead, is a pre-existing team without a lead. A team that lost
    /// its lead through a membership change is saved with `false`, so a
    /// restart does not mistake it for a pre-existing one and keeps asking
    /// for the choice immediately.
    #[serde(default = "legacy_unled_default")]
    lead_unled_legacy: bool,
}

fn legacy_unled_default() -> bool {
    true
}

impl From<SessionGroup> for StoredSessionGroup {
    fn from(group: SessionGroup) -> Self {
        Self {
            id: group.id,
            name: group.name,
            system_prompt: group.system_prompt,
            lead_session_id: group.lead_session_id,
            lead_unled_legacy: group.lead_unled_legacy,
        }
    }
}

impl From<StoredSessionGroup> for SessionGroup {
    fn from(stored: StoredSessionGroup) -> Self {
        Self {
            id: stored.id,
            name: stored.name,
            system_prompt: stored.system_prompt,
            lead_session_id: stored.lead_session_id,
            lead_unled_legacy: stored.lead_unled_legacy,
        }
    }
}

impl Serialize for SessionGroup {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        SessionGroupSummary::from(self).serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for SessionGroup {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        // Accepts both the wire shape (a client sending a group) and the
        // stored record. A prompt arriving from a client is ignored: only the
        // dedicated command may change it.
        #[derive(Deserialize)]
        struct Wire {
            id: String,
            name: String,
        }
        let wire = Wire::deserialize(deserializer)?;
        Ok(Self {
            id: wire.id,
            name: wire.name,
            system_prompt: String::new(),
            lead_session_id: None,
            lead_unled_legacy: false,
        })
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

pub fn validate_session_groups(groups: &[SessionGroup]) -> Result<(), String> {
    if groups.len() > MAX_SESSION_GROUPS {
        return Err("session_group_limit_reached".into());
    }
    let mut ids = BTreeSet::new();
    let mut names = BTreeSet::new();
    for group in groups {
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
        if let Some(lead) = group.lead_session_id.as_deref() {
            if lead.is_empty() || lead.len() > MAX_SESSION_GROUP_ID_BYTES {
                return Err("session_group_lead_invalid".into());
            }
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

pub fn load_session_groups(memory_dir: &Path) -> Result<Vec<SessionGroup>, String> {
    let path = session_groups_path(memory_dir);
    let metadata = match fs::metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(_) => return Err("session_group_store_metadata_failed".into()),
    };
    if !metadata.is_file() || metadata.len() > MAX_SESSION_GROUP_FILE_BYTES {
        return Err("session_group_store_invalid".into());
    }
    let bytes = fs::read(path).map_err(|_| "session_group_store_read_failed".to_string())?;
    let groups = serde_json::from_slice::<Vec<StoredSessionGroup>>(&bytes)
        .map_err(|_| "session_group_store_parse_failed".to_string())?
        .into_iter()
        .map(|stored| {
            // Only a record that neither names a lead nor was saved by a
            // build that knows leads is "pre-existing without a lead"; a
            // team whose lead left is saved as `false` and must stay so.
            let mut group = SessionGroup::from(stored);
            group.lead_unled_legacy = group.lead_session_id.is_none() && group.lead_unled_legacy;
            group
        })
        .collect::<Vec<_>>();
    validate_session_groups(&groups)?;
    Ok(groups)
}

pub fn save_session_groups(memory_dir: &Path, groups: &[SessionGroup]) -> Result<(), String> {
    validate_session_groups(groups)?;
    let path = session_groups_path(memory_dir);
    let guard = MemGuard::for_memory_domain(memory_dir, "session-groups");
    guard.with_write(|| {
        let stored = groups
            .iter()
            .cloned()
            .map(StoredSessionGroup::from)
            .collect::<Vec<_>>();
        let mut payload = serde_json::to_vec_pretty(&stored)
            .map_err(|_| "session_group_store_serialize_failed".to_string())?;
        payload.push(b'\n');
        // The loader refuses a file above the same bound, so a payload that
        // would cross it is rejected here, before the write: saving it would
        // succeed and the next start would lose every team. The old file
        // stays in place.
        if payload.len() as u64 > MAX_SESSION_GROUP_FILE_BYTES {
            return Err("session_group_store_too_large".to_string());
        }
        agent_core::atomic_write_file(&path, &payload)
            .map_err(|_| "session_group_store_write_failed".to_string())
    })?
}
