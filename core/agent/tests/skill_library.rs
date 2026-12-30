use agent_core::{session_store::SessionStore, skills::SkillLibrary};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
};

struct Fixture(PathBuf);

/// Wire paths are plain `String`s, so a literal `/` never matches on Windows.
/// Compare path *components* instead of hard-coding a separator.
fn ends_with_components(path: &str, tail: &[&str]) -> bool {
    let components: Vec<&std::ffi::OsStr> = Path::new(path)
        .components()
        .map(|component| component.as_os_str())
        .collect();
    if components.len() < tail.len() {
        return false;
    }
    components[components.len() - tail.len()..]
        .iter()
        .zip(tail)
        .all(|(component, expected)| component == expected)
}

/// True when `path` contains the consecutive components `parts` (for example
/// `.claude` immediately followed by `plugins`).
fn contains_components(path: &str, parts: &[&str]) -> bool {
    let components: Vec<&std::ffi::OsStr> = Path::new(path)
        .components()
        .map(|component| component.as_os_str())
        .collect();
    components.windows(parts.len()).any(|window| {
        window
            .iter()
            .zip(parts)
            .all(|(component, expected)| component == expected)
    })
}

fn canonical(path: &Path) -> PathBuf {
    let resolved = path.canonicalize().unwrap();
    #[cfg(not(windows))]
    return resolved;
    #[cfg(windows)]
    {
        let text = resolved.to_string_lossy();
        PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text))
    }
}
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "timem-skill-tests-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        // Production compares stored roots against canonical paths, so the fixture
        // must resolve too (macOS temp dirs live behind the /var symlink). Strip the
        // Windows verbatim prefix that canonicalize() adds: no real Host passes a
        // `\\?\` path through TIMEM_RESOURCES_DIR or the skill settings file.
        Self(canonical(&path))
    }
    fn store(&self) -> SessionStore {
        SessionStore::new(self.0.join("mem"))
    }
    fn library(&self, id: &str) -> SkillLibrary {
        self.store()
            .skill_library(id, Some(self.0.join("home")))
            .unwrap()
    }
    fn write(&self, sub: &str, name: &str) -> PathBuf {
        let dir = self.0.join(sub);
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("SKILL.md");
        fs::write(&file, format!("\u{feff}---\r\nname: '{name}'\r\ndescription: >-\r\n  Help with\r\n  testing\r\nmetadata:\r\n  requires: [example]\r\n---\r\nUnloaded body" )).unwrap();
        file
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn enabled(lib: &SkillLibrary, cwd: &Path) -> Vec<String> {
    let names: Vec<_> = lib
        .catalog(cwd)
        .unwrap()
        .directories
        .into_iter()
        .flat_map(|d| d.entries)
        .filter(|e| e.enabled)
        .map(|e| e.name)
        .collect();
    assert_eq!(lib.enabled_count(cwd).unwrap(), names.len());
    names
}

#[test]
fn skill_defaults_require_review_and_reject_stale_or_unscanned_content() {
    let f = Fixture::new();
    let cwd = f.0.join("project");
    let mut files = Vec::new();
    for sub in [
        "project/.claude",
        "project/.agents",
        "home/.claude",
        "home/.agents",
        "home/.codex",
    ] {
        files.push(f.write(&format!("{sub}/skills/demo"), "review_notes"));
    }
    let lib = f.library("a");
    let catalog = lib.catalog(&cwd).unwrap();
    assert_eq!(catalog.directories.len(), 5);
    assert!(enabled(&lib, &cwd).is_empty());
    let first = &catalog.directories[0].entries[0];
    assert_eq!(first.description, "Help with testing");
    assert!(lib
        .content(&cwd, &first.id)
        .unwrap()
        .1
        .contains("Unloaded body"));
    assert!(lib.content(&cwd, &first.path).is_err());
    assert!(lib.toggle(&cwd, "../SKILL.md", true).is_err());
    lib.toggle(&cwd, &first.id, true).unwrap();
    assert_eq!(enabled(&f.library("a"), &cwd), ["review_notes"]);
    assert_eq!(lib.enabled_count(&f.0).unwrap(), 0, "different project");
    assert!(enabled(&f.library("b"), &cwd).is_empty());
    let alt = &catalog.directories[1].entries[0];
    lib.toggle(&cwd, &alt.id, true).unwrap();
    assert_eq!(enabled(&lib, &cwd), ["review_notes"]);
    assert!(lib.toggle(&cwd, &first.id, false).is_err());
    fs::write(
        &files[1],
        "---\nname: review_notes\ndescription: Changed\n---\n",
    )
    .unwrap();
    assert!(lib.content(&cwd, &alt.id).is_err());
    assert!(lib.toggle(&cwd, &alt.id, true).is_err());
    assert!(enabled(&lib, &cwd).is_empty());
    assert_eq!(lib.catalog(&cwd).unwrap().inactive, ["review_notes"]);
    lib.forget("review_notes").unwrap();
    assert!(lib.catalog(&cwd).unwrap().inactive.is_empty());
}

#[test]
fn skill_share_is_idempotent_across_cwds_and_preserves_target_off() {
    let f = Fixture::new();
    let (a, b) = (f.0.join("a"), f.0.join("b"));
    f.write("a/.agents/skills/from-a", "from-a");
    f.write("b/.agents/skills/original", "original");
    f.write("home/.claude/skills/common", "common");
    let extra = f.write("a/custom skill", "extra");
    let (source, target) = (f.library("source"), f.library("target"));
    source.add_directory(&a, "custom skill").unwrap();
    assert!(source.add_directory(&a, "./custom skill").is_err());
    assert!(source.add_directory(&a, "missing").is_err());
    for (lib, cwd) in [(&source, &a), (&target, &b)] {
        for dir in lib.catalog(cwd).unwrap().directories {
            for entry in dir.entries {
                lib.toggle(cwd, &entry.id, true).unwrap();
                if cwd == &b && entry.name == "common" {
                    lib.toggle(cwd, &entry.id, false).unwrap();
                }
            }
        }
    }
    assert_eq!(target.catalog(&b).unwrap().disabled, ["common"]);
    assert!(source.merge_into(&a, &source, &a, false).is_err());
    let first = source.merge_into(&a, &target, &b, false).unwrap();
    assert_eq!(
        (first.directories_added, first.choices_added, first.kept),
        (2, 2, 1)
    );
    assert_eq!(enabled(&target, &b), ["original", "from-a", "extra"]);
    let repeat = source.merge_into(&a, &target, &b, false).unwrap();
    assert_eq!(
        (repeat.directories_added, repeat.choices_added, repeat.kept),
        (0, 0, 3)
    );
    // Remove by the path the catalog echoes back (what the UI sends), not a
    // locally rebuilt one: add_directory stores the canonical form, which on
    // Windows carries the `\\?\` prefix the fixture does not.
    let customs: Vec<String> = target
        .catalog(&b)
        .unwrap()
        .directories
        .iter()
        .filter(|d| d.scope == timem_ui_contract::skills::SkillScope::Custom)
        .map(|d| d.path.clone())
        .collect();
    let custom = customs
        .iter()
        .find(|path| Path::new(path).ends_with("custom skill"))
        .unwrap_or_else(|| panic!("no echoed custom directory: {customs:?}"));
    target.remove_directory(custom).unwrap();
    assert!(extra.exists());
    assert_eq!(enabled(&target, &b), ["original", "from-a"]);
    assert_eq!(enabled(&source, &a), ["from-a", "common", "extra"]);
}

#[test]
fn skill_changes_follow_turn_boundaries_and_require_review_of_changed_files() {
    use agent_core::{
        AgentCore, CoreProfile, CoreStep, LlmResponse, ResponseProtocolKind, UsageStats,
    };

    let f = Fixture::new();
    let source_cwd = f.0.join("source");
    let target_cwd = f.0.join("target");
    let shared = f.write("source/.agents/skills/shared", "shared-skill");
    let edited = f.write("target/.agents/skills/edited", "edited-skill");
    let deleted = f.write("target/.agents/skills/deleted", "deleted-skill");
    f.write("target/custom", "removed-root-skill");
    let source = f.library("source");
    let target = f.library("target");
    target.add_directory(&target_cwd, "custom").unwrap();
    let locate = |library: &SkillLibrary, cwd: &Path, name: &str| {
        library
            .catalog(cwd)
            .unwrap()
            .directories
            .into_iter()
            .flat_map(|dir| dir.entries)
            .find(|entry| entry.name == name)
            .unwrap()
    };
    let choose = |library: &SkillLibrary, cwd: &Path, name: &str| {
        let entry = locate(library, cwd, name);
        library.toggle(cwd, &entry.id, true).unwrap();
        entry.id
    };
    choose(&source, &source_cwd, "shared-skill");
    let old_id = choose(&target, &target_cwd, "edited-skill");
    let deleted_id = choose(&target, &target_cwd, "deleted-skill");
    choose(&target, &target_cwd, "removed-root-skill");
    let mut core = AgentCore::new(
        "STATIC",
        CoreProfile {
            model: "test".into(),
        },
        f.0.join("mem"),
    );
    core.change_prompt_cwd(target_cwd.display().to_string())
        .unwrap();
    core.bind_skill_library(target.clone());
    core.set_response_protocol(ResponseProtocolKind::Json);
    let prompt = |step| match step {
        CoreStep::NeedModel { prompt, .. } => prompt,
        other => panic!("expected a model request, got {other:?}"),
    };
    let response = |content: &str| LlmResponse {
        tool_calls: Vec::new(),
        content: content.into(),
        model_name: "test".into(),
        usage: UsageStats::zero(),
        truncated: false,
    };
    let check_first = |text: &str| {
        for name in ["edited-skill", "deleted-skill", "removed-root-skill"] {
            assert!(text.contains(name), "missing {name}");
        }
        assert!(!text.contains("shared-skill"));
        assert!(!text.contains("added-root-skill"));
        assert!(!text.contains("Unloaded body"));
    };
    check_first(&prompt(core.begin_turn("first task", None)));
    assert_eq!(
        source
            .merge_into(&source_cwd, &target, &target_cwd, false)
            .unwrap()
            .choices_added,
        1
    );
    let custom = target
        .catalog(&target_cwd)
        .unwrap()
        .directories
        .into_iter()
        .find(|dir| {
            dir.scope == timem_ui_contract::skills::SkillScope::Custom
                && Path::new(&dir.path).ends_with("custom")
        })
        .unwrap();
    target.remove_directory(&custom.path).unwrap();
    f.write("target/new-custom", "added-root-skill");
    target.add_directory(&target_cwd, "new-custom").unwrap();
    assert!(!locate(&target, &target_cwd, "added-root-skill").enabled);
    choose(&target, &target_cwd, "added-root-skill");
    fs::remove_file(deleted).unwrap();
    fs::write(
        &edited,
        "---\nname: edited-skill\ndescription: Reviewed second version\n---\nNew private body",
    )
    .unwrap();
    for id in [old_id.as_str(), deleted_id.as_str()] {
        assert_eq!(target.content(&target_cwd, id).unwrap_err(), "skill_stale");
    }
    check_first(&prompt(core.apply_model_response(response(
        r#"{"working_still_action":{"readfile":{"path":"missing.txt"}}}"#,
    ))));
    assert!(matches!(
        core.apply_model_response(response(
            r#"{"status":"ALL_FINISHED","final_answer":"done"}"#
        )),
        CoreStep::Final(_)
    ));

    let next = prompt(core.begin_turn("second task", None));
    assert!(next.contains("shared-skill"));
    assert!(next.contains("added-root-skill"));
    for name in ["edited-skill", "deleted-skill", "removed-root-skill"] {
        assert!(!next.contains(name), "stale entry {name}");
    }
    assert!(!next.contains("Unloaded body"));
    assert!(shared.is_file());
    assert!(matches!(
        core.apply_model_response(response(
            r#"{"status":"ALL_FINISHED","final_answer":"done"}"#
        )),
        CoreStep::Final(_)
    ));

    // While idle, selecting the reviewed version and disabling the shared
    // choice both apply at the very next turn, without restarting the Agent.
    let reviewed = locate(&target, &target_cwd, "edited-skill");
    assert_ne!(reviewed.id, old_id);
    target.toggle(&target_cwd, &reviewed.id, true).unwrap();
    let imported = locate(&target, &target_cwd, "shared-skill");
    target.toggle(&target_cwd, &imported.id, false).unwrap();
    let next = prompt(core.begin_turn("third task", None));
    assert!(next.contains("Reviewed second version"));
    assert!(!next.contains("New private body"));
    assert!(!next.contains("shared-skill"));
}

#[test]
fn skill_scanner_reports_invalid_documents_and_rejects_excess_index_atomically() {
    let f = Fixture::new();
    let lib = f.library("budget");
    let cwd = &f.0;
    for (i, bad) in [
        "---\nname: no-description\n---",
        "---\nname: x\nname: x\ndescription: shadow\n---",
        "---\nname: x\ndescription: &a [*a]\n---",
        "not yaml",
    ]
    .iter()
    .enumerate()
    {
        let path = f.write(&format!(".claude/skills/bad-{i}"), "bad");
        fs::write(path, bad).unwrap();
    }
    for i in 0..30 {
        let path = f.write(&format!(".claude/skills/{i}"), "entry");
        fs::write(
            path,
            format!(
                "---\nname: sample-{i}\ndescription: {}\n---\n",
                "字".repeat(180)
            ),
        )
        .unwrap();
    }
    let catalog = lib.catalog(cwd).unwrap();
    let dir = &catalog.directories[0];
    assert_eq!(dir.skipped, 4);
    let mut count = 0;
    for entry in &dir.entries {
        if let Err(error) = lib.toggle(cwd, &entry.id, true) {
            assert_eq!(error, "skill_prompt_limit");
            break;
        }
        count += 1;
    }
    assert!(count > 0 && count < 30);
    assert_eq!(enabled(&lib, cwd).len(), count);
}

#[cfg(unix)]
#[test]
fn skill_directory_links_work_for_user_installs_but_project_escape_and_file_links_fail_closed() {
    use std::os::unix::fs::symlink;
    let f = Fixture::new();
    let source = f.write("installed/demo", "demo");
    let user = f.0.join("home/.agents/skills");
    let project = f.0.join(".claude/skills");
    fs::create_dir_all(&user).unwrap();
    fs::create_dir_all(project.join("file")).unwrap();
    symlink(source.parent().unwrap(), user.join("demo")).unwrap();
    symlink(source.parent().unwrap(), project.join("escape")).unwrap();
    symlink(&source, project.join("file/SKILL.md")).unwrap();
    symlink("cycle", project.join("cycle")).unwrap();
    let catalog = f.library("owner").catalog(&f.0).unwrap();
    assert!(catalog.directories[0].entries.is_empty());
    assert_eq!(catalog.directories[1].entries[0].name, "demo");
}

#[test]
fn scan_limits_do_not_hide_reviewed_choices_or_alias_overlapping_roots() {
    let f = Fixture::new();
    let lib = f.library("overlap");
    let cwd = &f.0;
    f.write(".agents/skills/chosen", "chosen");
    lib.add_directory(cwd, ".agents/skills/chosen").unwrap();
    let catalog = lib.catalog(cwd).unwrap();
    let first = &catalog.directories[0].entries[0];
    let direct = &catalog.directories[1].entries[0];
    assert_ne!(first.id, direct.id);
    lib.toggle(cwd, &direct.id, true).unwrap();
    // Earlier priority directory exhausts discovery on invalid frontmatter.
    for i in 0..97 {
        let path = f.write(&format!(".claude/skills/bad-{i}"), "bad");
        fs::write(path, vec![b'x'; 128 * 1024]).unwrap();
    }
    let after = lib.catalog(cwd).unwrap();
    assert!(after.directories[0].limited);
    assert!(after.inactive.is_empty());
    assert!(after.directories[2].entries[0].enabled);
    assert!(lib.content(cwd, &direct.id).is_ok());
    lib.toggle(cwd, &direct.id, false).unwrap();
    lib.forget("chosen").unwrap();
    assert!(lib.catalog(cwd).unwrap().disabled.is_empty());
}

#[cfg(unix)]
#[test]
fn replacing_a_custom_root_with_a_symlink_does_not_redirect_discovery() {
    let f = Fixture::new();
    let lib = f.library("redirect");
    f.write("original/skill", "original");
    f.write("elsewhere/skill", "elsewhere");
    lib.add_directory(&f.0, "original").unwrap();
    let original = f.0.join("original");
    fs::rename(&original, f.0.join("old")).unwrap();
    std::os::unix::fs::symlink(f.0.join("elsewhere"), original).unwrap();
    let catalog = lib.catalog(&f.0).unwrap();
    assert!(catalog.directories[0].unavailable);
    assert!(catalog.directories[0].entries.is_empty());
}

#[test]
fn session_skills_snapshot_defaults_once_and_apply_only_on_request() {
    let f = Fixture::new();
    let store = SessionStore::new(f.0.join("mem"));
    let home = f.0.join("home");
    let cwd = f.0.join("project");
    f.write("project/.claude/skills/local", "project-only");
    f.write("home/.agents/skills/a", "one");
    let file = f.write("home/.codex/skills/b", "two");
    let defaults = store.default_skills(Some(home.clone()));
    let old = f.library("old");
    old.initialize().unwrap();
    let independent = f.library("independent");
    let local = &old.catalog(&cwd).unwrap().directories[0].entries[0];
    independent.toggle(&cwd, &local.id, true).unwrap();
    assert!(defaults.toggle(&local.id, true).is_err());
    assert!(defaults.content(&local.id).is_err());
    let catalog = defaults.catalog().unwrap();
    assert_eq!(catalog.directories.len(), 2);
    let first = &catalog.directories[0].entries[0];
    let second = &catalog.directories[1].entries[0];
    assert!(defaults
        .content(&first.id)
        .unwrap()
        .1
        .contains("Unloaded body"));
    assert_eq!(old.enabled_count(&cwd).unwrap(), 0);
    defaults.toggle(&first.id, true).unwrap();
    // Creation is the boundary, not first use, scan, or the next restart.
    old.initialize().unwrap();
    assert!(enabled(&old, &cwd).is_empty());
    assert!(!old.catalog(&cwd).unwrap().follows_defaults);
    assert!(old.toggle(&cwd, "unknown", true).is_err());
    let fresh = f.library("fresh");
    fresh.initialize().unwrap();
    assert_eq!(enabled(&fresh, &cwd), ["one"]);
    fresh.toggle(&cwd, &first.id, false).unwrap();
    assert!(!fresh.catalog(&cwd).unwrap().follows_defaults);
    let revision = || defaults.catalog().unwrap().default_revision.unwrap();
    let old_revision = revision();
    defaults.toggle(&second.id, true).unwrap();
    assert!(enabled(&fresh, &cwd).is_empty());
    fresh.forget("one").unwrap();
    f.library("fresh").initialize().unwrap();
    assert!(
        enabled(&f.library("fresh"), &cwd).is_empty(),
        "saved empty is explicit"
    );
    assert!(enabled(&old, &cwd).is_empty());
    assert_eq!(enabled(&independent, &cwd), ["project-only"]);
    let fork = f.library("fork");
    fork.initialize().unwrap();
    fork.toggle(&cwd, &local.id, true).unwrap();
    defaults.toggle(&first.id, false).unwrap();
    assert_eq!(enabled(&fork, &cwd), ["project-only", "one", "two"]);
    let targets = ["old", "fresh", "independent", "fork"].map(|id| (id.to_owned(), cwd.clone()));
    let apply = |rev: &str| store.apply_default_skills(Some(home.clone()).into(), rev, &targets);
    assert_eq!(apply(&old_revision).unwrap_err(), "skill_stale");
    let invalid_targets = [
        ("old".into(), cwd.clone()),
        ("../other".into(), cwd.clone()),
    ];
    assert_eq!(
        store
            .apply_default_skills(Some(home.clone()).into(), &revision(), &invalid_targets)
            .unwrap_err(),
        "session_id_invalid"
    );
    assert!(enabled(&old, &cwd).is_empty());
    assert_eq!(apply(&revision()).unwrap().updated, 4);
    assert_eq!(apply(&revision()).unwrap().unchanged, 4);
    assert_eq!(enabled(&fork, &cwd), ["project-only", "two"]);
    assert_eq!(enabled(&independent, &cwd), ["project-only", "two"]);
    assert_eq!(enabled(&f.library("fresh"), &cwd), ["two"]);
    assert_eq!(enabled(&old, &cwd), ["two"]);
    let other = SessionStore::new(f.0.join("other"))
        .skill_library("old", Some(home.clone()))
        .unwrap();
    assert!(enabled(&other, &cwd).is_empty());
    let reviewed = revision();
    fs::write(file, "---\nname: two\ndescription: New version\n---\n").unwrap();
    assert_eq!(apply(&reviewed).unwrap_err(), "skill_stale");
    assert_eq!(old.enabled_count(&cwd).unwrap(), 0);
    assert_eq!(defaults.catalog().unwrap().inactive, ["two"]);
    assert!(defaults.content(&second.id).is_err());
    defaults.forget("two").unwrap();
    assert_eq!(old.catalog(&cwd).unwrap().inactive, ["two"]);
    assert_eq!(apply(&revision()).unwrap().updated, 4);
    assert!(old.catalog(&cwd).unwrap().inactive.is_empty());
    assert_eq!(enabled(&independent, &cwd), ["project-only"]);
    fs::write(
        store
            .metadata_path_for_session("fresh")
            .with_file_name("skills.json"),
        b"broken",
    )
    .unwrap();
    defaults.toggle(&first.id, true).unwrap();
    let report = apply(&revision()).unwrap();
    assert_eq!((report.updated, report.failed), (3, 1));
    assert_eq!(
        fresh.enabled_count(&cwd).unwrap_err(),
        "skill_settings_read"
    );
}

#[test]
fn user_roots_and_relocated_tools_are_independent_of_the_session_cwd() {
    use agent_core::skills::SkillLocations;
    use timem_ui_contract::skills::SkillScope;
    let f = Fixture::new();
    let home = f.0.join("Home 用户");
    let store = SessionStore::new(f.0.join("mem"));
    for (dir, name) in [
        ("Home 用户/.claude", "claude"),
        ("Home 用户/.agents", "agents"),
        ("Home 用户/.codex", "codex"),
        ("Claude Config", "outside"),
        ("Codex Profile", "work"),
    ] {
        f.write(&format!("{dir}/skills/demo"), name);
    }
    let locations = SkillLocations::new(
        Some(home.clone()),
        Some(f.0.join("Claude Config")),
        Some(f.0.join("Codex Profile")),
    );
    let defaults = store.default_skills(locations.clone());
    let catalog = defaults.catalog().unwrap();
    assert_eq!(catalog.directories.len(), 5);
    assert!(catalog
        .directories
        .iter()
        .all(|r| r.scope == SkillScope::User));
    for root in &catalog.directories {
        defaults.toggle(&root.entries[0].id, true).unwrap();
    }
    let session = store.skill_library("live", locations).unwrap();
    session.initialize().unwrap();
    assert_eq!(session.enabled_count(&home).unwrap(), 5);
    assert_eq!(session.enabled_count(&f.0).unwrap(), 5);
    let relocated = SkillLocations::new(
        Some(home.clone()),
        Some(home.join(".claude")),
        Some(PathBuf::from("relative")),
    );
    let after = store.default_skills(relocated).catalog().unwrap();
    assert_eq!(after.directories.len(), 3);
    assert_eq!(after.inactive, ["outside", "work"]);
    assert!(store
        .default_skills(None)
        .catalog()
        .unwrap()
        .directories
        .is_empty());
}

// Exercise the native Host's path rules in a subprocess: never mutate the test
// runner's environment, and never enumerate the real account's skill folders.
#[test]
fn skill_locations_resolve_host_home_and_tool_overrides() {
    use agent_core::skills::SkillLocations;
    use std::process::Command;
    const MODE: &str = "TIMEM_TEST_SKILL_ROOTS";
    if let Ok(expected) = std::env::var(MODE) {
        let lib = SessionStore::new(std::env::current_dir().unwrap())
            .default_skills(SkillLocations::from_env());
        let catalog = lib.catalog().unwrap();
        let product = catalog
            .directories
            .iter()
            .find(|d| d.scope == timem_ui_contract::skills::SkillScope::Builtin)
            .unwrap();
        let (path, body) = lib.content(&product.entries[0].id).unwrap();
        let installed = std::env::current_dir()
            .unwrap()
            .join("resources/skills/timem_diagram/SKILL.md");
        if std::env::var_os("TIMEM_WORK_INSTRUCTION_HOME").is_some() {
            assert_ne!(Path::new(&path), installed);
        } else {
            assert_eq!(Path::new(&path), installed);
        }
        assert_eq!(
            body,
            include_str!("../../../resources/capabilities/skills/timem_diagram/SKILL.md")
        );
        let mut names: Vec<_> = catalog
            .directories
            .into_iter()
            .flat_map(|d| d.entries)
            .map(|e| e.name)
            .collect();
        names.sort();
        assert_eq!(names.join(","), expected);
        return;
    }
    let f = Fixture::new();
    f.write("account/.agents/skills/shared", "shared");
    f.write("claude-profile/skills/one", "first");
    f.write("codex-profile/skills/two", "second");
    f.write("sandbox/.claude/skills/test", "isolated");
    let installed = f.0.join("resources/skills/timem_diagram/SKILL.md");
    fs::create_dir_all(installed.parent().unwrap()).unwrap();
    fs::write(
        &installed,
        include_str!("../../../resources/capabilities/skills/timem_diagram/SKILL.md"),
    )
    .unwrap();
    let home = f.0.join("account");
    let mut child = Command::new(std::env::current_exe().unwrap());
    child
        .args([
            "--exact",
            "skill_locations_resolve_host_home_and_tool_overrides",
            "--nocapture",
        ])
        .current_dir(&f.0)
        .env_remove("TIMEM_WORK_INSTRUCTION_HOME")
        .env("TIMEM_RESOURCES_DIR", f.0.join("resources"))
        .env("CLAUDE_CONFIG_DIR", f.0.join("claude-profile"))
        .env("CODEX_HOME", f.0.join("codex-profile"))
        .env(
            "HOME",
            if cfg!(windows) {
                f.0.join("sandbox")
            } else {
                home.clone()
            },
        )
        .env(
            "USERPROFILE",
            if cfg!(windows) {
                home.clone()
            } else {
                f.0.join("sandbox")
            },
        )
        .env(MODE, "first,second,shared,timem-aboutme,timem_diagram");
    assert!(child.status().unwrap().success());
    #[cfg(windows)]
    {
        let account = home.to_str().unwrap().trim_start_matches(r"\\?\");
        child
            .env_remove("USERPROFILE")
            .env("HOMEDRIVE", &account[..2])
            .env("HOMEPATH", &account[2..]);
        assert!(child.status().unwrap().success());
    }
    fs::write(&installed, "untrusted change").unwrap();
    child
        .env("TIMEM_WORK_INSTRUCTION_HOME", f.0.join("sandbox"))
        .env(MODE, "isolated,timem-aboutme,timem_diagram");
    assert!(child.status().unwrap().success());
}

#[test]
fn timem_diagram_requires_the_selected_product_document_and_cannot_be_switched_off() {
    use agent_core::{readfile, skills::SkillLocations, AgentCore, CoreProfile};
    let f = Fixture::new();
    let cwd = f.0.join("home");
    f.write("home/.agents/skills/drawing", "timem_diagram");
    let store = SessionStore::new(f.0.join("mem"));
    let locations = SkillLocations::from(Some(cwd.clone())).with_builtin_skills();
    let defaults = store.default_skills(locations.clone());
    let catalog = defaults.catalog().unwrap();
    let builtin = catalog
        .directories
        .iter()
        .find(|d| d.scope == timem_ui_contract::skills::SkillScope::Builtin)
        .unwrap();
    let entry = &builtin.entries[0];
    assert_eq!(entry.name, "timem_diagram");
    assert!(entry.enabled);
    let local = catalog
        .directories
        .iter()
        .flat_map(|d| &d.entries)
        .find(|e| !e.path.starts_with("timem://"))
        .unwrap();
    assert!(!local.enabled);
    let lib = store.skill_library("drawing", locations.clone()).unwrap();
    lib.initialize().unwrap();
    assert!(!lib.catalog(&cwd).unwrap().follows_defaults);
    assert_eq!(enabled(&lib, &cwd), ["timem_diagram", "timem-aboutme"]);
    let mut core = AgentCore::new_with_interface_preferences(
        "{{MARKDOWN_DIAGRAM_GUIDANCE}}",
        CoreProfile {
            model: "test".into(),
        },
        f.0.join("mem"),
        agent_core::InterfacePreferences::markdown(),
    );
    core.change_prompt_cwd(cwd.display().to_string()).unwrap();
    let uri = "timem://skills/timem_diagram/SKILL.md";
    core.bind_skill_library(lib.clone());
    let tool_count = core.capability_tool_count();
    assert!(!core.render_prompt().contains(uri));
    core.bind_diagram_renderer("test");
    let prompt = core.render_prompt();
    assert_eq!(core.capability_tool_count(), tool_count);
    let guide = include_str!("../../../resources/capabilities/skills/timem_diagram/SKILL.md");
    let instructions = guide.split_once("\n---\n").unwrap().1.trim();
    assert!(prompt.contains(uri) && !prompt.contains(instructions));
    let (_, body) = lib.content(&cwd, &entry.id).unwrap();
    assert!(
        body.contains(instructions)
            && body.contains("timem-artifact")
            && body.contains("TIMEM_CLI")
    );
    // Out-of-session reads must not authorize a stale link from conversation history.
    for other in [
        uri.to_owned(),
        format!("{uri}/../SKILL.md"),
        format!("{uri}.old"),
    ] {
        assert!(!readfile::execute(&cwd, &serde_json::json!({"path":other})).contains(instructions));
    }
    for name in ["draw", "publish"] {
        assert!(!core.capability_contains_tool(name));
    }
    // The built-in is a product rule: it cannot be switched off at system
    // level, so the guide stays in the prompt and nothing is written.
    assert_eq!(
        defaults.toggle(&entry.id, false).unwrap_err(),
        "skill_builtin_managed"
    );
    assert_eq!(
        defaults.toggle(&entry.id, true).unwrap_err(),
        "skill_builtin_managed"
    );
    assert!(!store.root().join("default_skills.json").exists());
    core.bind_skill_library(store.skill_library("drawing", locations.clone()).unwrap());
    assert!(core.render_prompt().contains(uri));
    // A same-named local copy is shadowed by the always-on built-in and
    // cannot be switched on; an ordinary skill beside it keeps its switch.
    assert_eq!(
        lib.toggle(&cwd, &local.id, true).unwrap_err(),
        "skill_builtin_managed"
    );
    f.write("home/.agents/skills/notes", "notes");
    let lib = store.skill_library("drawing", locations.clone()).unwrap();
    let notes = lib
        .catalog(&cwd)
        .unwrap()
        .directories
        .into_iter()
        .flat_map(|d| d.entries)
        .find(|e| e.name == "notes")
        .unwrap();
    assert!(!notes.enabled);
    lib.toggle(&cwd, &notes.id, true).unwrap();
    core.bind_skill_library(lib);
    assert!(core.render_prompt().contains("Help with testing"));
    assert!(core.render_prompt().contains(uri));
}

#[test]
fn bundled_skills_are_always_on_and_ignore_every_saved_opt_out() {
    use agent_core::skills::SkillLocations;
    let f = Fixture::new();
    let store = SessionStore::new(f.0.join("mem"));
    let locations = SkillLocations::from(None).with_builtin_skills();
    let defaults = store.default_skills(locations.clone());
    let original = store.skill_library("original", locations.clone()).unwrap();
    let fresh = store.skill_library("fresh", locations.clone()).unwrap();
    original.initialize().unwrap();
    let rows = defaults.catalog().unwrap().directories.remove(0).entries;
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|r| r.enabled));
    assert_eq!(original.enabled_count(&f.0).unwrap(), 2);
    assert_eq!(fresh.enabled_count(&f.0).unwrap(), 2);
    let both = ["timem_diagram", "timem-aboutme"];
    // Per-Agent: neither built-in can be toggled, either way, by id.
    let old_agent_file = store
        .metadata_path_for_session("original")
        .with_file_name("skills.json");
    let mut legacy = serde_json::json!({"custom": [], "choices": {}});
    for row in &rows {
        legacy["choices"][&row.name] = serde_json::json!({"root":"timem://skills", "path":row.path,"id":row.id,"enabled":false});
        for enabled in [true, false] {
            assert_eq!(
                original.toggle(&f.0, &row.id, enabled).unwrap_err(),
                "skill_builtin_managed"
            );
        }
    }
    // A pre-rename Agent file that switched both built-ins off keeps them on.
    let legacy_text = legacy.to_string();
    fs::write(&old_agent_file, &legacy_text).unwrap();
    assert!(original.catalog(&f.0).unwrap().disabled.is_empty());
    assert_eq!(enabled(&original, &f.0), both);
    let file = store.root().join("default_skills.json");
    assert!(!file.exists());
    // A pre-upgrade empty system allowlist opted out of timem_diagram back
    // then; it is read but not honoured, and never rewritten.
    let empty_allowlist = r#"{"custom":[],"choices":{}}"#;
    fs::write(&file, empty_allowlist).unwrap();
    assert_eq!(enabled(&original, &f.0), both);
    assert_eq!(enabled(&fresh, &f.0), both);
    // The explicit format too: `builtin_off` naming either built-in, and a
    // reference choice with `enabled: false` under the former names.
    for off in [
        r#"{"custom":[],"choices":{},"builtin_off":["timem://skills/timem-aboutme/SKILL.md"]}"#,
        r#"{"custom":[],"choices":{},"builtin_off":["timem://skills/timem_diagram/SKILL.md","timem://skills/timem-aboutme/SKILL.md"]}"#,
    ] {
        fs::write(&file, off).unwrap();
        assert_eq!(enabled(&original, &f.0), both, "{off}");
        assert_eq!(enabled(&fresh, &f.0), both, "{off}");
        assert_eq!(fs::read_to_string(&file).unwrap(), off, "never rewritten");
    }
    fs::write(&file, empty_allowlist).unwrap();
    // System level: toggling a built-in is refused and writes nothing.
    let diagram = rows.iter().find(|r| r.name == "timem_diagram").unwrap();
    let aboutme = rows.iter().find(|r| r.name == "timem-aboutme").unwrap();
    for (id, enabled_flag) in [
        (&diagram.id, true),
        (&diagram.id, false),
        (&aboutme.id, false),
        (&aboutme.id, true),
    ] {
        assert_eq!(
            defaults.toggle(id, enabled_flag).unwrap_err(),
            "skill_builtin_managed"
        );
    }
    assert_eq!(fs::read_to_string(&file).unwrap(), empty_allowlist);
    assert_eq!(original.enabled_count(&f.0).unwrap(), 2);
    fresh.initialize().unwrap();
    assert_eq!(enabled(&fresh, &f.0), both);
    assert_eq!(fs::read_to_string(&old_agent_file).unwrap(), legacy_text);
    // A template carrying an opt-out is not a reason to skip applying the
    // rest of it; the built-ins come out on either side.
    let rev = defaults.catalog().unwrap().default_revision.unwrap();
    let report = store
        .apply_default_skills(locations.clone(), &rev, &[("original".into(), f.0.clone())])
        .unwrap();
    assert_eq!(report.unchanged, 1);
    assert_eq!(
        original
            .merge_into(&f.0, &fresh, &f.0, false)
            .unwrap()
            .choices_added,
        0
    );
    assert_eq!(fresh.enabled_count(&f.0).unwrap(), 2);
    // A damaged template is still refused wherever the template is read;
    // a per-Agent count no longer depends on it.
    fs::write(&file, b"invalid").unwrap();
    assert_eq!(defaults.catalog().unwrap_err(), "skill_settings_read");
    assert_eq!(
        defaults.toggle(&diagram.id, false).unwrap_err(),
        "skill_builtin_managed"
    );
    assert_eq!(original.enabled_count(&f.0).unwrap(), 2);
}

