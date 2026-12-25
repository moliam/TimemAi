//! `timem self skills` / `self skill toggle`: the self channel only ever
//! speaks about ordinary Skills. Builtins are neither listed nor toggleable,
//! the previewed state travels with the write, and nothing is sent to the
//! Host before the user confirms.
use crate::session_store::SessionStore;
use crate::skills::SkillLocations;
use crate::timem_aboutme_cli::{Request, Scope};
use crate::{ActionRuntime, AgentCore, CoreTopicEvent, HostDecision};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::path::PathBuf;

struct Fixture(PathBuf);

impl Fixture {
    fn new(tag: &str) -> Self {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "timem-self-skill-{tag}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
    fn write(&self, sub: &str, name: &str) -> PathBuf {
        let dir = self.0.join(sub);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("SKILL.md");
        std::fs::write(
            &file,
            format!("---\nname: '{name}'\ndescription: >-\n  Help with\n  testing\n---\nBody"),
        )
        .unwrap();
        file
    }
    fn library(&self) -> crate::skills::SkillLibrary {
        SessionStore::new(self.0.join("mem"))
            .skill_library(
                "self",
                SkillLocations::from(Some(self.0.join("home"))).with_builtin_skills(),
            )
            .unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

/// Host stand-in: records confirmations and commands; approves unless told
/// otherwise and answers every command with an echo.
struct HostRuntime {
    decide: HostDecision,
    confirms: RefCell<Vec<String>>,
    commands: RefCell<Vec<Value>>,
}

impl HostRuntime {
    fn new(decide: HostDecision) -> Self {
        Self {
            decide,
            confirms: RefCell::new(Vec::new()),
            commands: RefCell::new(Vec::new()),
        }
    }
}

impl ActionRuntime for HostRuntime {
    fn should_cancel(&mut self) -> bool {
        false
    }
    fn confirm_endpoint(&mut self, event: &CoreTopicEvent) -> HostDecision {
        self.confirms.borrow_mut().push(
            event.payload["request"]["message"]
                .as_str()
                .unwrap_or("")
                .to_owned(),
        );
        self.decide
    }
    fn endpoint_command(&mut self, command: crate::endpoint::Command) -> Result<Value, String> {
        // Record only what the test asserts on; `Command` is not serialized.
        let encoded = match &command {
            crate::endpoint::Command::ToggleSkill {
                id,
                enabled,
                expected,
            } => json!({"ToggleSkill": {"id": id, "enabled": enabled, "expected": expected}}),
            other => json!({"other": format!("{other:?}")}),
        };
        self.commands.borrow_mut().push(encoded);
        Ok(json!({"echo": true}))
    }
}

fn scope(fixture: &Fixture) -> (Scope, PathBuf) {
    let cwd = fixture.0.join("project");
    fixture.write("project/.agents/skills/ordinary", "ordinary");
    fixture.write("home/.claude/skills/personal", "personal");
    let library = fixture.library();
    library.initialize().unwrap();
    // A real Core bound to the library, so `Scope::current` takes the cheap
    // clone path (no scan) exactly as a foreground command does.
    let mut core = AgentCore::new(
        "STATIC",
        crate::CoreProfile {
            model: "test".into(),
        },
        fixture.0.join("core"),
    );
    // The real Host keeps the Core prompt cwd equal to the session's cwd;
    // the fixture does the same so the project Skill is in view.
    core.change_prompt_cwd(cwd.to_str().expect("fixture path is utf-8"))
        .unwrap();
    core.bind_skill_library(library);
    core.enable_endpoint_authoring();
    assert!(
        core.capability_contains_tool("endpoint"),
        "fixture: the aboutme guide must be selected for the self channel"
    );
    let _ = core.begin_turn("base question", None);
    // Every real turn records its audit line, which is also what binds the
    // Core to the session id the self channel scopes its writes to.
    core.record_turn_start_audit(
        &fixture.0.join("audit.jsonl"),
        "self",
        "turn_1",
        "base question",
    );
    let scope = Scope::current(&core).expect("endpoint selected and library bound");
    (scope, cwd)
}

fn parse(args: &[&str]) -> Result<Request, String> {
    let owned: Vec<String> = args.iter().map(|s| s.to_string()).collect();
    crate::timem_aboutme_cli::parse(&owned).ok_or_else(|| format!("cli must parse {args:?}"))
}

#[test]
fn skills_lists_ordinary_entries_only_and_never_a_builtin() {
    let fixture = Fixture::new("list");
    let (scope, cwd) = scope(&fixture);
    let mut runtime = HostRuntime::new(HostDecision::Decline);
    let reply = scope
        .execute(parse(&["skills"]).unwrap(), &mut runtime)
        .unwrap();
    let names: Vec<&str> = reply["catalog"]["directories"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|d| d["entries"].as_array().unwrap())
        .map(|e| e["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"ordinary") && names.contains(&"personal"));
    let scopes: Vec<&str> = reply["catalog"]["directories"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["scope"].as_str().unwrap())
        .collect();
    assert!(!scopes.contains(&"builtin"), "{scopes:?}");
    // The full library does expose builtins, so the filter is doing real work.
    let full = fixture.library().catalog(&cwd).unwrap();
    assert!(full
        .directories
        .iter()
        .any(|d| d.scope == timem_ui_contract::skills::SkillScope::Builtin));
    assert!(
        reply.get("loaded_this_turn").is_none(),
        "no name-based merge"
    );
    assert!(runtime.confirms.borrow().is_empty(), "a query never asks");
}

#[test]
fn toggle_refuses_builtin_and_unknown_ids_before_any_confirmation() {
    let fixture = Fixture::new("refuse");
    let (scope, cwd) = scope(&fixture);
    let full = fixture.library().catalog(&cwd).unwrap();
    let builtin_id = full
        .directories
        .iter()
        .find(|d| d.scope == timem_ui_contract::skills::SkillScope::Builtin)
        .map(|d| d.entries[0].id.clone())
        .expect("builtin present");
    let mut runtime = HostRuntime::new(HostDecision::Accept);
    for id in [&builtin_id[..], "not-a-skill"] {
        let error = scope
            .execute(parse(&["skill", "toggle", id, "on"]).unwrap(), &mut runtime)
            .unwrap_err();
        assert_eq!(error, "skill_not_found", "{id}");
    }
    assert!(
        runtime.confirms.borrow().is_empty(),
        "nothing reaches the user"
    );
    assert!(
        runtime.commands.borrow().is_empty(),
        "nothing reaches the Host"
    );
    // The builtin is still not toggleable through the library itself.
    assert_eq!(
        fixture
            .library()
            .toggle(&cwd, &builtin_id, false)
            .unwrap_err(),
        "skill_builtin_managed"
    );
}

#[test]
fn toggle_same_state_is_stale_without_asking() {
    let fixture = Fixture::new("stale");
    let (scope, _) = scope(&fixture);
    let id = scope
        .skills_catalog()
        .unwrap()
        .directories
        .iter()
        .flat_map(|d| d.entries.iter())
        .find(|e| e.name == "ordinary")
        .map(|e| e.id.clone())
        .unwrap();
    let mut runtime = HostRuntime::new(HostDecision::Accept);
    let error = scope
        .execute(
            parse(&["skill", "toggle", &id, "off"]).unwrap(),
            &mut runtime,
        )
        .unwrap_err();
    assert_eq!(error, "skill_stale");
    assert!(runtime.confirms.borrow().is_empty());
}

#[test]
fn toggle_asks_once_and_sends_the_previewed_state_only_after_approval() {
    let fixture = Fixture::new("approve");
    let (scope, cwd) = scope(&fixture);
    let catalog = scope.skills_catalog().unwrap();
    let entry = catalog
        .directories
        .iter()
        .flat_map(|d| d.entries.iter())
        .find(|e| e.name == "ordinary")
        .cloned()
        .unwrap();
    // Declined: nothing reaches the Host.
    let mut runtime = HostRuntime::new(HostDecision::Decline);
    let error = scope
        .execute(
            parse(&["skill", "toggle", &entry.id, "on"]).unwrap(),
            &mut runtime,
        )
        .unwrap_err();
    assert_eq!(error, "endpoint_not_approved");
    assert!(runtime.commands.borrow().is_empty());
    let message = runtime.confirms.borrow()[0].clone();
    assert!(message.contains("仅修改当前 Agent"));
    assert!(message.contains("内置 Skill 不在此列"));
    assert!(message.contains("ordinary") && message.contains("off → on"));
    // Approved: exactly one command carrying the previewed state.
    let mut runtime = HostRuntime::new(HostDecision::Accept);
    scope
        .execute(
            parse(&["skill", "toggle", &entry.id, "on"]).unwrap(),
            &mut runtime,
        )
        .unwrap();
    assert_eq!(runtime.confirms.borrow().len(), 1);
    let commands = runtime.commands.borrow();
    assert_eq!(commands.len(), 1);
    assert_eq!(commands[0]["ToggleSkill"]["id"], entry.id);
    assert_eq!(commands[0]["ToggleSkill"]["enabled"], true);
    // The previewed cwd travels with the write: the Host refuses a preview
    // that was computed in any other directory.
    // The CLI reports the directory it resolved (canonicalized), while the
    // fixture cwd is the un-canonicalized path; on Windows those differ by the
    // verbatim prefix and 8.3 short names, so compare against the same
    // canonical form instead of the raw fixture path.
    assert_eq!(
        commands[0]["ToggleSkill"]["expected"],
        json!({"path": entry.path, "enabled": false, "cwd": cwd.canonicalize().unwrap()})
    );
}

#[test]
fn without_a_bound_library_the_self_channel_is_not_offered_at_all() {
    let fixture = Fixture::new("unbound");
    let mut core = AgentCore::new(
        "STATIC",
        crate::CoreProfile {
            model: "test".into(),
        },
        fixture.0.join("core"),
    );
    core.enable_endpoint_authoring();
    let _ = core.begin_turn("base question", None);
    core.record_turn_start_audit(
        &fixture.0.join("audit.jsonl"),
        "self",
        "turn_1",
        "base question",
    );
    assert!(
        core.self_skill_library().is_none(),
        "no scan on the hot path"
    );
    // The aboutme guide is only selected with a library, so the foreground
    // channel reports `timem_aboutme_unavailable` before any Skill request
    // could run; there is no "empty catalog" answer to mistake for a list.
    assert!(Scope::current(&core).is_none());
    assert!(!core.capability_contains_tool("endpoint"));
}

#[test]
fn cli_parses_the_skill_grammar_and_rejects_bad_state() {
    assert!(matches!(parse(&["skills"]).unwrap(), Request::Skills));
    assert!(matches!(
        parse(&["skill", "toggle", "abc", "on"]).unwrap(),
        Request::ToggleSkill { id, enabled: true } if id == "abc"
    ));
    assert!(matches!(
        parse(&["skill", "toggle", "abc", "off"]).unwrap(),
        Request::ToggleSkill { enabled: false, .. }
    ));
    let bad: Vec<String> = vec![
        "skill".into(),
        "toggle".into(),
        "abc".into(),
        "maybe".into(),
    ];
    assert!(crate::timem_aboutme_cli::run(&bad).is_err());
    assert!(crate::timem_aboutme_cli::HELP.contains("self skill toggle <id> <on|off>"));
}
