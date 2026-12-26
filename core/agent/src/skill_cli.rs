//! One loopback capability per foreground shell, with no permanent daemon,
//! filesystem rendezvous, session selector, stdout protocol or shell parsing.
use crate::{diagram_cli, timem_aboutme_cli, ActionRuntime, AgentCore};
use serde::{Deserialize, Serialize};

use ring::rand::{SecureRandom, SystemRandom};
use std::{
    env,
    io::{self, Read, Write},
    net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream},
    process::Command,
    time::{Duration, Instant},
};

// Preserve the original diagram frames. Each operation is still gated by
// its own selected Skill, not merely possession of the foreground channel.
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum Request {
    Diagram(diagram_cli::Request),
    Settings(timem_aboutme_cli::Request),
}

#[derive(Clone, Debug)]
pub(crate) struct Scope {
    diagram: Option<diagram_cli::Scope>,
    settings: Option<timem_aboutme_cli::Scope>,
}
impl Scope {
    pub(crate) fn current(core: &AgentCore) -> Option<Self> {
        let diagram = diagram_cli::Scope::current(core);
        let settings = timem_aboutme_cli::Scope::current(core);
        (diagram.is_some() || settings.is_some()).then_some(Self { diagram, settings })
    }
    pub(crate) fn matches(&self, session: &str, turn: &str) -> bool {
        self.diagram
            .as_ref()
            .is_none_or(|d| d.matches(session, turn))
            && self
                .settings
                .as_ref()
                .is_none_or(|s| s.matches(session, turn))
    }
    fn execute(
        &self,
        request: Request,
        runtime: &mut dyn ActionRuntime,
    ) -> Result<serde_json::Value, String> {
        match request {
            Request::Diagram(cmd) => self
                .diagram
                .as_ref()
                .ok_or(diagram_cli::UNAVAILABLE)?
                .execute(cmd, runtime),
            Request::Settings(cmd) => self
                .settings
                .as_ref()
                .ok_or(timem_aboutme_cli::UNAVAILABLE)?
                .execute(cmd, runtime),
        }
    }
}
const CHANNEL: &str = "TIMEM_DIAGRAM_CHANNEL";
const EXE: &str = "TIMEM_CLI";
const MAX_FRAME: usize = 6 * diagram_cli::SOURCE_LIMIT as usize + 256;
const MAX_REPLY: u64 = 128 * 1024;
const DISCONNECTED: &str = "diagram_channel_closed: use a live foreground Timem command";
const READ_DEADLINE: Duration = Duration::from_secs(2);

pub(crate) fn configure(command: &mut Command, server: Option<&Server>) {
    configure_with(
        command,
        server,
        server.and_then(|_| crate::os::current_process_image()),
    );
}

/// Same contract as [`configure`], with the resolved executable supplied by the
/// caller so the fail-closed branch is testable without faking the process
/// image. `None` means the image could not be proven.
fn configure_with(
    command: &mut Command,
    server: Option<&Server>,
    executable: Option<std::path::PathBuf>,
) {
    // Do not leak an outer Timem shell's capability into nested hosts or jobs.
    command.env_remove(CHANNEL).env_remove(EXE);
    if let Some(server) = server {
        // Fail closed: without a provable executable there is no foreground
        // skill command to authorize, so the secret must not be handed out
        // either. Reported, not swallowed: a silently missing capability is
        // indistinguishable from a broken one.
        match executable {
            Some(executable) => {
                command.env(EXE, executable);
                command.env(CHANNEL, format!("{}:{}", server.port, server.secret));
            }
            None => eprintln!(
                "[timem_skill_unavailable] foreground executable could not be proven; \
                 the skill channel stays closed"
            ),
        }
    }
}

#[cfg(test)]
#[path = "../tests/unit/skill_cli_tests.rs"]
mod tests;