#[test]
fn apply_all_preserves_custom_and_same_name_local_choices() {
    let f = Fixture::new();
    let store = SessionStore::new(f.0.join("mem"));
    let home = f.0.join("home");
    let cwd = f.0.join("project");
    f.write("project/.agents/skills/local", "shared");
    f.write("project/extras/local", "extra");
    f.write("home/.agents/skills/user", "shared");
    f.write("home/.codex/skills/new", "added");
    let library = f.library("local");
    library.add_directory(&cwd, "extras").unwrap();
    let catalog = library.catalog(&cwd).unwrap();
    let project = &catalog.directories[0].entries[0];
    let custom = &catalog.directories.last().unwrap().entries[0];
    library.toggle(&cwd, &project.id, true).unwrap();
    library.toggle(&cwd, &custom.id, true).unwrap();
    let defaults = store.default_skills(Some(home.clone()));
    for dir in defaults.catalog().unwrap().directories {
        defaults.toggle(&dir.entries[0].id, true).unwrap();
    }
    let revision = defaults.catalog().unwrap().default_revision.unwrap();
    let apply = || {
        store
            .apply_default_skills(
                Some(home.clone()).into(),
                &revision,
                &[("local".into(), cwd.clone())],
            )
            .unwrap()
    };
    assert_eq!(apply().updated, 1);
    assert_eq!(enabled(&library, &cwd), ["shared", "added", "extra"]);
    assert!(library.catalog(&cwd).unwrap().directories[0].entries[0].enabled);
    library.toggle(&cwd, &project.id, false).unwrap();
    assert_eq!(apply().unchanged, 1);
    assert_eq!(enabled(&library, &cwd), ["added", "extra"]);
}

