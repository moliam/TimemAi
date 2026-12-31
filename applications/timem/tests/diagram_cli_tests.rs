//! Exercise the shipping binary from the same shell and approval path as a model.
use agent_core::{
    diagram, session_store::SessionStore, skills::SkillLocations, ActionRuntime, AgentCore,
    CapabilityProbeSource, CoreProfile, CoreStep, CoreTopicEvent, InteractionProfile, LlmResponse,
    NativeToolCall, ToolCallMode, UsageStats,
};
use serde_json::json;
use std::{fs, process::Command};

const BIN: &str = env!("CARGO_BIN_EXE_timem");
const ID: &str = "art_0123456789abcdef0123456789abcdef";

#[test]
fn diagram_cli_help_and_out_of_session_errors_do_not_start_a_host() {
    let invoke = |args: &[&str]| {
        Command::new(BIN)
            .env_remove("TIMEM_DIAGRAM_CHANNEL")
            .arg("diagram")
            .args(args)
            .output()
            .unwrap()
    };
    let help = invoke(&["--help"]);
    let text = String::from_utf8(help.stdout).unwrap();
    assert!(help.status.success() && text.contains("draw") && text.contains("publish"));
    assert!(text.contains("current Timem Agent"));
    for (args, reason) in [
        (&["draw", "svg"][..], "diagram_unavailable"),
        (&["publish", ID], "diagram_unavailable"),
        (&["publish", "../other"], "invalid_artifact_id"),
        (
            &["publish", ID, "--session", "other"],
            "invalid_diagram_arguments",
        ),
        (
            &["draw", "svg", "--space", "other"],
            "invalid_diagram_arguments",
        ),
    ] {
        let result = invoke(args);
        assert!(!result.status.success() && result.stdout.is_empty());
        assert!(String::from_utf8_lossy(&result.stderr).contains(reason));
    }
}

