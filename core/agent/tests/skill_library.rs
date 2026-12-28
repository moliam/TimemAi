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
    fn library(&self, id: &str) -> SkillLibrary {
        SessionStore::new(self.0.join("mem"))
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
    assert!(source.merge_into(&a, &source, &a).is_err());
    let first = source.merge_into(&a, &target, &b).unwrap();
    assert_eq!(
        (first.directories_added, first.choices_added, first.kept),
        (2, 2, 1)
    );
    assert_eq!(enabled(&target, &b), ["original", "from-a", "extra"]);
    let repeat = source.merge_into(&a, &target, &b).unwrap();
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
            .merge_into(&source_cwd, &target, &target_cwd)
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
            .merge_into(&f.0, &fresh, &f.0)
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
        // The guide keeps its id and URI; its occasion names the role
        // ("team admin"), not the whole sentence (the role's display name
        // in parentheses is wording, not contract).
        (
            "timem://skills/timem-aboutme/guides/team-lead.md",
            "team admin",
        ),
        (
            "timem://skills/timem-aboutme/guides/team-member.md",
            "team member",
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
    // A team-defined role is a member role too: the member guide's row names
    // it, so a member whose roster line carries a role the team defines still
    // matches the member guide, while the admin guide stays the admin's own
    // (the Host's single admin) and is never claimed for another role.
    let member_row = skills
        .lines()
        .find(|line| line.contains("timem-aboutme/guides/team-member.md"))
        .unwrap_or_else(|| panic!("team member guide row missing\n{skills}"));
    assert!(
        member_row.contains("other than the admin")
            && member_row.contains("a role the team defines"),
        "{member_row}"
    );
    let admin_row = skills
        .lines()
        .find(|line| line.contains("timem-aboutme/guides/team-lead.md"))
        .unwrap_or_else(|| panic!("team admin guide row missing\n{skills}"));
    assert!(admin_row.contains("team admin (管理员)"), "{admin_row}");
    assert!(!admin_row.contains("defines"), "{admin_row}");
    // Only the aboutme skill carries guide rows, and exactly these seven.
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