/// Public plugin trees (Claude Code cache/marketplaces) do not follow our
/// root-plus-one layout: `<marketplace>/<plugin>/<version>/SKILL.md`,
/// `<plugin>/skills/<skill>/SKILL.md`, `packages/<skill>/SKILL.md`, and a
/// flattened copy nested beside the real one. Discovery walks to a bounded
/// depth, takes the shallowest `SKILL.md` per folder, lists each skill once,
/// and never enables anything without an explicit choice.
#[test]
fn public_plugin_trees_are_walked_to_a_bounded_depth_and_listed_once() {
    use agent_core::skills::SkillLocations;
    let fixture = Fixture::new();
    let home = fixture.0.join("home");
    let plugins = home.join(".claude").join("plugins");
    let skill = |dir: &Path, name: &str| {
        fs::create_dir_all(dir).unwrap();
        fs::write(
            dir.join("SKILL.md"),
            format!("---\nname: {name}\ndescription: found by the plugin walk\n---\nbody"),
        )
        .unwrap();
    };
    // Flattened install: the version dir is the skill; a nested duplicate of
    // the same skill must not be listed a second time.
    skill(&plugins.join("cache/acme/feishu/1.0.0"), "feishu");
    skill(
        &plugins.join("cache/acme/feishu/1.0.0/feishu-all-operations"),
        "feishu-all-operations",
    );
    // Marketplace clone: plugin/skills/<skill>/.
    skill(
        &plugins.join("marketplaces/official/plugins/skill-creator/skills/skill-creator"),
        "skill-creator",
    );
    // Marketplace packages/<skill>/ and external_plugins/<name>/skills/<skill>/.
    skill(
        &plugins.join("marketplaces/acme/packages/agent-swarm"),
        "agent-swarm",
    );
    skill(
        &plugins.join("marketplaces/official/external_plugins/telegram/skills/telegram"),
        "telegram",
    );
    // Too deep and not a skill: ignored.
    skill(
        &plugins.join("marketplaces/official/plugins/deep/skills/a/b/c/d"),
        "too-deep",
    );
    fs::create_dir_all(plugins.join("marketplaces/official/plugins/deep/references")).unwrap();
    fs::write(
        plugins.join("marketplaces/official/plugins/deep/references/notes.md"),
        "not a skill",
    )
    .unwrap();
    // Codex ships its system skills one level below its own root.
    skill(
        &home.join(".codex/skills/.system/skill-creator"),
        "codex-skill-creator",
    );

    let locations = SkillLocations::from(Some(home.clone())).with_public_install_roots();
    let lib = SessionStore::new(fixture.0.join("mem")).default_skills(locations.clone());
    let catalog = lib.catalog().unwrap();
    let mut found: Vec<(String, String)> = catalog
        .directories
        .iter()
        .flat_map(|d| {
            d.entries
                .iter()
                .map(move |e| (e.name.clone(), d.path.clone()))
        })
        .collect();
    found.sort();
    let names: Vec<&str> = found.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(
        names,
        [
            "agent-swarm",
            "codex-skill-creator",
            "feishu",
            "skill-creator",
            "telegram"
        ],
        "{found:?}"
    );
    for (name, root) in &found {
        if name == "codex-skill-creator" {
            // Compare as paths: `join` keeps the literal `/` in the literal on
            // Windows while the scanned root uses `\`; `Path::eq` compares
            // components and is separator-agnostic.
            assert_eq!(Path::new(root.as_str()), home.join(".codex/skills/.system"));
            continue;
        }
        assert!(
            contains_components(root, &[".claude", "plugins"]),
            "{name}: {root}"
        );
        let path = catalog
            .directories
            .iter()
            .flat_map(|d| d.entries.iter())
            .find(|e| &e.name == name)
            .unwrap();
        assert!(!path.enabled, "discovery never enables: {name}");
    }
    // The grouped directory reports the walk's root, and the real body is
    // readable under the same id.
    let creator = catalog
        .directories
        .iter()
        .flat_map(|d| d.entries.iter())
        .find(|e| e.name == "skill-creator")
        .unwrap();
    let (_, document) = lib.content(&creator.id).unwrap();
    assert!(document.ends_with("\nbody"), "{document}");

    // An explicit sandbox home must not reach the account's plugin trees.
    let sandbox = SkillLocations::from(Some(home.clone()));
    let sandbox_catalog = SessionStore::new(fixture.0.join("mem"))
        .default_skills(sandbox)
        .catalog()
        .unwrap();
    assert!(
        sandbox_catalog
            .directories
            .iter()
            .flat_map(|d| d.entries.iter())
            .all(|e| e.name != "skill-creator"),
        "from(home) alone stays isolated"
    );
}

