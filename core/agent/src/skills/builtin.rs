//! Only ship the reviewed product document. Never run code from installed Skill directories.
use super::document;
use std::{path::Path, sync::OnceLock};
use timem_ui_contract::skills::SkillEntry;

pub(super) const ROOT: &str = "timem://skills";
pub(super) const DIAGRAM: &str = "timem://skills/timem_diagram/SKILL.md";
pub(super) const TEXT: &str =
    include_str!("../../../../resources/capabilities/skills/timem_diagram/SKILL.md");

pub(crate) fn builtin_document(path: &str) -> Option<&'static str> {
    (path == DIAGRAM).then_some(TEXT)
}

// A setting always pins the reviewed URI, never the path shown by an installer.
pub(super) fn choice(id: String, enabled: bool) -> super::Choice {
    super::Choice {
        root: ROOT.into(),
        path: DIAGRAM.into(),
        id,
        enabled,
    }
}

pub(super) fn is_reference(root: &Path, path: &Path) -> bool {
    root.to_str() == Some(ROOT) && path.to_str() == Some(DIAGRAM)
}

// Installers stage the ordinary SKILL.md. Standalone upgrades may replace only the
// executable; fall back to the same bundled revision rather than trusting stale files.
pub(super) fn installed_path() -> Option<std::path::PathBuf> {
    let mut dirs = crate::reminder_config::resource_dir_candidates();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(bin) = exe.parent() {
            dirs.insert(1.min(dirs.len()), bin.to_path_buf());
        }
    }
    dirs.into_iter()
        .map(|dir| dir.join("skills/timem_diagram/SKILL.md"))
        .find(|p| {
            super::valid_path(p)
                && document::read_regular(p, document::MAX_DOCUMENT).is_ok_and(|v| v == TEXT)
        })
}

pub(super) fn entry() -> SkillEntry {
    static ENTRY: OnceLock<SkillEntry> = OnceLock::new();
    ENTRY
        .get_or_init(|| {
            let (name, description) = document::header(TEXT).expect("bundled diagram front matter");
            SkillEntry {
                id: document::identity(ROOT, DIAGRAM, DIAGRAM, "builtin-v1"),
                name,
                description,
                path: DIAGRAM.into(),
                enabled: false,
            }
        })
        .clone()
}
