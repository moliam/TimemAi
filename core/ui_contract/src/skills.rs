//! Session and user-default Agent Skills. Only scan-issued identities may select or preview a file.
use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum SkillAction {
    EnabledCount,
    Scan,
    Content {
        id: String,
    },
    ReloadPreview {
        id: String,
    },
    ReloadApply {
        id: String,
        previous_id: String,
        #[serde(default)]
        scope: SkillReloadScope,
    },
    AddDirectory {
        path: String,
    },
    RemoveDirectory {
        path: String,
    },
    Toggle {
        id: String,
        enabled: bool,
    },
    Forget {
        name: String,
    },
    Targets {
        offset: usize,
    },
    Share {
        target_session_id: String,
        /// Explicit opt-in: also replace a stale enabled choice of the *same*
        /// Skill in the target with this session's current reviewed version.
        /// Absent on older clients, which keep target-wins.
        #[serde(default)]
        repair_stale: bool,
    },
    /// Merge this session's selection into every other Session of its group.
    ShareGroup {
        /// See [`SkillAction::Share::repair_stale`].
        #[serde(default)]
        repair_stale: bool,
    },
    /// Deliberate user re-authorization: re-validate every saved enabled choice
    /// and recover the ones whose exact reviewed version is available again.
    /// Never triggered by a scan, a reconnect or a Turn.
    Refresh,
}

/// Per-action scope; never saved in the Agent or the MEM template.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SkillReloadScope {
    #[default]
    AllConsumers,
    CurrentAgent,
}

/// MEM defaults have no session, cwd, arbitrary path or sharing operations.
#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum DefaultSkillAction {
    Scan,
    Content {
        id: String,
    },
    Toggle {
        id: String,
        enabled: bool,
    },
    Forget {
        name: String,
    },
    /// One-shot replacement of the MEM-managed choices, pinned to a reviewed template.
    ApplyAll {
        revision: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SkillScope {
    Builtin,
    Project,
    User,
    Custom,
}

#[derive(Debug, Clone, Serialize)]
pub struct SkillEntry {
    pub id: String,
    pub name: String,
    pub description: String,
    pub path: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct SkillDirectory {
    pub path: String,
    pub scope: SkillScope,
    pub entries: Vec<SkillEntry>,
    pub skipped: usize,
    pub limited: bool,
    pub unavailable: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct SkillCatalog {
    /// Retained for older clients. Snapshotted sessions never follow later edits.
    pub follows_defaults: bool,
    /// Only default catalogs support applying this exact selection to all sessions.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_revision: Option<String>,
    pub directories: Vec<SkillDirectory>,
    /// Previously enabled files that changed, moved or became unavailable in this cwd.
    /// Legacy shape, kept for older clients and `timem self skills`.
    pub inactive: Vec<String>,
    /// Typed detail for every `inactive` name, in the same order, derived in
    /// the same Core pass. Absent (not empty) when nothing is inactive.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inactive_details: Option<Vec<SkillInactive>>,
    /// Explicit off choices block same-name imports until the user forgets them.
    pub disabled: Vec<String>,
}

/// What can be said truthfully about one inactive choice. `Changed` carries
/// the id a deliberate reload would pin; it is offered only for the same name
/// at the exact saved root and lexical path. Nothing here authorises content.
#[derive(Debug, Clone, Serialize)]
pub struct SkillInactive {
    pub name: String,
    pub root: String,
    pub path: String,
    pub status: SkillInactiveStatus,
    pub provenance: SkillProvenance,
    /// Explicit review may reload a proven source or a legacy pin with no
    /// recorded physical origin; a known retarget never qualifies.
    pub reload_eligible: bool,
}

/// Whether the current version at the saved root and path is proven to be
/// the same source the user reviewed. `Proven`: the exact old id is back, or
/// the recorded physical file is the one that changed — a refresh recovers
/// it and a one-click reload is the same Skill. `Unproven`: nothing proves
/// the source (legacy choice without provenance, or a retargeted link), so
/// it is kept out of Refresh. The separate preview-required reload uses
/// `reload_eligible` to distinguish legacy pins from known retargets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SkillProvenance {
    Proven,
    Unproven,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SkillInactiveStatus {
    /// A valid document is at the saved root and path under a new id.
    Changed { current_id: String },
    /// The saved file was read but its frontmatter was rejected.
    Invalid,
    /// Missing, unreadable, renamed, an ineligible link, or a different name.
    Unavailable,
}

#[derive(Debug, Clone, Serialize)]
pub struct SkillTarget {
    pub session_id: String,
    pub display_name: String,
    pub question: String,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct SkillMerge {
    pub directories_added: usize,
    pub choices_added: usize,
    pub kept: usize,
    pub skipped: usize,
    /// Stale enabled choices of the same Skill replaced by an explicitly
    /// requested repair. Additive: older clients simply omit it.
    #[serde(default)]
    pub repaired: usize,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct SkillApplyReport {
    pub updated: usize,
    pub unchanged: usize,
    pub failed: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SkillResult {
    EnabledCount {
        count: usize,
        inactive_count: usize,
    },
    ReloadPreview {
        id: String,
        previous_id: String,
        path: String,
        text: String,
    },
    ReloadApplied {
        report: SkillApplyReport,
    },
    Catalog {
        catalog: SkillCatalog,
    },
    Content {
        path: String,
        text: String,
    },
    Targets {
        targets: Vec<SkillTarget>,
        offset: usize,
        total: usize,
    },
    Changed,
    /// A refresh re-validated the saved selection. `catalog` is authoritative
    /// post-save state; `recovered` names the choices that became usable again.
    Refreshed {
        catalog: SkillCatalog,
        recovered: Vec<String>,
    },
    AppliedAll {
        report: SkillApplyReport,
    },
    Shared {
        report: SkillMerge,
        target_session_id: String,
    },
    /// Aggregated over the other Sessions of the source group, in Host order.
    SharedGroup {
        report: SkillMerge,
        /// Other Sessions of the group that received the merge.
        target_sessions: usize,
    },
}