#[test]
fn timem_aboutme_requires_host_support_and_cannot_be_switched_off() {
    use agent_core::{skills::SkillLocations, AgentCore, CoreProfile};
    let f = Fixture::new();
    let store = SessionStore::new(f.0.join("mem"));
    let library = store
        .skill_library(
            "authoring",
            SkillLocations::from(None).with_builtin_skills(),
        )
        .unwrap();
    library.initialize().unwrap();
    let uri = "timem://skills/timem-aboutme/SKILL.md";
    let entry = library
        .catalog(&f.0)
        .unwrap()
        .directories
        .into_iter()
        .flat_map(|dir| dir.entries)
        .find(|entry| entry.path == uri)
        .unwrap();
    let mut core = AgentCore::new(
        "",
        CoreProfile {
            model: "test".into(),
        },
        &f.0,
    );
    core.bind_skill_library(library.clone());
    assert!(!core.capability_contains_tool("endpoint"));
    assert!(!core.render_prompt().contains(uri));
    core.enable_endpoint_authoring();
    assert!(core.capability_contains_tool("endpoint"));
    assert!(core.render_prompt().contains(uri));
    assert!(!core.render_prompt().contains("## 输入对象"));
    // The built-in cannot be switched off at system level; the prompt and
    // the tool stay exactly as they are.
    assert_eq!(
        store
            .default_skills(SkillLocations::from(None).with_builtin_skills())
            .toggle(&entry.id, false)
            .unwrap_err(),
        "skill_builtin_managed"
    );
    core.bind_skill_library(library);
    assert!(core.capability_contains_tool("endpoint"));
    assert!(core.render_prompt().contains(uri));
}

#[test]
fn a_legacy_allowlist_keeps_both_builtins_on_and_is_never_rewritten() {
    use agent_core::skills::SkillLocations;
    let f = Fixture::new();
    let store = SessionStore::new(f.0.join("mem"));
    let locations = SkillLocations::from(None).with_builtin_skills();
    let defaults = store.default_skills(locations.clone());
    let lib = store.skill_library("legacy", locations.clone()).unwrap();
    lib.initialize().unwrap();
    let file = store.root().join("default_skills.json");
    // A real pre-upgrade file: the user only ever added ordinary skills, so
    // the allowlist carries no built-in row at all. Back then its absence
    // switched timem_diagram off; that is not honoured any more.
    let root = f.0.join(".claude").join("skills");
    let path = root.join("codex-web-search").join("SKILL.md");
    let legacy = serde_json::json!({
        "custom": [],
        "choices": {"codex-web-search": {
            "root": root,
            "path": path,
            "id": "91cb5d79c91e49dc5c50329e5ab4645a67f5d3beb85b4b231a0bf1f1cde3017d",
            "enabled": true
        }}
    })
    .to_string();
    fs::write(&file, &legacy).unwrap();
    let both = ["timem_diagram", "timem-aboutme"];
    assert_eq!(enabled(&lib, &f.0), both);
    let fresh = store.skill_library("fresh", locations.clone()).unwrap();
    fresh.initialize().unwrap();
    assert_eq!(enabled(&fresh, &f.0), both);
    // Reading never rewrites a legacy file, and no toggle can convert it:
    // the built-ins are refused before any template read or write.
    assert_eq!(fs::read_to_string(&file).unwrap(), legacy);
    let rows = defaults.catalog().unwrap().directories.remove(0).entries;
    assert_eq!(rows.len(), 2);
    for row in &rows {
        for flag in [true, false] {
            assert_eq!(
                defaults.toggle(&row.id, flag).unwrap_err(),
                "skill_builtin_managed"
            );
        }
    }
    assert_eq!(fs::read_to_string(&file).unwrap(), legacy);
    // The ordinary choice in that file is untouched throughout.
    let saved: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(saved["choices"]["codex-web-search"]["enabled"], true);
    assert!(saved.get("builtin_off").is_none());
    assert_eq!(enabled(&lib, &f.0), both);
}

#[test]
fn a_file_that_already_carries_builtin_off_keeps_the_builtins_on_and_is_never_rewritten() {
    use agent_core::skills::SkillLocations;
    let f = Fixture::new();
    let store = SessionStore::new(f.0.join("mem"));
    let locations = SkillLocations::from(None).with_builtin_skills();
    let lib = store.skill_library("explicit", locations.clone()).unwrap();
    lib.initialize().unwrap();
    let file = store.root().join("default_skills.json");
    // The explicit opt-out format from earlier releases: either built-in, or
    // both, listed as off. Read, ignored, never rewritten.
    let both = ["timem_diagram", "timem-aboutme"];
    for explicit in [
        r#"{"custom":[],"choices":{},"builtin_off":["timem://skills/timem-aboutme/SKILL.md"]}"#,
        r#"{"custom":[],"choices":{},"builtin_off":["timem://skills/timem_diagram/SKILL.md"]}"#,
        r#"{"custom":[],"choices":{},"builtin_off":["timem://skills/timem_diagram/SKILL.md","timem://skills/timem-aboutme/SKILL.md"]}"#,
    ] {
        fs::write(&file, explicit).unwrap();
        assert_eq!(enabled(&lib, &f.0), both, "{explicit}");
        assert_eq!(fs::read_to_string(&file).unwrap(), explicit);
    }
}

#[test]
fn a_saved_selection_of_the_former_make_ep_uri_keeps_the_renamed_guide() {
    use agent_core::{skills::SkillLocations, AgentCore, CoreProfile};
    let f = Fixture::new();
    let store = SessionStore::new(f.0.join("mem"));
    let locations = || SkillLocations::from(None).with_builtin_skills();
    let library = store.skill_library("renamed", locations()).unwrap();
    library.initialize().unwrap();
    let legacy = "timem://skills/make-ep/SKILL.md";
    let current = "timem://skills/timem-aboutme/SKILL.md";
    let entry = library
        .catalog(&f.0)
        .unwrap()
        .directories
        .into_iter()
        .flat_map(|dir| dir.entries)
        .find(|entry| entry.path == current)
        .unwrap();
    assert_eq!(entry.name, "timem-aboutme");
    let file = store.root().join("default_skills.json");
    let choices = library.catalog(&f.0).unwrap().directories.remove(0).entries.into_iter().map(|row| {
        (row.name, serde_json::json!({"root":"timem://skills","path":row.path,"id":row.id,"enabled":true}))
    }).collect::<serde_json::Map<_,_>>();
    fs::write(
        &file,
        serde_json::json!({"custom":[],"choices":choices}).to_string(),
    )
    .unwrap();
    // The make-ep release keyed the guide by `self-modify` already, so a row
    // saved under the make-ep URI carries the same former id as a self-modify row.
    let former_id = agent_core::skills::former_timem_aboutme_id();
    let saved = fs::read_to_string(&file).unwrap();
    let renamed = saved
        .replace("\"timem-aboutme\":", "\"make-ep\":")
        .replace(current, legacy)
        .replace(entry.id.as_str(), &former_id);
    assert_ne!(
        saved, renamed,
        "the saved choice must pin the former name, URI and id"
    );
    fs::write(&file, &renamed).unwrap();
    let reopened = store.skill_library("renamed", locations()).unwrap();
    let catalog = reopened.catalog(&f.0).unwrap();
    assert!(
        catalog.inactive.is_empty(),
        "a make-ep alias is not inactive: {:?}",
        catalog.inactive
    );
    let guide = catalog
        .directories
        .iter()
        .flat_map(|dir| dir.entries.iter())
        .find(|e| e.path == current)
        .unwrap();
    assert_eq!(guide.name, "timem-aboutme");
    assert!(guide.enabled, "the make-ep alias keeps the guide on");
    let mut core = AgentCore::new(
        "",
        CoreProfile {
            model: "test".into(),
        },
        &f.0,
    );
    core.bind_skill_library(reopened);
    core.enable_endpoint_authoring();
    assert!(
        core.capability_contains_tool("endpoint"),
        "the saved selection still offers the endpoint tool"
    );
    // The resident index points at the current URI; both URIs resolve to the
    // same bundled document, so a model reading the old path still gets it.
    assert!(
        core.render_prompt().contains(current),
        "the resident index names the current URI"
    );
}

#[test]
fn a_saved_selection_under_the_former_self_modify_name_keeps_the_renamed_guide() {
    use agent_core::{skills::SkillLocations, AgentCore, CoreProfile};
    let f = Fixture::new();
    let store = SessionStore::new(f.0.join("mem"));
    let locations = || SkillLocations::from(None).with_builtin_skills();
    let library = store.skill_library("former_name", locations()).unwrap();
    library.initialize().unwrap();
    let legacy = "timem://skills/self-modify/SKILL.md";
    let current = "timem://skills/timem-aboutme/SKILL.md";
    let entry = library
        .catalog(&f.0)
        .unwrap()
        .directories
        .into_iter()
        .flat_map(|dir| dir.entries)
        .find(|entry| entry.path == current)
        .unwrap();
    let file = store.root().join("default_skills.json");
    let choices = library.catalog(&f.0).unwrap().directories.remove(0).entries.into_iter().map(|row| {
        (row.name, serde_json::json!({"root":"timem://skills","path":row.path,"id":row.id,"enabled":true}))
    }).collect::<serde_json::Map<_,_>>();
    fs::write(
        &file,
        serde_json::json!({"custom":[],"choices":choices}).to_string(),
    )
    .unwrap();
    // A release before the rename keyed this guide by the `self-modify` URI,
    // so every row it legitimately enabled carries the former id.
    let former_id = agent_core::skills::former_timem_aboutme_id();
    assert_ne!(
        former_id, entry.id,
        "the former id must differ from the current one"
    );
    let saved = fs::read_to_string(&file).unwrap();
    let pre_rename = saved
        .replace("\"timem-aboutme\":", "\"self-modify\":")
        .replace(current, legacy)
        .replace(entry.id.as_str(), &former_id);
    assert_ne!(
        saved, pre_rename,
        "the saved choice must pin the former name, URI and id"
    );

    // A real older user kept the guide on: the former name and id re-key and
    // re-pin to the current entry, and the guide stays on.
    fs::write(&file, &pre_rename).unwrap();
    let reopened = store.skill_library("former_name", locations()).unwrap();
    let catalog = reopened.catalog(&f.0).unwrap();
    assert!(
        catalog.inactive.is_empty(),
        "a pre-rename selection is not inactive: {:?}",
        catalog.inactive
    );
    let guide = catalog
        .directories
        .iter()
        .flat_map(|dir| dir.entries.iter())
        .find(|e| e.path == current)
        .unwrap();
    assert_eq!(guide.name, "timem-aboutme");
    assert!(
        guide.enabled,
        "the former-name selection must keep the guide on"
    );

    // An id no release ever reviewed was never an enabled guide. Renaming must
    // not promote it: the row stays under its former name and is not rewritten,
    // so the guide follows the system default instead of the row turning it on.
    let unreviewed = pre_rename.replace(&former_id, &"0".repeat(former_id.len()));
    fs::write(&file, &unreviewed).unwrap();
    let reopened = store.skill_library("former_name", locations()).unwrap();
    let catalog = reopened.catalog(&f.0).unwrap();
    let guide = catalog
        .directories
        .iter()
        .flat_map(|dir| dir.entries.iter())
        .find(|e| e.path == current)
        .unwrap();
    assert!(
        guide.enabled,
        "the legacy guide follows the enabled product default"
    );
    // The stale row stays unreviewed and the file is not rewritten. The
    // guide is on by product rule, not because of the stale row: an explicit
    // opt-out beside it is ignored the same way, and the row is untouched.
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        unreviewed,
        "reading never rewrites the saved setting"
    );
    let opted_out = serde_json::json!({
        "custom": [],
        "choices": { "self-modify": { "root": "timem://skills", "path": "timem://skills/self-modify/SKILL.md", "id": "0".repeat(former_id.len()), "enabled": true } },
        "builtin_off": ["timem://skills/timem-aboutme/SKILL.md"],
    });
    fs::write(&file, opted_out.to_string()).unwrap();
    let reopened = store.skill_library("former_name", locations()).unwrap();
    let catalog = reopened.catalog(&f.0).unwrap();
    let guide = catalog
        .directories
        .iter()
        .flat_map(|dir| dir.entries.iter())
        .find(|e| e.path == current)
        .unwrap();
    assert!(guide.enabled, "always on: {:?}", guide);
    // The product's own entry is used; the stale row is not adopted as an id.
    assert_ne!(guide.id, "0".repeat(former_id.len()));
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        opted_out.to_string(),
        "the stale row is neither rewritten nor dropped"
    );

    // Restore the reviewed pre-rename selection for the Core check below.
    fs::write(&file, &pre_rename).unwrap();
    let reopened = store.skill_library("former_name", locations()).unwrap();
    let catalog = reopened.catalog(&f.0).unwrap();
    assert!(
        catalog.inactive.is_empty(),
        "a pre-rename selection is not inactive: {:?}",
        catalog.inactive
    );
    let guide = catalog
        .directories
        .iter()
        .flat_map(|dir| dir.entries.iter())
        .find(|e| e.path == current)
        .unwrap();
    assert!(guide.enabled);
    let mut core = AgentCore::new(
        "",
        CoreProfile {
            model: "test".into(),
        },
        &f.0,
    );
    core.bind_skill_library(reopened);
    core.enable_endpoint_authoring();
    assert!(
        core.capability_contains_tool("endpoint"),
        "the former-name selection still offers the endpoint tool"
    );
}

