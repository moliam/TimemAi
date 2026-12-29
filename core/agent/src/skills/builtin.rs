//! Only ship the reviewed product documents. Never run code from installed Skill directories.
use super::document;
use std::path::Path;
use timem_ui_contract::skills::SkillEntry;

pub(super) const ROOT: &str = "timem://skills";
pub(super) const DIAGRAM: &str = "timem://skills/timem_diagram/SKILL.md";
pub(super) const TIMEM_ABOUTME: &str = "timem://skills/timem-aboutme/SKILL.md";
/// On-demand guides shipped under the `timem-aboutme` skill. They are
/// separate resources listed by the skill's index, readable only while the
/// skill itself is enabled; reading one never enables, toggles or grants
/// anything. The role guides (team admin, team member, external reception)
/// match the role the Host has projected for the reading Session; the
/// workflow guide is a one-off recipe that is read while a task of that
/// shape is under way and is not kept afterwards.
pub(super) const GUIDE_TEAM_LEAD: &str = "timem://skills/timem-aboutme/guides/team-lead.md";
pub(super) const GUIDE_TEAM_MEMBER: &str = "timem://skills/timem-aboutme/guides/team-member.md";
pub(super) const GUIDE_EXTERNAL_RECEPTION: &str =
    "timem://skills/timem-aboutme/guides/external-reception.md";
pub(super) const GUIDE_LOCAL_PROXY_WORKFLOW: &str =
    "timem://skills/timem-aboutme/guides/local-proxy-workflow.md";
/// The procedural sections of the skill that outgrew the entry document:
/// read on demand, exactly like the role guides, so the entry document stays
/// an index and summary that fits one read.
pub(super) const GUIDE_ENDPOINT_AUTHORING: &str =
    "timem://skills/timem-aboutme/guides/endpoint-authoring.md";
pub(super) const GUIDE_ENDPOINT_SWITCHING: &str =
    "timem://skills/timem-aboutme/guides/endpoint-switching.md";
pub(super) const GUIDE_FEISHU_CONNECTION: &str =
    "timem://skills/timem-aboutme/guides/feishu-connection.md";
/// Every on-demand guide, in the order the skill index lists them.
pub(super) const ABOUTME_GUIDES: &[&str] = &[
    GUIDE_ENDPOINT_AUTHORING,
    GUIDE_ENDPOINT_SWITCHING,
    GUIDE_FEISHU_CONNECTION,
    GUIDE_TEAM_LEAD,
    GUIDE_TEAM_MEMBER,
    GUIDE_EXTERNAL_RECEPTION,
    GUIDE_LOCAL_PROXY_WORKFLOW,
];
/// The guide shipped as `self-modify` (and earlier `make-ep`) before it was
/// renamed. Saved selections keep working; only the current URI is listed and
/// toggled.
pub(super) const SELF_MODIFY_LEGACY: &str = "timem://skills/self-modify/SKILL.md";
pub(super) const MAKE_EP_LEGACY: &str = "timem://skills/make-ep/SKILL.md";
/// Former front-matter names: a saved selection is keyed by the name of its time.
pub(super) const LEGACY_NAMES: &[&str] = &["self-modify", "make-ep"];
pub(super) const URIS: &[&str] = &[DIAGRAM, TIMEM_ABOUTME];
pub(super) const REFERENCES: &[&str] = &[
    DIAGRAM,
    TIMEM_ABOUTME,
    SELF_MODIFY_LEGACY,
    MAKE_EP_LEGACY,
    GUIDE_TEAM_LEAD,
    GUIDE_TEAM_MEMBER,
    GUIDE_EXTERNAL_RECEPTION,
    GUIDE_LOCAL_PROXY_WORKFLOW,
    GUIDE_ENDPOINT_AUTHORING,
    GUIDE_ENDPOINT_SWITCHING,
    GUIDE_FEISHU_CONNECTION,
];
pub(super) const TEXT: &str =
    include_str!("../../../../resources/capabilities/skills/timem_diagram/SKILL.md");

