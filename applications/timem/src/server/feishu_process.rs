//! Local lark-cli probes (profiles, identity, consumer gate) and the child
//! process primitive every `lark-cli` child of the Host is held in. The
//! managed connection itself is `feishu_link.rs`.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt},
    process::{Child, Command},
    time::timeout,
};

const PROBE_LIMIT: usize = 128 * 1024;
const PROBE_TIMEOUT: Duration = Duration::from_secs(5);
pub(super) const EVENT: &str = "im.message.receive_v1";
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
    pub(super) bot_open_id: String,
    pub(super) bot_name: String,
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
/// `lark-cli` from `PATH`, or the configured absolute path: desktop launches
/// often inherit a `PATH` without the package manager's bin directory.
pub(super) fn cli_path() -> String {
    std::env::var("TIMEM_FEISHU_CLI_PATH").unwrap_or_else(|_| "lark-cli".to_owned())
}

async fn probe(profile: Option<&str>, args: &[&str]) -> Result<Value, &'static str> {
    let mut command = Command::new(cli_path());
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
    profiles_with_refresh(None).await
}

async fn profiles_with_refresh(only: Option<&str>) -> Result<Vec<Profile>, &'static str> {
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
        if entry.token_status.as_deref() == Some("needs_refresh")
            && budget > 0
            && only.is_none_or(|name| entry.name == name)
        {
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
    resolve_from(name, profiles().await?).await
}

/// Targeted metadata discovery never refreshes unrelated profiles.
pub(super) async fn resolve_group_profile(name: &str) -> Result<Identity, &'static str> {
    let entries = profiles_with_refresh(Some(name)).await?;
    if entries
        .iter()
        .any(|entry| entry.name == name && !entry.ready)
    {
        return Err("feishu_profile_not_authenticated");
    }
    resolve_from(name, entries).await
}

async fn resolve_from(name: &str, entries: Vec<Profile>) -> Result<Identity, &'static str> {
    let mut matches = entries.into_iter().filter(|x| x.name == name);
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

const GROUP_PAGE_SIZE: usize = 20;

#[derive(Serialize)]
pub(super) struct GroupPage {
    groups: Vec<Group>,
    #[serde(skip_serializing_if = "Option::is_none")]
    next_page_token: Option<String>,
}

#[derive(Serialize)]
struct Group {
    chat_id: String,
    name: String,
}

pub(super) fn valid_page_token(token: &str) -> bool {
    !token.is_empty() && token.len() <= 1024 && token.bytes().all(|b| b.is_ascii_graphic())
}

fn group_read_error(error: &'static str) -> &'static str {
    match error {
        "feishu_cli_unavailable" => error,
        _ => "feishu_group_list_unavailable",
    }
}

fn bot_data(response: &Value) -> Result<&Value, &'static str> {
    if response["ok"] == true && response["identity"] == "bot" && response["data"].is_object() {
        Ok(&response["data"])
    } else {
        Err("feishu_group_list_unavailable")
    }
}

fn parse_group_page(response: &Value, cursor: Option<&str>) -> Result<GroupPage, &'static str> {
    let data = bot_data(response)?;
    let invalid = "feishu_group_list_unavailable";
    let chats = data["chats"]
        .as_array()
        .filter(|chats| chats.len() <= GROUP_PAGE_SIZE)
        .ok_or(invalid)?;
    let mut groups: Vec<Group> = Vec::with_capacity(chats.len());
    for row in chats {
        let chat_id = row["chat_id"]
            .as_str()
            .filter(|id| agent_core::session_store::FeishuScope::valid_group_id(id))
            .ok_or(invalid)?;
        if row["chat_mode"] == "p2p" || groups.iter().any(|g| g.chat_id == chat_id) {
            return Err(invalid);
        }
        groups.push(Group {
            chat_id: chat_id.to_owned(),
            name: row["name"]
                .as_str()
                .and_then(display_name)
                .unwrap_or(chat_id)
                .to_owned(),
        });
    }
    let next_page_token = if data["has_more"].as_bool().ok_or(invalid)? {
        Some(
            data["page_token"]
                .as_str()
                .filter(|token| valid_page_token(token) && Some(*token) != cursor)
                .ok_or(invalid)?
                .to_owned(),
        )
    } else {
        None
    };
    Ok(GroupPage {
        groups,
        next_page_token,
    })
}

pub(super) async fn group_page(
    identity: &Identity,
    cursor: Option<&str>,
) -> Result<GroupPage, &'static str> {
    let size = GROUP_PAGE_SIZE.to_string();
    let mut args = vec![
        "im",
        "+chat-list",
        "--as",
        "bot",
        "--types",
        "group",
        "--page-size",
        &size,
        "--format",
        "json",
    ];
    let cursor_arg = cursor.map(|token| format!("--page-token={token}"));
    if let Some(token) = &cursor_arg {
        args.push(token);
    }
    let response = probe(Some(&identity.profile), &args)
        .await
        .map_err(group_read_error)?;
    parse_group_page(&response, cursor)
}

/// The proof that a saved audience is still exactly what the bot has
/// joined: every required chat ID found in a fresh, Host-read group list of
/// the selected bot, and the display name the list carries for it.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct GroupProof {
    pub names: BTreeMap<String, String>,
}

/// Why a group audience could not be proven. `NotIn` names the first
/// required ID the complete list does not contain; it is reported only when
/// the whole list was traversed, so a list that was cut short never reads
/// as nonmembership.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum GroupProofFailure {
    /// The complete joined list does not contain this required group.
    NotIn(String),
    /// The list could not be read to the end (CLI, page or time bound).
    Unavailable,
}

