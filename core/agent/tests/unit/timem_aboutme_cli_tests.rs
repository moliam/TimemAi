//! `timem self skills` / `self skill toggle`: the self channel only ever
//! speaks about ordinary Skills. Builtins are neither listed nor toggleable,
//! the previewed state travels with the write, and nothing is sent to the
//! Host for a rejected Skill selection.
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
    /// Scripted Host replies for `Current` and `List` (the self channel reads
    /// both before a switch). Empty means "echo", as before.
    current: Option<Value>,
    list: Option<Value>,
    named: Option<Value>,
}

impl HostRuntime {
    fn new(decide: HostDecision) -> Self {
        Self {
            decide,
            confirms: RefCell::new(Vec::new()),
            commands: RefCell::new(Vec::new()),
            current: None,
            list: None,
            named: None,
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
            crate::endpoint::Command::ApplyCurrent { expected, change } => {
                json!({"ApplyCurrent": {"expected": expected, "change": format!("{change:?}")}})
            }
            crate::endpoint::Command::Target { id } => json!({"Target": id}),
            crate::endpoint::Command::TargetAgent { agent, id } => {
                json!({"TargetAgent": {"agent": agent, "id": id}})
            }
            other => json!({"other": format!("{other:?}")}),
        };
        self.commands.borrow_mut().push(encoded);
        Ok(match &command {
            crate::endpoint::Command::Current => self
                .current
                .clone()
                .unwrap_or_else(|| json!({"echo": true})),
            crate::endpoint::Command::List { .. } => {
                self.list.clone().unwrap_or_else(|| json!({"echo": true}))
            }
            crate::endpoint::Command::TargetAgent { .. } => {
                self.named.clone().expect("named preview")
            }
            crate::endpoint::Command::Target { id } => {
                let id = id.clone();
                self.list
                    .as_ref()
                    .and_then(|list| list["endpoints"].as_array())
                    .and_then(|rows| rows.iter().find(|row| row["id"] == id).cloned())
                    .map(|mut row| {
                        // Mirror the Host: the override is read by id from
                        // the session's per-endpoint map, absent => null.
                        row["reasoning_override"] = self
                            .current
                            .as_ref()
                            .and_then(|c| c.get("endpoint_reasoning_overrides"))
                            .and_then(|m| m.get(id.as_str()))
                            .cloned()
                            .unwrap_or(Value::Null);
                        row
                    })
                    .unwrap_or_else(|| json!({"id": "missing"}))
            }
            _ => json!({"echo": true}),
        })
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
fn toggle_sends_exact_preview_without_configuration_confirmation() {
    let fixture = Fixture::new("preview");
    let (scope, cwd) = scope(&fixture);
    let entry = scope
        .skills_catalog()
        .unwrap()
        .directories
        .into_iter()
        .flat_map(|d| d.entries)
        .find(|e| e.name == "ordinary")
        .unwrap();
    let mut runtime = HostRuntime::new(HostDecision::Decline);
    let reply = scope
        .execute(
            parse(&["skill", "toggle", &entry.id, "on"]).unwrap(),
            &mut runtime,
        )
        .unwrap();
    assert!(runtime.confirms.borrow().is_empty());
    assert_eq!(
        reply["effective"], "saved_not_loaded",
        "an echo without a committed pin cannot update the prompt"
    );
    let commands = runtime.commands.borrow();
    assert_eq!(commands.len(), 1);
    assert_eq!(
        commands[0]["ToggleSkill"],
        json!({"id": entry.id, "enabled": true, "expected": {"path": entry.path, "enabled": false, "cwd": cwd.canonicalize().unwrap()}})
    );
}

#[test]
fn live_skill_delta_does_not_admit_unrelated_new_versions() {
    let fixture = Fixture::new("version-isolation");
    let (_scope, cwd) = scope(&fixture);
    let library = fixture.library();
    let entry = |name: &str| {
        library
            .self_catalog(&cwd)
            .unwrap()
            .directories
            .into_iter()
            .flat_map(|d| d.entries)
            .find(|e| e.name == name)
            .unwrap()
    };
    let old = entry("personal");
    library.toggle(&cwd, &old.id, true).unwrap();
    let old = library.committed_turn_entry(&cwd, &old).unwrap();
    let mut live = crate::skills::LiveSkillIndex {
        entries: vec![old.clone()],
        pending: None,
    };
    std::fs::write(
        &old.path,
        "---\nname: personal\ndescription: changed outside this worker\n---\nchanged",
    )
    .unwrap();
    let new = entry("personal");
    assert_ne!(old.id, new.id);
    library.toggle(&cwd, &new.id, true).unwrap();
    assert!(library.committed_turn_entry(&cwd, &old).is_err());

    let ordinary = entry("ordinary");
    library.toggle(&cwd, &ordinary.id, true).unwrap();
    live.apply(library.committed_turn_entry(&cwd, &ordinary).unwrap(), true)
        .unwrap();
    assert!(live.entries.iter().any(|e| e.id == ordinary.id));
    assert!(live.entries.iter().any(|e| e.id == old.id));
    assert!(!live.entries.iter().any(|e| e.id == new.id));
    assert!(!live
        .pending
        .as_ref()
        .unwrap()
        .as_ref()
        .unwrap()
        .contains("changed outside this worker"));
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

// ---- self endpoint use -------------------------------------------------------

fn switch_fixture() -> (Value, Value) {
    let current = json!({
        "endpoint_id": "ep-a", "model": "model-a", "revision": "rev-a",
        "model_endpoint_ids": ["ep-a", "ep-c"],
        "reasoning_effort": "medium", "reasoning_override": null,
        "reasoning_shared_default": "medium",
        "endpoint_reasoning_overrides": {"ep-b": "low"},
        "allowed_reasoning": ["low", "medium", "high"],
    });
    let list = json!({"endpoints": [
        {"id": "ep-a", "name": "A", "model": "model-a", "api_protocol": "openai-compatible",
         "api_key_configured": true, "revision": "rev-a",
         "allowed_reasoning": ["low", "medium", "high"], "reasoning_shared_default": "medium"},
        {"id": "ep-b", "name": "B", "model": "model-b", "api_protocol": "openai-compatible",
         "api_key_configured": true, "revision": "rev-b",
         "allowed_reasoning": ["low", "medium", "high"], "reasoning_shared_default": "low"},
    ], "next_offset": null});
    (current, list)
}

#[test]
fn use_grammar_is_three_state_and_rejects_garbage() {
    assert!(matches!(
        parse(&["endpoint", "use", "ep-b"]).unwrap(),
        Request::Use {
            reasoning: None,
            ..
        }
    ));
    assert!(matches!(
        parse(&["endpoint", "use", "ep-b", "reasoning_effort", "high"]).unwrap(),
        Request::Use { reasoning: Some(level), .. } if level == "high"));
    assert!(matches!(
        parse(&["endpoint", "use", "ep-b", "reasoning_effort", "default"]).unwrap(),
        Request::Use { reasoning: Some(level), .. } if level == "default"));
    assert!(crate::timem_aboutme_cli::parse(&["endpoint".into(), "use".into()]).is_none());
    assert!(crate::timem_aboutme_cli::parse(&[
        "endpoint".into(),
        "use".into(),
        "ep-b".into(),
        "reasoning_effort".into()
    ])
    .is_none());
    assert!(crate::timem_aboutme_cli::parse(&[
        "endpoint".into(),
        "use".into(),
        "ep-b".into(),
        "bogus".into(),
        "x".into()
    ])
    .is_none());
    assert!(
        crate::timem_aboutme_cli::Request::Use {
            id: "x".into(),
            reasoning: None,
            agent: None
        }
        .writes(),
        "a switch is a write"
    );
}

fn named_switch_fixture(relation: &str) -> Value {
    let (current, list) = switch_fixture();
    let mut endpoint = list["endpoints"][1].clone();
    endpoint["reasoning_override"] = json!("low");
    json!({
        "current": current, "endpoint": endpoint, "relation": relation,
        "actor_mailbox": "id_actor1", "target_mailbox": "id_targe1",
        "facts": {
            "actor": {"session": "actor1", "team": null, "role": null, "mailbox": "id_actor1"},
            "target": {"session": "targe1", "team": "team-1", "role": "worker", "mailbox": "id_targe1"}
        }
    })
}

#[test]
fn use_agent_grammar_accepts_only_one_space_separated_trailing_option() {
    assert!(
        matches!(parse(&["endpoint", "use", "ep-b", "--agent", "targe1"]).unwrap(),
        Request::Use { reasoning: None, agent: Some(agent), .. } if agent == "targe1")
    );
    assert!(
        matches!(parse(&["endpoint", "use", "ep-b", "reasoning_effort", "default", "--agent", "id_targe1"]).unwrap(),
        Request::Use { reasoning: Some(level), agent: Some(agent), .. } if level == "default" && agent == "id_targe1")
    );
    for suffix in [
        &["--agent"][..],
        &["--agent=id_targe1"],
        &["--agent", "targe1", "--agent", "id_targe1"],
        &["--agent", "targe1", "reasoning_effort", "high"],
    ] {
        let args: Vec<_> = ["endpoint", "use", "ep-b"]
            .into_iter()
            .chain(suffix.iter().copied())
            .map(str::to_owned)
            .collect();
        assert!(crate::timem_aboutme_cli::parse(&args).is_none(), "{args:?}");
    }
}

#[test]
fn use_binds_target_chain_revision_and_override_in_one_confirmation_then_sends_once() {
    let fixture = Fixture::new("use-accept");
    let (scope, _) = scope(&fixture);
    let mut runtime = HostRuntime::new(HostDecision::Accept);
    let preview = named_switch_fixture("approval_required");
    runtime.named = Some(preview.clone());
    let reply = scope
        .execute(
            parse(&[
                "endpoint",
                "use",
                "ep-b",
                "reasoning_effort",
                "high",
                "--agent",
                "targe1",
            ])
            .unwrap(),
            &mut runtime,
        )
        .unwrap();
    assert_eq!(reply["echo"], true);
    let confirms = runtime.confirms.borrow();
    assert_eq!(confirms.len(), 1);
    let text = &confirms[0];
    for needle in [
        "执行者：id_actor1",
        "目标 Agent：id_targe1",
        "ep-a → ep-c",
        "model-b",
        "rev-b",
        "low",
        "high",
    ] {
        assert!(text.contains(needle), "missing {needle}: {text}");
    }
    let commands = runtime.commands.borrow();
    assert_eq!(commands.len(), 2, "one preview and one apply");
    assert_eq!(commands[1]["ApplyCurrent"]["expected"], preview["current"]);
    let sent = commands[1]["ApplyCurrent"]["change"].as_str().unwrap();
    for needle in [
        "Level",
        "high",
        "rev-b",
        "target_override: Some",
        "low",
        "ApprovalRequired",
        "actor1",
        "targe1",
    ] {
        assert!(sent.contains(needle), "missing {needle}: {sent}");
    }
}

#[test]
fn use_approval_previews_only_compatible_target_preferences_without_rewriting_the_pin() {
    let fixture = Fixture::new("use-inheritance");
    let (scope, _) = scope(&fixture);
    for (clear, pin, global, expected) in [
        (false, "low", "high", "low"),
        (false, "obsolete", "high", "high"),
        (true, "low", "high", "high"),
        (true, "high", "obsolete", "low"),
        (false, "obsolete", "disabled", "none"),
    ] {
        let mut preview = named_switch_fixture("approval_required");
        preview["current"]["reasoning_effort_override"] = json!(global);
        preview["endpoint"]["reasoning_override"] = json!(pin);
        preview["endpoint"]["allowed_reasoning"] = json!(["none", "low", "high"]);
        let mut runtime = HostRuntime::new(HostDecision::Accept);
        runtime.named = Some(preview.clone());
        let mut args = vec!["endpoint", "use", "ep-b"];
        if clear {
            args.extend(["reasoning_effort", "default"]);
        }
        args.extend(["--agent", "targe1"]);
        scope.execute(parse(&args).unwrap(), &mut runtime).unwrap();
        let confirms = runtime.confirms.borrow();
        assert_eq!(confirms.len(), 1);
        let intent = if clear {
            "清除此接入点的覆盖，继承默认"
        } else {
            "保留目标已有覆盖"
        };
        assert!(
            confirms[0].contains(&format!("推理档：{intent} → {expected}\n")),
            "{}",
            confirms[0]
        );
        let commands = runtime.commands.borrow();
        assert_eq!(commands.len(), 2);
        let apply = &commands[1]["ApplyCurrent"];
        assert_eq!(apply["expected"], preview["current"]);
        let change = apply["change"].as_str().unwrap();
        assert!(change.contains(&format!("target_override: Some({pin:?})")));
        assert!(change.contains(if clear { "Clear" } else { "Keep" }));
    }
}

#[test]
fn use_declined_sends_nothing() {
    let fixture = Fixture::new("use-decline");
    let (scope, _) = scope(&fixture);
    let mut runtime = HostRuntime::new(HostDecision::Decline);
    runtime.named = Some(named_switch_fixture("approval_required"));
    let error = scope
        .execute(
            parse(&["endpoint", "use", "ep-b", "--agent", "targe1"]).unwrap(),
            &mut runtime,
        )
        .unwrap_err();
    assert!(
        error.contains("not_approved") || error.contains("declined"),
        "{error}"
    );
    assert_eq!(runtime.confirms.borrow().len(), 1);
    assert!(runtime
        .commands
        .borrow()
        .iter()
        .all(|c| c.get("ApplyCurrent").is_none()));
}

#[test]
fn use_direct_relations_do_not_request_confirmation() {
    let fixture = Fixture::new("use-direct");
    let (scope, _) = scope(&fixture);
    for (request, relation) in [
        (parse(&["endpoint", "use", "ep-b"]).unwrap(), None),
        (
            parse(&["endpoint", "use", "ep-b", "--agent", "targe1"]).unwrap(),
            Some("self_agent"),
        ),
        (
            parse(&["endpoint", "use", "ep-b", "--agent", "targe1"]).unwrap(),
            Some("admin_to_member"),
        ),
    ] {
        let (current, list) = switch_fixture();
        let mut runtime = HostRuntime::new(HostDecision::Decline);
        runtime.current = Some(current);
        runtime.list = Some(list);
        runtime.named = relation.map(named_switch_fixture);
        scope.execute(request, &mut runtime).unwrap();
        assert!(runtime.confirms.borrow().is_empty());
        assert_eq!(
            runtime
                .commands
                .borrow()
                .iter()
                .filter(|c| c.get("ApplyCurrent").is_some())
                .count(),
            1
        );
    }
}

#[test]
fn use_illegal_level_is_refused_before_any_confirmation() {
    let fixture = Fixture::new("use-illegal");
    let (scope, _) = scope(&fixture);
    let (current, list) = switch_fixture();
    let mut runtime = HostRuntime::new(HostDecision::Accept);
    runtime.current = Some(current);
    runtime.list = Some(list);
    let error = scope
        .execute(
            parse(&["endpoint", "use", "ep-b", "reasoning_effort", "ultra"]).unwrap(),
            &mut runtime,
        )
        .unwrap_err();
    assert_eq!(error, "session_reasoning_effort_unsupported");
    assert!(runtime.confirms.borrow().is_empty());
    assert!(runtime
        .commands
        .borrow()
        .iter()
        .all(|c| c.get("ApplyCurrent").is_none()));
}

#[test]
fn use_unknown_target_is_refused_before_any_confirmation() {
    let fixture = Fixture::new("use-missing");
    let (scope, _) = scope(&fixture);
    let (current, list) = switch_fixture();
    let mut runtime = HostRuntime::new(HostDecision::Accept);
    runtime.current = Some(current);
    runtime.list = Some(list);
    let error = scope
        .execute(parse(&["endpoint", "use", "ep-zzz"]).unwrap(), &mut runtime)
        .unwrap_err();
    assert_eq!(error, "model_endpoint_not_found");
    assert!(runtime.confirms.borrow().is_empty());
}

#[test]
fn use_without_level_keeps_the_targets_existing_override() {
    let fixture = Fixture::new("use-keep");
    let (scope, _) = scope(&fixture);
    let (current, list) = switch_fixture();
    let mut runtime = HostRuntime::new(HostDecision::Accept);
    runtime.current = Some(current);
    runtime.list = Some(list);
    scope
        .execute(parse(&["endpoint", "use", "ep-b"]).unwrap(), &mut runtime)
        .unwrap();
    let commands = runtime.commands.borrow();
    let sent = format!(
        "{}",
        commands
            .iter()
            .find(|c| c.get("ApplyCurrent").is_some())
            .unwrap()["ApplyCurrent"]["change"]
    );
    assert!(sent.contains("Keep"), "no level means keep: {sent}");
    assert!(
        !sent.contains("Clear") && !sent.contains("Level("),
        "{sent}"
    );
}

#[test]
fn use_default_clears_the_targets_override() {
    let fixture = Fixture::new("use-clear");
    let (scope, _) = scope(&fixture);
    let (current, list) = switch_fixture();
    let mut runtime = HostRuntime::new(HostDecision::Accept);
    runtime.current = Some(current);
    runtime.list = Some(list);
    scope
        .execute(
            parse(&["endpoint", "use", "ep-b", "reasoning_effort", "default"]).unwrap(),
            &mut runtime,
        )
        .unwrap();
    let commands = runtime.commands.borrow();
    let sent = format!(
        "{}",
        commands
            .iter()
            .find(|c| c.get("ApplyCurrent").is_some())
            .unwrap()["ApplyCurrent"]["change"]
    );
    assert!(
        sent.contains("Clear"),
        "explicit default means clear: {sent}"
    );
}

#[test]
fn missing_bound_revision_stops_writes_before_confirmation() {
    let fixture = Fixture::new("missing-revision");
    let (scope, _) = scope(&fixture);
    let (mut current, _) = switch_fixture();
    current["revision"] = Value::Null;
    let mut runtime = HostRuntime::new(HostDecision::Accept);
    runtime.current = Some(current);
    for args in [
        ["endpoint", "use", "ep-b"],
        ["set", "reasoning_effort", "high"],
    ] {
        assert_eq!(
            scope
                .execute(parse(&args).unwrap(), &mut runtime)
                .unwrap_err(),
            "endpoint_revision_unavailable"
        );
    }
    assert!(runtime.confirms.borrow().is_empty());
}
