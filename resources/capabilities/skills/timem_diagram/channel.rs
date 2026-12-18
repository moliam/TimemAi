//! One loopback capability per foreground shell, with no permanent daemon,
//! filesystem rendezvous, session selector, stdout protocol or shell parsing.
use super::{Request, Scope, UNAVAILABLE};
use crate::ActionRuntime;
use ring::rand::{SecureRandom, SystemRandom};
use std::{
    env,
    io::{self, Read, Write},
    net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream},
    process::Command,
    time::{Duration, Instant},
};

const CHANNEL: &str = "TIMEM_DIAGRAM_CHANNEL";
const EXE: &str = "TIMEM_CLI";
const MAX_FRAME: usize = 6 * super::SOURCE_LIMIT as usize + 256;
const MAX_REPLY: u64 = 8192;
const DISCONNECTED: &str = "diagram_channel_closed: use a live foreground Timem command";
const READ_DEADLINE: Duration = Duration::from_secs(2);

pub(crate) fn configure(command: &mut Command, server: Option<&Server>) {
    // Do not leak an outer Timem shell's capability into nested hosts or jobs.
    command.env_remove(CHANNEL).env_remove(EXE);
    if let Some(server) = server {
        command
            .env(EXE, &server.executable)
            .env(CHANNEL, format!("{}:{}", server.port, server.secret));
    }
}

pub(super) struct Client {
    port: u16,
    secret: String,
}
impl Client {
    pub(super) fn from_env() -> Result<Self, String> {
        let value = env::var(CHANNEL).map_err(|_| UNAVAILABLE)?;
        let (port, secret) = value.split_once(':').ok_or(UNAVAILABLE)?;
        if secret.len() != 32 || !secret.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(UNAVAILABLE.into());
        }
        Ok(Self {
            port: port.parse().map_err(|_| UNAVAILABLE)?,
            secret: secret.into(),
        })
    }

    pub(super) fn send(self, request: Request) -> Result<String, String> {
        let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, self.port));
        let mut socket =
            TcpStream::connect_timeout(&addr, READ_DEADLINE).map_err(|_| DISCONNECTED)?;
        socket
            .set_write_timeout(Some(READ_DEADLINE))
            .map_err(|_| DISCONNECTED)?;
        socket
            .set_read_timeout(Some(Duration::from_secs(12)))
            .map_err(|_| DISCONNECTED)?;
        let mut body = self.secret.into_bytes();
        serde_json::to_writer(&mut body, &request).map_err(|_| "invalid_diagram_request")?;
        // A transport failure after sending is not a negative acknowledgment.
        // Never replay a publish: each explicit invocation appends a new event.
        let lost_reply = || {
            match &request {
            Request::Publish { id } => format!(
                "diagram_channel_closed: publish unconfirmed; use readfile on timem://artifacts/{id} before retrying"
            ),
            Request::Draw { .. } => DISCONNECTED.into(),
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
    executable: std::path::PathBuf,
    incoming: Option<Incoming>,
}
impl std::fmt::Debug for Server {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DiagramChannel")
    }
}
impl Server {
    pub(crate) fn open(scope: Scope) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        listener.set_nonblocking(true)?;
        let mut nonce = [0u8; 16];
        SystemRandom::new()
            .fill(&mut nonce)
            .map_err(|_| io::Error::other("diagram_channel_unavailable"))?;
        Ok(Self {
            scope,
            port: listener.local_addr()?.port(),
            listener,
            secret: format!("{:032x}", u128::from_be_bytes(nonce)),
            executable: env::current_exe()?,
            incoming: None,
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
            Ok(request) => self.scope.execute(request, runtime),
            Err(_) => Err("invalid_diagram_request".into()),
        };
        // Small bounded replies only. A disconnected caller is not permission
        // to retry or duplicate a publication that was already committed.
        let bytes = serde_json::to_vec(&reply)?;
        if bytes.len() as u64 > MAX_REPLY {
            return Err(io::Error::other("diagram_reply_limit"));
        }
        input.socket.write_all(&bytes)
    }
}