#[test]
fn an_external_skill_merely_named_like_the_former_guide_keeps_its_own_selection() {
    let f = Fixture::new();
    // A user skill whose front matter happens to carry the guide's former name.
    f.write("home/.agents/skills/old-name", "self-modify");
    let cwd = f.0.join("project");
    let library = f.library("same_name");
    let catalog = library.catalog(&cwd).unwrap();
    let external = catalog
        .directories
        .iter()
        .flat_map(|dir| dir.entries.iter())
        .find(|e| {
            e.name == "self-modify" && ends_with_components(&e.path, &["old-name", "SKILL.md"])
        })
        .expect("the user skill is listed")
        .clone();
    library.toggle(&cwd, &external.id, true).unwrap();
    drop(library);
    let reopened = f.library("same_name");
    let catalog = reopened.catalog(&cwd).unwrap();
    assert!(catalog.inactive.is_empty(), "{:?}", catalog.inactive);
    let still = catalog
        .directories
        .iter()
        .flat_map(|dir| dir.entries.iter())
        .find(|e| e.id == external.id)
        .expect("the user skill stays listed");
    assert!(
        still.enabled,
        "an external same-name skill must keep its own selection"
    );
}

/// The Agent's own view (`timem self skills`) never lists a builtin: the
/// Builtin directory is removed while ordinary entries keep their effective
/// state, and toggling still refuses builtin ids through the library.
#[test]
fn self_catalog_hides_builtin_directories_but_keeps_ordinary_state() {
    use agent_core::skills::SkillLocations;
    use timem_ui_contract::skills::SkillScope;
    let f = Fixture::new();
    let cwd = f.0.join("project");
    f.write("project/.agents/skills/ordinary", "ordinary");
    let store = SessionStore::new(f.0.join("mem"));
    let locations = SkillLocations::from(Some(f.0.join("home"))).with_builtin_skills();
    let lib = store.skill_library("self", locations).unwrap();
    lib.initialize().unwrap();

    let full = lib.catalog(&cwd).unwrap();
    let builtin: Vec<(String, String)> = full
        .directories
        .iter()
        .filter(|d| d.scope == SkillScope::Builtin)
        .flat_map(|d| d.entries.iter().map(|e| (e.id.clone(), e.name.clone())))
        .collect();
    assert!(!builtin.is_empty(), "fixture must expose builtin skills");
    let builtin_dirs = full
        .directories
        .iter()
        .filter(|d| d.scope == SkillScope::Builtin)
        .count();
    let ordinary_id = full
        .directories
        .iter()
        .flat_map(|d| d.entries.iter())
        .find(|e| e.name == "ordinary")
        .map(|e| e.id.clone())
        .expect("ordinary skill discovered from the project cwd");

    let self_view = lib.self_catalog(&cwd).unwrap();
    assert!(
        self_view
            .directories
            .iter()
            .all(|d| d.scope != SkillScope::Builtin),
        "no builtin directory in the self view"
    );
    assert_eq!(
        self_view.directories.len() + builtin_dirs,
        full.directories.len()
    );
    let listed: Vec<String> = self_view
        .directories
        .iter()
        .flat_map(|d| d.entries.iter().map(|e| e.name.clone()))
        .collect();
    assert!(builtin.iter().all(|(_, name)| !listed.contains(name)));
    assert!(listed.contains(&"ordinary".to_string()));
    assert!(self_view.default_revision.is_none());
    // Builtins never leak through the inactive/disabled lists either.
    assert!(self_view.inactive.is_empty() && self_view.disabled.is_empty());

    // Ordinary toggle through the library is reflected by the next self view.
    assert!(!self_view
        .directories
        .iter()
        .flat_map(|d| d.entries.iter())
        .any(|e| e.id == ordinary_id && e.enabled));
    lib.toggle(&cwd, &ordinary_id, true).unwrap();
    let after = lib.self_catalog(&cwd).unwrap();
    assert!(after
        .directories
        .iter()
        .flat_map(|d| d.entries.iter())
        .any(|e| e.id == ordinary_id && e.enabled));
    // A builtin id never becomes toggleable from the self path.
    for (id, _) in &builtin {
        assert_eq!(
            lib.toggle(&cwd, id, false).unwrap_err(),
            "skill_builtin_managed"
        );
    }
    // Among ordinary Skills only `ordinary` is on; builtins keep their own
    // system-managed state and stay outside this view.
    let ordinary_on: Vec<String> = lib
        .self_catalog(&cwd)
        .unwrap()
        .directories
        .into_iter()
        .flat_map(|d| d.entries)
        .filter(|e| e.enabled)
        .map(|e| e.name)
        .collect();
    assert_eq!(ordinary_on, ["ordinary"]);
}

/// The `timem-aboutme` row lists its on-demand guides: one line per guide
/// with what it is for and its path. Listing is data for the model to choose
/// from; it enables nothing, and an unrelated skill never carries a guide.
#[test]
fn the_aboutme_index_lists_every_on_demand_guide_under_its_skill_row() {
    use agent_core::{skills::SkillLocations, AgentCore, CoreProfile};
    let f = Fixture::new();
    let store = SessionStore::new(f.0.join("mem"));
    let library = store
        .skill_library("guides", SkillLocations::from(None).with_builtin_skills())
        .unwrap();
    library.initialize().unwrap();
    let mut core = AgentCore::new(
        "",
        CoreProfile {
            model: "test".into(),
        },
        &f.0,
    );
    core.enable_endpoint_authoring();
    core.bind_skill_library(library);
    let prompt = core.render_prompt();
    let skills_at = prompt
        .find("RESIDENT DELTA: skills\n")
        .expect("skills slot");
    let skills = &prompt[skills_at..];
    // (guide URI, the occasion its row must name) — the roster of occasions
    // is data the model matches against intent, not a route.
    let guides = [
        (
            "timem://skills/timem-aboutme/guides/endpoint-authoring.md",
            "shared model endpoint",
        ),
        (
            "timem://skills/timem-aboutme/guides/endpoint-switching.md",
            "switching the current Agent's endpoint",
        ),
        (
            "timem://skills/timem-aboutme/guides/feishu-connection.md",
            "connecting Feishu",
        ),
        (
            "timem://skills/timem-aboutme/guides/external-reception.md",
            "external reception",
        ),
        (
            "timem://skills/timem-aboutme/guides/local-proxy-workflow.md",
            "one-off local proxy workflow",
        ),
    ];
    for (guide, occasion) in guides {
        let row = skills
            .lines()
            .find(|line| line.contains(guide))
            .unwrap_or_else(|| panic!("guide row missing: {guide}\n{skills}"));
        assert!(
            row.contains("\"timem-aboutme guide\"") && row.contains(occasion),
            "{row}"
        );
    }
    // The skill lists exactly the five supported guide rows.
    let guide_rows = skills
        .lines()
        .filter(|line| line.contains("timem-aboutme/guides/"))
        .count();
    assert_eq!(guide_rows, guides.len(), "{skills}");
    assert!(
        !skills.contains("timem_diagram/guides/"),
        "another skill never lists a guide: {skills}"
    );
}

// --- Deliberate refresh (re-authorization) and opt-in stale share repair ---

/// `(kind, current_id)` of the typed inactive detail for `name`.
fn inactive_detail(
    lib: &SkillLibrary,
    cwd: &Path,
    name: &str,
) -> Option<(&'static str, Option<String>)> {
    lib.catalog(cwd)
        .unwrap()
        .inactive_details
        .unwrap_or_default()
        .into_iter()
        .find(|d| d.name == name)
        .map(|d| match d.status {
            timem_ui_contract::skills::SkillInactiveStatus::Changed { current_id } => {
                ("changed", Some(current_id))
            }
            timem_ui_contract::skills::SkillInactiveStatus::Invalid => ("invalid", None),
            timem_ui_contract::skills::SkillInactiveStatus::Unavailable => ("unavailable", None),
        })
}

/// The saved choice as persisted: `(id, enabled, resolved)`.
fn read_choice(store: &SessionStore, id: &str, name: &str) -> (String, bool, Option<PathBuf>) {
    let text =
        fs::read_to_string(store.root().join("sessions").join(id).join("skills.json")).unwrap();
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    let c = &v["choices"][name];
    (
        c["id"].as_str().unwrap().to_owned(),
        c["enabled"].as_bool().unwrap(),
        c.get("resolved")
            .and_then(|r| r.as_str())
            .map(PathBuf::from),
    )
}

fn write_choices_without_provenance(store: &SessionStore, id: &str, names: &[&str]) {
    let file = store.root().join("sessions").join(id).join("skills.json");
    let mut v: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    for name in names {
        v["choices"][name]
            .as_object_mut()
            .unwrap()
            .remove("resolved");
    }
    fs::write(file, serde_json::to_vec(&v).unwrap()).unwrap();
}

/// A library whose Host bundles the built-ins: the Agent panel badge and
/// the "always on" rows come from the effective view, so `refresh` must hand
/// back exactly the catalog an ordinary `catalog` scan shows.
fn bundled_library(f: &Fixture, id: &str) -> (SkillLibrary, PathBuf) {
    use agent_core::skills::SkillLocations;
    let locations = SkillLocations::from(None).with_builtin_skills();
    let store = f.store();
    let library = store.skill_library(id, locations).unwrap();
    let file = store
        .metadata_path_for_session(id)
        .with_file_name("skills.json");
    (library, file)
}

fn builtin_rows(catalog: &timem_ui_contract::skills::SkillCatalog) -> Vec<(String, bool)> {
    use timem_ui_contract::skills::SkillScope;
    catalog
        .directories
        .iter()
        .filter(|d| d.scope == SkillScope::Builtin)
        .flat_map(|d| d.entries.iter())
        .map(|e| (e.name.clone(), e.enabled))
        .collect()
}

#[test]
fn refresh_no_op_with_builtins_returns_the_effective_catalog_and_writes_nothing() {
    let f = Fixture::new();
    let cwd = f.0.join("proj");
    f.write("proj/.agents/skills/demo", "demo");
    let (lib, file) = bundled_library(&f, "a");
    let ordinary = lib.catalog(&cwd).unwrap();
    let demo = ordinary
        .directories
        .iter()
        .flat_map(|d| d.entries.iter())
        .find(|e| e.name == "demo")
        .unwrap()
        .id
        .clone();
    lib.toggle(&cwd, &demo, true).unwrap();
    let before = fs::read(&file).unwrap();

    // Nothing changed on disk: a no-op refresh is read-only and its catalog
    // is the effective one — built-ins stay on exactly as `catalog` shows.
    let (refreshed, recovered) = lib.refresh(&cwd).unwrap();
    assert!(recovered.is_empty(), "nothing to recover");
    assert_eq!(
        fs::read(&file).unwrap(),
        before,
        "a no-op refresh writes nothing"
    );
    let builtins = builtin_rows(&refreshed);
    assert_eq!(builtins.len(), 2, "both built-ins are listed");
    assert!(
        builtins.iter().all(|(_, enabled)| *enabled),
        "built-ins stay on"
    );
    let ordinary_after = lib.catalog(&cwd).unwrap();
    assert_eq!(
        serde_json::to_value(&refreshed).unwrap(),
        serde_json::to_value(&ordinary_after).unwrap(),
        "a no-op refresh returns exactly the ordinary effective catalog"
    );
}

#[test]
fn refresh_recover_with_builtins_keeps_the_effective_view_and_writes_only_user_choices() {
    let f = Fixture::new();
    let cwd = f.0.join("proj");
    let demo_file = f.write("proj/.agents/skills/demo", "demo");
    let (lib, file) = bundled_library(&f, "a");
    let v1 = lib
        .catalog(&cwd)
        .unwrap()
        .directories
        .into_iter()
        .flat_map(|d| d.entries)
        .find(|e| e.name == "demo")
        .unwrap()
        .id;
    lib.toggle(&cwd, &v1, true).unwrap();
    fs::write(
        &demo_file,
        "---\nname: 'demo'\ndescription: 'v2'\n---\nDemo v2\n",
    )
    .unwrap();
    let stale = lib.catalog(&cwd).unwrap();
    assert_eq!(stale.inactive, vec!["demo".to_string()]);

    let (refreshed, recovered) = lib.refresh(&cwd).unwrap();
    assert_eq!(recovered, vec!["demo".to_string()]);
    let builtins = builtin_rows(&refreshed);
    assert_eq!(builtins.len(), 2);
    assert!(builtins.iter().all(|(_, enabled)| *enabled));
    assert!(refreshed.inactive.is_empty());
    let ordinary_after = lib.catalog(&cwd).unwrap();
    assert_eq!(
        serde_json::to_value(&refreshed).unwrap(),
        serde_json::to_value(&ordinary_after).unwrap(),
        "a recovering refresh returns exactly the ordinary effective catalog"
    );
    // Only the recovered independent choice reached the file; the built-ins
    // are applied at read time and are never written as choices.
    let saved: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    let choices = saved["choices"].as_object().unwrap();
    assert_eq!(
        choices.len(),
        1,
        "only the user choice is persisted: {saved}"
    );
    assert_eq!(
        choices["demo"]["id"],
        current_demo_id(&lib, &cwd),
        "pinned to the current version"
    );
    assert!(choices.values().all(|c| c["root"] != "timem://skills"));
}

