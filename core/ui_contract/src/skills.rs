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
    },
    /// Merge this session's selection into every other Session of its group.
    ShareGroup,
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
    pub inactive: Vec<String>,
    /// Explicit off choices block same-name imports until the user forgets them.
    pub disabled: Vec<String>,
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
