//! The built-in Skill's command line is compiled into the product, not registered
//! in the model tool catalog. Installed Markdown is never executable code.
use crate::{
    diagram, session_store::SessionStore, ActionRuntime, AgentCore, CoreSessionState, CoreTopic,
    CoreTopicEvent,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    io::{self, Read},
    path::PathBuf,
    sync::{
        atomic::{AtomicU8, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

use crate::skill_cli::Client;

const HELP: &str = "timem diagram — check and publish a diagram in the current Timem Session

  timem diagram draw mermaid    Read raw UTF-8 Mermaid from stdin; return a checked draft ID
  timem diagram draw svg        Read restricted UTF-8 SVG from stdin; return a checked draft ID
  timem diagram publish <id>    Publish a saved draft; return its Markdown reference

Run in an approved foreground shell of the current Agent; the built-in timem_diagram Skill is always on.
Use the TIMEM_CLI executable provided by Timem. No workspace, session or credentials to specify.
JSON results on stdout, errors on stderr. Never publish a failed draft.";
pub(crate) const UNAVAILABLE: &str =
    "diagram_unavailable: run in an approved foreground Timem shell of the current Agent (the built-in timem_diagram Skill is always on; no switch is involved)";
pub(crate) const SOURCE_LIMIT: u64 = 36000;

#[derive(Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "lowercase", deny_unknown_fields)]
pub(crate) enum Request {
    Draw { format: String, source: String },
    Publish { id: String },
}

/// Entry point for `timem diagram`; help and argument errors need no running Host.
pub fn run(args: &[String]) -> Result<String, String> {
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        [] | ["--help" | "-h" | "help"] | ["draw" | "publish", "--help" | "-h"] => Ok(HELP.into()),
        ["draw", format @ ("mermaid" | "svg")] => {
            let channel = Client::diagram()?;
            let mut source = String::new();
            io::stdin()
                .lock()
                .take(SOURCE_LIMIT + 3)
                .read_to_string(&mut source)
                .map_err(|_| "invalid_diagram_input: expected UTF-8 stdin")?;
            // A UTF-8 BOM is shell transport, never diagram content: Windows
            // PowerShell prefixes native-process stdin with one whenever the
            // user's `$OutputEncoding` is a BOM-emitting UTF8Encoding, and a
            // profile-level setting stacked on a command-level one yields
            // more than one. Strip them all.
            while source.starts_with('\u{feff}') {
                source.replace_range(..3, "");
            }
            // A here-document or PowerShell here-string contributes a line terminator.
            if source.ends_with('\n') {
                source.pop();
                if source.ends_with('\r') {
                    source.pop();
                }
            }
            if source.len() as u64 > SOURCE_LIMIT || source.trim().is_empty() {
                return Err("invalid_diagram_input: empty or oversized stdin".into());
            }
            channel.send(Request::Draw {
                format: (*format).into(),
                source,
            })
        }
        ["publish", id] if diagram::valid_id(id) => {
            Client::diagram()?.send(Request::Publish { id: (*id).into() })
        }
        ["publish", _] => Err("invalid_artifact_id".into()),
        _ => Err("invalid_diagram_arguments: see timem diagram --help".into()),
    }
}

#[derive(Debug, Default)]
pub(crate) struct Budget {
    draws: AtomicU8,
    publications: AtomicU8,
}

// AtomicU8::try_update is not stable on the minimum Rust release. Reserve
// only below the limit, retrying only if another command changed the count.
fn reserve(counter: &AtomicU8, limit: u8) -> bool {
    let mut used = counter.load(Ordering::Relaxed);
    while used < limit {
        match counter.compare_exchange(used, used + 1, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => return true,
            Err(actual) => used = actual,
        }
    }
    false
}

#[derive(Clone, Debug)]
pub(crate) struct Scope {
    memory_dir: PathBuf,
    session: String,
    turn: String,
    renderer: diagram::Renderer,
    budget: Arc<Budget>,
}

impl Scope {
    pub(crate) fn current(core: &AgentCore) -> Option<Self> {
        if !core.diagram_selected {
            return None;
        }
        Some(Self {
            memory_dir: core.memory_dir.clone(),
            session: core.current_session_id.clone()?,
            turn: core.current_action_turn_id.clone()?,
            renderer: core.diagram_renderer?,
            budget: core.diagram_budget.clone(),
        })
    }

    pub(crate) fn matches(&self, session: &str, turn: &str) -> bool {
        self.session == session && self.turn == turn
    }

    pub(crate) fn execute(
        &self,
        request: Request,
        runtime: &mut dyn ActionRuntime,
    ) -> Result<Value, String> {
        match request {
            Request::Draw { format, source } => self.draw(&format, &source, runtime),
            Request::Publish { id } => self.publish(&id, runtime),
        }
    }

    pub(crate) fn draw(
        &self,
        format: &str,
        source: &str,
        runtime: &mut dyn ActionRuntime,
    ) -> Result<Value, String> {
        if runtime.should_cancel() {
            return Err("cancelled".into());
        }
        if !reserve(&self.budget.draws, diagram::MAX_DRAWS) {
            return Err("draw_limit: publish an existing draft or use text".into());
        }
        let check = match format {
            "svg" => {
                let size = diagram::validate(source).map_err(|e| format!("invalid_svg: {e}"))?;
                let result = diagram::probe(self.session.clone(), source, size, runtime)?;
                runtime.on_core_topic_events(std::slice::from_ref(&result));
                match result.payload["status"].as_str() {
                    Some("checked") => {
                        json!({"verified":result.payload["verified"],"width":size.0,"height":size.1})
                    }
                    Some("cancelled") => return Err("cancelled".into()),
                    _ => return Err(diagram::RENDER_FAILED.into()),
                }
            }
            "mermaid" => {
                if !diagram::valid_mermaid_size(source) {
                    return Err("invalid_mermaid: pass 1–12000 UTF-16 units of raw Mermaid".into());
                }
                let deadline = Instant::now() + Duration::from_secs(5);
                let result = self.renderer.check(source, deadline);
                if runtime.should_cancel() {
                    return Err("cancelled".into());
                }
                if Instant::now() >= deadline {
                    return Err("render_timeout: split the diagram".into());
                }
                match result
                    .ok()
                    .filter(|s| s.len() <= 1024)
                    .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                {
                    Some(check) if check["ok"] == true => check,
                    Some(check) if check["ok"] == false => {
                        return Err(format!("invalid_mermaid: {check}"))
                    }
                    _ => return Err("renderer_failure: verification unavailable".into()),
                }
            }
            _ => return Err("invalid_diagram_format".into()),
        };
        if runtime.should_cancel() {
            return Err("cancelled".into());
        }
        let id = SessionStore::new(&self.memory_dir).save_diagram(&self.session, format, source)?;
        Ok(
            json!({"ok":true, "status":"draft", "id":id, "uri":format!("timem://artifacts/{id}"), "format":format, "check":check}),
        )
    }

    pub(crate) fn publish(
        &self,
        id: &str,
        runtime: &mut dyn ActionRuntime,
    ) -> Result<Value, String> {
        if runtime.should_cancel() {
            return Err("cancelled".into());
        }
        if !reserve(&self.budget.publications, diagram::MAX_PUBLICATIONS) {
            return Err("publication_limit: use text".into());
        }
        let format = SessionStore::new(&self.memory_dir)
            .publish_diagram(&self.session, id)
            .inspect_err(|_| {
                self.budget.publications.fetch_sub(1, Ordering::Relaxed);
            })?;
        runtime.on_core_topic_events(&[CoreTopicEvent::new(
            &self.session,
            CoreTopic::new(diagram::PUBLISHED, json!({})),
            CoreSessionState::Running,
            json!({"id":id,"format":format}),
        )]);
        Ok(
            json!({"ok":true,"status":"published", "format":format, "id":id,
            "uri":format!("timem://artifacts/{id}"), "reference":crate::artifacts::reference(id)}),
        )
    }
}