/// A library with the given public locations over this fixture's store.
fn library_at(
    f: &Fixture,
    id: &str,
    locations: agent_core::skills::SkillLocations,
) -> (SkillLibrary, PathBuf) {
    let store = f.store();
    let library = store.skill_library(id, locations).unwrap();
    let file = store
        .metadata_path_for_session(id)
        .with_file_name("skills.json");
    (library, file)
}

/// The historical, supported upgrade path: an Agent whose Host bundled no
/// Skills recorded an ordinary `timem-aboutme` exact-ID choice on, then off
/// (both legal then). The same store is reopened with bundled Skills on (the
/// former system-off → always-on upgrade): the built-in shadows that name,
/// the explicit `false` row stays on disk as the per-Agent loader keeps it.
/// `recover_an_unrelated_ordinary_skill_writing_only_its_pin` recovers an
/// independent Skill and must change nothing else in the file.
fn historical_off_choice_named_like_a_builtin(
    f: &Fixture,
) -> (SkillLibrary, PathBuf, PathBuf, PathBuf) {
    use agent_core::skills::SkillLocations;
    let cwd = f.0.join("proj");
    let demo_file = f.write("proj/.agents/skills/demo", "demo");
    // A real custom root with an ordinary file that happens to carry a
    // built-in's name.
    let custom = f.0.join("custom-roots");
    let shadow_dir = custom.join("timem-aboutme");
    fs::create_dir_all(&shadow_dir).unwrap();
    fs::write(
        shadow_dir.join("SKILL.md"),
        "---\nname: 'timem-aboutme'\ndescription: 'local copy'\n---\nLocal\n",
    )
    .unwrap();
    // Before the upgrade: no bundled Skills, so the name is an ordinary Skill.
    let (before, _) = library_at(f, "a", SkillLocations::from(Some(f.0.join("home"))));
    before
        .add_directory(&cwd, custom.to_str().unwrap())
        .unwrap();
    let aboutme = before
        .catalog(&cwd)
        .unwrap()
        .directories
        .into_iter()
        .flat_map(|d| d.entries)
        .find(|e| e.name == "timem-aboutme")
        .unwrap();
    before.toggle(&cwd, &aboutme.id, true).unwrap();
    before.toggle(&cwd, &aboutme.id, false).unwrap();
    // After the upgrade: bundled Skills on.
    let (after, file) = library_at(
        f,
        "a",
        SkillLocations::from(Some(f.0.join("home"))).with_builtin_skills(),
    );
    let catalog = after.catalog(&cwd).unwrap();
    // Exactly one row is enabled for that name and it is the built-in; the
    // ordinary same-named row may be discovered but is never the selection.
    let enabled: Vec<_> = catalog
        .directories
        .iter()
        .filter(|d| {
            d.entries
                .iter()
                .any(|e| e.name == "timem-aboutme" && e.enabled)
        })
        .collect();
    assert_eq!(enabled.len(), 1);
    assert_eq!(
        enabled[0].path, "timem://skills",
        "the enabled row is the built-in"
    );
    let v1 = current_demo_id(&after, &cwd);
    after.toggle(&cwd, &v1, true).unwrap();
    (after, file, demo_file, custom)
}

#[test]
fn recover_an_unrelated_ordinary_skill_writing_only_its_pin() {
    use agent_core::skills::SkillLocations;
    let f = Fixture::new();
    let cwd = f.0.join("proj");
    let (lib, file, demo_file, custom) = historical_off_choice_named_like_a_builtin(&f);
    let before_bytes = fs::read(&file).unwrap();
    let before: serde_json::Value = serde_json::from_slice(&before_bytes).unwrap();
    // The supported read path really carries the collision.
    assert_eq!(before["choices"]["timem-aboutme"]["enabled"], false);
    assert_eq!(
        before["custom"].as_array().unwrap(),
        &[serde_json::json!(custom.to_string_lossy())]
    );
    // Ordinary path: no-op refresh writes nothing (bytes identical).
    let (no_op, recovered) = lib.refresh(&cwd).unwrap();
    assert!(recovered.is_empty());
    assert_eq!(
        fs::read(&file).unwrap(),
        before_bytes,
        "no-op writes nothing"
    );
    assert_eq!(
        serde_json::to_value(&no_op).unwrap(),
        serde_json::to_value(lib.catalog(&cwd).unwrap()).unwrap()
    );

    // Recover the independent ordinary Skill.
    fs::write(
        &demo_file,
        "---\nname: 'demo'\ndescription: 'v2'\n---\nDemo v2\n",
    )
    .unwrap();
    assert_eq!(
        lib.catalog(&cwd).unwrap().inactive,
        vec!["demo".to_string()]
    );
    let (refreshed, recovered) = lib.refresh(&cwd).unwrap();
    assert_eq!(recovered, vec!["demo".to_string()]);
    assert!(refreshed.inactive.is_empty());
    assert_eq!(
        serde_json::to_value(&refreshed).unwrap(),
        serde_json::to_value(lib.catalog(&cwd).unwrap()).unwrap(),
        "the reply is the effective catalog"
    );

    // Full parsed settings: only demo's reviewed pin (id + provenance) changed.
    let after: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    let mut expected = before.clone();
    expected["choices"]["demo"]["id"] = serde_json::json!(current_demo_id(&lib, &cwd));
    expected["choices"]["demo"]["resolved"] =
        serde_json::json!(demo_file.canonicalize().unwrap().to_string_lossy());
    assert_eq!(after, expected, "only the recovered ordinary entry changed");
    assert_eq!(
        after["choices"]["timem-aboutme"], before["choices"]["timem-aboutme"],
        "the shadowed explicit-off row survives byte-for-byte"
    );
    assert_eq!(
        after["custom"], before["custom"],
        "the custom root survives"
    );
    assert!(
        after["choices"]
            .as_object()
            .unwrap()
            .values()
            .all(|c| c["root"] != "timem://skills"),
        "no built-in row is written"
    );
    // Idempotent: a second refresh is a no-op with the same bytes.
    let again = fs::read(&file).unwrap();
    assert!(lib.refresh(&cwd).unwrap().1.is_empty());
    assert_eq!(fs::read(&file).unwrap(), again);
    // Same-name collision is still refused on the enable side (unchanged rule).
    let shadow = lib
        .catalog(&cwd)
        .unwrap()
        .directories
        .into_iter()
        .flat_map(|d| d.entries)
        .find(|e| e.name == "timem-aboutme")
        .unwrap();
    assert_eq!(
        lib.toggle(&cwd, &shadow.id, true).unwrap_err(),
        "skill_builtin_managed"
    );
    let _ = SkillLocations::from(None);
}

fn current_demo_id(lib: &SkillLibrary, cwd: &Path) -> String {
    lib.catalog(cwd)
        .unwrap()
        .directories
        .into_iter()
        .flat_map(|d| d.entries)
        .find(|e| e.name == "demo")
        .unwrap()
        .id
}

#[test]
fn refresh_recovers_a_proven_same_source_and_keeps_everything_else() {
    let f = Fixture::new();
    let cwd = f.0.join("proj");
    let file = f.write("proj/.agents/skills/demo", "demo");
    let off_file = f.write("proj/.agents/skills/off", "off");
    let lib = f.library("a");
    let locate = |name: &str| {
        lib.catalog(&cwd)
            .unwrap()
            .directories
            .into_iter()
            .flat_map(|d| d.entries)
            .find(|e| e.name == name)
            .unwrap()
    };
    let v1 = locate("demo").id;
    lib.toggle(&cwd, &v1, true).unwrap();
    let off_v1 = locate("off").id;
    lib.toggle(&cwd, &off_v1, true).unwrap();
    lib.toggle(&cwd, &off_v1, false).unwrap();
    let (off_id_before, _, off_resolved) = read_choice(&f.store(), "a", "off");
    assert!(
        !off_id_before.is_empty() && off_resolved.is_none(),
        "an explicit off keeps no provenance"
    );

    // Valid edit: a new choice carries provenance, so the same physical file
    // changed under it and a deliberate refresh re-pins it.
    let (v1_saved, _, provenance) = read_choice(&f.store(), "a", "demo");
    assert_eq!(v1_saved, v1);
    let provenance = provenance.expect("new choice records provenance");
    assert!(provenance.is_file());
    fs::write(
        &file,
        "---\nname: 'demo'\ndescription: 'v2'\n---\nReviewed second version\n",
    )
    .unwrap();
    let catalog = lib.catalog(&cwd).unwrap();
    assert_eq!(catalog.inactive, vec!["demo".to_string()]);
    let (kind, current_id) = inactive_detail(&lib, &cwd, "demo").unwrap();
    assert_eq!(kind, "changed");
    let current_id = current_id.unwrap();
    assert_ne!(current_id, v1);
    assert_eq!(
        read_choice(&f.store(), "a", "demo").0,
        v1,
        "a scan never rewrites the saved choice"
    );

    // Refresh is the only thing that writes; it reports what it recovered and
    // returns the authoritative post-save catalog.
    let (after, recovered) = lib.refresh(&cwd).unwrap();
    assert_eq!(recovered, vec!["demo".to_string()]);
    assert!(after.inactive.is_empty() && after.inactive_details.is_none());
    assert_eq!(enabled(&lib, &cwd), vec!["demo".to_string()]);
    let (v2_saved, enabled_flag, provenance_now) = read_choice(&f.store(), "a", "demo");
    assert!(enabled_flag && v2_saved == current_id && v2_saved != v1);
    assert_eq!(
        provenance_now.as_deref(),
        Some(provenance.as_path()),
        "same physical file"
    );
    assert_eq!(
        read_choice(&f.store(), "a", "off"),
        (off_id_before, false, None),
        "an explicit off is untouched by refresh"
    );

    // Unchanged + repeated refresh: nothing written, nothing recovered.
    let before = fs::read(f.store().root().join("sessions/a/skills.json")).unwrap();
    let (_, again) = lib.refresh(&cwd).unwrap();
    assert!(again.is_empty());
    assert_eq!(
        fs::read(f.store().root().join("sessions/a/skills.json")).unwrap(),
        before,
        "an empty refresh does not rewrite the file"
    );

    // Malformed after that: typed Invalid, no recovery, prior choice unchanged.
    fs::write(
        &file,
        "---\nname: 'demo'\ndescription: >-\nunindented continuation\n---\nx\n",
    )
    .unwrap();
    let catalog = lib.catalog(&cwd).unwrap();
    assert_eq!(catalog.inactive, vec!["demo".to_string()]);
    assert!(
        catalog
            .directories
            .iter()
            .flat_map(|d| &d.entries)
            .all(|e| e.name != "demo"),
        "still elided from All"
    );
    assert_eq!(
        catalog.directories.iter().map(|d| d.skipped).sum::<usize>(),
        1
    );
    assert_eq!(inactive_detail(&lib, &cwd, "demo").unwrap().0, "invalid");
    let (_, none) = lib.refresh(&cwd).unwrap();
    assert!(none.is_empty());
    assert_eq!(
        read_choice(&f.store(), "a", "demo").0,
        v2_saved,
        "invalid bytes do not move the saved id"
    );
    let id_for_stale = v2_saved.clone();
    assert_eq!(lib.content(&cwd, &id_for_stale).unwrap_err(), "skill_stale");
    assert_eq!(
        lib.toggle(&cwd, &id_for_stale, true).unwrap_err(),
        "skill_stale"
    );

    // Fixed again: refresh recovers once more under the same provenance.
    fs::write(
        &file,
        "---\nname: 'demo'\ndescription: 'v3'\n---\nReviewed third version\n",
    )
    .unwrap();
    let (_, recovered) = lib.refresh(&cwd).unwrap();
    assert_eq!(recovered, vec!["demo".to_string()]);
    assert_eq!(enabled(&lib, &cwd), vec!["demo".to_string()]);

    // Missing: Unavailable, no Reload claim, prior choice kept.
    fs::remove_file(&off_file).unwrap();
    let detail = inactive_detail(&lib, &cwd, "off");
    assert!(
        detail.is_none(),
        "an explicit off is not listed as inactive"
    );
    let demo_file = f.0.join("proj/.agents/skills/demo/SKILL.md");
    fs::remove_file(&demo_file).unwrap();
    assert_eq!(
        inactive_detail(&lib, &cwd, "demo").unwrap().0,
        "unavailable"
    );
    let (_, none) = lib.refresh(&cwd).unwrap();
    assert!(none.is_empty());
    assert_ne!(
        read_choice(&f.store(), "a", "demo").0,
        v1,
        "saved id untouched by a missing file"
    );
}

