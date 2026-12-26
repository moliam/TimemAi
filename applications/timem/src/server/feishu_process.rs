//! Local lark-cli probes and the single owned managed gateway process.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{io, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt},
    process::{Child, Command},
    time::timeout,
};

const PROBE_LIMIT: usize = 128 * 1024;
const PROBE_TIMEOUT: Duration = Duration::from_secs(5);
const START_TIMEOUT: Duration = Duration::from_secs(12);
const EVENT: &str = "im.message.receive_v1";
/// The one user-identity call lark-cli refreshes a lapsed user access token
/// for; `profile list`, `auth status` and `whoami` only report the status.
const USER_INFO: &str = "/open-apis/authen/v1/user_info";
/// Refresh calls per list, so a CLI that hangs on `api` holds the settings
/// projection for at most `REFRESH_BUDGET × PROBE_TIMEOUT` instead of one
/// timeout per profile.
const REFRESH_BUDGET: usize = 4;

#[derive(Serialize, Deserialize)]
#[serde(rename_all(deserialize = "camelCase"))]
pub(super) struct Profile {
    pub name: String,
    pub app_id: String,
    #[serde(rename(deserialize = "user"))]
    pub user_name: Option<String>,
    #[serde(skip_deserializing)]
    pub ready: bool,
    #[serde(skip_serializing)]
    pub(super) token_status: Option<String>,
}

pub(super) struct Identity {
    pub profile: String,
    pub app_id: String,
    pub user_open_id: String,
    pub user_name: Option<String>,
    bot_open_id: String,
    bot_name: String,
}

async fn limited(input: impl AsyncRead + Unpin, limit: usize) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    input
        .take((limit + 1) as u64)
        .read_to_end(&mut bytes)
        .await?;
    if bytes.len() > limit {
        return Err(io::Error::other("CLI output limit"));
    }
    Ok(bytes)
}

/// `lark-cli` from `PATH`, or the configured absolute path: desktop launches
/// often inherit a `PATH` without the package manager's bin directory.
fn cli() -> String {
    std::env::var("TIMEM_FEISHU_CLI_PATH").unwrap_or_else(|_| "lark-cli".to_owned())
}

async fn probe(profile: Option<&str>, args: &[&str]) -> Result<Value, &'static str> {
    let mut command = Command::new(cli());
    if let Some(name) = profile {
        command.args(["--profile", name]);
    }
    #[cfg(unix)]
    command.process_group(0);
    let child = command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| "feishu_cli_unavailable")?;
    let mut probe = Gateway { child };
    let out = probe.child.stdout.take().ok_or("feishu_cli_incompatible")?;
    let err = probe.child.stderr.take().ok_or("feishu_cli_incompatible")?;
    match timeout(PROBE_TIMEOUT, async {
        let (out, err) = tokio::try_join!(limited(out, PROBE_LIMIT), limited(err, PROBE_LIMIT))?;
        Ok::<_, io::Error>((out, err, probe.child.wait().await?))
    })
    .await
    {
        Ok(Ok((out, _, status))) if status.success() => {
            serde_json::from_slice(&out).map_err(|_| "feishu_cli_incompatible")
        }
        Ok(Ok(_)) => Err("feishu_cli_probe_failed"),
        result => {
            probe.stop().await;
            Err(if result.is_err() {
                "feishu_cli_timeout"
            } else {
                "feishu_cli_incompatible"
            })
        }
    }
}

pub(super) fn app_id_shape(value: &str) -> bool {
    identifier(value, "cli_") && value.len() <= 64
}

fn identifier(value: &str, prefix: &str) -> bool {
    value.strip_prefix(prefix).is_some_and(|tail| {
        !tail.is_empty()
            && tail.len() <= 128
            && tail
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
    })
}

/// One bounded user-identity call. Its success is the proof that the sign-in
/// works now, whatever the reported status said.
async fn refresh_user_token(name: &str) -> bool {
    probe(
        Some(name),
        &["api", "GET", USER_INFO, "--as", "user", "--json"],
    )
    .await
    .is_ok_and(|response| response["ok"] == true)
}

pub(super) async fn profiles() -> Result<Vec<Profile>, &'static str> {
    let mut entries: Vec<Profile> =
        serde_json::from_value(probe(None, &["profile", "list"]).await?)
            .map_err(|_| "feishu_cli_incompatible")?;
    if entries.len() > 128 {
        return Err("feishu_cli_incompatible");
    }
    let mut budget = REFRESH_BUDGET;
    for entry in &mut entries {
        if entry.name.is_empty()
            || entry.name.len() > 256
            || entry.name.chars().any(char::is_control)
            || !identifier(&entry.app_id, "cli_")
        {
            return Err("feishu_cli_incompatible");
        }
        // lark-cli refreshes a lapsed user token only on a real user call, so
        // a profile that merely sat unused for a while reports `needs_refresh`
        // while its sign-in is still recoverable; try that once here.
        if entry.token_status.as_deref() == Some("needs_refresh") && budget > 0 {
            budget -= 1;
            if refresh_user_token(&entry.name).await {
                entry.token_status = Some("valid".to_owned());
            }
        }
        entry.ready = entry.token_status.as_deref() == Some("valid");
    }
    Ok(entries)
}