impl From<GroupProofFailure> for &'static str {
    fn from(failure: GroupProofFailure) -> Self {
        match failure {
            GroupProofFailure::NotIn(_) => "feishu_bot_not_in_group",
            GroupProofFailure::Unavailable => "feishu_group_list_unavailable",
        }
    }
}

/// Pages of the joined-group list one proof may read: every page the panel
/// lets the user scan (20 × 20 groups), so a group selectable in the panel
/// is provable here, whatever its page. A list that continues past it is
/// not proven either way and the proof refuses rather than guess.
const VERIFY_PAGES: usize = 20;
/// Wall-clock bound of one proof, whatever the CLI answers.
const VERIFY_DEADLINE: Duration = Duration::from_secs(20);

/// Prove that `required` (non-empty, valid IDs) is within the groups the
/// bot of `identity` has joined, by reading the joined list fresh from the
/// CLI from its first page: never a list or a name the client sent. The
/// walk stops as soon as every required ID has been seen (that is a
/// complete proof of exactly those IDs), otherwise at the end of the list,
/// which proves nonmembership of what is missing. A walk cut short by the
/// page bound, a repeated cursor, a malformed page or the deadline is
/// `Unavailable`, never `NotIn`: a truncated list cannot prove that the bot
/// is not in a group.
pub(super) async fn verify_groups(
    identity: &Identity,
    required: &[String],
) -> Result<GroupProof, GroupProofFailure> {
    // Every required ID must be well-formed: a malformed one is never
    // filtered out and forgotten, it refuses the whole proof.
    if required.is_empty()
        || required
            .iter()
            .any(|id| !agent_core::session_store::FeishuScope::valid_group_id(id))
    {
        return Err(GroupProofFailure::Unavailable);
    }
    let required: BTreeSet<&str> = required.iter().map(String::as_str).collect();
    let started = std::time::Instant::now();
    let mut names: BTreeMap<String, String> = BTreeMap::new();
    let mut listed: Vec<String> = Vec::new();
    let mut seen_cursors: Vec<String> = Vec::with_capacity(VERIFY_PAGES);
    let mut cursor: Option<String> = None;
    for _ in 0..VERIFY_PAGES {
        let remaining = VERIFY_DEADLINE.saturating_sub(started.elapsed());
        if remaining.is_zero() {
            return Err(GroupProofFailure::Unavailable);
        }
        let page =
            match tokio::time::timeout(remaining, group_page(identity, cursor.as_deref())).await {
                Ok(Ok(page)) => page,
                _ => return Err(GroupProofFailure::Unavailable),
            };
        for group in &page.groups {
            // The same group on two pages is a listing that cannot be
            // trusted to be complete or correct, never a nonmembership.
            if listed.contains(&group.chat_id) {
                return Err(GroupProofFailure::Unavailable);
            }
            listed.push(group.chat_id.clone());
            if required.contains(group.chat_id.as_str()) {
                names.insert(group.chat_id.clone(), group.name.clone());
            }
        }
        // A cursor handed back twice is a loop, not a list: a listing that
        // loops cannot be trusted even on the page that completed the set.
        if page
            .next_page_token
            .as_ref()
            .is_some_and(|next| seen_cursors.contains(next))
        {
            return Err(GroupProofFailure::Unavailable);
        }
        if names.len() == required.len() {
            return Ok(GroupProof { names });
        }
        match page.next_page_token {
            // The end of the joined list: whatever is missing is not joined.
            None => {
                return Err(required
                    .iter()
                    .find(|id| !names.contains_key(**id))
                    .map_or(GroupProofFailure::Unavailable, |missing| {
                        GroupProofFailure::NotIn((*missing).to_owned())
                    }));
            }
            Some(next) => {
                seen_cursors.push(next.clone());
                cursor = Some(next);
            }
        }
    }
    // The page bound was reached while the list still continues: the
    // remaining pages were not read, so nothing is proven about them.
    Err(GroupProofFailure::Unavailable)
}

pub(super) async fn require_no_consumer(identity: &Identity) -> Result<(), &'static str> {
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

/// One owned `lark-cli` child in its own process group: the handle every
/// probe and the managed consumer share. Dropping it kills the group.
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

    /// Take the pipes of a just-spawned child for the caller that reads them.
    pub(super) fn from_child(child: Child) -> Gateway {
        Gateway { child }
    }

    pub(super) fn take_stdin(&mut self) -> Option<tokio::process::ChildStdin> {
        self.child.stdin.take()
    }

    pub(super) fn take_stdout(&mut self) -> Option<tokio::process::ChildStdout> {
        self.child.stdout.take()
    }

    pub(super) fn take_stderr(&mut self) -> Option<tokio::process::ChildStderr> {
        self.child.stderr.take()
    }

    /// Kill the process group now, without waiting: for a row the Host is
    /// taking away under a lock.
    pub(super) fn kill(&mut self) {
        self.terminate_group();
    }

    /// Kill the process group now and report whether the leader is still
    /// there: for a task that must reap its own child without holding the
    /// handle's lock across an await.
    pub(super) fn kill_and_report(&mut self) -> bool {
        self.terminate_group();
        self.is_running()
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

    fn terminate(&mut self) {
        self.terminate_group();
    }

    fn terminate_group(&mut self) {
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

#[cfg(all(test, unix))]
#[path = "../../tests/unit/feishu_process_tests.rs"]
mod tests;