#[test]
fn a_legacy_choice_recovers_only_on_its_exact_old_id() {
    let f = Fixture::new();
    let cwd = f.0.join("proj");
    let file = f.write("proj/.agents/skills/demo", "demo");
    let lib = f.library("a");
    let v1 = {
        lib.catalog(&cwd)
            .unwrap()
            .directories
            .into_iter()
            .flat_map(|d| d.entries)
            .find(|e| e.name == "demo")
            .unwrap()
            .id
    };
    lib.toggle(&cwd, &v1, true).unwrap();
    // Strip provenance the way a file written before this release would read.
    write_choices_without_provenance(&f.store(), "a", &["demo"]);
    assert!(read_choice(&f.store(), "a", "demo").2.is_none());

    // Changed bytes without provenance: never inferred from lexical equality,
    // even though this is an ordinary direct file today (it could have been a
    // link before). Stays inactive; the exact current id is offered for review.
    fs::write(
        &file,
        "---\nname: 'demo'\ndescription: 'changed'\n---\nChanged\n",
    )
    .unwrap();
    let (_, recovered) = lib.refresh(&cwd).unwrap();
    assert!(
        recovered.is_empty(),
        "a legacy choice with changed bytes is never auto-enabled"
    );
    assert_eq!(read_choice(&f.store(), "a", "demo").0, v1);
    assert_eq!(inactive_detail(&lib, &cwd, "demo").unwrap().0, "changed");

    // Byte-for-byte restoration: the exact old id is current again. A legacy
    // choice needs no recovery at all — `enabled` is computed against the
    // saved id on every scan, so the restored file is simply usable again and
    // refresh has nothing to write.
    f.write("proj/.agents/skills/demo", "demo");
    assert_eq!(
        enabled(&lib, &cwd),
        vec!["demo".to_string()],
        "usable again by the ordinary scan"
    );
    let (_, recovered) = lib.refresh(&cwd).unwrap();
    assert!(
        recovered.is_empty(),
        "nothing to recover: the restored exact id was never stale for refresh to repair"
    );
    assert_eq!(read_choice(&f.store(), "a", "demo").0, v1);
}

#[test]
fn refresh_never_follows_a_retargeted_link_even_with_identical_bytes() {
    use std::os::unix::fs::symlink;
    let f = Fixture::new();
    let cwd = f.0.join("cwd");
    fs::create_dir_all(&cwd).unwrap();
    let user_root = f.0.join("home/.claude/skills");
    fs::create_dir_all(&user_root).unwrap();
    let a = f.0.join("real/a");
    let b = f.0.join("real/b");
    for (dir, body) in [(&a, "Linked body"), (&b, "Linked body")] {
        fs::create_dir_all(dir).unwrap();
        fs::write(
            dir.join("SKILL.md"),
            format!("---\nname: 'linked'\ndescription: 'L'\n---\n{body}\n"),
        )
        .unwrap();
    }
    symlink(&a, user_root.join("linked")).unwrap();
    let lib = f.library("a");
    let id = lib
        .catalog(&cwd)
        .unwrap()
        .directories
        .into_iter()
        .flat_map(|d| d.entries)
        .find(|e| e.name == "linked")
        .unwrap()
        .id;
    lib.toggle(&cwd, &id, true).unwrap();
    let (_, _, provenance) = read_choice(&f.store(), "a", "linked");
    let provenance = provenance.unwrap();
    assert!(
        provenance.starts_with(&a),
        "provenance is the resolved physical file"
    );

    // Same lexical root and path, same bytes, different physical file.
    fs::remove_file(user_root.join("linked")).unwrap();
    symlink(&b, user_root.join("linked")).unwrap();
    let (_, recovered) = lib.refresh(&cwd).unwrap();
    assert!(
        recovered.is_empty(),
        "a retargeted link is a different source even with identical bytes"
    );
    assert_eq!(
        read_choice(&f.store(), "a", "linked").0,
        id,
        "saved id untouched"
    );
    assert_eq!(enabled(&lib, &cwd), Vec::<String>::new());
    assert_eq!(
        inactive_detail(&lib, &cwd, "linked").unwrap().0,
        "changed",
        "still offered for explicit review"
    );
    let catalog = lib.catalog(&cwd).unwrap();
    let changed = catalog
        .inactive_details
        .unwrap()
        .into_iter()
        .find(|item| item.name == "linked")
        .unwrap();
    let timem_ui_contract::skills::SkillInactiveStatus::Changed { current_id } = changed.status
    else {
        panic!("retargeted version should still be available for local review");
    };
    assert!(!changed.reload_eligible);
    assert_eq!(
        lib.reload_preview(&cwd, &current_id).unwrap_err(),
        "skill_stale"
    );
    assert_eq!(
        lib.reload_begin(&cwd, &current_id, &id).err().as_deref(),
        Some("skill_stale")
    );
    assert_eq!(read_choice(&f.store(), "a", "linked").0, id);
}

#[test]
fn refresh_applies_from_the_next_turn_only() {
    use agent_core::{
        AgentCore, CoreProfile, CoreStep, LlmResponse, ResponseProtocolKind, UsageStats,
    };
    let f = Fixture::new();
    let cwd = f.0.join("proj");
    let file = f.write("proj/.agents/skills/demo", "demo");
    let lib = f.library("a");
    let id = lib
        .catalog(&cwd)
        .unwrap()
        .directories
        .into_iter()
        .flat_map(|d| d.entries)
        .find(|e| e.name == "demo")
        .unwrap()
        .id;
    lib.toggle(&cwd, &id, true).unwrap();
    let mut core = AgentCore::new(
        "STATIC",
        CoreProfile {
            model: "test".into(),
        },
        f.0.join("mem"),
    );
    core.change_prompt_cwd(cwd.display().to_string()).unwrap();
    core.bind_skill_library(lib.clone());
    core.set_response_protocol(ResponseProtocolKind::Json);
    let prompt = |step| match step {
        CoreStep::NeedModel { prompt, .. } => prompt,
        other => panic!("expected a model request, got {other:?}"),
    };
    let response = |content: &str| LlmResponse {
        tool_calls: Vec::new(),
        content: content.into(),
        model_name: "test".into(),
        usage: UsageStats::zero(),
        truncated: false,
    };
    let first = prompt(core.begin_turn("first task", None));
    assert!(first.contains("demo"));
    fs::write(
        &file,
        "---\nname: 'demo'\ndescription: 'v2'\n---\nUnloaded second body\n",
    )
    .unwrap();
    // Mid-turn refresh recovers the saved selection but the active Turn keeps
    // what it loaded; the next Turn renders the recovered entry.
    let (_, recovered) = lib.refresh(&cwd).unwrap();
    assert_eq!(recovered, vec!["demo".to_string()]);
    let same = prompt(core.apply_model_response(response("working")));
    assert!(same.contains("demo"), "active Turn keeps its loaded index");
    assert!(
        !same.contains("second"),
        "nothing from the new version leaks mid-turn"
    );
    let next = prompt(core.begin_turn("second task", None));
    assert!(next.contains("demo"));
    assert!(
        !next.contains("Unloaded body"),
        "bodies never enter the prompt"
    );
}

#[test]
fn share_repairs_only_a_stale_same_source_target_and_only_when_asked() {
    let f = Fixture::new();
    let cwd = f.0.join("proj");
    let demo = f.write("proj/.agents/skills/demo", "demo");
    let off = f.write("proj/.agents/skills/off", "off");
    let current = f.write("proj/.agents/skills/current", "current");
    let other = f.write("other/.agents/skills/other", "other");
    let _ = other;
    let a = f.library("a");
    let b = f.library("b");
    let locate = |lib: &SkillLibrary, name: &str| {
        lib.catalog(&cwd)
            .unwrap()
            .directories
            .into_iter()
            .flat_map(|d| d.entries)
            .find(|e| e.name == name)
            .unwrap()
    };
    // A: demo v1 enabled (will go stale), off explicitly off, current enabled.
    let demo_v1 = locate(&a, "demo").id;
    a.toggle(&cwd, &demo_v1, true).unwrap();
    let off_v1 = locate(&a, "off").id;
    a.toggle(&cwd, &off_v1, true).unwrap();
    a.toggle(&cwd, &off_v1, false).unwrap();
    let current_id = locate(&a, "current").id;
    a.toggle(&cwd, &current_id, true).unwrap();
    // The file changes: demo and off both have new versions on disk.
    fs::write(
        &demo,
        "---\nname: 'demo'\ndescription: 'v2'\n---\nDemo v2\n",
    )
    .unwrap();
    fs::write(&off, "---\nname: 'off'\ndescription: 'v2'\n---\nOff v2\n").unwrap();
    // B enables the new demo and the new off.
    let demo_v2 = locate(&b, "demo").id;
    b.toggle(&cwd, &demo_v2, true).unwrap();
    let off_v2 = locate(&b, "off").id;
    b.toggle(&cwd, &off_v2, true).unwrap();

    // Legacy share: target wins, nothing repaired, no field drift.
    let report = b.merge_into(&cwd, &a, &cwd, false).unwrap();
    assert_eq!((report.repaired, report.choices_added), (0, 0));
    assert!(report.kept >= 2);
    assert_eq!(
        read_choice(&f.store(), "a", "demo").0,
        demo_v1,
        "legacy share leaves the stale choice"
    );

    // Opt-in repair: the stale enabled demo is replaced; the explicit off is not.
    let report = b.merge_into(&cwd, &a, &cwd, true).unwrap();
    assert_eq!(report.repaired, 1, "only the stale enabled demo");
    assert_eq!((report.choices_added, report.directories_added), (0, 0));
    let (demo_now, demo_enabled, _) = read_choice(&f.store(), "a", "demo");
    assert_eq!((demo_now.as_str(), demo_enabled), (demo_v2.as_str(), true));
    let (off_now, off_enabled, _) = read_choice(&f.store(), "a", "off");
    assert_eq!(
        (off_now.as_str(), off_enabled),
        (off_v1.as_str(), false),
        "explicit off is never repaired"
    );
    assert_eq!(
        enabled(&a, &cwd),
        vec!["current".to_string(), "demo".to_string()]
    );

    // A stale target is repaired by a current source; a target that is still
    // current is kept, even when asked.
    fs::write(
        &current,
        "---\nname: 'current'\ndescription: 'v2'\n---\nCurrent v2\n",
    )
    .unwrap();
    let current_v2 = locate(&b, "current").id;
    b.toggle(&cwd, &current_v2, true).unwrap();
    let report = b.merge_into(&cwd, &a, &cwd, true).unwrap();
    assert_eq!(
        report.repaired, 1,
        "A's v1 is stale now and B's v2 is current on both sides"
    );
    assert_eq!(read_choice(&f.store(), "a", "current").0, current_v2);
    let again = b.merge_into(&cwd, &a, &cwd, true).unwrap();
    assert_eq!(
        (again.repaired, again.kept),
        (0, 3),
        "nothing left stale: all three kept"
    );
    assert_eq!(
        read_choice(&f.store(), "a", "current").0,
        current_v2,
        "a current target choice wins"
    );
}

/// A repair must not downgrade the target's provenance. The source record
/// may be a pre-provenance one whose exact id merely happens to be current;
/// copying it wholesale would drop the physical origin the repair itself
/// just verified on both sides, and the target's next same-source edit would
/// be unrecoverable by its own refresh. The repair keeps the verified origin.
#[test]
fn share_repair_keeps_the_verified_target_provenance_from_a_legacy_current_source() {
    let f = Fixture::new();
    let cwd = f.0.join("proj");
    let demo = f.write("proj/.agents/skills/demo", "demo");
    let a = f.library("a");
    let b = f.library("b");
    let locate = |lib: &SkillLibrary, name: &str| {
        lib.catalog(&cwd)
            .unwrap()
            .directories
            .into_iter()
            .flat_map(|d| d.entries)
            .find(|e| e.name == name)
            .unwrap()
    };
    // A: v1 enabled with provenance; then the file becomes v2.
    let v1 = locate(&a, "demo").id;
    a.toggle(&cwd, &v1, true).unwrap();
    fs::write(
        &demo,
        "---\nname: 'demo'\ndescription: 'v2'\n---\nDemo v2\n",
    )
    .unwrap();
    // B: v2 enabled, then stripped to a legacy record (no `resolved`) whose
    // exact id is still current.
    let v2 = locate(&b, "demo").id;
    b.toggle(&cwd, &v2, true).unwrap();
    write_choices_without_provenance(&f.store(), "b", &["demo"]);
    assert_eq!(read_choice(&f.store(), "b", "demo").2, None);

    let report = b.merge_into(&cwd, &a, &cwd, true).unwrap();
    assert_eq!(
        report.repaired, 1,
        "a legacy current source repairs a proven stale target"
    );
    let (saved, enabled_flag, provenance) = read_choice(&f.store(), "a", "demo");
    assert!(enabled_flag && saved == v2);
    let physical = demo.canonicalize().unwrap();
    assert_eq!(
        provenance.as_deref(),
        Some(physical.as_path()),
        "the repair keeps the origin it verified, not the source's missing one"
    );
    assert_eq!(enabled(&a, &cwd), vec!["demo".to_string()]);

    // The next same-source edit leaves A stale but Proven, and A's own
    // refresh recovers it.
    fs::write(
        &demo,
        "---\nname: 'demo'\ndescription: 'v3'\n---\nDemo v3\n",
    )
    .unwrap();
    let catalog = a.catalog(&cwd).unwrap();
    assert_eq!(catalog.inactive, vec!["demo".to_string()]);
    let (kind, _) = inactive_detail(&a, &cwd, "demo").unwrap();
    assert_eq!(kind, "changed");
    let (_, recovered) = a.refresh(&cwd).unwrap();
    assert_eq!(
        recovered,
        vec!["demo".to_string()],
        "still refreshable after the repair"
    );
    assert_eq!(
        read_choice(&f.store(), "a", "demo").0,
        locate(&a, "demo").id
    );
}