#[tokio::test]
async fn diagram_cli_reports_lost_publication_receipt_without_retrying() {
    use std::time::Duration;
    use tokio::{io::AsyncReadExt, net::TcpListener, task, time::timeout};

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let client = task::spawn_blocking(move || {
        Command::new(BIN)
            .env(
                "TIMEM_DIAGRAM_CHANNEL",
                format!("{}:{:032x}", addr.port(), 1),
            )
            .args(["diagram", "publish", ID])
            .output()
            .unwrap()
    });
    // From the CLI's perspective the worker may have committed before the
    // connection dropped. Replaying would append another publication.
    timeout(Duration::from_secs(5), async {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut request = String::new();
        stream.read_to_string(&mut request).await.unwrap();
        assert!(request.contains(ID));
    })
    .await
    .unwrap();
    let output = client.await.unwrap();
    assert!(!output.status.success() && output.stdout.is_empty());
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(
        error.contains("unconfirmed") && error.contains(&format!("timem://artifacts/{ID}")),
        "{error}"
    );
    assert_eq!(
        listener.into_std().unwrap().accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

#[derive(Default)]
struct Runtime {
    probes: usize,
    published: Vec<String>,
}
impl ActionRuntime for Runtime {
    fn should_cancel(&mut self) -> bool {
        false
    }
    fn request_diagram_review(&mut self, _: &CoreTopicEvent) -> Option<agent_core::TopicReply> {
        self.probes += 1;
        None
    }
    fn on_core_topic_events(&mut self, events: &[CoreTopicEvent]) {
        for event in events.iter().filter(|e| e.topic.name == diagram::PUBLISHED) {
            assert_eq!(event.session_id, "abc123");
            self.published
                .push(event.payload["id"].as_str().unwrap().into());
        }
    }
}

fn shell(commands: &[&str]) -> LlmResponse {
    LlmResponse {
        content: String::new(),
        tool_calls: commands
            .iter()
            .enumerate()
            .map(|(i, cmd)| {
                let arguments = json!({"cmd":cmd,"timeout_ms":15000});
                NativeToolCall {
                    assistant_continuation: None,
                    id: format!("call_{i}"),
                    name: agent_core::os::local_shell_tool_name().into(),
                    raw_arguments: arguments.to_string(),
                    arguments,
                }
            })
            .collect(),
        model_name: "test".into(),
        usage: UsageStats::zero(),
        truncated: false,
    }
}

fn session(
    label: &str,
) -> (
    std::path::PathBuf,
    AgentCore,
    agent_core::skills::SkillLibrary,
) {
    let root = std::env::temp_dir().join(format!("timem diagram {label} {}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let store = SessionStore::new(&root);
    let library = store
        .skill_library("abc123", SkillLocations::from(None).with_builtin_skills())
        .unwrap();
    library.initialize().unwrap();
    let mut core = AgentCore::new(
        "test",
        CoreProfile {
            model: "test".into(),
        },
        &root,
    );
    core.set_interaction_profile(&InteractionProfile {
        api_protocol: "openai_compatible".into(),
        model: "test".into(),
        gateway: "test".into(),
        requested_mode: ToolCallMode::Native,
        resolved_mode: ToolCallMode::Native,
        active_prompt_protocol: "json".into(),
        parallel_supported: true,
        parallel_enabled: true,
        source: CapabilityProbeSource::Explicit,
        reason: "test".into(),
        probe_latency_ms: None,
        observed_tool_calls: 2,
    });
    core.change_prompt_cwd(root.to_str().unwrap()).unwrap();
    core.bind_diagram_renderer("test");
    core.bind_skill_library(library.clone());
    core.record_turn_start_audit(&root.join("audit"), "abc123", "t", "test");
    core.begin_turn("test", None);
    (root, core, library)
}

#[test]
fn diagram_cli_uses_current_session_for_parallel_local_commands() {
    let (root, mut core, library) = session("approval");
    let store = SessionStore::new(&root);
    let mut runtime = Runtime::default();
    // current_exe is this test harness, so call the product explicitly. The
    // browser suite separately exercises the injected executable path.
    // Unix deliberately delivers the source behind two UTF-8 BOMs: the CLI
    // must treat BOMs as shell transport rather than diagram content, and a
    // profile-level BOM-emitting `$OutputEncoding` stacked on a command-level
    // one yields more than one. Windows pins `$OutputEncoding` to a BOM-less
    // UTF-8 so the input no longer depends on the runner profile; the CLI's
    // BOM handling is the same code on both platforms.
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 100"><circle cx="80" cy="50" r="20"/></svg>"#;
    #[cfg(unix)]
    let (draw, publish, noise) = {
        let bin = BIN.replace('\'', "'\\''");
        (
            format!("printf '\\xef\\xbb\\xbf\\xef\\xbb\\xbf%s' '{svg}' | '{bin}' diagram draw svg"),
            format!("'{bin}' diagram publish"),
            format!("echo 'timem diagram publish {ID}'"),
        )
    };
    #[cfg(windows)]
    let (draw, publish, noise) = {
        let bin = BIN.replace('\'', "''");
        (
            format!(
                "$OutputEncoding = [Text.UTF8Encoding]::new($false); '{svg}' | & '{bin}' diagram draw svg; exit $LASTEXITCODE"
            ),
            format!("& '{bin}' diagram publish"),
            format!("Write-Output 'timem diagram publish {ID}'"),
        )
    };
    let step = core.apply_model_response_with_action_runtime(shell(&[&draw, &noise]), &mut runtime);
    assert!(matches!(step, CoreStep::NeedModel { .. }));
    let results = core
        .model_interaction_request("")
        .native_exchanges
        .pop()
        .unwrap()
        .results;
    assert_eq!(runtime.probes, 1, "{results:?}");
    assert!(runtime.published.is_empty());
    let id = results[0]
        .content
        .split_once("timem://artifacts/")
        .unwrap()
        .1[..36]
        .to_owned();
    assert!(store.published_diagram("abc123", &id).is_err());
    let publish = format!("{publish} {id}");
    assert!(matches!(
        core.apply_model_response_with_action_runtime(shell(&[&publish]), &mut runtime),
        CoreStep::NeedModel { .. }
    ));
    assert_eq!(runtime.published, [id.as_str()]);
    assert_eq!(store.published_diagram("abc123", &id).unwrap().source, svg);
    core.apply_model_response_with_action_runtime(shell(&[&noise, &publish]), &mut runtime);
    assert_eq!(runtime.published, [id.as_str(), id.as_str()]);
    // The diagram Skill is a built-in and always on: switching it off is
    // refused at the system level and nothing changes on disk.
    let entry = library
        .catalog(&root)
        .unwrap()
        .directories
        .into_iter()
        .flat_map(|d| d.entries)
        .find(|e| e.name == "timem_diagram")
        .unwrap();
    assert_eq!(
        store
            .default_skills(SkillLocations::from(None).with_builtin_skills())
            .toggle(&entry.id, false)
            .unwrap_err(),
        "skill_builtin_managed"
    );
    assert!(!store.root().join("default_skills.json").exists());
    core.bind_skill_library(library);
    core.apply_model_response_with_action_runtime(shell(&[&publish]), &mut runtime);
    assert_eq!(
        runtime.published.len(),
        3,
        "a refused switch-off never removes the CLI"
    );
    // Without the bundled document the same command is still refused: the
    // product without the built-in never exposes the diagram channel.
    let unstyled = store
        .skill_library("abc123", SkillLocations::from(None))
        .unwrap();
    unstyled.initialize().unwrap();
    core.bind_skill_library(unstyled);
    core.apply_model_response_with_action_runtime(shell(&[&publish]), &mut runtime);
    assert_eq!(runtime.published.len(), 3);
    let result = core
        .model_interaction_request("")
        .native_exchanges
        .pop()
        .unwrap();
    assert!(result.results[0].content.contains("diagram_unavailable"));
    drop(core);
    fs::remove_dir_all(&root).unwrap();
}

#[cfg(unix)]
#[test]
fn diagram_cli_rejects_invalid_capability_and_expires_after_handoff() {
    let (root, mut core, _) = session("lifetime");
    let mut runtime = Runtime::default();
    let (tx, rx) = std::sync::mpsc::sync_channel(2);
    core.set_shell_job_exit_listener(move |job| {
        tx.try_send(job.stderr.clone()).unwrap();
    });
    let publish = format!("'{}' diagram publish {ID}", BIN.replace('\'', "'\\''"));
    // A live job with a different nonce must not even reach artifact lookup.
    let bad = format!(
        r#"TIMEM_DIAGRAM_CHANNEL="${{TIMEM_DIAGRAM_CHANNEL%%:*}}:00000000000000000000000000000000" {publish}"#
    );
    core.apply_model_response_with_action_runtime(shell(&[&bad]), &mut runtime);
    let result = core
        .model_interaction_request("")
        .native_exchanges
        .pop()
        .unwrap();
    assert!(result.results[0].content.contains("diagram_channel_closed"));
    for (background, expected) in [
        (true, "diagram_unavailable"),
        (false, "diagram_channel_closed"),
    ] {
        // A background child gets no capability. A promoted foreground job has
        // the original environment but must no longer reach the worker.
        let mut call = shell(&[&format!("sleep 0.3; {publish}")]);
        call.tool_calls[0].arguments["background"] = json!(background);
        call.tool_calls[0].arguments["timeout_ms"] = json!(30);
        call.tool_calls[0].raw_arguments = call.tool_calls[0].arguments.to_string();
        core.apply_model_response_with_action_runtime(call, &mut runtime);
        let stderr = rx.recv_timeout(std::time::Duration::from_secs(4)).unwrap();
        assert!(stderr.contains(expected), "{stderr}");
    }
    assert!(runtime.published.is_empty());
    drop(core);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn timem_aboutme_cli_is_scoped_and_requires_fresh_confirmation() {
    use agent_core::{endpoint::Command as Op, timem_aboutme_cli::Change, HostDecision};
    use serde_json::Value;
    #[derive(Default)]
    struct Settings {
        accept: bool,
        confirmations: usize,
        writes: usize,
        cwd: std::path::PathBuf,
        toggle_id: std::cell::RefCell<String>,
        library: Option<agent_core::skills::SkillLibrary>,
    }
    impl ActionRuntime for Settings {
        fn should_cancel(&mut self) -> bool {
            false
        }
        fn confirm_endpoint(&mut self, event: &CoreTopicEvent) -> HostDecision {
            assert_eq!(event.session_id, "abc123");
            let message = event.payload["request"]["message"].as_str().unwrap();
            // One confirmation per write, naming exactly what changes and that
            // it is scoped to this Agent only.
            assert!(message.contains("仅修改当前 Agent"));
            assert!(message.contains("medium") && message.contains("high"));
            self.confirmations += 1;
            if self.accept {
                HostDecision::Accept
            } else {
                HostDecision::Decline
            }
        }
        fn endpoint_command(&mut self, cmd: Op) -> Result<Value, String> {
            // This fixture represents a resolved binding: the Host `Current`
            // projection carries the definition revision, which the CLI checks
            // before any reasoning level (a readable binding whose shared
            // definition is unavailable reports a null revision instead).
            let before = json!({"endpoint_id":"test","revision":"r1","model":"fixture","reasoning_effort":"medium","allowed_reasoning":["medium","high"]});
            match cmd {
                Op::Current => Ok(before),
                Op::List { offset: 0 } => Ok(json!({"endpoints":[]})),
                Op::ToggleSkill {
                    id,
                    enabled,
                    expected,
                } => {
                    assert_eq!(id.as_str(), self.toggle_id.borrow().as_str());
                    assert_eq!(expected["enabled"], !enabled);
                    // The CLI reports the directory it resolved, so compare
                    // against the same canonical form: on macOS `/var` is a
                    // symlink to `/private/var`, and Windows adds a verbatim
                    // prefix, so the raw fixture path never matches.
                    assert_eq!(expected["cwd"], json!(self.cwd.canonicalize().unwrap()));
                    self.writes += 1;
                    self.library
                        .as_ref()
                        .unwrap()
                        .toggle(&self.cwd, &id, enabled)?;
                    Ok(json!({"result": {"kind": "changed"}}))
                }
                Op::ApplyCurrent {
                    expected,
                    change: Change::Reasoning(Some(level)),
                } => {
                    assert_eq!(expected, before);
                    assert_eq!(level, "high");
                    self.writes += 1;
                    Ok(json!({"reasoning_effort":level}))
                }
                _ => panic!("unexpected operation"),
            }
        }
    }
    for args in [
        &["self", "get"][..],
        &["self", "get", "--session", "other"],
        &["self", "set", "bash_approval", "approve"],
        &["self", "set", "builtin_skill", "off"],
    ] {
        let result = Command::new(BIN)
            .env_remove("TIMEM_DIAGRAM_CHANNEL")
            .args(args)
            .output()
            .unwrap();
        assert!(!result.status.success() && result.stdout.is_empty());
    }
    let (root, mut core, _library) = session("timem-aboutme");
    // One ordinary user Skill next to the builtins: it is listed and toggleable.
    let user_home = root.join("home");
    let ordinary = user_home.join(".claude").join("skills").join("ordinary");
    fs::create_dir_all(&ordinary).unwrap();
    fs::write(
        ordinary.join("SKILL.md"),
        "---\nname: ordinary\ndescription: an ordinary test Skill\n---\n# ordinary\n",
    )
    .unwrap();
    let library = SessionStore::new(&root)
        .skill_library(
            "abc123",
            SkillLocations::from(Some(user_home)).with_builtin_skills(),
        )
        .unwrap();
    core.bind_skill_library(library.clone());
    let mut runtime = Settings {
        cwd: root.clone(),
        library: Some(library.clone()),
        ..Settings::default()
    };
    let foreground = |core: &mut AgentCore, runtime: &mut Settings, args: &str| {
        #[cfg(unix)]
        let cmd = format!("'{}' {args}", BIN.replace('\'', "'\\''"));
        #[cfg(windows)]
        let cmd = format!("& '{}' {args}; exit $LASTEXITCODE", BIN.replace('\'', "''"));
        core.apply_model_response_with_action_runtime(shell(&[&cmd]), runtime)
    };
    let latest_output = |core: &mut AgentCore| {
        core.model_interaction_request("")
            .native_exchanges
            .pop()
            .unwrap()
            .results
            .remove(0)
            .content
    };
    let call = |core: &mut AgentCore, runtime: &mut Settings, args: &str| {
        foreground(core, runtime, args);
        latest_output(core)
    };
    let set = "self set reasoning_effort high";
    assert!(call(&mut core, &mut runtime, set).contains("timem_aboutme_unavailable"));
    core.enable_endpoint_authoring();
    let id = library
        .catalog(&root)
        .unwrap()
        .directories
        .into_iter()
        .flat_map(|d| d.entries)
        .find(|e| e.name == "timem_diagram")
        .unwrap()
        .id;
    // Built-ins are always on: the system-level switch is refused before any
    // write, and the CLI keeps working for this Agent.
    assert_eq!(
        SessionStore::new(&root)
            .default_skills(SkillLocations::from(None).with_builtin_skills())
            .toggle(&id, false)
            .unwrap_err(),
        "skill_builtin_managed"
    );
    core.bind_skill_library(library.clone());
    // Positive control: the diagram CLI is reached and answers with its own
    // argument error for a malformed id — not the unavailable refusal.
    let out = call(&mut core, &mut runtime, "diagram publish not-an-artifact");
    assert!(
        out.contains("invalid_artifact_id") && !out.contains("diagram_unavailable"),
        "the always-on built-in still reaches the diagram CLI: {out}"
    );
    // A well-formed id that was never published reaches the artifact store:
    // not found, not the unavailable refusal.
    let out = call(&mut core, &mut runtime, &format!("diagram publish {ID}"));
    assert!(
        out.contains("artifact_not_found") && !out.contains("diagram_unavailable"),
        "a refused switch-off never removes the CLI: {out}"
    );
    let listed = |core: &mut AgentCore, runtime: &mut Settings| {
        let out = call(core, runtime, "self skills");
        let out = serde_json::from_str::<Value>(&out).unwrap();
        // The shell tool result wraps the CLI stdout twice (tool_output → stdout string).
        let out = &out["action_result"]["tool_output"]["stdout"];
        let out = serde_json::from_str::<Value>(out.as_str().unwrap()).unwrap();
        assert_eq!(
            out["note"],
            "builtin Skills are always on, are not listed and cannot be toggled here; catalog reflects saved selections"
        );
        out["catalog"]["directories"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|d| d["entries"].as_array().unwrap())
            .map(|e| {
                (
                    e["id"].as_str().unwrap().to_string(),
                    e["enabled"].as_bool().unwrap(),
                )
            })
            .collect::<Vec<_>>()
    };
    let (ordinary, _) = listed(&mut core, &mut runtime).pop().unwrap();
    assert_ne!(
        ordinary, "ordinary",
        "toggle takes the listed catalog id, not the name"
    );
    *runtime.toggle_id.borrow_mut() = ordinary.clone();
    // A builtin id is not an ordinary Skill of this Agent: refused before any confirmation.
    let skills = call(
        &mut core,
        &mut runtime,
        "self skill toggle timem-aboutme on",
    );
    assert!(
        skills.contains("skill_not_found") && runtime.confirmations == 0,
        "{skills}"
    );
    // The target state is already in effect: stale, no confirmation.
    let skills = call(
        &mut core,
        &mut runtime,
        &format!("self skill toggle {ordinary} off"),
    );
    assert!(
        skills.contains("skill_stale") && runtime.confirmations == 0,
        "{skills}"
    );
    assert!(call(&mut core, &mut runtime, "self get").contains("medium"));
    assert!(call(&mut core, &mut runtime, "self endpoint list").contains("endpoints"));
    // A level outside the bound endpoint's allowance is refused before any
    // confirmation (fail closed); the Host projection here carries the
    // revision, so this reaches the reasoning check rather than the
    // revision gate.
    let confirmations_before = runtime.confirmations;
    let refused = call(&mut core, &mut runtime, "self set reasoning_effort low");
    assert!(refused.contains("unsupported"), "{refused}");
    assert_eq!(
        runtime.confirmations, confirmations_before,
        "an unsupported level never asks for confirmation"
    );
    assert!(call(&mut core, &mut runtime, set).contains("endpoint_not_approved"));
    assert_eq!((runtime.confirmations, runtime.writes), (1, 0));
    assert_eq!(
        listed(&mut core, &mut runtime),
        [(ordinary.clone(), false)],
        "invalid Skill writes and declined reasoning writes save nothing"
    );
    let skill_row = "[\"ordinary\",\"an ordinary test Skill\",";
    assert!(!core.render_prompt().contains(skill_row));
    let CoreStep::NeedModel { prompt, .. } = foreground(
        &mut core,
        &mut runtime,
        &format!("self skill toggle {ordinary} on"),
    ) else {
        panic!("Skill enable did not continue the same Turn");
    };
    let result = latest_output(&mut core);
    assert!(
        result.contains("next_request") && result.contains("changed"),
        "{result}"
    );
    assert!(
        prompt.contains(skill_row),
        "next request omits enabled Skill"
    );
    assert_eq!((runtime.confirmations, runtime.writes), (1, 1));
    let catalog = library.self_catalog(&root).unwrap();
    let entry = catalog
        .directories
        .iter()
        .flat_map(|d| &d.entries)
        .find(|e| e.id == ordinary)
        .unwrap();
    let arguments = json!({"path": entry.path});
    let mut read = shell(&[]);
    read.tool_calls.push(NativeToolCall {
        assistant_continuation: None,
        id: "read_ordinary_skill".into(),
        name: "readfile".into(),
        raw_arguments: arguments.to_string(),
        arguments,
    });
    assert!(matches!(
        core.apply_model_response_with_action_runtime(read, &mut runtime),
        CoreStep::NeedModel { .. }
    ));
    assert!(latest_output(&mut core).contains("# ordinary"));
    assert_eq!(listed(&mut core, &mut runtime), [(ordinary.clone(), true)]);
    let CoreStep::NeedModel { prompt, .. } = foreground(
        &mut core,
        &mut runtime,
        &format!("self skill toggle {ordinary} off"),
    ) else {
        panic!("Skill disable did not continue the same Turn");
    };
    assert!(
        !prompt.contains(skill_row),
        "next request still indexes disabled Skill"
    );
    assert!(latest_output(&mut core).contains("next_request"));
    assert_eq!(listed(&mut core, &mut runtime), [(ordinary, false)]);
    assert_eq!((runtime.confirmations, runtime.writes), (1, 2));
    runtime.accept = true;
    let result = call(&mut core, &mut runtime, set);
    assert!(result.contains("high"), "{result}");
    assert_eq!((runtime.confirmations, runtime.writes), (2, 3));
    fs::remove_dir_all(root).unwrap();
}
