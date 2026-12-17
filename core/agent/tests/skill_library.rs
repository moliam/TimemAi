use agent_core::{session_store::SessionStore, skills::SkillLibrary};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
};

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "timem-skill-tests-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path.canonicalize().unwrap())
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
    target
        .remove_directory(extra.parent().unwrap().to_str().unwrap())
        .unwrap();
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