#[test]
fn share_repair_refuses_a_source_that_is_not_current_on_both_sides() {
    let f = Fixture::new();
    let cwd = f.0.join("proj");
    let demo = f.write("proj/.agents/skills/demo", "demo");
    let a = f.library("a");
    let b = f.library("b");
    let locate = |lib: &SkillLibrary| {
        lib.catalog(&cwd)
            .unwrap()
            .directories
            .into_iter()
            .flat_map(|d| d.entries)
            .find(|e| e.name == "demo")
            .unwrap()
            .id
    };
    let v1 = locate(&a);
    a.toggle(&cwd, &v1, true).unwrap();
    fs::write(
        &demo,
        "---\nname: 'demo'\ndescription: 'v2'\n---\nDemo v2\n",
    )
    .unwrap();
    let v2 = locate(&b);
    b.toggle(&cwd, &v2, true).unwrap();
    // The file changes again after B enabled it: B's choice is stale too.
    fs::write(
        &demo,
        "---\nname: 'demo'\ndescription: 'v3'\n---\nDemo v3\n",
    )
    .unwrap();
    let report = b.merge_into(&cwd, &a, &cwd, true).unwrap();
    assert_eq!((report.repaired, report.choices_added), (0, 0));
    assert_eq!(
        read_choice(&f.store(), "a", "demo").0,
        v1,
        "a stale source repairs nothing"
    );
}

#[test]
fn share_repair_never_follows_a_retargeted_link_even_with_identical_bytes() {
    use std::os::unix::fs::symlink;
    let f = Fixture::new();
    let cwd = f.0.join("cwd");
    fs::create_dir_all(&cwd).unwrap();
    let user_root = f.0.join("home/.claude/skills");
    fs::create_dir_all(&user_root).unwrap();
    let a_dir = f.0.join("real/a");
    let b_dir = f.0.join("real/b");
    for dir in [&a_dir, &b_dir] {
        fs::create_dir_all(dir).unwrap();
        fs::write(
            dir.join("SKILL.md"),
            "---\nname: 'linked'\ndescription: 'L'\n---\nLinked body\n",
        )
        .unwrap();
    }
    symlink(&a_dir, user_root.join("linked")).unwrap();
    let a = f.library("a");
    let b = f.library("b");
    let id_of = |lib: &SkillLibrary| {
        lib.catalog(&cwd)
            .unwrap()
            .directories
            .into_iter()
            .flat_map(|d| d.entries)
            .find(|e| e.name == "linked")
            .unwrap()
            .id
    };
    // Both enable the version at a.
    let v = id_of(&a);
    a.toggle(&cwd, &v, true).unwrap();
    b.toggle(&cwd, &v, true).unwrap();
    // The link is retargeted to b with identical bytes: both choices go stale.
    fs::remove_file(user_root.join("linked")).unwrap();
    symlink(&b_dir, user_root.join("linked")).unwrap();
    // B re-enables the version at b (explicitly reviewed), then shares it.
    let v_b = id_of(&b);
    b.toggle(&cwd, &v_b, true).unwrap();
    let report = b.merge_into(&cwd, &a, &cwd, true).unwrap();
    assert_eq!(
        report.repaired, 0,
        "A's provenance is a; the current source resolves to b"
    );
    assert_eq!(
        read_choice(&f.store(), "a", "linked").0,
        v,
        "A's stale choice is left exactly as it was"
    );
    assert_eq!(enabled(&a, &cwd), Vec::<String>::new());
}

#[test]
fn share_repair_leaves_a_legacy_target_without_provenance_unchanged_for_changed_bytes() {
    let f = Fixture::new();
    let cwd = f.0.join("proj");
    let demo = f.write("proj/.agents/skills/demo", "demo");
    let a = f.library("a");
    let b = f.library("b");
    let id_of = |lib: &SkillLibrary| {
        lib.catalog(&cwd)
            .unwrap()
            .directories
            .into_iter()
            .flat_map(|d| d.entries)
            .find(|e| e.name == "demo")
            .unwrap()
            .id
    };
    let v1 = id_of(&a);
    a.toggle(&cwd, &v1, true).unwrap();
    write_choices_without_provenance(&f.store(), "a", &["demo"]);
    fs::write(
        &demo,
        "---\nname: 'demo'\ndescription: 'v2'\n---\nDemo v2\n",
    )
    .unwrap();
    let v2 = id_of(&b);
    b.toggle(&cwd, &v2, true).unwrap();
    let report = b.merge_into(&cwd, &a, &cwd, true).unwrap();
    assert_eq!(
        report.repaired, 0,
        "no provenance ⇒ nothing proves the same physical source"
    );
    assert_eq!(read_choice(&f.store(), "a", "demo").0, v1);
    assert!(enabled(&a, &cwd).is_empty());
}

#[test]
fn share_repair_is_judged_against_the_targets_roots_before_the_share_imports_a_directory() {
    let f = Fixture::new();
    let cwd_a = f.0.join("a");
    let cwd_b = f.0.join("b");
    // The Skill lives in B's project root, which A has not added yet.
    let demo = f.write("b/.agents/skills/demo", "demo");
    let a = f.library("a");
    let b = f.library("b");
    let id_in = |lib: &SkillLibrary, cwd: &Path| {
        lib.catalog(cwd)
            .unwrap()
            .directories
            .into_iter()
            .flat_map(|d| d.entries)
            .find(|e| e.name == "demo")
            .map(|e| e.id)
    };
    // A once had the same Skill from B's project root enabled (v1), then the
    // file changed; A no longer lists that root among its custom roots.
    let v1 = id_in(&b, &cwd_b).unwrap();
    b.toggle(&cwd_b, &v1, true).unwrap();
    {
        // Seed A's saved choice directly: same root/path/id, enabled, with provenance.
        let root = cwd_b.join(".agents/skills");
        let resolved = demo.canonicalize().unwrap();
        let file = f.store().root().join("sessions/a/skills.json");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        let v = serde_json::json!({ "custom": [], "choices": { "demo": {
            "root": root, "path": demo, "id": v1, "enabled": true, "resolved": resolved } } });
        fs::write(&file, serde_json::to_vec(&v).unwrap()).unwrap();
    }
    fs::write(
        &demo,
        "---\nname: 'demo'\ndescription: 'v2'\n---\nDemo v2\n",
    )
    .unwrap();
    let v2 = id_in(&b, &cwd_b).unwrap();
    b.toggle(&cwd_b, &v2, true).unwrap();
    let report = b.merge_into(&cwd_b, &a, &cwd_a, true).unwrap();
    // The share imports B's project root into A (directories_added) and adds
    // nothing else; the repair must not be granted by that import alone: A's
    // pre-import roots did not contain the Skill's root, so it is not a
    // repair of a choice A can currently resolve at all.
    assert_eq!(report.directories_added, 1);
    assert_eq!(
        report.repaired, 0,
        "repair eligibility is judged before the import"
    );
    assert_eq!(read_choice(&f.store(), "a", "demo").0, v1);
}

// Use the same public selection/catalog/merge boundary as a Session. Each case
// starts with two independently reviewed, same-name documents.
#[test]
fn checked_share_repairs_only_proved_malformed_different_source() {
    use timem_ui_contract::skills::SkillInactiveStatus;

    for case in [
        "malformed",
        "legacy",
        "missing",
        "non_utf8",
        "too_large",
        "unavailable_old_root",
        "import_only_new_root",
        "changed",
        "renamed",
        "current",
        "off",
        "stale_sender",
    ] {
        let f = Fixture::new();
        let sender_cwd = f.0.join("sender");
        let recipient_cwd = f.0.join("recipient");
        fs::create_dir_all(&sender_cwd).unwrap();
        let source_dir = if case == "import_only_new_root" {
            "sender/.agents/skills/new"
        } else {
            "home/.claude/skills/new"
        };
        let source = f.write(source_dir, "demo");
        let original = f.write("recipient/.agents/skills/original", "demo");
        let sender = f.library("sender");
        let recipient = f.library("recipient");
        let id_for = |library: &SkillLibrary, cwd: &Path, path: &Path| {
            library
                .catalog(cwd)
                .unwrap()
                .directories
                .into_iter()
                .flat_map(|d| d.entries)
                .find(|e| canonical(Path::new(&e.path)) == canonical(path))
                .unwrap()
                .id
        };
        let source_id = id_for(&sender, &sender_cwd, &source);
        let old_id = id_for(&recipient, &recipient_cwd, &original);
        sender.toggle(&sender_cwd, &source_id, true).unwrap();
        recipient.toggle(&recipient_cwd, &old_id, true).unwrap();
        if case == "off" {
            recipient.toggle(&recipient_cwd, &old_id, false).unwrap();
        }
        if case == "legacy" {
            write_choices_without_provenance(&f.store(), "recipient", &["demo"]);
        }
        if case == "malformed" {
            // The exact current ID proves the source even when its saved row
            // predates provenance. The repaired target gets fresh proof.
            write_choices_without_provenance(&f.store(), "sender", &["demo"]);
        }
        match case {
            "missing" => fs::remove_file(&original).unwrap(),
            "non_utf8" => fs::write(&original, b"\xff").unwrap(),
            "too_large" => fs::write(&original, vec![b'x'; 128 * 1024 + 1]).unwrap(),
            "changed" => {
                fs::write(&original, "---\nname: demo\ndescription: valid edit\n---\n").unwrap()
            }
            "renamed" => fs::write(
                &original,
                "---\nname: renamed\ndescription: valid edit\n---\n",
            )
            .unwrap(),
            "current" => (),
            _ => fs::write(&original, "No Skill header.").unwrap(),
        }
        if case == "stale_sender" {
            fs::write(
                &source,
                "---\nname: demo\ndescription: not yet reviewed\n---\n",
            )
            .unwrap();
        }
        let target_cwd = if case == "unavailable_old_root" {
            &sender_cwd
        } else {
            &recipient_cwd
        };
        let before = read_choice(&f.store(), "recipient", "demo");
        let sender_before = read_choice(&f.store(), "sender", "demo");

        // Check that the primary red fixture really is a qualified malformed
        // pin, rather than an absent skill or an unavailable original path.
        if case == "malformed" {
            let catalog = recipient.catalog(target_cwd).unwrap();
            assert!(matches!(
                &catalog.inactive_details.unwrap()[0].status,
                SkillInactiveStatus::Invalid
            ));
            assert!(before.2.is_some());
            let unchecked = sender
                .merge_into(&sender_cwd, &recipient, target_cwd, false)
                .unwrap();
            assert_eq!((unchecked.repaired, unchecked.kept), (0, 1));
            assert_eq!(read_choice(&f.store(), "recipient", "demo"), before);
        }

        let report = sender
            .merge_into(&sender_cwd, &recipient, target_cwd, true)
            .unwrap();
        let after = read_choice(&f.store(), "recipient", "demo");
        assert_eq!(report.choices_added, 0, "{case}");
        assert_eq!(
            read_choice(&f.store(), "sender", "demo"),
            sender_before,
            "{case}"
        );
        if case == "malformed" {
            assert_eq!((report.repaired, report.kept), (1, 0));
            assert_eq!(
                after,
                (source_id, true, Some(source.canonicalize().unwrap()))
            );
            assert_eq!(enabled(&recipient, target_cwd), ["demo"]);
            assert_eq!(fs::read_to_string(&original).unwrap(), "No Skill header.");
            // The new proof lets the recipient recover a later edit to the
            // replacement's own path, rather than the old one.
            fs::write(&source, "---\nname: demo\ndescription: later edit\n---\n").unwrap();
            assert_eq!(recipient.refresh(target_cwd).unwrap().1, ["demo"]);
        } else {
            assert_eq!((report.repaired, report.kept), (0, 1), "{case}");
            assert_eq!(after, before, "{case}");
            if case == "import_only_new_root" {
                assert_eq!(
                    report.directories_added, 1,
                    "root import alone is not replacement authority"
                );
            }
        }
    }
}

#[cfg(unix)]
#[test]
fn checked_share_keeps_a_retargeted_malformed_pin() {
    use std::os::unix::fs::symlink;
    use timem_ui_contract::skills::SkillInactiveStatus;

    let f = Fixture::new();
    let cwd = f.0.join("cwd");
    fs::create_dir_all(&cwd).unwrap();
    let sender_file = f.write("home/.claude/skills/reviewed", "demo");
    let original = f.write("real/original", "demo");
    let other = f.write("real/unreviewed", "demo");
    let linked = f.0.join("home/.claude/skills/linked");
    symlink(original.parent().unwrap(), &linked).unwrap();
    let sender = f.library("sender");
    let recipient = f.library("recipient");
    for (library, path) in [
        (&sender, sender_file),
        (&recipient, linked.join("SKILL.md")),
    ] {
        let entry = library
            .catalog(&cwd)
            .unwrap()
            .directories
            .into_iter()
            .flat_map(|d| d.entries)
            .find(|e| Path::new(&e.path) == path)
            .unwrap();
        library.toggle(&cwd, &entry.id, true).unwrap();
    }
    let before = read_choice(&f.store(), "recipient", "demo");
    fs::remove_file(&linked).unwrap();
    symlink(other.parent().unwrap(), &linked).unwrap();
    fs::write(&other, "No Skill header.").unwrap();
    let catalog = recipient.catalog(&cwd).unwrap();
    assert!(matches!(
        &catalog.inactive_details.unwrap()[0].status,
        SkillInactiveStatus::Invalid
    ));
    let report = sender.merge_into(&cwd, &recipient, &cwd, true).unwrap();
    assert_eq!((report.repaired, report.kept), (0, 1));
    assert_eq!(read_choice(&f.store(), "recipient", "demo"), before);
}
