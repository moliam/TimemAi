//! Only ship the reviewed product documents. Never run code from installed Skill directories.
use super::document;
use std::path::Path;
use timem_ui_contract::skills::SkillEntry;

pub(super) const ROOT: &str = "timem://skills";
pub(super) const DIAGRAM: &str = "timem://skills/timem_diagram/SKILL.md";
pub(super) const SELF_MODIFY: &str = "timem://skills/self-modify/SKILL.md";
/// The guide shipped as `make-ep` before it was renamed. Saved selections keep
/// working; only the current URI is listed and toggled.
pub(super) const SELF_MODIFY_LEGACY: &str = "timem://skills/make-ep/SKILL.md";
pub(super) const URIS: &[&str] = &[DIAGRAM, SELF_MODIFY];
pub(super) const REFERENCES: &[&str] = &[DIAGRAM, SELF_MODIFY, SELF_MODIFY_LEGACY];
pub(super) const TEXT: &str =
    include_str!("../../../../resources/capabilities/skills/timem_diagram/SKILL.md");

pub(crate) fn builtin_document(path: &str, diagram: bool, endpoint: bool) -> Option<&'static str> {
    match path {
        DIAGRAM if diagram => Some(TEXT),
        SELF_MODIFY | SELF_MODIFY_LEGACY if endpoint => Some(include_str!(
            "../../../../resources/capabilities/skills/self-modify/SKILL.md"
        )),
        _ => None,
    }
}

// A setting always pins the reviewed URI, never the path shown by an installer.
pub(super) fn choice(uri: &str, id: String, enabled: bool) -> super::Choice {
    super::Choice {
        root: ROOT.into(),
        path: uri.into(),
        id,
        enabled,
    }
}

pub(super) fn is_reference(root: &Path, path: &Path) -> bool {
    root.to_str() == Some(ROOT) && path.to_str().is_some_and(|uri| REFERENCES.contains(&uri))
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

pub(super) fn entry(uri: &str) -> SkillEntry {
    static ENTRIES: std::sync::OnceLock<Vec<SkillEntry>> = std::sync::OnceLock::new();
    // A pre-rename selection pins the former URI; it names the same entry.
    let uri = if uri == SELF_MODIFY_LEGACY { SELF_MODIFY } else { uri };
    ENTRIES
        .get_or_init(|| {
            URIS.iter()
                .map(|uri| {
                    let text = builtin_document(uri, true, true).expect("reviewed skill");
                    let (name, description) =
                        document::header(text).expect("bundled skill front matter");
                    SkillEntry {
                        id: document::identity(ROOT, uri, uri, "builtin-v1"),
                        name,
                        description,
                        path: (*uri).into(),
                        enabled: false,
                    }
                })
                .collect()
        })
        .iter()
        .find(|entry| entry.path == uri)
        .expect("known product URI")
        .clone()
}
