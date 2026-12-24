use agent_core::{session_store::SessionStore, skills::SkillLibrary};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
};

struct Fixture(PathBuf);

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
        .env(MODE, "first,second,self-modify,shared,timem_diagram");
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
        .env(MODE, "isolated,self-modify,timem_diagram");
    assert!(child.status().unwrap().success());
}

#[test]
fn timem_diagram_requires_the_selected_product_document_and_supports_local_off() {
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
        .find(|e| e.id != entry.id)
        .unwrap();
    assert!(!local.enabled);
    let lib = store.skill_library("drawing", locations.clone()).unwrap();
    lib.initialize().unwrap();
    assert!(!lib.catalog(&cwd).unwrap().follows_defaults);
    assert_eq!(enabled(&lib, &cwd), ["timem_diagram", "self-modify"]);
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
    lib.toggle(&cwd, &entry.id, false).unwrap();
    core.bind_skill_library(store.skill_library("drawing", locations).unwrap());
    assert!(!core.capability_contains_tool("draw"));
    assert!(!core.render_prompt().contains(uri));
    assert!(core.render_prompt().contains("`mermaid`"));
    lib.toggle(&cwd, &local.id, true).unwrap();
    core.bind_skill_library(lib);
    assert!(!core.capability_contains_tool("publish"));
    assert!(core.render_prompt().contains("Help with testing"));
    assert!(!core.render_prompt().contains(uri));
}

#[test]
fn diagram_system_default_only_seeds_a_missing_allowlist() {
    use agent_core::skills::SkillLocations;
    let f = Fixture::new();
    let store = SessionStore::new(f.0.join("mem"));
    let locations = SkillLocations::from(None).with_builtin_skills();
    let defaults = store.default_skills(locations.clone());
    let initial = store.skill_library("initial", locations.clone()).unwrap();
    let independent = store
        .skill_library("independent", locations.clone())
        .unwrap();
    let catalog = defaults.catalog().unwrap();
    let id = &catalog.directories[0].entries[0].id;
    let ep = catalog.directories[0]
        .entries
        .iter()
        .find(|e| e.name == "self-modify")
        .unwrap();
    initial.initialize().unwrap();
    let other = SessionStore::new(f.0.join("another_mem"));
    let revision = defaults.catalog().unwrap().default_revision.unwrap();
    assert_eq!(
        other
            .apply_default_skills(
                locations.clone(),
                &revision,
                &[("initial".into(), f.0.clone())]
            )
            .unwrap_err(),
        "skill_stale"
    );
    assert_eq!(enabled(&initial, &f.0), ["timem_diagram", "self-modify"]);
    let file = store.root().join("default_skills.json");
    assert!(
        !file.exists(),
        "creating a session must not materialize MEM defaults"
    );
    // Explicit choices are independent, not another copy of the product defaults.
    independent.toggle(&f.0, id, true).unwrap();
    defaults.toggle(id, false).unwrap();
    defaults.toggle(&ep.id, false).unwrap();
    assert_eq!(enabled(&initial, &f.0), ["timem_diagram", "self-modify"]);
    assert_eq!(enabled(&independent, &f.0), ["timem_diagram"]);
    let reopened = SessionStore::new(store.root());
    let fresh = reopened.skill_library("fresh", locations.clone()).unwrap();
    fresh.initialize().unwrap();
    assert!(enabled(&fresh, &f.0).is_empty());
    assert!(!fresh.catalog(&f.0).unwrap().follows_defaults);
    reopened
        .default_skills(locations.clone())
        .toggle(id, true)
        .unwrap();
    assert_eq!(enabled(&initial, &f.0), ["timem_diagram", "self-modify"]);
    fresh.initialize().unwrap();
    assert!(enabled(&fresh, &f.0).is_empty());
    fs::write(file, b"invalid").unwrap();
    let new = reopened.skill_library("new", locations).unwrap();
    assert_eq!(new.initialize().unwrap_err(), "skill_settings_read");
    assert!(enabled(&new, &f.0).is_empty());
    assert!(enabled(&fresh, &f.0).is_empty());
    assert_eq!(enabled(&independent, &f.0), ["timem_diagram"]);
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
            assert_eq!(*root, home.join(".codex/skills/.system").to_string_lossy());
            continue;
        }
        assert!(root.contains("/.claude/plugins/"), "{name}: {root}");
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
fn self_modify_is_only_exposed_when_the_host_and_session_both_enable_it() {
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
    let uri = "timem://skills/self-modify/SKILL.md";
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
    library.toggle(&f.0, &entry.id, false).unwrap();
    core.bind_skill_library(library);
    assert!(!core.capability_contains_tool("endpoint"));
    assert!(!core.render_prompt().contains(uri));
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
    let current = "timem://skills/self-modify/SKILL.md";
    let entry = library
        .catalog(&f.0)
        .unwrap()
        .directories
        .into_iter()
        .flat_map(|dir| dir.entries)
        .find(|entry| entry.path == current)
        .unwrap();
    assert_eq!(entry.name, "self-modify");
    library.toggle(&f.0, &entry.id, true).unwrap();
    // Rewrite only the saved URI: this is what a MEM written before the rename holds.
    let file = store.metadata_path_for_session("renamed").with_file_name("skills.json");
    let saved = fs::read_to_string(&file).unwrap();
    let rewritten = saved.replace(current, legacy);
    assert_ne!(saved, rewritten, "the enabled choice must pin the URI");
    fs::write(&file, rewritten).unwrap();
    let reopened = store.skill_library("renamed", locations()).unwrap();
    let catalog = reopened.catalog(&f.0).unwrap();
    assert!(catalog.inactive.is_empty(), "a pre-rename selection must not become inactive: {:?}", catalog.inactive);
    let listed: Vec<_> = catalog
        .directories
        .iter()
        .flat_map(|dir| dir.entries.iter().map(|e| (e.name.as_str(), e.path.as_str(), e.enabled)))
        .collect();
    assert_eq!(
        listed,
        // initialize() applied the product defaults; the renamed entry is on.
        [("timem_diagram", "timem://skills/timem_diagram/SKILL.md", true), ("self-modify", current, true)]
    );
    let mut core = AgentCore::new("", CoreProfile { model: "test".into() }, &f.0);
    core.bind_skill_library(reopened);
    core.enable_endpoint_authoring();
    assert!(core.capability_contains_tool("endpoint"), "the saved selection still offers the endpoint tool");
    // The resident index points at the current URI; both URIs resolve to the
    // same bundled document, so a model reading the old path still gets it.
    assert!(core.render_prompt().contains(current), "the resident index names the current URI");
}