pub(super) async fn resolve(name: &str) -> Result<Identity, &'static str> {
    let mut matches = profiles().await?.into_iter().filter(|x| x.name == name);
    let found = matches.next().ok_or("feishu_profile_not_found")?;
    if matches.next().is_some() {
        return Err("feishu_cli_incompatible");
    }
    let (who, auth, dry, bot_info) = tokio::try_join!(
        probe(Some(name), &["whoami", "--as", "user"]),
        probe(Some(name), &["auth", "status", "--json"]),
        probe(
            Some(name),
            &["event", "consume", EVENT, "--as", "bot", "--dry-run"]
        ),
        probe(
            Some(name),
            &["api", "GET", "/open-apis/bot/v3/info", "--as", "bot"]
        ),
    )?;
    if who["profile"].as_str() != Some(name)
        || who["appId"].as_str() != Some(&found.app_id)
        || auth["appId"].as_str() != Some(&found.app_id)
        || who["brand"] != "feishu"
    {
        return Err("feishu_profile_mismatch");
    }
    let user = &auth["identities"]["user"];
    let user_open_id = who["onBehalfOf"]["openId"]
        .as_str()
        .filter(|id| identifier(id, "ou_") && user["openId"].as_str() == Some(id))
        .ok_or("feishu_profile_not_authenticated")?;
    if who["identity"] != "user"
        || who["available"] != true
        || user["available"] != true
        || auth["identities"]["bot"]["available"] != true
    {
        return Err("feishu_profile_not_authenticated");
    }
    let decision = &dry["data"]["decision"];
    if dry["ok"] != true
        || dry["dry_run"] != true
        || decision["status"] != "ready"
        || decision["event_key"] != EVENT
        || decision["identity"] != "bot"
    {
        return Err("feishu_subscription_unavailable");
    }
    let bot = &bot_info["data"];
    let bot_open_id = bot["open_id"]
        .as_str()
        .filter(|id| identifier(id, "ou_"))
        .ok_or("feishu_cli_incompatible")?;
    let bot_name = bot["app_name"]
        .as_str()
        .and_then(display_name)
        .ok_or("feishu_cli_incompatible")?;
    if bot_info["ok"] != true || bot_info["identity"] != "bot" {
        return Err("feishu_cli_incompatible");
    }
    Ok(Identity {
        profile: found.name,
        app_id: found.app_id,
        user_open_id: user_open_id.to_owned(),
        user_name: who["onBehalfOf"]["userName"]
            .as_str()
            .and_then(display_name)
            .or_else(|| found.user_name.as_deref().and_then(display_name))
            .map(str::to_owned),
        bot_open_id: bot_open_id.to_owned(),
        bot_name: bot_name.to_owned(),
    })
}

fn display_name(value: &str) -> Option<&str> {
    let value = value.trim();
    (!value.is_empty() && value.chars().count() <= 128 && !value.chars().any(char::is_control))
        .then_some(value)
}

async fn require_no_consumer(identity: &Identity) -> Result<(), &'static str> {
    let status = probe(
        Some(&identity.profile),
        &["event", "status", "--json", "--current"],
    )
    .await?;
    check_no_consumer(&status, &identity.app_id)
}

fn check_no_consumer(status: &Value, app_id: &str) -> Result<(), &'static str> {
    let apps = status["apps"].as_array().ok_or("feishu_cli_incompatible")?;
    for app in apps {
        if app["app_id"].as_str() != Some(app_id) {
            return Err("feishu_profile_mismatch");
        }
        match app.get("active_consumers") {
            Some(count) => match count.as_u64() {
                Some(0) => (),
                Some(_) => return Err("feishu_consumer_conflict"),
                None => return Err("feishu_cli_incompatible"),
            },
            // `active_consumers` is `omitempty` in Lark CLI: the key is absent
            // both when no daemon runs for this app and when a daemon runs
            // with no consumer attached. The latter is the normal state for
            // up to 30 s after a Host exits (`Bus shutting down (idle 30s)`),
            // and `event consume` reuses such a bus (`start_or_reuse_local_bus`),
            // so a running daemon without consumers is not a conflict either.
            None if app["running"] == true
                || (app["status"] == "not_running" && app["running"] == false) =>
            {
                continue;
            }
            None => return Err("feishu_cli_incompatible"),
        }
    }
    Ok(())
}

pub(super) struct Gateway {
    child: Child,
}

impl Gateway {
    pub(super) fn is_running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    pub(super) async fn stop(&mut self) {
        self.terminate();
        let _ = self.child.wait().await;
    }

    /// Wrap a child the test spawned itself (see the test fixture).
    #[cfg(test)]
    pub(super) fn from_child_for_test(child: Child) -> Gateway {
        Gateway { child }
    }