pub(super) struct Client {
    port: u16,
    secret: String,
}
impl Client {
    pub(crate) fn diagram() -> Result<Self, String> {
        Self::from_env(diagram_cli::UNAVAILABLE)
    }
    pub(crate) fn settings(request: timem_aboutme_cli::Request) -> Result<String, String> {
        Self::from_env(timem_aboutme_cli::UNAVAILABLE)?.send_frame(Request::Settings(request))
    }
    fn from_env(unavailable: &str) -> Result<Self, String> {
        let value = env::var(CHANNEL).map_err(|_| unavailable)?;
        let (port, secret) = value.split_once(':').ok_or(unavailable)?;
        if secret.len() != 32 || !secret.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(unavailable.into());
        }
        Ok(Self {
            port: port.parse().map_err(|_| unavailable)?,
            secret: secret.into(),
        })
    }

    pub(crate) fn send(self, request: diagram_cli::Request) -> Result<String, String> {
        self.send_frame(Request::Diagram(request))
    }
    fn send_frame(self, request: Request) -> Result<String, String> {
        let disconnected = if matches!(request, Request::Settings(_)) {
            "timem_aboutme_channel_closed"
        } else {
            DISCONNECTED
        };
        let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, self.port));
        let mut socket =
            TcpStream::connect_timeout(&addr, READ_DEADLINE).map_err(|_| disconnected)?;
        socket
            .set_write_timeout(Some(READ_DEADLINE))
            .map_err(|_| disconnected)?;
        socket
            .set_read_timeout(Some(if matches!(request, Request::Settings(_)) {
                crate::endpoint::CONFIRM_TIMEOUT + Duration::from_secs(35)
            } else {
                Duration::from_secs(12)
            }))
            .map_err(|_| disconnected)?;
        let mut body = self.secret.into_bytes();
        serde_json::to_writer(&mut body, &request).map_err(|_| "invalid_skill_request")?;
        // A transport failure after sending is not a negative acknowledgment.
        // Never replay a publish: each explicit invocation appends a new event.
        let lost_reply = || {
            match &request {
            Request::Diagram(diagram_cli::Request::Publish { id }) => format!(
                "diagram_channel_closed: publish unconfirmed; use readfile on timem://artifacts/{id} before retrying"
            ),
            Request::Diagram(_) => DISCONNECTED.into(),
            Request::Settings(_) => "timem_aboutme_result_unknown_check_before_retry".into(),
        }
        };
        socket
            .write_all(&body)
            .and_then(|_| socket.shutdown(Shutdown::Write))
            .map_err(|_| lost_reply())?;
        let mut bytes = Vec::new();
        socket
            .take(MAX_REPLY + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| lost_reply())?;
        if bytes.len() as u64 > MAX_REPLY {
            return Err(lost_reply());
        }
        let reply: Result<serde_json::Value, String> =
            serde_json::from_slice(&bytes).map_err(|_| lost_reply())?;
        reply.map(|value| value.to_string())
    }
}

struct Incoming {
    socket: TcpStream,
    body: Vec<u8>,
    since: Instant,
}
pub(crate) struct Server {
    scope: Scope,
    listener: TcpListener,
    port: u16,
    secret: String,
    incoming: Option<Incoming>,
    settings_left: u8,
    write_requested: bool,
}
impl std::fmt::Debug for Server {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SkillChannel")
    }
}
impl Server {
    pub(crate) fn open(scope: Scope) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        listener.set_nonblocking(true)?;
        let mut nonce = [0u8; 16];
        SystemRandom::new()
            .fill(&mut nonce)
            .map_err(|_| io::Error::other("skill_channel_unavailable"))?;
        Ok(Self {
            scope,
            port: listener.local_addr()?.port(),
            listener,
            secret: format!("{:032x}", u128::from_be_bytes(nonce)),
            incoming: None,
            settings_left: 32,
            write_requested: false,
        })
    }

    // Advance at most one bounded frame per ordinary foreground wait tick. An
    // idle connection or a partial write must not block shell output/cancellation.
    pub(crate) fn poll(&mut self, runtime: &mut dyn ActionRuntime) -> io::Result<()> {
        let mut input = match self.incoming.take() {
            Some(pending) if pending.since.elapsed() >= READ_DEADLINE => return Ok(()),
            Some(pending) => pending,
            None => match self.listener.accept() {
                Ok((socket, _)) => {
                    socket.set_nonblocking(true)?;
                    Incoming {
                        socket,
                        body: Vec::new(),
                        since: Instant::now(),
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(()),
                Err(e) => return Err(e),
            },
        };
        let remaining = MAX_FRAME + 1 - input.body.len();
        let read = (&mut input.socket)
            .take(remaining as u64)
            .read_to_end(&mut input.body);
        if input.body.len() > MAX_FRAME {
            return Ok(());
        }
        match read {
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                self.incoming = Some(input);
                return Ok(());
            }
            Err(e) => return Err(e),
            Ok(_) => (),
        }
        let Some(body) = input.body.strip_prefix(self.secret.as_bytes()) else {
            return Ok(());
        };
        let reply = match serde_json::from_slice(body) {
            Ok(Request::Settings(cmd)) => {
                if self.settings_left == 0 || (cmd.writes() && self.write_requested) {
                    Err("timem_aboutme_command_limit".into())
                } else {
                    self.settings_left -= 1;
                    self.write_requested |= cmd.writes();
                    self.scope.execute(Request::Settings(cmd), runtime)
                }
            }
            Ok(request) => self.scope.execute(request, runtime),
            Err(_) => Err("invalid_skill_request".into()),
        };
        // Small bounded replies only. A disconnected caller is not permission
        // to retry or duplicate a publication that was already committed.
        let bytes = serde_json::to_vec(&reply)?;
        if bytes.len() as u64 > MAX_REPLY {
            return Err(io::Error::other("skill_reply_limit"));
        }
        input.socket.write_all(&bytes)
    }
}