pub(crate) fn builtin_document(path: &str, diagram: bool, endpoint: bool) -> Option<&'static str> {
    match path {
        DIAGRAM if diagram => Some(TEXT),
        TIMEM_ABOUTME | SELF_MODIFY_LEGACY | MAKE_EP_LEGACY if endpoint => Some(include_str!(
            "../../../../resources/capabilities/skills/timem-aboutme/SKILL.md"
        )),
        // The guides ride the same switch as the skill that lists them: a user
        // who disabled `timem-aboutme` cannot read them either, and reading
        // never changes the switch or any tool's visibility.
        GUIDE_TEAM_LEAD if endpoint => Some(include_str!(
            "../../../../resources/capabilities/skills/timem-aboutme/guides/team-lead.md"
        )),
        GUIDE_TEAM_MEMBER if endpoint => Some(include_str!(
            "../../../../resources/capabilities/skills/timem-aboutme/guides/team-member.md"
        )),
        GUIDE_EXTERNAL_RECEPTION if endpoint => Some(include_str!(
            "../../../../resources/capabilities/skills/timem-aboutme/guides/external-reception.md"
        )),
        GUIDE_LOCAL_PROXY_WORKFLOW if endpoint => Some(include_str!(
            "../../../../resources/capabilities/skills/timem-aboutme/guides/local-proxy-workflow.md"
        )),
        GUIDE_ENDPOINT_AUTHORING if endpoint => Some(include_str!(
            "../../../../resources/capabilities/skills/timem-aboutme/guides/endpoint-authoring.md"
        )),
        GUIDE_ENDPOINT_SWITCHING if endpoint => Some(include_str!(
            "../../../../resources/capabilities/skills/timem-aboutme/guides/endpoint-switching.md"
        )),
        GUIDE_FEISHU_CONNECTION if endpoint => Some(include_str!(
            "../../../../resources/capabilities/skills/timem-aboutme/guides/feishu-connection.md"
        )),
        _ => None,
    }
}

/// The guide list the skill index renders under `timem-aboutme`: every
/// on-demand guide with the role or occasion that names it. Data for the
/// model to choose from; it never selects, enables or routes on its own.
pub(crate) fn aboutme_guide_index() -> impl Iterator<Item = (&'static str, &'static str)> {
    ABOUTME_GUIDES.iter().copied().zip(GUIDE_OCCASIONS)
}

/// What each guide is for, in `ABOUTME_GUIDES` order. The model matches the
/// user's intent and the Host-projected role itself; nothing here is a
/// keyword route.
const GUIDE_OCCASIONS: [&str; 7] = [
    "creating, inspecting or editing a shared model endpoint (fields, examples, the input-object reference)",
    "switching the current Agent's endpoint or listing what it can use",
    "connecting Feishu or another external request source",
    "team admin (管理员): splitting and dispatching work, collecting results, final reporting",
    "team member (any member role other than the admin: 审美家, Worker, 质安员, or a role the team defines): taking an assignment, reporting back to the admin",
    "external reception (Feishu or other external channels): answering on the request's own channel, keeping sources apart",
    "one-off local proxy workflow (example: a local Codex CLI proxy): prepare, configure, start, verify, wrap up — a recipe, never run from the guide",
];

// A setting always pins the reviewed URI, never the path shown by an installer.
/// The id a pre-rename release computed for this guide: it keyed the entry by
/// the `self-modify` URI (and mapped `make-ep` onto it) before the rename.
pub(super) fn former_aboutme_id() -> String {
    document::identity(ROOT, SELF_MODIFY_LEGACY, SELF_MODIFY_LEGACY, "builtin-v1")
}

/// True for a former URI of the timem-aboutme guide.
pub(super) fn is_legacy_aboutme(path: &str) -> bool {
    path == SELF_MODIFY_LEGACY || path == MAKE_EP_LEGACY
}

pub(super) fn choice(uri: &str, id: String, enabled: bool) -> super::Choice {
    super::Choice {
        resolved: None,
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
    // A pre-rename selection pins a former URI; it names the same entry.
    let uri = if is_legacy_aboutme(uri) {
        TIMEM_ABOUTME
    } else {
        uri
    };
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