    /// The child's pid, for tests that must observe the process from outside.
    #[cfg(test)]
    pub(super) fn pid_for_test(&self) -> u32 {
        self.child.id().expect("child has a pid")
    }

    /// Kill the child from outside (as a crash would), without reaping it:
    /// the tick's own liveness check must be what notices the exit.
    #[cfg(test)]
    pub(super) fn kill_for_test(&mut self) {
        #[cfg(unix)]
        if let Some(pid) = self.child.id().and_then(|id| i32::try_from(id).ok()) {
            // SAFETY: pid is the still-owned leader of the private group.
            unsafe {
                libc::kill(-pid, libc::SIGKILL);
            }
        }
    }

    /// Block until the child is gone (busy-wait on the same liveness check
    /// the tick uses, then reap it so the runtime's reaper finds it done).
    #[cfg(test)]
    pub(super) fn wait_reaped_for_test(&mut self) {
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while self.is_running() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = self.child.try_wait();
    }

    fn terminate(&mut self) {
        // Private process group, still inside the original process cgroup.
        // Never signal an id once Tokio has reaped the leader.
        #[cfg(unix)]
        if let Some(pid) = self.child.id().and_then(|id| i32::try_from(id).ok()) {
            // SAFETY: pid is the still-owned leader of the private group.
            unsafe {
                libc::kill(-pid, libc::SIGKILL);
            }
        }
        let _ = self.child.start_kill();
    }
}

impl Drop for Gateway {
    fn drop(&mut self) {
        self.terminate();
    }
}

/// Start the managed gateway child. The command is built here, after this
/// function's last await; `spawn_guarded` is what actually spawns it: the
/// caller takes its locks, re-checks that the start is still allowed and
/// calls `spawn()` on the command while still holding them, returning the
/// child. So the process is created under the same gate a delete closes,
/// with no await in between, and a start that was refused spawns nothing.
pub(super) async fn start(
    identity: &Identity,
    port: u16,
    session: &str,
    bearer: &str,
    spawn_guarded: impl FnOnce(&mut Command) -> Result<Child, &'static str>,
) -> Result<Gateway, &'static str> {
    if !cfg!(unix) {
        return Err("feishu_managed_platform_unavailable");
    }
    if port == 0
        || bearer.is_empty()
        || bearer.len() > 1024
        || !bearer.bytes().all(|c| (b'!'..=b'~').contains(&c))
    {
        return Err("feishu_gateway_invalid_binding");
    }
    let verified = resolve(&identity.profile).await?;
    if verified.app_id != identity.app_id
        || verified.user_open_id != identity.user_open_id
        || verified.bot_open_id != identity.bot_open_id
    {
        return Err("feishu_profile_mismatch");
    }
    require_no_consumer(&verified).await?;
    let mut command = Command::new("python3");
    command.args([
        "-I",
        "-c",
        include_str!("../../../../docs/agent-api/feishu_gateway.py"),
        "--managed",
        "--allowed-only",
        "--profile",
        &identity.profile,
        "--base",
        &format!("http://127.0.0.1:{port}"),
        "--session",
        session,
        "--allow",
        &verified.user_open_id,
        &format!("--binding-app-id={}", verified.app_id),
        &format!("--binding-bot-open-id={}", verified.bot_open_id),
        &format!("--binding-bot-name={}", verified.bot_name),
    ]);
    if let Some(name) = verified.user_name {
        command.arg(format!("--sender-name={}={name}", verified.user_open_id));
    }
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(unix)]
    command.process_group(0);
    let mut gateway = Gateway {
        child: spawn_guarded(&mut command)?,
    };
    let result = timeout(START_TIMEOUT, async {
        let mut input = gateway
            .child
            .stdin
            .take()
            .ok_or("feishu_gateway_start_failed")?;
        input
            .write_all(bearer.as_bytes())
            .await
            .map_err(|_| "feishu_gateway_start_failed")?;
        input
            .write_all(b"\n")
            .await
            .map_err(|_| "feishu_gateway_start_failed")?;
        drop(input);
        let out = gateway
            .child
            .stdout
            .take()
            .ok_or("feishu_gateway_start_failed")?;
        let mut out = tokio::io::BufReader::new(out);
        use tokio::io::AsyncBufReadExt;
        let mut frame = Vec::new();
        (&mut out)
            .take(128)
            .read_until(b'\n', &mut frame)
            .await
            .map_err(|_| "feishu_gateway_start_failed")?;
        if frame != b"{\"version\":1,\"status\":\"ready\"}\n" || !gateway.is_running() {
            return Err("feishu_gateway_start_failed");
        }
        Ok(())
    })
    .await;
    match result {
        Ok(Ok(())) => Ok(gateway),
        other => {
            gateway.stop().await;
            Err(match other {
                Ok(Err(error)) => error,
                _ => "feishu_gateway_start_timeout",
            })
        }
    }
}

#[cfg(all(test, unix))]
#[path = "../../tests/unit/feishu_process_tests.rs"]
mod tests;
