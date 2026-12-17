//! Session-local Agent Skills. Only scan-issued identities may select or preview a file.
use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum SkillAction {
    EnabledCount,
    Scan,
    Content { id: String },
    AddDirectory { path: String },
    RemoveDirectory { path: String },
    Toggle { id: String, enabled: bool },
    Forget { name: String },
    Targets { offset: usize },
    Share { target_session_id: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SkillScope {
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
    Shared {
        report: SkillMerge,
        target_session_id: String,
    },
}
