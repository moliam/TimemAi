//! Host-side external access boundaries that the browser acceptance cannot
//! reach with a scripted Host: the connection list cap, the start gate and
//! the managed gateway capacity.
use super::*;

/// Point the Host at a `lark-cli` that answers nothing, so no test here
/// ever probes the real CLI installed on the machine (or the real Feishu
/// sign-in behind it). Held for the test's lifetime. Cross-platform: the
/// path is an empty file in a temporary directory this fixture created
/// exclusively, runnable nowhere; the directory is removed on drop.
struct NoCli {
    dir: std::path::PathBuf,
    previous_cli: Option<std::ffi::OsString>,
    _env: std::sync::MutexGuard<'static, ()>,
}

/// One process-wide lock for every fixture that sets `TIMEM_FEISHU_CLI_PATH`.
pub(in crate::server) fn cli_env_lock() -> std::sync::MutexGuard<'static, ()> {
    static ENV_LOCK: std::sync::OnceLock<std::sync::Mutex<()>> = std::sync::OnceLock::new();
    ENV_LOCK
        .get_or_init(|| std::sync::Mutex::new(()))
        .lock()
        .unwrap()
}

impl NoCli {
    fn install() -> Self {
        let env = cli_env_lock();
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        // The directory must be this fixture's own: created atomically, so
        // a name that already exists is never reused, overwritten or later
        // removed by someone else's drop. A few attempts, then fail.
        let mut dir = None;
        for _ in 0..16 {
            let candidate = std::env::temp_dir().join(format!(
                "timem-no-lark-cli-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ));
            match std::fs::create_dir(&candidate) {
                Ok(()) => {
                    dir = Some(candidate);
                    break;
                }
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(err) => panic!("cannot create the fixture directory: {err}"),
            }
        }
        let dir = dir.expect("no free fixture directory name");
        let path = dir.join("lark-cli");
        std::fs::write(&path, "").unwrap();
        let previous_cli = std::env::var_os("TIMEM_FEISHU_CLI_PATH");
        std::env::set_var("TIMEM_FEISHU_CLI_PATH", &path);
        Self {
            dir,
            previous_cli,
            _env: env,
        }
    }
}

impl Drop for NoCli {
    fn drop(&mut self) {
        match &self.previous_cli {
            Some(value) => std::env::set_var("TIMEM_FEISHU_CLI_PATH", value),
            None => std::env::remove_var("TIMEM_FEISHU_CLI_PATH"),
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A `lark-cli` that knows `team-a` (`cli_a`, user `ou_usera` "Alice") and
/// `team-b` (`cli_b`, user `ou_userb`, no name anywhere, so the row shows a
/// short id), answers every probe `resolve`
/// and `start` make, and reports no consumer. A file `$FAKE_DIR/no_consumer`
/// switches `event status` to a conflicting consumer; removing a profile's
/// line from `$FAKE_DIR/users` switches its signed-in user to `ou_other`.
#[cfg(unix)]
pub(in crate::server) struct FakeCli {
    pub(in crate::server) root: std::path::PathBuf,
    previous_cli: Option<std::ffi::OsString>,
    _env: std::sync::MutexGuard<'static, ()>,
}

#[cfg(unix)]
const FAKE_SCRIPT: &str = r##"#!/bin/sh
FAKE_DIR="$1"; shift
if [ "$1" = "--profile" ]; then P="$2"; shift 2; else P=""; fi
echo "$P $*" >> "$FAKE_DIR/log"
app_id() { case "$1" in team-a) echo cli_a ;; team-b) echo cli_b ;; *) exit 1 ;; esac; }
open_id() { if [ -f "$FAKE_DIR/users" ] && grep -q "^$1 " "$FAKE_DIR/users"; then grep "^$1 " "$FAKE_DIR/users" | cut -d' ' -f2; else case "$1" in team-a) echo ou_usera ;; team-b) echo ou_userb ;; esac; fi; }
user_name() { if [ "$(open_id "$1")" = ou_usera ]; then echo '"userName":"Alice",' ; else echo '' ; fi; }
case "$1" in
  profile) echo "[{\"name\":\"team-a\",\"appId\":\"cli_a\",\"user\":\"A\",\"tokenStatus\":\"valid\"},{\"name\":\"team-b\",\"appId\":\"cli_b\",\"tokenStatus\":\"valid\"}]" ;;
  whoami) echo "{\"profile\":\"$P\",\"appId\":\"$(app_id "$P")\",\"brand\":\"feishu\",\"identity\":\"user\",\"available\":true,\"onBehalfOf\":{\"openId\":\"$(open_id "$P")\",$(user_name "$P")\"available\":true}}" ;;
  auth) echo "{\"appId\":\"$(app_id "$P")\",\"identities\":{\"user\":{\"openId\":\"$(open_id "$P")\",\"available\":true},\"bot\":{\"available\":true}}}" ;;
  event)
    case "$2" in
      consume)
        # dry-run (resolve's probe) answers a decision; a real consume does
        # what lark-cli does: the ready marker on stderr, then the lines of
        # $FAKE_DIR/events.ndjson on stdout (none in most tests), then it
        # waits until stdin closes. $FAKE_DIR/exit_after N ends it after N
        # events; $FAKE_DIR/consume_fail ends it at once, never ready.
        case "$*" in
          *--dry-run*) echo "{\"ok\":true,\"dry_run\":true,\"data\":{\"decision\":{\"status\":\"ready\",\"event_key\":\"$3\",\"identity\":\"bot\"}}}" ;;
          *) if [ -f "$FAKE_DIR/consume_fail" ]; then echo "consumer refused" >&2; exit 1; fi
             # Decide and record everything before the ready marker: once it
             # is out, the Host may kill this child at once (a wrong key), so
             # nothing may be written or read after it that a test relies on.
             if [ -f "$FAKE_DIR/ready_key" ]; then rk="$(cat "$FAKE_DIR/ready_key")"; else rk="$3"; fi
             echo "$$" > "$FAKE_DIR/consume_pid.$P"
             # ready_then_eof arms one consumer only: the marker is consumed
             # here, so a replacement the Host starts later serves normally.
             if [ -f "$FAKE_DIR/ready_then_eof" ]; then armed=1; rm -f "$FAKE_DIR/ready_then_eof"; else armed=0; fi
             echo "[event] ready event_key=$rk" >&2
             # Armed: the event stream ends when the test writes close_stream,
             # while the process stays alive.
             if [ "$armed" = 1 ]; then while [ ! -f "$FAKE_DIR/close_stream" ]; do sleep 0.02; done; exec 1>&-; fi
             # Like the real consumer, end when stdin closes.
             # (`&` gives a background job /dev/null as stdin, so the
             # consumer's own stdin is duplicated first.)
             exec 3<&0
             ( cat <&3 >/dev/null; kill $$ 2>/dev/null ) >/dev/null 2>&1 &
             # stderr_flood: diagnostics keep coming for the whole life of
             # the consumer (the Host must drain them without keeping them).
             if [ -f "$FAKE_DIR/stderr_flood" ]; then
               ( while :; do echo "diagnostic line that never ends" >&2; sleep 0.01; done ) &
             fi
             # overlong_no_newline: one stdout "line" past the Host's bound,
             # without a newline, then silence until stdin closes.
             if [ -f "$FAKE_DIR/overlong_no_newline" ]; then
               head -c 131072 /dev/zero | tr '\0' x
               cat <&3 >/dev/null
               exit 0
             fi
             # Events stream as the test appends them: the file is followed
             # from its first line, so a test may write it before or after
             # the consumer starts. exit_after N ends the stream after N lines.
             while [ ! -f "$FAKE_DIR/events.ndjson" ]; do sleep 0.05; done
             # events_raw: the stream is passed through byte for byte (a
             # line split across writes must reach the Host as two reads).
             if [ -f "$FAKE_DIR/events_raw" ]; then exec tail -c +1 -f "$FAKE_DIR/events.ndjson"; fi
             n=0; limit=-1
             [ -f "$FAKE_DIR/exit_after" ] && limit="$(cat "$FAKE_DIR/exit_after")"
             tail -n +1 -f "$FAKE_DIR/events.ndjson" | while IFS= read -r line; do
               printf '%s\n' "$line"
               n=$((n + 1))
               if [ "$limit" -ge 0 ] && [ "$n" -ge "$limit" ]; then exit 0; fi
             done
             exit 0 ;;
        esac ;;
      status) if [ -f "$FAKE_DIR/no_consumer" ]; then echo "{\"apps\":[{\"app_id\":\"$(app_id "$P")\",\"active_consumers\":1}]}" ; else echo "{\"apps\":[{\"app_id\":\"$(app_id "$P")\",\"active_consumers\":0}]}" ; fi ;;
      *) exit 1 ;;
    esac ;;
  api)
    # The joined-group list is read only through `im +chat-list` (below);
    # the other API calls are the identity probes.
    case "$3" in
      *) echo "{\"ok\":true,\"identity\":\"bot\",\"data\":{\"open_id\":\"ou_bota\",\"app_name\":\"Bot A\"}}" ;;
    esac ;;
  im)
    # The connection's short-lived calls. +chat-list prints the groups the
    # bot has joined, two pages: alpha, then beta behind cursor2. A group
    # named in $FAKE_DIR/left_groups (one chat_id per line) is omitted as a
    # bot that left it would be. +messages-reply appends its arguments and
    # the stdin text to replies.log; mget prints mget.json (the real shape:
    # data.messages[] with the rendered `content`); the download writes
    # payload.bin to --output (or 2 MiB + 1 bytes when `oversize` exists)
    # and answers with data.saved_path like the CLI.
    left() { [ -f "$FAKE_DIR/left_groups" ] && grep -qx "$1" "$FAKE_DIR/left_groups"; }
    page() { # page <has_more> <page_token> <chat_id>... -> the joined groups of this page, minus the left ones
      h="$1"; t="$2"; shift 2; first=1; out="["
      for c in "$@"; do
        left "$c" && continue
        case "$c" in oc_alpha) n="Group A" ;; oc_beta) n="Group B" ;; oc_gamma) n="Group C" ;; *) n="Group ${c#oc_}" ;; esac
        [ "$first" = 1 ] || out="$out,"; first=0
        out="$out{\"chat_id\":\"$c\",\"name\":\"$n\",\"ignored\":\"never project\"}"
      done
      echo "{\"ok\":true,\"identity\":\"bot\",\"data\":{\"chats\":$out],\"has_more\":$h,\"page_token\":\"$t\"}}"
    }
    case "$2" in
      +chat-list)
        # list_hold: every joined-list call parks until list_release exists
        # (a proof in flight), so a test can observe what runs beside it.
        if [ -f "$FAKE_DIR/list_hold" ]; then
          while [ ! -f "$FAKE_DIR/list_release" ]; do sleep 0.02; done
        fi
        # chat_pages: scripted pages for the proof tests, one per line as
        # `<cursor>\t<page json>`; the first page has the empty cursor. A
        # cursor with no line is a page the CLI fails on (exit 1).
        if [ -f "$FAKE_DIR/chat_pages" ]; then
          tok=""; for a in "$@"; do case "$a" in --page-token=*) tok="${a#--page-token=}" ;; esac; done
          line="$(awk -F'\t' -v c="$tok" '$1 == c { print $2; exit }' "$FAKE_DIR/chat_pages")"
          [ -n "$line" ] && { echo "$line"; exit 0; }
          exit 1
        fi
        case "$*" in
          # third_group: the bot has also joined oc_gamma (behind the cursor).
          *--page-token=cursor2*) if [ -f "$FAKE_DIR/third_group" ]; then page false "" oc_beta oc_gamma; else page false "" oc_beta; fi ;;
          *) page true cursor2 oc_alpha ;;
        esac ;;
      +messages-reply)
        printf -- '--- reply\n' >> "$FAKE_DIR/replies.log"
        printf '%s\n' "$P $*" >> "$FAKE_DIR/replies.log"
        printf -- '--- text\n' >> "$FAKE_DIR/replies.log"
        # reply_hold: the first reply hangs before it answers until the test
        # writes $FAKE_DIR/reply_release, so later replies queue behind it.
        if [ -f "$FAKE_DIR/reply_hold" ] && [ "$(grep -c '^--- reply$' "$FAKE_DIR/replies.log")" -eq 1 ]; then
          while [ ! -f "$FAKE_DIR/reply_release" ]; do sleep 0.02; done
        fi
        # The text may arrive without a trailing newline; the log stays
        # line-oriented so the marker of the next reply starts on its own line.
        cat >> "$FAKE_DIR/replies.log"
        printf '\n' >> "$FAKE_DIR/replies.log"
        # reply_fail N: the Nth reply fails like a CLI that lost the token
        # (non-zero exit, diagnostics on stderr, no envelope).
        if [ -f "$FAKE_DIR/reply_fail" ]; then
          n=$(cat "$FAKE_DIR/reply_fail")
          c=$(grep -c '^--- reply$' "$FAKE_DIR/replies.log")
          if [ "$c" -ge "$n" ]; then echo "reply refused: token expired" >&2; exit 1; fi
        fi
        echo '{"ok":true}' ;;
      +messages-mget) cat "$FAKE_DIR/mget.json" ;;
      reactions)
        # reactions create: one JSON line per call in reactions.log; with
        # $FAKE_DIR/reaction_hold every call hangs until reaction_release,
        # so a test can keep both slots busy.
        printf '%s\n' "$*" >> "$FAKE_DIR/reactions.log"
        if [ -f "$FAKE_DIR/reaction_hold" ]; then
          while [ ! -f "$FAKE_DIR/reaction_release" ]; do sleep 0.02; done
        fi
        # reaction_fail: the CLI lost the permission (non-zero exit, no envelope).
        if [ -f "$FAKE_DIR/reaction_fail" ]; then echo "reaction refused: no permission" >&2; exit 1; fi
        echo '{"ok":true}' ;;
      +messages-resources-download)
        # Like the real CLI: the resource is saved under --output (the
        # Host names one directory per resource and a file inside it), and
        # the reply names the saved file in data.saved_path. download_fail
        # (or download_fail/<file-key>) fails like a CLI that lost the token
        # (non-zero exit, no envelope); saved_path_escape names a file
        # outside --output's directory; payloads/<file-key> is that one
        # resource's bytes.
        out=""; prev=""; fkey=""
        for arg in "$@"; do
          [ "$prev" = "--output" ] && out="$arg"
          [ "$prev" = "--file-key" ] && fkey="$arg"
          prev="$arg"
        done
        # Record this fixture's exact output path before either success or failure.
        [ -n "$out" ] || exit 1
        printf '%s\n' "$out" >> "$FAKE_DIR/downloads.log" || exit 1
        # One payload for all resources ($FAKE_DIR/payload.bin), or one per
        # resource ($FAKE_DIR/payloads/<file-key>); download_fail/<file-key>
        # fails just that resource.
        if [ -f "$FAKE_DIR/download_fail" ] || [ -f "$FAKE_DIR/download_fail/$fkey" ]; then echo "download refused: token expired" >&2; exit 1; fi
        payload="$FAKE_DIR/payload.bin"
        [ -f "$FAKE_DIR/payloads/$fkey" ] && payload="$FAKE_DIR/payloads/$fkey"
        # Like the CLI under RLIMIT_FSIZE, a write past the limit fails the
        # child; a missing payload fails too (never a silent empty file).
        if [ -f "$FAKE_DIR/oversize" ]; then
          head -c 2097153 /dev/zero > "$out" 2>/dev/null
          [ "$(stat -c %s "$out" 2>/dev/null || echo 0)" -le 2097152 ] || { rm -f "$out"; echo "write failed: file too large" >&2; exit 1; }
        else
          cp "$payload" "$out" || exit 1
        fi
        if [ -f "$FAKE_DIR/saved_path_escape" ]; then saved="$FAKE_DIR/payload.bin"; else saved="$out"; fi
        echo "{\"ok\":true,\"data\":{\"saved_path\":\"$saved\",\"size_bytes\":$(stat -c %s "$out" 2>/dev/null || echo 0)}}" ;;
      *) exit 1 ;;
    esac ;;
  *) exit 1 ;;
esac
"##;

#[cfg(unix)]
impl FakeCli {
    pub(in crate::server) fn install() -> Self {
        let env = cli_env_lock();
        // One directory per process: a test that ended without dropping its
        // fixture (a panic) leaves its logs behind, and the next test must
        // not read them as its own.
        let root = std::env::temp_dir().join(format!("timem-fake-lark-cli-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("script"), FAKE_SCRIPT).unwrap();
        let path = root.join("lark-cli");
        std::fs::write(
            &path,
            format!(
                "#!/bin/sh\nexec /bin/sh '{}' '{}' \"$@\"\n",
                root.join("script").display(),
                root.display()
            ),
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let previous_cli = std::env::var_os("TIMEM_FEISHU_CLI_PATH");
        std::env::set_var("TIMEM_FEISHU_CLI_PATH", &path);
        Self {
            root,
            previous_cli,
            _env: env,
        }
    }

    /// Hand one event to the running consumer: it reads the file line by
    /// line, so appending is enough.
    /// Append raw bytes to the event stream (a partial line, or a tail).
    pub(in crate::server) fn push_raw(&self, bytes: &str) {
        use std::io::Write as _;
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.root.join("events.ndjson"))
            .unwrap();
        file.write_all(bytes.as_bytes()).unwrap();
    }

    pub(in crate::server) fn push_event(&self, event: &serde_json::Value) {
        use std::io::Write as _;
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.root.join("events.ndjson"))
            .unwrap();
        writeln!(file, "{event}").unwrap();
    }

    /// Every reply the connection sent: (arguments, text) in order.
    pub(in crate::server) fn replies(&self) -> Vec<(String, String)> {
        let log = std::fs::read_to_string(self.root.join("replies.log")).unwrap_or_default();
        let mut out: Vec<(String, String)> = Vec::new();
        let mut args: Option<String> = None;
        let mut text = String::new();
        for line in log.lines() {
            if line == "--- reply" {
                if let Some(args) = args.take() {
                    out.push((args, std::mem::take(&mut text).trim_end().to_owned()));
                }
                args = Some(String::new());
            } else if line == "--- text" {
                // The text follows; the arguments line is complete.
            } else if args.as_ref().is_some_and(|a| a.is_empty()) {
                args = Some(line.to_owned());
            } else if args.is_some() {
                text.push_str(line);
                text.push('\n');
            }
        }
        if let Some(args) = args {
            out.push((args, text.trim_end().to_owned()));
        }
        out
    }

    #[allow(dead_code)]
    /// The receipt reactions the fake CLI was asked for, in order.
    pub(in crate::server) fn reactions(&self) -> Vec<String> {
        std::fs::read_to_string(self.root.join("reactions.log"))
            .unwrap_or_default()
            .lines()
            .filter_map(|line| {
                line.split("--message-id ")
                    .nth(1)
                    .and_then(|rest| rest.split_whitespace().next())
            })
            .map(str::to_owned)
            .collect()
    }

    pub(in crate::server) fn calls(&self, tail: &str) -> usize {
        std::fs::read_to_string(self.root.join("log"))
            .unwrap_or_default()
            .lines()
            .filter(|line| line.ends_with(tail))
            .count()
    }

    /// Calls whose argument list contains `part`, cursor pages included.
    pub(in crate::server) fn calls_containing(&self, part: &str) -> usize {
        std::fs::read_to_string(self.root.join("log"))
            .unwrap_or_default()
            .lines()
            .filter(|line| line.contains(part))
            .count()
    }
}

#[cfg(unix)]
impl Drop for FakeCli {
    fn drop(&mut self) {
        match &self.previous_cli {
            Some(value) => std::env::set_var("TIMEM_FEISHU_CLI_PATH", value),
            None => std::env::remove_var("TIMEM_FEISHU_CLI_PATH"),
        }
        if std::env::var_os("TIMEM_FAKE_KEEP").is_none() {
            let _ = std::fs::remove_dir_all(&self.root);
        } else {
            eprintln!("fake cli kept at {}", self.root.display());
        }
    }
}

/// A connection that stays alive until dropped, for tests that need a
/// binding that is listening and running without an event stream: a child
/// the Host really owns and a task that waits. Spawned on a runtime of its
/// own; the child is killed when the binding is dropped.
#[cfg(unix)]
pub(in crate::server) fn live_link_stub() -> feishu_link::Link {
    static RUNTIME: std::sync::OnceLock<tokio::runtime::Runtime> = std::sync::OnceLock::new();
    let runtime = RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
    });
    // Own thread: the caller may itself be inside a Tokio runtime.
    std::thread::spawn(move || {
        runtime.block_on(async {
            let mut command = tokio::process::Command::new("sleep");
            command.args(["30"]).kill_on_drop(true);
            #[cfg(unix)]
            command.process_group(0);
            feishu_link::Link::stub_for_test(feishu_process::Gateway::from_child(
                command.spawn().expect("sleep spawns"),
            ))
        })
    })
    .join()
    .unwrap()
}

fn saved_feishu(profile: &str, app_id: &str) -> ExternalAccessSettings {
    ExternalAccessSettings::from_feishu_bindings([FeishuBinding {
        profile: profile.to_string(),
        app_id: Some(app_id.to_string()),
        scope: Default::default(),
        group_name: None,
        group_names: std::collections::BTreeMap::new(),
    }])
    .unwrap()
}

fn saved_feishu_many(bindings: &[(&str, &str)]) -> ExternalAccessSettings {
    ExternalAccessSettings::from_feishu_bindings(bindings.iter().map(|(profile, app_id)| {
        FeishuBinding {
            profile: profile.to_string(),
            app_id: Some(app_id.to_string()),
            scope: Default::default(),
            group_name: None,
            group_names: std::collections::BTreeMap::new(),
        }
    }))
    .unwrap()
}

fn api_only() -> ExternalAccessSettings {
    ExternalAccessSettings {
        general_enabled: Some(true),
        ..Default::default()
    }
}

fn item_profile(item: &serde_json::Value) -> &str {
    item["profile"]
        .as_str()
        .expect("binding item names its profile")
}

fn sessions_with(
    state: &AppState,
    settings: impl Fn(usize) -> ExternalAccessSettings,
    count: usize,
) {
    let mut sessions = state.sessions.lock().unwrap();
    let template = sessions.values().next().unwrap().clone();
    sessions.clear();
    for index in 0..count {
        let mut session = template.clone();
        session.session_id = format!("session-{index}");
        session.display_name = format!("Agent {index}");
        session.external_access = settings(index);
        sessions.insert(session.session_id.clone(), session);
    }
}

fn claimed_items(body: &serde_json::Value) -> Vec<serde_json::Value> {
    body["items"].as_array().unwrap().clone()
}

#[tokio::test]
async fn recovery_list_keeps_4096_candidates_and_refuses_the_4097th_instead_of_guessing() {
    let _cli = NoCli::install();
    let state = crate::server::tests::routing_test_state();
    // 4096 bindings exactly fill the plan: 2048 Agents with two bindings
    // each. Counting is per binding, so multi-binding Agents never hide a
    // binding behind the Agent-level cap.
    sessions_with(
        &state,
        |index| {
            if index == 0 {
                api_only()
            } else {
                saved_feishu_many(&[("team-a", "cli_a"), ("team-b", "cli_b")])
            }
        },
        2049,
    );
    let body = claim_recovery(&state, Purpose::Manual).await.unwrap();
    let items = claimed_items(&body);
    assert_eq!(
        items.iter().filter(|item| item["feishu"] == true).count(),
        4096,
        "4096 bindings are all offered"
    );
    assert_eq!(body["limit"], MAX_GATEWAYS);
    assert_eq!(body["overflow"], false);
    assert!(
        items
            .iter()
            .all(|item| item["feishu"] == true || item["general"] == true),
        "only restorable bindings or read-only General rows are listed"
    );
    let mut first_agent: Vec<&str> = items
        .iter()
        .filter(|item| item["feishu"] == true && item["session_id"] == "session-1")
        .map(item_profile)
        .collect();
    first_agent.sort_unstable();
    assert_eq!(
        first_agent,
        ["team-a", "team-b"],
        "both bindings of one Agent are offered separately"
    );

    // One more binding: the Host refuses to present a partial choice list
    // instead of silently dropping bindings the user cannot see.
    sessions_with(
        &state,
        |index| {
            if index == 0 {
                api_only()
            } else {
                saved_feishu_many(&[("team-a", "cli_a"), ("team-b", "cli_b")])
            }
        },
        2050,
    );
    state.external_access.clear();
    let body = claim_recovery(&state, Purpose::Manual).await.unwrap();
    assert_eq!(
        body["overflow"], true,
        "one binding too many is refused as a whole"
    );
    assert_eq!(
        claimed_items(&body).len(),
        0,
        "no partial list is presented"
    );
    // The overflow claim is replaced by the next one from the same live
    // settings: nothing is remembered that a later claim could resurrect.
    sessions_with(
        &state,
        |index| {
            if index == 0 {
                api_only()
            } else {
                saved_feishu_many(&[("team-a", "cli_a"), ("team-b", "cli_b")])
            }
        },
        2049,
    );
    let again = claim_recovery(&state, Purpose::Manual).await.unwrap();
    assert_eq!(again["overflow"], false);
    assert_eq!(
        claimed_items(&again)
            .iter()
            .filter(|item| item["feishu"] == true)
            .count(),
        4096
    );
}

#[tokio::test]
async fn recovery_plan_ignores_agents_without_any_saved_external_binding() {
    let _cli = NoCli::install();
    let state = crate::server::tests::routing_test_state();
    sessions_with(&state, |_| ExternalAccessSettings::default(), 3);
    let body = claim_recovery(&state, Purpose::Manual).await.unwrap();
    assert!(claimed_items(&body).is_empty());
    // An empty plan still issues a ticket so the dialog can close cleanly.
    assert!(body["ticket"].is_string());
}

#[test]
fn managed_gateway_capacity_is_sixteen_and_reuses_no_foreign_slot() {
    for running in [0, 15, 16, 17] {
        assert_eq!(
            gateway_capacity_exhausted(running),
            running >= MAX_GATEWAYS,
            "running={running}"
        );
    }
    assert_eq!(MAX_GATEWAYS, 16);
}

#[cfg(unix)]
#[tokio::test]
async fn recovery_ticket_is_bound_to_the_claimed_plan_and_rows_stay_retryable() {
    let _cli = FakeCli::install();
    let state = crate::server::tests::routing_test_state();
    sessions_with(
        &state,
        |_| saved_feishu_many(&[("team-a", "cli_a"), ("team-b", "cli_b")]),
        2,
    );
    let epoch = *state.mem_epoch.read().unwrap();
    let body = claim_recovery(&state, Purpose::Manual).await.unwrap();
    let items = claimed_items(&body);
    assert_eq!(
        items.len(),
        4,
        "one shared App ID across two Agents is still listed; the Host refuses it at start"
    );
    assert!(
        items.iter().all(|item| item.get("unavailable").is_none()),
        "every row resolves: {items:?}"
    );
    // The owner label differs per profile (name when the CLI reports one,
    // a short id otherwise), so the user sees which sign-in they approve.
    let owner = |session: &str, profile: &str| {
        items
            .iter()
            .find(|item| item["session_id"] == session && item["profile"] == profile)
            .map(|item| item["owner"].as_str().unwrap().to_owned())
            .unwrap()
    };
    assert_eq!(owner("session-0", "team-a"), "Alice");
    assert_eq!(owner("session-0", "team-b"), "…_userb");
    let ticket = body["ticket"].as_str().unwrap().to_string();
    // A changed binding invalidates the pending entry: no listener starts for
    // a profile the user has since edited.
    state
        .sessions
        .lock()
        .unwrap()
        .get_mut("session-1")
        .unwrap()
        .external_access = saved_feishu_many(&[("team-a", "cli_a"), ("team-c", "cli_other")]);
    let taken = take_recovery(
        &state,
        "session-1",
        "team-b",
        epoch,
        &ticket,
        Purpose::Manual,
    );
    assert!(matches!(taken, Err(CONFLICT)), "{taken:?}");
    // A stale epoch or unknown ticket never starts anything either.
    assert!(matches!(
        take_recovery(
            &state,
            "session-0",
            "team-a",
            epoch + 1,
            &ticket,
            Purpose::Manual
        ),
        Err(CONFLICT)
    ));
    // Taking one binding leaves the Agent's other binding pending.
    let (profile, app_id, owner) = take_recovery(
        &state,
        "session-0",
        "team-a",
        epoch,
        &ticket,
        Purpose::Manual,
    )
    .unwrap();
    // The identity the user approved: the verified App ID, and the owner
    // scope derived from the signed-in user the CLI reported.
    assert_eq!(app_id, "cli_a", "the verified App ID, not the saved text");
    assert_eq!(
        owner.as_deref(),
        Some(result_scope("cli_a", "ou_usera").as_str())
    );
    assert_eq!(profile, "team-a");
    let items = claimed_items(&body);
    let row = items
        .iter()
        .find(|item| item["session_id"] == "session-0" && item["profile"] == "team-a")
        .unwrap();
    assert_eq!(row["owner"], "Alice", "the row shows who is signed in");
    assert_eq!(row["app_id"], "cli_a");
    // The row stays in the claim: a start that failed can be retried from
    // the same ticket without a new claim. Nothing has started for it yet,
    // so the take is not a consumption.
    assert_eq!(
        take_recovery(
            &state,
            "session-0",
            "team-a",
            epoch,
            &ticket,
            Purpose::Manual
        )
        .unwrap()
        .0,
        "team-a"
    );
    let (profile, _, _) = take_recovery(
        &state,
        "session-0",
        "team-b",
        epoch,
        &ticket,
        Purpose::Manual,
    )
    .unwrap();
    assert_eq!(profile, "team-b");
    // A new claim replaces the ticket: the old one starts nothing.
    let next = claim_recovery(&state, Purpose::Manual).await.unwrap();
    assert_ne!(next["ticket"].as_str().unwrap(), ticket);
    assert!(matches!(
        take_recovery(
            &state,
            "session-0",
            "team-a",
            epoch,
            &ticket,
            Purpose::Manual
        ),
        Err(CONFLICT)
    ));
    // A row whose child is running is no longer offered, so it cannot be
    // started twice from a fresh claim.
    test_api::insert_binding(
        &state,
        Key::new("session-0", "team-a"),
        Binding {
            app_id: "cli_a".into(),
            epoch,
            link: Some(live_link_stub()),
        },
    );
    let after = claim_recovery(&state, Purpose::Manual).await.unwrap();
    assert!(
        claimed_items(&after)
            .iter()
            .all(|item| !(item["session_id"] == "session-0" && item["profile"] == "team-a")),
        "a running binding is not offered again"
    );
}

#[test]
fn legacy_single_field_update_cannot_overwrite_a_multi_binding_agent() {
    let state = crate::server::tests::routing_test_state();
    sessions_with(
        &state,
        |_| saved_feishu_many(&[("team-a", "cli_a"), ("team-b", "cli_b")]),
        1,
    );
    let epoch = *state.mem_epoch.read().unwrap();
    // A legacy client sends only `feishu_profile` and a `previous` without the
    // list. The Host refuses to drop the binding the client never saw.
    let legacy = Previous {
        general_attachments_enabled: None,
        general_enabled: None,
        feishu_profile: Some("team-a".into()),
        feishu_profiles: None,
        feishu_scopes: None,
    };
    let next = saved_feishu("team-a", "cli_a");
    assert!(matches!(
        persist(&state, "session-0", epoch, &legacy, &next),
        Err(CONFLICT)
    ));
    // A client that saw the whole list may remove one binding; the other
    // keeps its place and its App ID.
    let seen = Previous {
        general_attachments_enabled: None,
        general_enabled: None,
        feishu_profile: None,
        feishu_profiles: Some(vec!["team-a".into(), "team-b".into()]),
        feishu_scopes: None,
    };
    let next = saved_feishu("team-a", "cli_a");
    assert!(persist(&state, "session-0", epoch, &seen, &next).is_ok());
    let saved = state.sessions.lock().unwrap()["session-0"]
        .external_access
        .clone();
    assert_eq!(
        saved.feishu_bindings(),
        vec![FeishuBinding {
            profile: "team-a".into(),
            app_id: Some("cli_a".into()),
            scope: Default::default(),
            group_name: None,
            group_names: std::collections::BTreeMap::new(),
        }]
    );
    // A list the client misremembers is a conflict, never a silent rewrite.
    let stale = Previous {
        general_attachments_enabled: None,
        general_enabled: None,
        feishu_profile: None,
        feishu_profiles: Some(vec!["team-x".into(), "team-a".into()]),
        feishu_scopes: None,
    };
    let next = ExternalAccessSettings::default();
    assert!(matches!(
        persist(&state, "session-0", epoch, &stale, &next),
        Err(CONFLICT)
    ));
}

#[cfg(unix)]
#[test]
fn admission_refuses_duplicate_identity_in_use_apps_and_a_full_host() {
    let mut bindings: HashMap<Key, Binding> = HashMap::new();
    let stub = |app_id: &str| Binding {
        app_id: app_id.to_owned(),
        epoch: 1,
        link: None,
    };
    // A binding whose child exited (or that never started) holds neither its
    // App ID nor capacity: the same App ID may be bound elsewhere, or
    // re-saved here, and the entry is replaced.
    let exited = stub("cli_same");
    assert!(!exited.listening());
    assert_eq!(
        identity_conflict(
            &Key::new("s", "team-a"),
            &exited,
            &Key::new("s", "team-b"),
            "cli_same"
        ),
        None
    );
    assert_eq!(
        identity_conflict(
            &Key::new("s", "team-a"),
            &exited,
            &Key::new("other", "team-b"),
            "cli_same"
        ),
        None
    );
    // A binding with a live child holds its App ID.
    let mut listening = stub("cli_same");
    listening.link = Some(live_link_stub());
    assert!(listening.listening());
    // Same App ID under another profile of the same Agent: duplicate identity.
    assert_eq!(
        identity_conflict(
            &Key::new("s", "team-a"),
            &listening,
            &Key::new("s", "team-b"),
            "cli_same"
        ),
        Some("feishu_duplicate_binding")
    );
    // Same App ID under another Agent: in use.
    assert_eq!(
        identity_conflict(
            &Key::new("s", "team-a"),
            &listening,
            &Key::new("other", "team-b"),
            "cli_same"
        ),
        Some("feishu_app_in_use")
    );
    // Re-activating the same key is always allowed: it replaces itself.
    assert_eq!(
        identity_conflict(
            &Key::new("s", "team-a"),
            &listening,
            &Key::new("s", "team-a"),
            "cli_same"
        ),
        None
    );
    // A different App ID is never an identity conflict.
    assert_eq!(
        identity_conflict(
            &Key::new("s", "team-a"),
            &listening,
            &Key::new("s", "team-b"),
            "cli_free"
        ),
        None
    );
    // admission_failure composes the rule with capacity over the whole table.
    bindings.insert(Key::new("s", "team-a"), listening);
    assert_eq!(
        admission_failure(&bindings, &Key::new("s", "team-b"), "cli_same"),
        Some("feishu_duplicate_binding")
    );
    assert_eq!(
        admission_failure(&bindings, &Key::new("other", "team-b"), "cli_same"),
        Some("feishu_app_in_use")
    );
    assert_eq!(
        admission_failure(&bindings, &Key::new("s", "team-b"), "cli_free"),
        None
    );
}

#[tokio::test]
async fn recovery_rows_report_the_general_api_truthfully_for_dual_agents() {
    let _cli = NoCli::install();
    let mut state = crate::server::tests::routing_test_state();
    state.agent_api = std::sync::Arc::new(crate::server::agent_api::AgentApi::new(true));
    // Agent 0 has a bot and the API, Agent 1 has a bot and the API off,
    // Agent 2 has the API only, Agent 3 has a bot only.
    sessions_with(
        &state,
        |index| match index {
            0 | 1 => ExternalAccessSettings {
                general_enabled: Some(index == 0),
                ..saved_feishu_many(&[("team-a", &format!("cli_a_{index}"))])
            },
            2 => api_only(),
            _ => saved_feishu("team-b", "cli_b_3"),
        },
        4,
    );
    let body = claim_recovery(&state, Purpose::Manual).await.unwrap();
    let items = claimed_items(&body);
    let row = |index: usize| {
        items
            .iter()
            .find(|item| item["session_id"] == format!("session-{index}"))
            .unwrap_or_else(|| panic!("Agent {index} is listed: {items:?}"))
    };
    // A bot row carries the Agent's real API flag: the dialog offers the
    // whole Agent, not just the bot, and never hides an enabled API.
    assert_eq!(
        (row(0)["feishu"].as_bool(), row(0)["general"].as_bool()),
        (Some(true), Some(true))
    );
    // Explicitly off stays off even though the Host-wide default is on;
    // an unset flag follows the Host default.
    assert_eq!(
        (row(1)["feishu"].as_bool(), row(1)["general"].as_bool()),
        (Some(true), Some(false))
    );
    assert_eq!(
        (row(3)["feishu"].as_bool(), row(3)["general"].as_bool()),
        (Some(true), Some(true))
    );
    // The API-only Agent is listed read-only so the user sees why the dialog
    // appeared; nothing is started for it.
    let api_only_row = row(2);
    assert_eq!(
        (
            api_only_row["feishu"].as_bool(),
            api_only_row["general"].as_bool(),
            api_only_row["profile"].as_str()
        ),
        (Some(false), Some(true), None)
    );
    assert_eq!(items.len(), 4);
}

#[cfg(unix)]
#[test]
fn recorded_failures_are_bounded_host_wide_and_never_claim_identity() {
    let runtime = Runtime::default();
    let stub = |app_id: &str| Binding {
        app_id: app_id.to_owned(),
        epoch: 7,
        link: None,
    };
    for index in 0..=MAX_RECORDED_FAILURES {
        let record_at = Instant::now()
            - std::time::Duration::from_secs(MAX_RECORDED_FAILURES as u64 - index as u64);
        Runtime::record_failure_in(
            &mut runtime.locked().unwrap(),
            Key::new(&format!("session-{index}"), "team-a"),
            FailureRecord {
                epoch: 7,
                reason: "feishu_gateway_exit",
                recorded_at: record_at,
            },
        );
    }
    {
        let failures = &runtime.locked().unwrap().failures;
        assert_eq!(
            failures.len(),
            MAX_RECORDED_FAILURES,
            "the table never grows past the bound"
        );
        assert!(
            !failures.contains_key(&Key::new("session-0", "team-a")),
            "the oldest record made room"
        );
        assert!(failures.contains_key(&Key::new(
            &format!("session-{MAX_RECORDED_FAILURES}"),
            "team-a"
        )));
    }
    // A failure record explains the state to the user but grants nothing:
    // the App ID of a failed binding is free for any other Agent or profile,
    // and a live entry elsewhere does not make it an identity conflict.
    assert!(runtime.binding_failure("session-1", "team-a", 7).is_some());
    assert_eq!(
        runtime.binding_failure("session-1", "team-a", 7),
        Some("feishu_gateway_exit")
    );
    assert_eq!(
        runtime.binding_failure("session-1", "team-a", 8),
        None,
        "a stale epoch shows no reason"
    );
    // Admission scans the binding table only: the failure table is invisible
    // to it, so the failed App ID is free everywhere.
    let mut bindings: HashMap<Key, Binding> = HashMap::new();
    assert_eq!(
        admission_failure(&bindings, &Key::new("session-1", "team-a"), "cli_any"),
        None
    );
    // A binding with a live child elsewhere does hold its App ID, as before.
    let mut live = stub("cli_x");
    live.link = Some(live_link_stub());
    bindings.insert(Key::new("other", "team-z"), live);
    assert_eq!(
        admission_failure(&bindings, &Key::new("session-1", "team-a"), "cli_x"),
        Some("feishu_app_in_use")
    );
    assert_eq!(
        admission_failure(&bindings, &Key::new("session-1", "team-a"), "cli_free"),
        None
    );
    // Forgetting the record (re-save or revoke) is the only way back.
    runtime
        .locked()
        .unwrap()
        .failures
        .remove(&Key::new("session-1", "team-a"));
    assert!(runtime.binding_failure("session-1", "team-a", 7).is_none());
}

#[test]
fn a_general_only_put_changes_the_flag_and_keeps_every_binding() {
    // The Web client sends the complete `previous` and epoch with only
    // `general_enabled` on top: the binding list is untouched, and the flag
    // must take effect in both directions (the second review found it was
    // swallowed, so the authorization switch never flipped).
    let update: Update = serde_json::from_str(
        r#"{"mem_epoch":1,"general_enabled":false,"previous":{"general_enabled":true,"feishu_profiles":["team-a","team-b"]}}"#,
    )
    .unwrap();
    assert!(matches!(update.requested(), Ok(Requested::Unchanged)));
    let saved = ExternalAccessSettings {
        general_enabled: Some(true),
        ..saved_feishu_many(&[("team-a", "cli_a"), ("team-b", "cli_b")])
    };
    let off = unchanged_settings(&saved, update.general_enabled);
    assert_eq!(off.general_enabled, Some(false), "off is applied");
    assert_eq!(
        off.feishu_bindings(),
        saved.feishu_bindings(),
        "both bindings stay as saved"
    );
    assert_eq!(
        off.feishu_app_id.as_deref(),
        Some("cli_a"),
        "the legacy fields stay too"
    );
    let back: Update = serde_json::from_str(
        r#"{"mem_epoch":1,"general_enabled":true,"previous":{"general_enabled":false,"feishu_profiles":["team-a","team-b"]}}"#,
    )
    .unwrap();
    let on = unchanged_settings(&off, back.general_enabled);
    assert_eq!(on.general_enabled, Some(true), "on is applied");
    assert_eq!(on.feishu_bindings(), saved.feishu_bindings());
    // Omitting the flag leaves the saved one alone (no accidental flip).
    let neither: Update = serde_json::from_str(
        r#"{"mem_epoch":1,"previous":{"general_enabled":true,"feishu_profiles":["team-a","team-b"]}}"#,
    )
    .unwrap();
    let same = unchanged_settings(&saved, neither.general_enabled);
    assert_eq!(same.general_enabled, saved.general_enabled);
    assert_eq!(same.feishu_bindings(), saved.feishu_bindings());
    // An explicit `null` is the Web client's "inherit the Host default": it is
    // written as `None`, not confused with an omitted field (third review).
    let inherit: Update = serde_json::from_str(
        r#"{"mem_epoch":1,"general_enabled":null,"previous":{"general_enabled":true,"feishu_profiles":["team-a","team-b"]}}"#,
    )
    .unwrap();
    assert!(matches!(inherit.requested(), Ok(Requested::Unchanged)));
    let inherited = unchanged_settings(&saved, inherit.general_enabled);
    assert_eq!(
        inherited.general_enabled, None,
        "null is written as inherit"
    );
    assert_eq!(
        inherited.feishu_bindings(),
        saved.feishu_bindings(),
        "bindings stay as saved"
    );
    // From an explicit off, inherit writes None too (the Host default decides).
    let inherited_off = unchanged_settings(&off, inherit.general_enabled);
    assert_eq!(inherited_off.general_enabled, None);
    // The same three states on a list PUT.
    let list_inherit: Update = serde_json::from_str(
        r#"{"mem_epoch":1,"general_enabled":null,"previous":{"general_enabled":true,"feishu_profiles":["team-a"]},"feishu_profiles":["team-a"]}"#,
    )
    .unwrap();
    assert!(matches!(list_inherit.requested(), Ok(Requested::List(_))));
    let listed_inherit = list_settings(
        vec![("team-a".into(), "cli_a".into())],
        &saved,
        list_inherit.general_enabled,
    )
    .unwrap();
    assert_eq!(
        listed_inherit.general_enabled, None,
        "a list PUT with null inherits too"
    );
    // A legacy client that names the single field with the full list shape
    // and no General flag still only touches the list.
    let legacy_list: Update = serde_json::from_str(
        r#"{"mem_epoch":1,"previous":{"general_enabled":true,"feishu_profile":"team-a"},"feishu_profile":"team-a"}"#,
    )
    .unwrap();
    assert!(matches!(legacy_list.requested(), Ok(Requested::List(_))));
    let listed = list_settings(
        vec![("team-a".into(), "cli_a".into())],
        &saved,
        legacy_list.general_enabled,
    )
    .unwrap();
    assert_eq!(
        listed.general_enabled,
        Some(true),
        "a list PUT that omits the flag keeps the saved General state"
    );
    let flipped = list_settings(
        vec![("team-a".into(), "cli_a".into())],
        &saved,
        Some(Some(false)),
    )
    .unwrap();
    assert_eq!(
        flipped.general_enabled,
        Some(false),
        "and one that sends it applies it"
    );
}

#[tokio::test]
async fn a_kept_binding_without_a_verified_app_id_is_refused_not_rediscovered() {
    // A saved row without an App ID (older or partial data) that the client
    // keeps: the Host must not discover the profile and adopt whatever bot
    // answers under that name. Re-adding explicitly is the only way.
    let previous = Previous {
        general_attachments_enabled: None,
        general_enabled: Some(false),
        feishu_profiles: Some(vec!["team-a".into(), "team-old".into()]),
        feishu_profile: None,
        feishu_scopes: None,
    };
    let mut saved_app_ids: HashMap<String, String> = HashMap::new();
    saved_app_ids.insert("team-a".into(), "cli_a".into());
    let kept = resolve_requested(
        &["team-a".to_string(), "team-old".to_string()],
        &previous,
        &saved_app_ids,
    )
    .await;
    assert!(
        matches!(
            kept,
            Err((StatusCode::CONFLICT, "feishu_profile_unverified"))
        ),
        "{kept:?}"
    );
    // Dropping the unverified row while keeping the verified one works with
    // the CLI down: no discovery is needed for what stays.
    let dropped = resolve_requested(&["team-a".to_string()], &previous, &saved_app_ids).await;
    assert_eq!(
        dropped.unwrap(),
        vec![("team-a".to_string(), "cli_a".to_string())]
    );
    // Once the Host has a verified App ID for that row, keeping it reuses
    // that identity without any discovery: the CLI being absent changes
    // nothing, and the saved bot is neither re-verified nor re-bound.
    saved_app_ids.insert("team-old".into(), "cli_old".into());
    let reused = resolve_requested(&["team-old".to_string()], &previous, &saved_app_ids).await;
    assert_eq!(
        reused.unwrap(),
        vec![("team-old".to_string(), "cli_old".to_string())]
    );
}

#[test]
fn general_file_generation_tracks_real_settings_commit_and_regrant() {
    let state = crate::server::tests::routing_test_state();
    sessions_with(&state, |_| api_only(), 1);
    let epoch = *state.mem_epoch.read().unwrap();
    let snapshot = || state.sessions.lock().unwrap()["session-0"].clone();
    let save = |change: serde_json::Value| {
        let old = snapshot().external_access;
        let mut body = change;
        body["mem_epoch"] = json!(epoch);
        body["previous"] = json!({"general_enabled":old.general_enabled,"feishu_profiles":[]});
        if body.get("general_attachments_enabled").is_some() {
            body["previous"]["general_attachments_enabled"] =
                json!(old.general_attachments_enabled);
        }
        let update: Update = serde_json::from_value(body).unwrap();
        let mut next = unchanged_settings(&old, update.general_enabled);
        apply_general_files(&update, &old, &mut next).unwrap();
        assert!(persist(&state, "session-0", epoch, &update.previous, &next).is_ok());
        snapshot()
    };
    let original = snapshot();
    let on = save(json!({"general_attachments_enabled":true}));
    assert!(!std::sync::Arc::ptr_eq(
        &original.file_generation,
        &on.file_generation
    ));
    let legacy = save(json!({"general_enabled":true}));
    assert!(legacy.external_access.general_attachments_enabled);
    assert!(std::sync::Arc::ptr_eq(
        &on.file_generation,
        &legacy.file_generation
    ));
    let off = save(json!({"general_attachments_enabled":false}));
    assert_eq!(off.external_access.general_enabled, Some(true));
    let regrant = save(json!({"general_attachments_enabled":true}));
    assert!(!std::sync::Arc::ptr_eq(
        &on.file_generation,
        &regrant.file_generation
    ));
    for disabled in [json!(null), json!(false)] {
        let on = save(json!({"general_attachments_enabled":true}));
        assert!(on.external_access.general_attachments_enabled);
        let off = save(json!({"general_enabled":disabled}));
        assert!(!off.external_access.general_attachments_enabled);
        let reopened = save(json!({"general_enabled":true}));
        assert!(!reopened.external_access.general_attachments_enabled);
    }
}

// ---- E6: exit, explicit reconnect, owner re-check, deletion gate ----

fn web_headers() -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert("host", "127.0.0.1:1".parse().unwrap());
    headers.insert("origin", "http://127.0.0.1:1".parse().unwrap());
    headers
}

fn loopback() -> SocketAddr {
    "127.0.0.1:40000".parse().unwrap()
}

fn stored_binding(
    session: &str,
    profile: &str,
    app_id: &str,
    epoch: u64,
    link: Option<feishu_link::Link>,
) -> (Key, Binding) {
    (
        Key::new(session, profile),
        Binding {
            app_id: app_id.to_owned(),
            epoch,
            link,
        },
    )
}

#[cfg(unix)]
#[tokio::test]
async fn an_exited_connection_keeps_its_row_and_admits_nothing() {
    let _cli = FakeCli::install();
    let state = crate::server::tests::routing_test_state();
    sessions_with(&state, |_| saved_feishu("team-a", "cli_a"), 1);
    let epoch = *state.mem_epoch.read().unwrap();
    // A real connection through the start path: the task serves the fake
    // consumer, so the binding is running and admits by its key.
    let link = test_api::live_link(&state, "session-0", "team-a", "cli_a", epoch).await;
    let (key, binding) = stored_binding("session-0", "team-a", "cli_a", epoch, Some(link));
    // The adoption by hand (opens the registration gate under the lock).
    test_api::insert_binding(&state, key, binding);
    let key = Key::new("session-0", "team-a");
    assert!(state.external_access.allows_key(&key, epoch));
    assert!(state
        .external_access
        .running_binding("session-0", "team-a", epoch));

    // The child dies on its own (crash, kill, logout). The task sees its
    // output end, takes the connection out itself and keeps the row.
    {
        let mut table = state.external_access.locked().unwrap();
        let binding = table.bindings.get_mut(&key).unwrap();
        binding.link.as_ref().unwrap().kill_for_test();
    }
    assert!(
        test_api::wait_retired(&state, "session-0", "team-a", epoch).await,
        "the task retired its own exit"
    );
    assert!(
        !state.external_access.allows_key(&key, epoch),
        "an exited connection admits nothing"
    );
    assert!(!state
        .external_access
        .running_binding("session-0", "team-a", epoch));
    assert_eq!(
        state
            .external_access
            .binding_failure("session-0", "team-a", epoch),
        Some("feishu_gateway_exited"),
        "the row stays and says why"
    );
    let saved = state.sessions.lock().unwrap()["session-0"]
        .external_access
        .clone();
    assert_eq!(
        saved.feishu_bindings().len(),
        1,
        "the saved binding is untouched"
    );
    // Nothing restarts by itself: the row is offered to the user again
    // through a fresh claim.
    let body = claim_recovery(&state, Purpose::Manual).await.unwrap();
    assert!(claimed_items(&body)
        .iter()
        .any(|item| item["session_id"] == "session-0" && item["profile"] == "team-a"));
    // The Agent no longer accepts external input from this binding.
    assert!(!state.sessions.lock().unwrap()["session-0"].accepts_external_input);
}

/// A frozen team member (a team awaiting its mapping, an archived member)
/// keeps its saved bindings but may neither change them nor have them
/// started: the PUT is refused with the Host's reason and the saved
/// configuration is untouched, the binding is offered neither to the
/// automatic nor to the manual recovery, and a direct start is refused.
/// A normal Agent beside it is unaffected.
#[cfg(unix)]
#[tokio::test]
async fn a_frozen_team_member_keeps_its_bindings_but_cannot_change_or_start_them() {
    let cli = FakeCli::install();
    let state = crate::server::tests::routing_test_state();
    let binding = ExternalAccessSettings {
        feishu_bindings: vec![FeishuBinding {
            profile: "team-a".to_string(),
            app_id: Some("cli_a".to_string()),
            scope: Default::default(),
            group_name: None,
            group_names: std::collections::BTreeMap::new(),
        }],
        ..ExternalAccessSettings::default()
    };
    sessions_with(&state, |_| binding.clone(), 2);
    // The Host's projection of the freeze, as `teams::refresh_rows` sets it.
    state
        .sessions
        .lock()
        .unwrap()
        .get_mut("session-0")
        .unwrap()
        .input_blocked_reason = Some("team_migration_required");
    let epoch = *state.mem_epoch.read().unwrap();

    // PUT: refused, nothing written.
    let update: Update = serde_json::from_value(json!({
        "mem_epoch": epoch,
        "previous": {"feishu_profiles": ["team-a"]},
        "feishu_profiles": ["team-b"],
    }))
    .unwrap();
    let response = put(
        State((state.clone(), 0)),
        ConnectInfo(loopback()),
        Path("session-0".to_owned()),
        Query(AuthQuery { token: None }),
        web_headers(),
        Ok(Json(update)),
    )
    .await;
    assert_eq!(response.status(), StatusCode::CONFLICT);
    let saved = state.sessions.lock().unwrap()["session-0"]
        .external_access
        .clone();
    assert_eq!(saved, binding, "the saved bindings are untouched");

    // Recovery, automatic and manual: the frozen member is offered nothing.
    let before = cli.calls("auth status --json");
    for purpose in [Purpose::Manual, Purpose::Auto] {
        let body = claim_recovery(&state, purpose).await.unwrap();
        assert!(
            claimed_items(&body)
                .iter()
                .all(|item| item["session_id"] != "session-0"),
            "a frozen member is offered no recovery: {body}"
        );
    }
    assert_eq!(
        cli.calls("event consume"),
        before,
        "offering nothing to a frozen member starts nothing"
    );
    // A normal Agent beside it is unaffected by the same PUT shape.
    let update: Update = serde_json::from_value(json!({
        "mem_epoch": epoch,
        "previous": {"feishu_profiles": ["team-a"]},
        "general_enabled": false,
    }))
    .unwrap();
    let response = put(
        State((state.clone(), 0)),
        ConnectInfo(loopback()),
        Path("session-1".to_owned()),
        Query(AuthQuery { token: None }),
        web_headers(),
        Ok(Json(update)),
    )
    .await;
    assert_eq!(
        response.status(),
        StatusCode::OK,
        "a normal Agent still saves"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn saving_a_binding_never_starts_a_connection() {
    let cli = FakeCli::install();
    let state = crate::server::tests::routing_test_state();
    sessions_with(&state, |_| ExternalAccessSettings::default(), 1);
    let epoch = *state.mem_epoch.read().unwrap();
    let before = cli.calls("auth status --json");
    let update: Update = serde_json::from_value(json!({
        "mem_epoch": epoch,
        "previous": {"feishu_profiles": []},
        "feishu_profiles": ["team-a"],
    }))
    .unwrap();
    let response = put(
        State((state.clone(), 0)),
        ConnectInfo(loopback()),
        Path("session-0".to_owned()),
        Query(AuthQuery { token: None }),
        web_headers(),
        Ok(Json(update)),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK, "the binding is saved");
    let saved = state.sessions.lock().unwrap()["session-0"]
        .external_access
        .clone();
    assert_eq!(saved.feishu_bindings()[0].app_id.as_deref(), Some("cli_a"));
    assert!(
        state.external_access.locked().unwrap().bindings.is_empty(),
        "saving starts nothing"
    );
    assert_eq!(
        cli.calls("event consume"),
        before,
        "no start probe was made"
    );
    let body = claim_recovery(&state, Purpose::Manual).await.unwrap();
    assert!(
        claimed_items(&body)
            .iter()
            .any(|item| item["session_id"] == "session-0" && item["profile"] == "team-a"),
        "the saved binding waits for the user's explicit connect"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn start_refuses_a_row_whose_sign_in_changed_after_the_list() {
    let cli = FakeCli::install();
    let state = crate::server::tests::routing_test_state();
    sessions_with(&state, |_| saved_feishu("team-a", "cli_a"), 1);
    let epoch = *state.mem_epoch.read().unwrap();
    let body = claim_recovery(&state, Purpose::Manual).await.unwrap();
    let ticket = body["ticket"].as_str().unwrap().to_owned();
    let row = claimed_items(&body).remove(0);
    assert_eq!(row["owner"], "Alice");
    // The user switches the profile to another account between the list
    // and the confirm: the identity resolved at start no longer matches
    // the owner the user approved, so nothing starts.
    std::fs::write(cli.root.join("users"), "team-a ou_other\n").unwrap();
    let response = recover(
        State((state.clone(), 0)),
        ConnectInfo(loopback()),
        web_headers(),
        Json(RecoveryRequest::Start {
            ticket,
            mem_epoch: epoch,
            session_id: "session-0".into(),
            profile: "team-a".into(),
            feishu_scope: None,
        }),
    )
    .await;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let body: serde_json::Value = {
        let bytes = axum::body::to_bytes(response.into_body(), 1 << 16)
            .await
            .unwrap();
        serde_json::from_slice(&bytes).unwrap()
    };
    assert_eq!(body["error"], "feishu_profile_mismatch", "{body}");
    assert!(
        state.external_access.locked().unwrap().bindings.is_empty(),
        "a changed identity never lands"
    );
    assert_eq!(cli.calls("event consume"), 0, "no gateway was started");
}

#[cfg(unix)]
#[tokio::test]
async fn a_deleted_agent_cannot_have_a_connection_land_for_it() {
    let cli = FakeCli::install();
    let state = crate::server::tests::routing_test_state();
    sessions_with(&state, |_| saved_feishu("team-a", "cli_a"), 1);
    let epoch = *state.mem_epoch.read().unwrap();
    // Deletion begins: the gate closes before any irreversible step.
    state.external_access.remove("session-0");
    // A landing that was already in flight is refused and its child killed.
    let result = activate(
        &state,
        "session-0",
        epoch,
        "team-a",
        "cli_a",
        None,
        &FeishuScope::PrivateOnly,
    )
    .await;
    assert_eq!(result, Err("external_access_conflict"));
    assert!(
        state.external_access.locked().unwrap().bindings.is_empty(),
        "nothing lands for an Agent being deleted"
    );
    assert_eq!(cli.calls("event consume"), 0, "no gateway was started");
    // A new Agent instance under the same id (deletion finished, row gone
    // and recreated) starts with an open gate: the mark is dropped with the
    // row, and nothing of the old instance survives.
    state.external_access.forget_deleting("session-0");
    sessions_with(&state, |_| saved_feishu("team-a", "cli_a"), 1);
    let body = claim_recovery(&state, Purpose::Manual).await.unwrap();
    let ticket = body["ticket"].as_str().unwrap().to_owned();
    assert!(take_recovery(
        &state,
        "session-0",
        "team-a",
        epoch,
        &ticket,
        Purpose::Manual
    )
    .is_ok());
    let (key, binding) = stored_binding(
        "session-0",
        "team-a",
        "cli_a",
        epoch,
        Some(live_link_stub()),
    );
    state
        .external_access
        .locked()
        .unwrap()
        .bindings
        .insert(key.clone(), binding);
    state.external_access.remove("session-0");
    assert!(state.external_access.locked().unwrap().bindings.is_empty());
    assert!(!state.external_access.allows_key(&key, epoch));
    assert!(state
        .external_access
        .binding_failure("session-0", "team-a", epoch)
        .is_none());
    assert!(matches!(
        take_recovery(
            &state,
            "session-0",
            "team-a",
            epoch,
            &ticket,
            Purpose::Manual
        ),
        Err(CONFLICT)
    ));
}

// ---- x8gcqd round 2: one approval = one connection; no window across awaits ----

#[cfg(unix)]
fn start_request(ticket: &str, epoch: u64, id: &str, profile: &str) -> RecoveryRequest {
    RecoveryRequest::Start {
        ticket: ticket.to_owned(),
        mem_epoch: epoch,
        session_id: id.to_owned(),
        profile: profile.to_owned(),
        feishu_scope: None,
    }
}

/// Number of real `lark-cli event consume` children the fake CLI started
/// (the dry-run probe of `resolve` is not one).
#[cfg(unix)]
fn consume_children(cli: &FakeCli) -> usize {
    std::fs::read_to_string(cli.root.join("log"))
        .unwrap_or_default()
        .lines()
        .filter(|line| line.ends_with("event consume im.message.receive_v1 --as bot"))
        .count()
}

#[cfg(unix)]
#[tokio::test]
async fn one_approval_starts_one_connection_and_a_replayed_start_lands_nothing() {
    let cli = FakeCli::install();
    let state = crate::server::tests::routing_test_state();
    sessions_with(&state, |_| saved_feishu("team-a", "cli_a"), 1);
    let epoch = *state.mem_epoch.read().unwrap();
    let body = claim_recovery(&state, Purpose::Manual).await.unwrap();
    let ticket = body["ticket"].as_str().unwrap().to_owned();
    // The user approves once: the start lands and the child runs.
    let first = recover(
        State((state.clone(), 0)),
        ConnectInfo(loopback()),
        web_headers(),
        Json(start_request(&ticket, epoch, "session-0", "team-a")),
    )
    .await;
    if first.status() != StatusCode::OK {
        let body = axum::body::to_bytes(first.into_body(), 1 << 16)
            .await
            .unwrap();
        let log = std::fs::read_to_string(cli.root.join("log")).unwrap_or_default();
        panic!(
            "first start failed: {}\nCLI LOG:\n{log}",
            String::from_utf8_lossy(&body)
        );
    }
    assert!(state
        .external_access
        .running_binding("session-0", "team-a", epoch));
    assert_eq!(consume_children(&cli), 1);
    let store = current_session_store(&state).unwrap();
    assert!(store
        .load_session("session-0")
        .unwrap()
        .unwrap()
        .external_access
        .reconnect_requested("team-a"));
    assert!(claimed_items(&claim_recovery(&state, Purpose::Auto).await.unwrap()).is_empty());
    // The child dies on its own while the approval stands: the task
    // restores the connection in place (one more child, the row running
    // again) without any new approval — a transient loss is not a
    // disconnect the user has to settle.
    {
        state
            .external_access
            .locked()
            .unwrap()
            .bindings
            .get_mut(&Key::new("session-0", "team-a"))
            .unwrap()
            .link
            .as_ref()
            .unwrap()
            .kill_for_test();
    }
    assert!(
        test_api::wait_restored(&state, "session-0", "team-a", epoch).await,
        "the task restored the connection on its own"
    );
    assert_eq!(consume_children(&cli), 2, "exactly one replacement child");
    // The same approved Start arrives again (replay, retry, double click):
    // that approval was spent on the first connection, so nothing starts
    // beside the restored one.
    let replay = recover(
        State((state.clone(), 0)),
        ConnectInfo(loopback()),
        web_headers(),
        Json(start_request(&ticket, epoch, "session-0", "team-a")),
    )
    .await;
    assert_eq!(
        replay.status(),
        StatusCode::CONFLICT,
        "a spent approval starts nothing"
    );
    // The restored connection shows as running, so a new claim has no row
    // for it and nothing can start a second consumer of the same stream.
    let next = claim_recovery(&state, Purpose::Auto).await.unwrap();
    assert!(claimed_items(&next).is_empty());
    let next_ticket = next["ticket"].as_str().unwrap().to_owned();
    let again = recover(
        State((state.clone(), 0)),
        ConnectInfo(loopback()),
        web_headers(),
        Json(start_request(&next_ticket, epoch, "session-0", "team-a")),
    )
    .await;
    assert_eq!(again.status(), StatusCode::CONFLICT);
    assert_eq!(consume_children(&cli), 2, "no third child was spawned");
    assert!(state
        .external_access
        .running_binding("session-0", "team-a", epoch));
}

#[cfg(unix)]
#[tokio::test]
async fn a_start_overtaken_by_a_delete_while_resolving_lands_nothing() {
    let cli = FakeCli::install();
    let state = crate::server::tests::routing_test_state();
    sessions_with(&state, |_| saved_feishu("team-a", "cli_a"), 1);
    let epoch = *state.mem_epoch.read().unwrap();
    let body = claim_recovery(&state, Purpose::Manual).await.unwrap();
    let ticket = body["ticket"].as_str().unwrap().to_owned();
    // Hold the start after the CLI answered and before anything is spawned.
    // The start needs no port: the connection is a Host task, so the refusal
    // below can only come from the last check under the gate.
    let release = test_api::pause_before_spawn(&state);
    let start = tokio::spawn({
        let state = state.clone();
        let request = start_request(&ticket, epoch, "session-0", "team-a");
        async move {
            recover(
                State((state, 0)),
                ConnectInfo(loopback()),
                web_headers(),
                Json(request),
            )
            .await
        }
    });
    // Deletion begins while the start is held (after its take, before its
    // spawn): wait for the start to actually reach the pause point.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !test_api::start_is_paused(&state) && std::time::Instant::now() < deadline {
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert!(
        test_api::start_is_paused(&state),
        "the start reached its pause"
    );
    state.external_access.remove("session-0");
    release.send(()).await.unwrap();
    let response = start.await.unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let body: serde_json::Value = {
        let bytes = axum::body::to_bytes(response.into_body(), 1 << 16)
            .await
            .unwrap();
        serde_json::from_slice(&bytes).unwrap()
    };
    // The refusal is the gate's, read under the table right before the
    // spawn would have happened: the start got past every earlier check.
    assert_eq!(body["error"], "external_access_conflict", "{body}");
    assert_eq!(
        consume_children(&cli),
        0,
        "nothing was spawned after the gate closed"
    );
    assert!(state.external_access.locked().unwrap().bindings.is_empty());
    assert_eq!(
        state
            .external_access
            .binding_failure("session-0", "team-a", epoch),
        None,
        "no failure is written for an Agent being deleted"
    );
    // Another Agent is untouched by all of this.
    sessions_with(
        &state,
        |index| {
            if index == 1 {
                saved_feishu("team-b", "cli_b")
            } else {
                ExternalAccessSettings::default()
            }
        },
        2,
    );
    let other = claim_recovery(&state, Purpose::Manual).await.unwrap();
    assert!(claimed_items(&other)
        .iter()
        .any(|item| item["session_id"] == "session-1" && item["profile"] == "team-b"));
}

#[cfg(unix)]
#[tokio::test]
async fn a_late_start_error_for_a_finished_delete_writes_nothing_back() {
    let cli = FakeCli::install();
    let state = crate::server::tests::routing_test_state();
    sessions_with(&state, |_| saved_feishu("team-a", "cli_a"), 1);
    let epoch = *state.mem_epoch.read().unwrap();
    let body = claim_recovery(&state, Purpose::Manual).await.unwrap();
    let ticket = body["ticket"].as_str().unwrap().to_owned();
    let release = test_api::pause_before_spawn(&state);
    let start = tokio::spawn({
        let state = state.clone();
        let request = start_request(&ticket, epoch, "session-0", "team-a");
        async move {
            recover(
                State((state, 0)),
                ConnectInfo(loopback()),
                web_headers(),
                Json(request),
            )
            .await
        }
    });
    // The deletion runs to completion (gate closed, row gone, gate forgot),
    // then the start is released and fails: nothing may be written back.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !test_api::start_is_paused(&state) && std::time::Instant::now() < deadline {
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert!(
        test_api::start_is_paused(&state),
        "the start reached its pause"
    );
    state.external_access.remove("session-0");
    state.sessions.lock().unwrap().remove("session-0");
    state.external_access.forget_deleting("session-0");
    release.send(()).await.unwrap();
    let response = start.await.unwrap();
    // The row is gone, so the take itself refuses; whatever the code, the
    // invariants are: no child, no binding, nothing written back.
    assert!(matches!(
        response.status(),
        StatusCode::NOT_FOUND | StatusCode::CONFLICT | StatusCode::SERVICE_UNAVAILABLE
    ));
    assert_eq!(consume_children(&cli), 0);
    assert!(state.external_access.locked().unwrap().bindings.is_empty());
    assert_eq!(
        state
            .external_access
            .binding_failure("session-0", "team-a", epoch),
        None
    );
}

// ---- x8gcqd round 3: an ordinary start failure is written back; no lock cycle ----

/// A start refused for an ordinary reason (the signed-in user changed after
/// the list) is written back under the same locks a concurrent claim takes:
/// the row keeps its reason, so the panel can show why nothing connected.
#[cfg(unix)]
#[tokio::test]
async fn an_ordinary_start_failure_is_written_back_for_its_row() {
    let cli = FakeCli::install();
    let state = crate::server::tests::routing_test_state();
    sessions_with(&state, |_| saved_feishu("team-a", "cli_a"), 1);
    let epoch = *state.mem_epoch.read().unwrap();
    let body = claim_recovery(&state, Purpose::Manual).await.unwrap();
    let ticket = body["ticket"].as_str().unwrap().to_owned();
    std::fs::write(cli.root.join("users"), "team-a ou_other\n").unwrap();
    let response = recover(
        State((state.clone(), 0)),
        ConnectInfo(loopback()),
        web_headers(),
        Json(start_request(&ticket, epoch, "session-0", "team-a")),
    )
    .await;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let body: serde_json::Value = {
        let bytes = axum::body::to_bytes(response.into_body(), 1 << 16)
            .await
            .unwrap();
        serde_json::from_slice(&bytes).unwrap()
    };
    assert_eq!(body["error"], "feishu_profile_mismatch", "{body}");
    assert_eq!(
        state
            .external_access
            .binding_failure("session-0", "team-a", epoch),
        Some("feishu_profile_mismatch"),
        "the refusal is recorded for the row it concerns"
    );
    assert!(state.external_access.locked().unwrap().bindings.is_empty());
    assert_eq!(consume_children(&cli), 0, "no gateway was started");
    // The failed start consumed nothing: the same approval still starts.
    std::fs::write(cli.root.join("users"), "team-a ou_usera\n").unwrap();
    let retry = recover(
        State((state.clone(), 0)),
        ConnectInfo(loopback()),
        web_headers(),
        Json(start_request(&ticket, epoch, "session-0", "team-a")),
    )
    .await;
    assert_eq!(retry.status(), StatusCode::OK);
    assert_eq!(consume_children(&cli), 1);
}

/// A claim that overlaps a refused start's write-back must not deadlock:
/// both take the same locks in the same order, so each finishes. The start
/// is held past the CLI probes and fails for an ordinary reason right after
/// its release (its consumer never becomes ready); the claim, which awaits
/// the CLI, runs meanwhile. Bounded by deadlines, since a lock cycle would
/// hang forever.
#[cfg(unix)]
#[tokio::test]
async fn a_claim_during_a_failed_start_write_back_completes() {
    let cli = FakeCli::install();
    std::fs::write(cli.root.join("consume_fail"), "").unwrap();
    let state = crate::server::tests::routing_test_state();
    sessions_with(&state, |_| saved_feishu("team-a", "cli_a"), 1);
    let epoch = *state.mem_epoch.read().unwrap();
    let body = claim_recovery(&state, Purpose::Manual).await.unwrap();
    let ticket = body["ticket"].as_str().unwrap().to_owned();
    let release = test_api::pause_before_spawn(&state);
    let start = tokio::spawn({
        let state = state.clone();
        let request = start_request(&ticket, epoch, "session-0", "team-a");
        async move {
            recover(
                State((state, 0)),
                ConnectInfo(loopback()),
                web_headers(),
                Json(request),
            )
            .await
        }
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !test_api::start_is_paused(&state) && std::time::Instant::now() < deadline {
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert!(
        test_api::start_is_paused(&state),
        "the start reached its pause"
    );
    // The claim awaits the CLI, so it overlaps the start's write-back once
    // the start is released; the claim must replace the plan.
    let claim = tokio::spawn({
        let state = state.clone();
        async move { claim_recovery(&state, Purpose::Manual).await.unwrap() }
    });
    release.send(()).await.unwrap();
    let response = tokio::time::timeout(std::time::Duration::from_secs(20), start)
        .await
        .expect("the refused start finishes")
        .unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let body: serde_json::Value = {
        let bytes = axum::body::to_bytes(response.into_body(), 1 << 16)
            .await
            .unwrap();
        serde_json::from_slice(&bytes).unwrap()
    };
    assert_eq!(body["error"], "feishu_gateway_start_failed", "{body}");
    let next = tokio::time::timeout(std::time::Duration::from_secs(20), claim)
        .await
        .expect("a concurrent claim is not blocked by the write-back")
        .unwrap();
    assert_ne!(next["ticket"].as_str().unwrap(), ticket);
    assert_eq!(
        state
            .external_access
            .binding_failure("session-0", "team-a", epoch),
        Some("feishu_gateway_start_failed")
    );
    // The consumer was started and killed with the failed start.
    assert_eq!(consume_children(&cli), 1);
    assert!(
        !state
            .external_access
            .running_binding("session-0", "team-a", epoch),
        "nothing landed"
    );
}

fn alive(pid: u32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/status"))
        .map(|status| {
            status
                .lines()
                .find(|line| line.starts_with("State:"))
                .is_some_and(|line| !line.contains('Z'))
        })
        .unwrap_or(false)
}

/// A child that already exists (the fixture spawns it, standing in for one
/// the gate let through), whose Agent's deletion then closed the gate
/// before the landing, is neither registered nor left running: the
/// adoption refuses and the child is killed outside the lock. Linux only:
/// the exit is observed through `/proc`.
#[cfg(target_os = "linux")]
#[cfg(unix)]
#[tokio::test]
async fn a_child_whose_gate_closed_before_its_landing_is_not_registered_and_dies() {
    let state = crate::server::tests::routing_test_state();
    sessions_with(&state, |_| saved_feishu("team-a", "cli_a"), 1);
    let epoch = *state.mem_epoch.read().unwrap();
    let cli = FakeCli::install();
    let link = test_api::live_link(&state, "session-0", "team-a", "cli_a", epoch).await;
    let pid = link.pid_for_test();
    assert!(alive(pid));
    // The deletion closes the gate after the link exists, before landing.
    state.external_access.remove("session-0");
    let refused = adopt(
        &state,
        &Key::new("session-0", "team-a"),
        "session-0",
        epoch,
        "team-a",
        "cli_a",
        "cli_a",
        link,
    );
    drop(cli);
    assert_eq!(refused, Err("external_access_conflict"));
    assert!(state.external_access.locked().unwrap().bindings.is_empty());
    // Dropping the refused child kills its process group; the reaper of the
    // runtime that spawned it may lag, so a zombie counts as dead.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
            // Gone, or a zombie whose group leader was killed: dead either way.
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => break,
            Ok(stat)
                if stat
                    .rsplit(')')
                    .next()
                    .is_some_and(|rest| rest.trim_start().starts_with('Z')) =>
            {
                break;
            }
            Ok(_) => {}
            Err(err) => panic!("cannot read the refused child's status: {err}"),
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the refused child lives on"
        );
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
}

/// The restart case (a field report): the Host comes back with the Agent
/// restored from disk — the reconnect intent kept, the binding table empty —
/// and the user approves the automatic prompt. The start must land on the
/// first try, and a failure of any step must come back as its own code.
#[cfg(unix)]
#[tokio::test]
async fn a_restart_with_kept_intent_recovers_on_the_first_approval() {
    let cli = FakeCli::install();
    let state = crate::server::tests::routing_test_state();
    sessions_with(
        &state,
        |_| {
            let mut saved = saved_feishu("team-a", "cli_a");
            saved.feishu_reconnect = vec!["team-a".to_owned()];
            saved
        },
        1,
    );
    let epoch = *state.mem_epoch.read().unwrap();
    // Nothing is running after the restart: the table is empty and the
    // projection says 0 of 1 listeners.
    assert!(state.external_access.locked().unwrap().bindings.is_empty());
    assert_eq!(
        state
            .external_access
            .binding_failure("session-0", "team-a", epoch),
        None,
        "a restart leaves no stale failure behind"
    );
    let body = claim_recovery(&state, Purpose::Auto).await.unwrap();
    let rows = claimed_items(&body);
    assert_eq!(rows.len(), 1, "{body}");
    assert_eq!(item_profile(&rows[0]), "team-a");
    assert!(rows[0].get("unavailable").is_none(), "{rows:?}");
    let ticket = body["ticket"].as_str().unwrap().to_owned();
    let started = recover(
        State((state.clone(), 0)),
        ConnectInfo(loopback()),
        web_headers(),
        Json(start_request(&ticket, epoch, "session-0", "team-a")),
    )
    .await;
    if started.status() != StatusCode::OK {
        let body = axum::body::to_bytes(started.into_body(), 1 << 16)
            .await
            .unwrap();
        let log = std::fs::read_to_string(cli.root.join("log")).unwrap_or_default();
        panic!(
            "restart recovery failed: {}\nCLI LOG:\n{log}",
            String::from_utf8_lossy(&body)
        );
    }
    assert!(state
        .external_access
        .running_binding("session-0", "team-a", epoch));
    assert_eq!(consume_children(&cli), 1);
    // The intent is kept (a later restart asks again) and the row is consumed
    // so a replayed approval lands nothing.
    assert!(state.sessions.lock().unwrap()["session-0"]
        .external_access
        .reconnect_requested("team-a"));
    let replay = recover(
        State((state.clone(), 0)),
        ConnectInfo(loopback()),
        web_headers(),
        Json(start_request(&ticket, epoch, "session-0", "team-a")),
    )
    .await;
    assert_eq!(replay.status(), StatusCode::CONFLICT);
    assert_eq!(consume_children(&cli), 1, "a replay starts nothing");
}

/// The diagnostic lines of the routes carry the outcome, the cost and the
/// session — never an identity. A start the CLI refuses is logged with its
/// code and nothing that names the profile, App ID, owner or ticket; a
/// successful approval is logged as `ok`. This is the only local evidence a
/// user without the source tree can hand over when a reconnect fails.
#[cfg(unix)]
#[tokio::test]
async fn route_diagnostics_name_the_outcome_and_never_an_identity() {
    let cli = FakeCli::install();
    let mut state = crate::server::tests::routing_test_state();
    let log_path = cli.root.join("runtime.log");
    state.runtime_log =
        crate::runtime_log::RuntimeLog::with_path_and_limit(log_path.clone(), 64 * 1024);
    sessions_with(
        &state,
        |_| {
            let mut saved = saved_feishu("team-a", "cli_a");
            saved.feishu_reconnect = vec!["team-a".to_owned()];
            saved
        },
        1,
    );
    let epoch = *state.mem_epoch.read().unwrap();
    let lines = || -> Vec<serde_json::Value> {
        std::fs::read_to_string(&log_path)
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect()
    };
    // The panel's read succeeds: the hot path stays out of the log.
    let body = get(
        State((state.clone(), 0)),
        ConnectInfo(loopback()),
        Path("session-0".to_owned()),
        Query(AuthQuery { token: None }),
        web_headers(),
    )
    .await;
    assert_eq!(body.status(), StatusCode::OK);
    assert!(lines().is_empty(), "a successful panel read logs nothing");

    // The sign-in changes between the approval and the start: the owner the
    // user approved no longer matches, so the start is refused by code.
    let claim = claim_recovery(&state, Purpose::Auto).await.unwrap();
    let ticket = claim["ticket"].as_str().unwrap().to_owned();
    std::fs::write(cli.root.join("users"), "team-a ou_someone_else\n").unwrap();
    let refused = recover(
        State((state.clone(), 0)),
        ConnectInfo(loopback()),
        web_headers(),
        Json(start_request(&ticket, epoch, "session-0", "team-a")),
    )
    .await;
    assert_eq!(refused.status(), StatusCode::SERVICE_UNAVAILABLE);
    let refused_body = axum::body::to_bytes(refused.into_body(), 1 << 16)
        .await
        .unwrap();
    let code = serde_json::from_slice::<serde_json::Value>(&refused_body).unwrap()["error"]
        .as_str()
        .unwrap()
        .to_owned();
    let logged = lines();
    let start = logged
        .iter()
        .find(|line| line["stage"] == "external_access_start")
        .expect("the refused start is logged");
    assert_eq!(start["fields"]["outcome"], code, "{start}");
    assert_eq!(start["fields"]["session_id"], "session-0");
    assert!(start["fields"]["elapsed_ms"].is_u64());
    let text = serde_json::to_string(&logged).unwrap();
    for secret in ["team-a", "cli_a", "ou_someone_else", &ticket] {
        assert!(
            !text.contains(secret),
            "the log names an identity: {secret}"
        );
    }
    assert!(
        logged
            .iter()
            .filter(|line| line["stage"] == "external_access_start")
            .count()
            == 1,
        "one line per start"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn an_early_refusal_of_a_start_is_logged_by_its_code() {
    let cli = FakeCli::install();
    let mut state = crate::server::tests::routing_test_state();
    let log_path = cli.root.join("runtime.log");
    state.runtime_log =
        crate::runtime_log::RuntimeLog::with_path_and_limit(log_path.clone(), 64 * 1024);
    sessions_with(
        &state,
        |_| {
            let mut saved = saved_feishu("team-a", "cli_a");
            saved.feishu_reconnect = vec!["team-a".to_owned()];
            saved
        },
        1,
    );
    let epoch = *state.mem_epoch.read().unwrap();
    let lines = || -> Vec<serde_json::Value> {
        std::fs::read_to_string(&log_path)
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect()
    };
    fn starts(lines: &[serde_json::Value]) -> Vec<&serde_json::Value> {
        lines
            .iter()
            .filter(|line| line["stage"] == "external_access_start")
            .collect()
    }

    // A start naming a session the Host does not own answers 404 before the
    // ticket is looked at, and the line names that refusal; the id it names is
    // the line carries no session at all, whatever the request sent.
    let forged_path = "cli_forged-ticket-ou_forged";
    let refused = recover(
        State((state.clone(), 0)),
        ConnectInfo(loopback()),
        web_headers(),
        Json(start_request(
            "ticket-never-issued",
            epoch,
            forged_path,
            "team-a",
        )),
    )
    .await;
    assert_eq!(refused.status(), StatusCode::NOT_FOUND);
    let logged = lines();
    let early = starts(&logged);
    assert_eq!(early.len(), 1, "{logged:?}");
    assert_eq!(early[0]["fields"]["outcome"], "session_not_found");
    assert!(early[0]["fields"]["session_id"].is_null(), "{logged:?}");
    assert!(
        !serde_json::to_string(&logged).unwrap().contains("forged"),
        "the log names a request identity: {logged:?}"
    );

    // The row is approved and started; the same request replayed under the
    // same ticket is refused as a conflict (one approval, one connection).
    let claim = claim_recovery(&state, Purpose::Auto).await.unwrap();
    let ticket = claim["ticket"].as_str().unwrap().to_owned();
    let started = recover(
        State((state.clone(), 0)),
        ConnectInfo(loopback()),
        web_headers(),
        Json(start_request(&ticket, epoch, "session-0", "team-a")),
    )
    .await;
    assert_eq!(started.status(), StatusCode::OK);
    let replay = recover(
        State((state.clone(), 0)),
        ConnectInfo(loopback()),
        web_headers(),
        Json(start_request(&ticket, epoch, "session-0", "team-a")),
    )
    .await;
    assert_eq!(replay.status(), StatusCode::CONFLICT);
    let logged = lines();
    let starts = starts(&logged);
    assert_eq!(starts.len(), 3, "{logged:?}");
    assert_eq!(starts[0]["fields"]["outcome"], "session_not_found");
    assert_eq!(starts[1]["fields"]["outcome"], "ok");
    assert_eq!(
        starts[2]["fields"]["outcome"], "external_access_conflict",
        "the replay is refused by code"
    );
    assert_eq!(starts[2]["fields"]["session_id"], "session-0");
    let text = serde_json::to_string(&logged).unwrap();
    for secret in ["team-a", "cli_a", &ticket] {
        assert!(
            !text.contains(secret),
            "the log names an identity: {secret}"
        );
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_read_failure_logs_no_request_identity() {
    let cli = FakeCli::install();
    let mut state = crate::server::tests::routing_test_state();
    let log_path = cli.root.join("runtime.log");
    state.runtime_log =
        crate::runtime_log::RuntimeLog::with_path_and_limit(log_path.clone(), 64 * 1024);
    let lines = || -> Vec<serde_json::Value> {
        std::fs::read_to_string(&log_path)
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect()
    };
    // A path is request text: a forged identity sent there is refused by
    // the discovery failure and never echoed.
    let forged_path = "cli_forged-ticket-ou_forged";
    let _held = state.external_access.discovery.lock().await;
    let busy = get(
        State((state.clone(), 0)),
        ConnectInfo(loopback()),
        Path(forged_path.to_owned()),
        Query(AuthQuery { token: None }),
        web_headers(),
    )
    .await;
    assert_eq!(busy.status(), StatusCode::TOO_MANY_REQUESTS);
    let logged = lines();
    assert_eq!(logged.len(), 1, "{logged:?}");
    assert_eq!(logged[0]["stage"], "external_access_get");
    assert_eq!(logged[0]["fields"]["outcome"], "external_access_busy");
    assert!(logged[0]["fields"]["session_id"].is_null(), "{logged:?}");
    drop(_held);

    // A known key is echoed, so the user can tell which Agent's panel read
    // failed; a successful read still logs nothing.
    sessions_with(&state, |_| api_only(), 1);
    let _held = state.external_access.discovery.lock().await;
    let busy = get(
        State((state.clone(), 0)),
        ConnectInfo(loopback()),
        Path("session-0".to_owned()),
        Query(AuthQuery { token: None }),
        web_headers(),
    )
    .await;
    assert_eq!(busy.status(), StatusCode::TOO_MANY_REQUESTS);
    let logged = lines();
    assert_eq!(logged.len(), 2, "{logged:?}");
    assert_eq!(logged[1]["fields"]["session_id"], "session-0");
    drop(_held);
    let text = serde_json::to_string(&logged).unwrap();
    assert!(
        !text.contains("forged"),
        "the log names a request identity: {text}"
    );
}

#[test]
fn reconnect_intent_follows_only_unchanged_bindings() {
    let mut saved = saved_feishu_many(&[("team-a", "cli_a"), ("team-b", "cli_b")]);
    let legacy = serde_json::to_value(&saved).unwrap();
    assert!(legacy.get("feishu_reconnect").is_none());
    saved = serde_json::from_value(legacy).unwrap();
    assert!(saved.feishu_reconnect.is_empty());
    saved.feishu_reconnect = vec!["team-a".into(), "team-b".into()];
    let next = list_settings(
        vec![
            ("team-a".into(), "cli_a".into()),
            ("team-b".into(), "cli_new".into()),
        ],
        &saved,
        None,
    )
    .unwrap();
    assert_eq!(next.feishu_reconnect, ["team-a"]);
    assert!(list_settings(vec![], &saved, None)
        .unwrap()
        .feishu_reconnect
        .is_empty());
    assert!(matches!(
        serde_json::from_value::<RecoveryRequest>(json!({})).unwrap(),
        RecoveryRequest::Claim {
            purpose: Purpose::Manual
        }
    ));
}

#[cfg(unix)]
#[tokio::test]
async fn automatic_recovery_only_lists_lost_connections_and_preserves_manual_ticket() {
    let cli = FakeCli::install();
    let state = crate::server::tests::routing_test_state();
    sessions_with(
        &state,
        |i| {
            if i == 0 {
                api_only()
            } else {
                saved_feishu_many(&[("team-a", "cli_a"), ("team-b", "cli_b")])
            }
        },
        2,
    );
    let epoch = *state.mem_epoch.read().unwrap();
    let manual = claim_recovery(&state, Purpose::Manual).await.unwrap();
    assert_eq!(claimed_items(&manual).len(), 3);
    let ticket = manual["ticket"].as_str().unwrap();
    assert!(claimed_items(&claim_recovery(&state, Purpose::Auto).await.unwrap()).is_empty());
    let take =
        |token: &str, purpose| take_recovery(&state, "session-1", "team-a", epoch, token, purpose);
    assert!(take(ticket, Purpose::Manual).is_ok());
    state
        .sessions
        .lock()
        .unwrap()
        .get_mut("session-1")
        .unwrap()
        .external_access
        .feishu_reconnect
        .push("team-a".into());
    let auto = claim_recovery(&state, Purpose::Auto).await.unwrap();
    let rows = claimed_items(&auto);
    assert_eq!(rows.len(), 1);
    assert_eq!(item_profile(&rows[0]), "team-a");
    let reconnect = auto["ticket"].as_str().unwrap();
    assert!(take(reconnect, Purpose::Auto).is_ok());
    assert!(matches!(take(ticket, Purpose::Auto), Err(CONFLICT)));
    assert!(matches!(take(reconnect, Purpose::Manual), Err(CONFLICT)));
    state
        .sessions
        .lock()
        .unwrap()
        .get_mut("session-1")
        .unwrap()
        .external_access
        .feishu_reconnect
        .clear();
    assert!(matches!(take(reconnect, Purpose::Auto), Err(CONFLICT)));
    assert!(take(ticket, Purpose::Manual).is_ok());
    assert_eq!(consume_children(&cli), 0);
}

// ---- Per-channel external input projection -------------------------------
//
// The sidebar shows one mark per Agent. The Host decides what that mark may
// claim, per channel: a Feishu listener is a consumer that printed its ready
// marker and has not exited (a binding-table entry with a link), `total` is
// every saved binding (connected or not), and the General API is the
// effective flag. The single `accepts_external_input` bit stays for older
// clients and is exactly "any channel". These tests read the projection and
// the published event, never a profile or a credential.

type Projection = (ExternalInputProjection, bool);

fn projection_of(state: &AppState, id: &str) -> Projection {
    let sessions = state.sessions.lock().unwrap();
    let session = &sessions[id];
    (session.external_input, session.accepts_external_input)
}

/// Project `id` the way a settings PUT does: under MEM → sessions → table
/// with the live epoch the caller holds.
fn project_like_a_put(state: &AppState, id: &str) {
    let live_epoch = state.mem_epoch.read().unwrap();
    let mut sessions = state.sessions.lock().unwrap();
    let table = state.external_access.locked().unwrap();
    let session = sessions.get_mut(id).unwrap();
    project_input(state, session, &table, *live_epoch);
}

/// The next `session_external_input_changed` of `id` after `after`, as
/// JSON. Subscribe before the step that publishes: a broadcast channel
/// delivers to the receivers that exist when the event is published.
async fn input_event_after(
    _state: &AppState,
    mut receiver: tokio::sync::broadcast::Receiver<crate::server::WireEvent>,
    id: &str,
    after: u64,
) -> serde_json::Value {
    let deadline = Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let event = tokio::time::timeout(
            deadline.saturating_duration_since(Instant::now()),
            receiver.recv(),
        )
        .await
        .expect("the Host publishes the change")
        .expect("the event channel is live");
        let crate::server::WireEvent::SemanticEvent { event_seq, event } = event else {
            continue;
        };
        if event_seq <= after {
            continue;
        }
        let event = serde_json::to_value(&*event).unwrap();
        if event["type"] == "session_external_input_changed" && event["session_id"] == id {
            return event;
        }
    }
}

/// Insert a connection for `(id, profile)` and project as the adopt does.
async fn connect(state: &AppState, id: &str, profile: &str, app_id: &str) -> u64 {
    let epoch = *state.mem_epoch.read().unwrap();
    let link = test_api::live_link(state, id, profile, app_id, epoch).await;
    test_api::insert_live_binding(state, id, profile, app_id, epoch, link);
    project_like_a_put(state, id);
    epoch
}

#[cfg(unix)]
#[tokio::test]
async fn a_listener_is_counted_per_channel_and_its_exit_keeps_the_api_channel() {
    let _cli = FakeCli::install();
    let mut state = crate::server::tests::routing_test_state();
    sessions_with(&state, |_| saved_feishu("team-a", "cli_a"), 1);
    // General API inherited from the Host default: open before anything
    // connects. The old bit is true from here on and never moves again in
    // this test; only the per-channel projection does.
    state.agent_api = Arc::new(crate::server::agent_api::AgentApi::new(true));
    assert!(
        state.agent_api.enabled(),
        "the fixture Host enables the API"
    );
    project_like_a_put(&state, "session-0");
    let saved_not_connected = (
        ExternalInputProjection {
            general_api: true,
            feishu: FeishuListeners {
                listening: 0,
                total: 1,
            },
        },
        true,
    );
    assert_eq!(projection_of(&state, "session-0"), saved_not_connected);

    connect(&state, "session-0", "team-a", "cli_a").await;
    let listening = (
        ExternalInputProjection {
            general_api: true,
            feishu: FeishuListeners {
                listening: 1,
                total: 1,
            },
        },
        true,
    );
    assert_eq!(
        projection_of(&state, "session-0"),
        listening,
        "a ready consumer is a listener"
    );

    // The consumer dies on its own: the task retires the row and projects.
    let after = state.semantic_delivery.baseline();
    let receiver = state.events.subscribe();
    {
        let mut table = state.external_access.locked().unwrap();
        table
            .bindings
            .get_mut(&Key::new("session-0", "team-a"))
            .unwrap()
            .link
            .as_ref()
            .unwrap()
            .kill_for_test();
    }
    let event = input_event_after(&state, receiver, "session-0", after).await;
    let live_epoch = *state.mem_epoch.read().unwrap();
    assert!(
        test_api::wait_retired(&state, "session-0", "team-a", live_epoch).await,
        "the task retired its own row"
    );
    assert_eq!(
        event["accepts_external_input"], true,
        "the bit alone would say nothing changed"
    );
    assert_eq!(
        event["external_input"],
        json!({ "general_api": true, "feishu": { "listening": 0, "total": 1 } }),
        "the event names the channel that went away"
    );
    assert_eq!(
        projection_of(&state, "session-0"),
        saved_not_connected,
        "snapshot and event agree: stopped with a saved binding is not 'no binding'"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn partial_listeners_are_counted_and_only_this_agents_bindings_count() {
    let _cli = FakeCli::install();
    let state = crate::server::tests::routing_test_state();
    sessions_with(&state, |_| ExternalAccessSettings::default(), 2);
    let two = saved_feishu_many(&[("team-a", "cli_a"), ("team-b", "cli_b")]);
    state
        .sessions
        .lock()
        .unwrap()
        .get_mut("session-0")
        .unwrap()
        .external_access = two;
    // session-1 binds the profile the fake CLI knows (`team-b`/`cli_b`).
    state
        .sessions
        .lock()
        .unwrap()
        .get_mut("session-1")
        .unwrap()
        .external_access = saved_feishu("team-b", "cli_b");
    project_like_a_put(&state, "session-0");
    assert_eq!(
        projection_of(&state, "session-0"),
        (
            ExternalInputProjection {
                general_api: false,
                feishu: FeishuListeners {
                    listening: 0,
                    total: 2
                }
            },
            false,
        ),
        "all stopped: the bit is false, total still counts both"
    );
    connect(&state, "session-0", "team-a", "cli_a").await;
    assert_eq!(
        projection_of(&state, "session-0"),
        (
            ExternalInputProjection {
                general_api: false,
                feishu: FeishuListeners {
                    listening: 1,
                    total: 2
                }
            },
            true,
        ),
        "one of two listening is 1/2, never presented as all"
    );
    connect(&state, "session-1", "team-b", "cli_b").await;
    project_like_a_put(&state, "session-0");
    assert_eq!(
        projection_of(&state, "session-0").0.feishu.listening,
        1,
        "another Agent's listener never counts here"
    );
    assert_eq!(
        projection_of(&state, "session-1").0.feishu,
        FeishuListeners {
            listening: 1,
            total: 1
        }
    );
}

#[tokio::test]
async fn nothing_published_when_no_channel_changes_and_no_bindings_means_zero_total() {
    let _cli = NoCli::install();
    let state = crate::server::tests::routing_test_state();
    sessions_with(&state, |_| ExternalAccessSettings::default(), 1);
    project_like_a_put(&state, "session-0");
    let first = projection_of(&state, "session-0");
    assert_eq!(
        first.0.feishu,
        FeishuListeners {
            listening: 0,
            total: 0
        },
        "no binding at all"
    );
    let after_first = state.semantic_delivery.baseline();
    project_like_a_put(&state, "session-0");
    assert_eq!(projection_of(&state, "session-0"), first);
    assert_eq!(
        state.semantic_delivery.baseline(),
        after_first,
        "an unchanged projection publishes nothing"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn a_ready_marker_for_another_event_key_is_not_a_listener() {
    let cli = FakeCli::install();
    // The consumer reports a subscription this Host never asked for.
    std::fs::write(cli.root.join("ready_key"), "im.message.receive_v1_wrong").unwrap();
    let state = crate::server::tests::routing_test_state();
    sessions_with(&state, |_| saved_feishu("team-a", "cli_a"), 1);
    let epoch = *state.mem_epoch.read().unwrap();
    project_like_a_put(&state, "session-0");
    let before = projection_of(&state, "session-0");
    let body = claim_recovery(&state, Purpose::Manual).await.unwrap();
    let ticket = body["ticket"].as_str().unwrap().to_owned();
    let started = recover(
        State((state.clone(), 0)),
        ConnectInfo(loopback()),
        web_headers(),
        Json(start_request(&ticket, epoch, "session-0", "team-a")),
    )
    .await;
    assert_eq!(
        started.status(),
        StatusCode::SERVICE_UNAVAILABLE,
        "a wrong subscription is a start failure, never a running connection"
    );
    let answer = axum::body::to_bytes(started.into_body(), 1 << 16)
        .await
        .unwrap();
    let answer: serde_json::Value = serde_json::from_slice(&answer).unwrap();
    assert_ne!(
        answer["feishu_running"], true,
        "the start answers not running"
    );
    assert_eq!(
        state
            .external_access
            .binding_failure("session-0", "team-a", epoch),
        Some("feishu_gateway_event_mismatch"),
        "the failure is recorded for the row like any other start failure"
    );
    assert!(!state
        .external_access
        .running_binding("session-0", "team-a", epoch));
    assert_eq!(
        projection_of(&state, "session-0"),
        before,
        "the projection never counted it"
    );
    assert_eq!(consume_children(&cli), 1, "one child was started");
    // The child that printed the wrong marker is killed: no consumer of
    // this Host stays alive after the refused start.
    let mut alive = true;
    for _ in 0..100 {
        if consume_children_alive(&cli) == 0 {
            alive = false;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(!alive, "the wrongly-subscribed consumer was killed");
}

#[cfg(unix)]
#[tokio::test]
async fn a_stream_that_ends_after_ready_retires_the_listener_and_keeps_the_others() {
    let cli = FakeCli::install();
    let state = crate::server::tests::routing_test_state();
    sessions_with(
        &state,
        |_| saved_feishu_many(&[("team-a", "cli_a"), ("team-b", "cli_b")]),
        1,
    );
    let epoch = *state.mem_epoch.read().unwrap();
    // team-a starts plain and stays; team-b is armed to end its stream on a
    // trigger written below.
    connect(&state, "session-0", "team-a", "cli_a").await;
    std::fs::write(cli.root.join("ready_then_eof"), "").unwrap();
    connect(&state, "session-0", "team-b", "cli_b").await;
    // The marker is consumed by the consumer it armed (it arms one child).
    let _ = std::fs::remove_file(cli.root.join("ready_then_eof"));
    assert_eq!(
        projection_of(&state, "session-0").0.feishu,
        FeishuListeners {
            listening: 2,
            total: 2
        },
        "both were adopted alive and projected before anything ends"
    );
    let after = state.semantic_delivery.baseline();
    let receiver = state.events.subscribe();
    // Only now does the stream of team-b end; its process stays alive.
    std::fs::write(cli.root.join("close_stream"), "").unwrap();
    assert!(
        test_api::wait_retired(&state, "session-0", "team-b", epoch).await,
        "the task noticed the ended stream and retired its row"
    );
    let event = input_event_after(&state, receiver, "session-0", after).await;
    assert_eq!(
        event["external_input"]["feishu"],
        json!({ "listening": 1, "total": 2 }),
        "the other listener keeps the Agent at 1/2"
    );
    assert_eq!(
        projection_of(&state, "session-0").0.feishu,
        FeishuListeners {
            listening: 1,
            total: 2
        }
    );
    assert!(!state
        .external_access
        .running_binding("session-0", "team-b", epoch));
}

/// The archive's own window: a manifest edit marks the row frozen (phase 2 of
/// its commit) and only then does the archive close the gate (`deleting`).
/// A child whose start or ready marker lands in between is refused at both
/// the start and the adoption — the row already refuses every input, so a
/// listener adopted here could only be killed right after, or worse, serve.
/// Nothing is published and no row remains.
#[cfg(unix)]
#[tokio::test]
async fn a_frozen_row_refuses_the_start_the_spawn_and_the_adoption_before_its_gate_closes() {
    let cli = FakeCli::install();
    let state = crate::server::tests::routing_test_state();
    sessions_with(
        &state,
        |_| saved_feishu_many(&[("team-a", "cli_a"), ("team-b", "cli_b")]),
        1,
    );
    let epoch = *state.mem_epoch.read().unwrap();
    // team-a is live first, so the Agent has something to lose.
    connect(&state, "session-0", "team-a", "cli_a").await;
    let before = projection_of(&state, "session-0");
    let baseline = state.semantic_delivery.baseline();
    // Every count below is relative: team-a's own consumer is already one.
    let consumers = consume_children(&cli);
    assert_eq!(consumers, 1, "team-a's consumer is the only one so far");
    // The manifest has marked the row frozen; the archive's gate is not
    // closed yet (this is the window between the two).
    {
        let mut sessions = state.sessions.lock().unwrap();
        let session = sessions.get_mut("session-0").unwrap();
        session.archived = true;
        session.input_blocked_reason = Some("archived");
    }
    assert!(
        !state.external_access.is_deleting("session-0"),
        "the fixture is before the archive's gate"
    );
    // A start of team-b through the real start path is refused before any
    // child is spawned.
    let started = activate(
        &state,
        "session-0",
        epoch,
        "team-b",
        "cli_b",
        None,
        &FeishuScope::PrivateOnly,
    )
    .await;
    // The start's own first check names the frozen reason; either way no
    // child is spawned for a frozen row.
    assert!(
        matches!(started, Err("archived") | Err("external_access_conflict")),
        "a frozen row starts no listener: {started:?}"
    );
    assert!(
        test_api::binding_pid(&state, &Key::new("session-0", "team-b")).is_none(),
        "no child was left behind"
    );
    assert_eq!(
        consume_children(&cli),
        consumers,
        "the first check spawned nothing"
    );
    // The row thaws, a start passes its first check and is held right
    // before its spawn; the freeze lands meanwhile, and the guard under the
    // locks is what refuses it — no child is created at all.
    {
        let mut sessions = state.sessions.lock().unwrap();
        let session = sessions.get_mut("session-0").unwrap();
        session.input_blocked_reason = None;
        session.archived = false;
    }
    let release = test_api::pause_before_spawn(&state);
    let start = tokio::spawn({
        let state = state.clone();
        async move {
            activate(
                &state,
                "session-0",
                epoch,
                "team-b",
                "cli_b",
                None,
                &FeishuScope::PrivateOnly,
            )
            .await
        }
    });
    let held = Instant::now() + std::time::Duration::from_secs(10);
    while !test_api::start_is_paused(&state) && Instant::now() < held {
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert!(
        test_api::start_is_paused(&state),
        "the start reached its pause"
    );
    {
        let mut sessions = state.sessions.lock().unwrap();
        let session = sessions.get_mut("session-0").unwrap();
        session.input_blocked_reason = Some("archived");
        session.archived = true;
    }
    release.send(()).await.unwrap();
    let outcome = tokio::time::timeout(std::time::Duration::from_secs(20), start)
        .await
        .expect("the refused start finishes")
        .unwrap();
    assert_eq!(
        outcome,
        Err("external_access_conflict"),
        "the spawn guard refuses a row frozen after the first check"
    );
    assert_eq!(
        consume_children(&cli),
        consumers,
        "the guard spawned nothing"
    );
    assert!(
        test_api::binding_pid(&state, &Key::new("session-0", "team-b")).is_none(),
        "the guard left no child behind"
    );
    assert!(
        state
            .external_access
            .binding_failure("session-0", "team-b", epoch)
            .is_none(),
        "a refusal before the spawn records no failure"
    );
    // A child that was already started before the row froze (its ready
    // marker landed in the window) is refused at the adoption as well.
    let link = test_api::live_link(&state, "session-0", "team-b", "cli_b", epoch).await;
    let pid = link.pid_for_test();
    let adopted = test_api::adopt(&state, "session-0", "team-b", "cli_b", "cli_b", epoch, link);
    assert_eq!(
        adopted,
        Err("external_access_conflict"),
        "a frozen row adopts no listener"
    );
    // The kill follows the drop; wait for the exit, bounded, instead of
    // reading /proc once.
    {
        let deadline = Instant::now() + std::time::Duration::from_secs(10);
        while alive(pid) && Instant::now() < deadline {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert!(!alive(pid), "the refused child is killed with its link");
    }
    assert!(
        !state
            .external_access
            .running_binding("session-0", "team-b", epoch),
        "no running binding remains"
    );
    assert!(
        state
            .external_access
            .binding_failure("session-0", "team-b", epoch)
            .is_none(),
        "the adoption records nothing itself"
    );
    assert_eq!(
        projection_of(&state, "session-0"),
        before,
        "the projection is untouched"
    );
    assert_eq!(
        state.semantic_delivery.baseline(),
        baseline,
        "no event was published"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn an_adopt_of_a_consumer_that_already_ended_lands_nothing_and_answers_not_running() {
    let cli = FakeCli::install();
    let state = crate::server::tests::routing_test_state();
    sessions_with(
        &state,
        |_| saved_feishu_many(&[("team-a", "cli_a"), ("team-b", "cli_b")]),
        1,
    );
    let epoch = *state.mem_epoch.read().unwrap();
    // team-a is live first, so the Agent has something to lose.
    connect(&state, "session-0", "team-a", "cli_a").await;
    let before = projection_of(&state, "session-0");
    let baseline = state.semantic_delivery.baseline();
    // Start team-b through the real start path, end its child before the
    // adoption, then run the real adoption.
    std::fs::write(cli.root.join("ready_then_eof"), "").unwrap();
    let mut link = test_api::live_link(&state, "session-0", "team-b", "cli_b", epoch).await;
    // The marker is consumed by the consumer it armed (it arms one child).
    let _ = std::fs::remove_file(cli.root.join("ready_then_eof"));
    std::fs::write(cli.root.join("close_stream"), "").unwrap();
    // The child's stream ends; the task notices and its link is dead.
    // (The task's retire finds no row and writes nothing: the link is
    // still in the test's hands, not in the table.)
    let deadline = Instant::now() + std::time::Duration::from_secs(10);
    while test_api::link_running(&mut link) && Instant::now() < deadline {
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert!(
        !test_api::link_running(&mut link),
        "the task ended the connection before the adoption"
    );
    let outcome = test_api::adopt(&state, "session-0", "team-b", "cli_b", "cli_b", epoch, link);
    assert_eq!(
        outcome,
        Err("feishu_gateway_exited"),
        "a dead consumer is refused, not adopted"
    );
    assert!(!state
        .external_access
        .running_binding("session-0", "team-b", epoch));
    assert!(
        state
            .external_access
            .binding_failure("session-0", "team-b", epoch)
            .is_none(),
        "the adoption records nothing itself; the start's error path does"
    );
    assert_eq!(
        projection_of(&state, "session-0"),
        before,
        "the projection is untouched"
    );
    assert_eq!(
        state.semantic_delivery.baseline(),
        baseline,
        "no success event was published"
    );
    // The in-memory settings are what an adoption writes first (and then
    // persists); a refused adoption leaves them without the intent.
    assert!(
        !state.sessions.lock().unwrap()["session-0"]
            .external_access
            .reconnect_requested("team-b"),
        "no reconnect intent was recorded for a connection that never was"
    );
}

/// Children of the fake CLI still alive, by the pid files it wrote.
#[cfg(unix)]
fn consume_children_alive(cli: &FakeCli) -> usize {
    std::fs::read_dir(&cli.root)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .filter(|entry| {
                    entry
                        .file_name()
                        .to_string_lossy()
                        .starts_with("consume_pid.")
                })
                .filter(|entry| {
                    let pid = std::fs::read_to_string(entry.path())
                        .ok()
                        .and_then(|text| text.trim().parse::<i32>().ok());
                    pid.is_some_and(|pid| {
                        // Signal 0 probes existence; a zombie is reaped by the Host.
                        unsafe { libc::kill(pid, 0) == 0 }
                    })
                })
                .count()
        })
        .unwrap_or(0)
}

#[cfg(unix)]
async fn scope_put(state: &AppState, id: &str, value: Value) -> (StatusCode, Value) {
    let response = put(
        State((state.clone(), 0)),
        ConnectInfo(loopback()),
        Path(id.to_owned()),
        Query(AuthQuery { token: None }),
        web_headers(),
        Ok(Json(serde_json::from_value(value).unwrap())),
    )
    .await;
    json_response(response).await
}

#[cfg(unix)]
async fn json_response(response: Response) -> (StatusCode, Value) {
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}

#[cfg(unix)]
#[tokio::test]
async fn feishu_scope_group_discovery_is_authenticated_paged_and_metadata_only() {
    let cli = FakeCli::install();
    let state = crate::server::tests::routing_test_state();
    sessions_with(&state, |_| saved_feishu("team-a", "cli_a"), 1);
    let list = |headers, token: Option<&str>| {
        feishu_groups(
            State((state.clone(), 0)),
            ConnectInfo(loopback()),
            Path("session-0".into()),
            headers,
            Ok(Json(GroupsRequest {
                profile: "team-a".into(),
                page_token: token.map(str::to_owned),
            })),
        )
    };
    let mut headers = web_headers();
    headers.remove("origin");
    assert_eq!(list(headers, None).await.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(
        list(web_headers(), Some("bad token")).await.status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert!(!std::fs::read_to_string(cli.root.join("log"))
        .unwrap_or_default()
        .contains("+chat-list"));
    assert_eq!(
        json_response(list(web_headers(), None).await).await,
        (
            StatusCode::OK,
            json!({"groups":[{"chat_id":"oc_alpha","name":"Group A"}],"next_page_token":"cursor2"})
        )
    );
    assert_eq!(
        json_response(list(web_headers(), Some("cursor2")).await).await,
        (
            StatusCode::OK,
            json!({"groups":[{"chat_id":"oc_beta","name":"Group B"}]})
        )
    );
    assert_eq!(
        std::fs::read_to_string(cli.root.join("log"))
            .unwrap()
            .lines()
            .filter(|line| line
                .contains("im +chat-list --as bot --types group --page-size 20 --format json"))
            .count(),
        2
    );
    assert_eq!(cli.calls("--page-all"), 0);
}

#[cfg(unix)]
#[tokio::test]
async fn feishu_scope_edits_live_revoke_old_link_reply_permit_and_confirmation() {
    use crate::server::agent_api;
    let cli = FakeCli::install();
    let state = crate::server::tests::routing_test_state();
    let id = crate::server::tests::register_real_worker(&state, "FEISHU_SCOPE_RUNTIME");
    state
        .sessions
        .lock()
        .unwrap()
        .get_mut(&id)
        .unwrap()
        .external_access = saved_feishu("team-a", "cli_a");
    let epoch = *state.mem_epoch.read().unwrap();
    let profile = "team-a";
    let key = Key::new(&id, profile);
    let private = FeishuScope::PrivateOnly;
    let group_a = FeishuScope::PrivateAndGroup {
        chat_id: "oc_alpha".into(),
    };
    let group_b = FeishuScope::PrivateAndGroup {
        chat_id: "oc_beta".into(),
    };
    let group_missing = FeishuScope::PrivateAndGroup {
        chat_id: "oc_missing".into(),
    };
    let payload = |prior: &FeishuScope, next: &FeishuScope, confirm: bool| {
        json!({
            "mem_epoch":epoch, "feishu_profiles":[profile],
            "previous":{"feishu_profiles":[profile],"feishu_scopes":[{"profile":profile,"scope":prior}]},
            "feishu_scopes":[{"profile":profile,"scope":next,"confirm_group":confirm}],
        })
    };
    let connect = |scope: FeishuScope| {
        let state = state.clone();
        let id = id.clone();
        async move {
            let claim = claim_recovery(&state, Purpose::Manual).await.unwrap();
            let ticket = claim["ticket"].as_str().unwrap();
            let row = claimed_items(&claim)
                .into_iter()
                .find(|r| r["session_id"] == id && r["profile"] == profile)
                .unwrap();
            assert_eq!(projected_scope(&row["scope"]), Some(scope.clone()));
            if scope != FeishuScope::PrivateOnly {
                let missing = take_scoped_recovery(
                    &state,
                    &id,
                    profile,
                    epoch,
                    ticket,
                    Purpose::Manual,
                    None,
                );
                assert!(matches!(missing, Err(CONFLICT)));
            }
            let response = recover(
                State((state, 0)),
                ConnectInfo(loopback()),
                web_headers(),
                Json(RecoveryRequest::Start {
                    ticket: ticket.to_owned(),
                    mem_epoch: epoch,
                    session_id: id,
                    profile: profile.into(),
                    feishu_scope: Some(scope),
                }),
            )
            .await;
            assert_eq!(
                response.status(),
                StatusCode::OK,
                "{:?}",
                json_response(response).await
            );
        }
    };
    let link_id = || {
        state
            .external_access
            .locked()
            .unwrap()
            .bindings
            .get(&key)
            .and_then(|b| b.link.as_ref())
            .map(feishu_link::Link::id)
    };
    connect(private.clone()).await;
    let first = link_id().unwrap();
    for (body, expected) in [
        (
            payload(&private, &group_a, false),
            "feishu_group_confirm_required",
        ),
        (payload(&group_a, &group_b, true), "external_access_stale"),
        (
            payload(&private, &group_missing, true),
            "feishu_bot_not_in_group",
        ),
    ] {
        let (status, result) = scope_put(&state, &id, body).await;
        assert!(!status.is_success());
        assert_eq!(result["error"], expected);
        assert_eq!(
            link_id(),
            Some(first),
            "rejected save left original authority alone"
        );
    }
    let (status, result) = scope_put(&state, &id, payload(&private, &group_a, true)).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(
        result["feishu_bindings"][0]["scope"],
        json!({"mode":"private_and_group","chat_id":"oc_alpha","group_name":"Group A"})
    );
    assert_eq!(link_id(), None);
    connect(group_a.clone()).await;
    let old_link = link_id().unwrap();
    // The real scoped admission is the barrier, not a timing guess.
    cli.push_event(
        &json!({"type":feishu_process::EVENT,"message_type":"text","message_id":"om_live_alpha",
        "sender_id":"ou_usera","sender_type":"user","chat_type":"group","chat_id":"oc_alpha",
        "content":"@Bot A question","mentions":[{"id":"ou_bota","key":"@_user_1","name":"Bot A"}]}),
    );
    let deadline = Instant::now() + std::time::Duration::from_secs(5);
    let (request, text, _) = loop {
        if let Some(admitted) = agent_api::test_api::admitted(&state, &id)
            .into_iter()
            .next()
        {
            break admitted;
        }
        assert!(Instant::now() < deadline, "group request was not admitted");
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    };
    assert!(
        text.contains("\"type\":\"group\"") && text.ends_with("question"),
        "{text}"
    );
    let (context, worker) = agent_api::test_api::request_scope(&state, &request);
    let late = agent_api::test_api::reply_event(
        &state,
        &id,
        &request,
        "old audience must not receive this",
        true,
    );
    // Legacy list saves keep group scope, name, and the live link.
    let (status, _) = scope_put(&state, &id, json!({"mem_epoch":epoch,"previous":{"feishu_profiles":[profile]},"feishu_profiles":[profile]})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(link_id(), Some(old_link));
    let before = state.sessions.lock().unwrap()[&id]
        .turns
        .last()
        .unwrap()
        .turn_id
        .clone();
    let (status, result) = scope_put(&state, &id, payload(&group_a, &group_b, true)).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result["feishu_bindings"][0]["scope"]["chat_id"], "oc_beta");
    assert_eq!(result["feishu_running"], false);
    assert_eq!(
        state.sessions.lock().unwrap()[&id]
            .turns
            .last()
            .unwrap()
            .turn_id,
        before
    );
    assert!(!state.external_access.holds_link(&key, epoch, old_link));
    assert!(!state
        .external_access
        .restart_allowed(&state, &key, epoch, old_link, "cli_a"));
    assert!(!state.sessions.lock().unwrap()[&id]
        .external_access
        .reconnect_requested(profile));
    agent_api::record_topic(&state, &id, &context, &worker, late);
    assert!(agent_api::test_api::admitted(&state, &id).is_empty());
    let mut command = tokio::process::Command::new("/definitely-not-started");
    assert!(matches!(
        state
            .external_access
            .spawn_outbound(&key, epoch, old_link, &mut command),
        Err("external_access_disabled")
    ));
    assert!(cli.replies().is_empty());
    // A live B narrows to private, without deleting/recreating this Agent.
    connect(group_b.clone()).await;
    assert!(link_id().is_some());
    let (status, result) = scope_put(&state, &id, payload(&group_b, &private, false)).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(link_id(), None);
    connect(private).await;
    assert!(link_id().is_some());
    assert_eq!(*state.mem_epoch.read().unwrap(), epoch);
}

#[cfg(unix)]
#[tokio::test]
async fn feishu_scope_changes_invalidate_an_unconsumed_confirmation() {
    let _cli = FakeCli::install();
    let state = crate::server::tests::routing_test_state();
    let a = FeishuScope::PrivateAndGroup {
        chat_id: "oc_alpha".into(),
    };
    let b = FeishuScope::PrivateAndGroup {
        chat_id: "oc_beta".into(),
    };
    sessions_with(
        &state,
        |_| {
            let mut binding = FeishuBinding::private("team-a".into(), Some("cli_a".into()));
            binding.scope = a.clone();
            ExternalAccessSettings::from_feishu_bindings([binding]).unwrap()
        },
        1,
    );
    let epoch = *state.mem_epoch.read().unwrap();
    let claim = claim_recovery(&state, Purpose::Manual).await.unwrap();
    let ticket = claim["ticket"].as_str().unwrap();
    let take = |scope| {
        take_scoped_recovery(
            &state,
            "session-0",
            "team-a",
            epoch,
            ticket,
            Purpose::Manual,
            scope,
        )
    };
    assert!(take(Some(&a)).is_ok());
    assert!(matches!(take(Some(&b)), Err(CONFLICT)));
    assert!(matches!(take(None), Err(CONFLICT)));
    let (status, result) = scope_put(&state, "session-0", json!({
        "mem_epoch":epoch, "previous":{"feishu_profiles":["team-a"],"feishu_scopes":[{"profile":"team-a","scope":a}]},
        "feishu_scopes":[{"profile":"team-a","scope":b,"confirm_group":true}],
    })).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(
        state
            .external_access
            .locked()
            .unwrap()
            .recovery
            .as_ref()
            .unwrap()
            .ticket
            .as_deref(),
        Some(ticket)
    );
    assert!(matches!(take(Some(&a)), Err(CONFLICT)));
    assert!(matches!(take(Some(&b)), Err(CONFLICT)));
}

/// `verify_groups` proves an audience against a scripted joined list. Every
/// negative is table-driven: the proof reports nonmembership only when the
/// complete list was read and lacks the ID; anything that cuts the walk
/// short (a failing page, a loop, a page listed twice, a malformed required
/// ID, a CLI that cannot be reached) is "unavailable", never "not in".
#[cfg(unix)]
#[tokio::test]
async fn feishu_group_proof_reports_nonmembership_only_from_a_complete_list() {
    let cli = FakeCli::install();
    let identity = feishu_process::Identity {
        profile: "team-a".into(),
        app_id: "cli_a".into(),
        user_open_id: "ou_usera".into(),
        user_name: None,
        bot_open_id: "ou_bota".into(),
        bot_name: "Bot A".into(),
    };
    let page = |has_more: bool, token: &str, ids: &[(&str, &str)]| {
        let chats: Vec<String> = ids
            .iter()
            .map(|(id, name)| format!(r#"{{"chat_id":"{id}","name":"{name}"}}"#))
            .collect();
        format!(
            r#"{{"ok":true,"identity":"bot","data":{{"chats":[{}],"has_more":{has_more},"page_token":"{token}"}}}}"#,
            chats.join(",")
        )
    };
    let script = |pages: &[(String, String)]| {
        std::fs::write(
            cli.root.join("chat_pages"),
            pages
                .iter()
                .map(|(cursor, body)| format!("{cursor}\t{body}"))
                .collect::<Vec<_>>()
                .join("\n"),
        )
        .unwrap();
    };
    let both: Vec<String> = vec!["oc_alpha".to_owned(), "oc_beta".to_owned()];
    let alpha_only: Vec<String> = vec!["oc_alpha".to_owned()];
    // Complete over two pages, both required present: proven with names.
    script(&[
        (
            "".into(),
            page(true, "c2", &[("oc_x", "X"), ("oc_alpha", "Group A")]),
        ),
        ("c2".into(), page(false, "", &[("oc_beta", "Group B")])),
    ]);
    let proof = feishu_process::verify_groups(&identity, &both)
        .await
        .unwrap();
    assert_eq!(
        proof.names,
        [
            ("oc_alpha".to_owned(), "Group A".to_owned()),
            ("oc_beta".to_owned(), "Group B".to_owned()),
        ]
        .into_iter()
        .collect()
    );
    // Complete, one required ID missing: explicit nonmembership.
    script(&[("".into(), page(false, "", &[("oc_alpha", "Group A")]))]);
    assert_eq!(
        feishu_process::verify_groups(&identity, &both).await,
        Err(feishu_process::GroupProofFailure::NotIn("oc_beta".into()))
    );
    // A required ID that is only on the next page is proven by reading on.
    script(&[
        (
            "".into(),
            page(true, "c2", &[("oc_x", "X"), ("oc_alpha", "Group A")]),
        ),
        ("c2".into(), page(true, "c3", &[("oc_beta", "Group B")])),
        ("c3".into(), page(false, "", &[("oc_y", "Y")])),
    ]);
    assert!(feishu_process::verify_groups(&identity, &both)
        .await
        .is_ok());
    // Cut short: every one of these is unavailable, never nonmembership.
    let cases: Vec<(&str, Vec<(String, String)>, Vec<String>)> = vec![
        (
            "the list continues but the next page fails",
            vec![("".into(), page(true, "c2", &[("oc_x", "X")]))],
            both.clone(),
        ),
        (
            "the list continues past the page bound",
            (0..20)
                .map(|i| {
                    (
                        if i == 0 {
                            String::new()
                        } else {
                            format!("c{i}")
                        },
                        page(true, &format!("c{}", i + 1), &[(&format!("oc_x{i}"), "X")]),
                    )
                })
                .collect(),
            both.clone(),
        ),
        (
            "a cursor that hands back an earlier page (loop)",
            vec![
                ("".into(), page(true, "c2", &[("oc_x", "X")])),
                ("c2".into(), page(true, "c2", &[("oc_y", "Y")])),
            ],
            both.clone(),
        ),
        (
            "a cursor on the very page that completed the set hands back an earlier page",
            vec![
                (
                    "".into(),
                    page(true, "c2", &[("oc_x", "X"), ("oc_alpha", "Group A")]),
                ),
                ("c2".into(), page(true, "c2", &[("oc_beta", "Group B")])),
            ],
            both.clone(),
        ),
        (
            "the same group listed on two pages",
            vec![
                (
                    "".into(),
                    page(true, "c2", &[("oc_x", "X"), ("oc_alpha", "Group A")]),
                ),
                ("c2".into(), page(false, "", &[("oc_alpha", "Group A")])),
            ],
            both.clone(),
        ),
        (
            "a malformed required ID is refused, not filtered",
            vec![("".into(), page(false, "", &[("oc_alpha", "Group A")]))],
            vec!["oc_alpha".into(), "not an id".into()],
        ),
        ("a page the CLI cannot answer", vec![], alpha_only.clone()),
    ];
    for (name, pages, required) in cases {
        script(&pages);
        assert_eq!(
            feishu_process::verify_groups(&identity, &required).await,
            Err(feishu_process::GroupProofFailure::Unavailable),
            "{name}"
        );
    }
    // A group the bot left is simply not in the list: explicit nonmembership.
    std::fs::remove_file(cli.root.join("chat_pages")).unwrap();
    std::fs::write(cli.root.join("left_groups"), "oc_beta\n").unwrap();
    assert_eq!(
        feishu_process::verify_groups(&identity, &both).await,
        Err(feishu_process::GroupProofFailure::NotIn("oc_beta".into()))
    );
    std::fs::remove_file(cli.root.join("left_groups")).unwrap();
}

/// One binding, several explicitly selected groups: additions are proven
/// from one fresh joined list and need the confirmation; the saved audience
/// is a canonical ID list with presentation names; a real @ in each
/// selected group is admitted and one in any other group is silently
/// dropped; narrowing (even with the CLI unreachable) and an order-only
/// difference need neither confirmation nor the CLI, and only a real
/// authority change revokes the running listener.
#[cfg(unix)]
#[tokio::test]
async fn feishu_multi_group_binding_admits_exactly_the_selected_groups() {
    use crate::server::agent_api;
    let cli = FakeCli::install();
    let mut state = crate::server::tests::routing_test_state();
    let log_path = cli.root.join("runtime.log");
    state.runtime_log =
        crate::runtime_log::RuntimeLog::with_path_and_limit(log_path.clone(), 64 * 1024);
    let id = crate::server::tests::register_real_worker(&state, "FEISHU_MULTI_GROUP");
    state
        .sessions
        .lock()
        .unwrap()
        .get_mut(&id)
        .unwrap()
        .external_access = saved_feishu("team-a", "cli_a");
    let epoch = *state.mem_epoch.read().unwrap();
    let profile = "team-a";
    let key = Key::new(&id, profile);
    let private = FeishuScope::PrivateOnly;
    let both = FeishuScope::from_groups(["oc_alpha", "oc_beta"]).unwrap();
    let alpha = FeishuScope::from_groups(["oc_alpha"]).unwrap();
    let payload = |prior: &FeishuScope, next: &FeishuScope, confirm: Option<bool>| {
        let mut edit = json!({"profile":profile,"scope":next});
        if let Some(confirm) = confirm {
            edit["confirm_group"] = json!(confirm);
        }
        json!({
            "mem_epoch":epoch, "feishu_profiles":[profile],
            "previous":{"feishu_profiles":[profile],"feishu_scopes":[{"profile":profile,"scope":prior}]},
            "feishu_scopes":[edit],
        })
    };
    let scope_of =
        |body: &serde_json::Value| projected_scope(&body["feishu_bindings"][0]["scope"]).unwrap();
    let link_id = || {
        state
            .external_access
            .locked()
            .unwrap()
            .bindings
            .get(&key)
            .and_then(|b| b.link.as_ref())
            .map(feishu_link::Link::id)
    };
    let connect = |scope: FeishuScope| {
        let state = state.clone();
        let id = id.clone();
        async move {
            let claim = claim_recovery(&state, Purpose::Manual).await.unwrap();
            let ticket = claim["ticket"].as_str().unwrap();
            let row = claimed_items(&claim)
                .into_iter()
                .find(|r| r["session_id"] == id && r["profile"] == profile)
                .unwrap();
            assert_eq!(projected_scope(&row["scope"]), Some(scope.clone()));
            // A Start that echoes a different audience than the saved one
            // is refused: the user confirmed exactly this list.
            let mut wrong = scope.clone();
            if let FeishuScope::PrivateAndGroups { chat_ids } = &mut wrong {
                let mut ids = chat_ids.to_vec();
                ids.pop();
                wrong = FeishuScope::from_groups(ids).unwrap_or(FeishuScope::PrivateOnly);
            }
            if wrong != scope {
                assert!(matches!(
                    take_scoped_recovery(
                        &state,
                        &id,
                        profile,
                        epoch,
                        ticket,
                        Purpose::Manual,
                        Some(&wrong)
                    ),
                    Err(CONFLICT)
                ));
            }
            let response = recover(
                State((state.clone(), 0)),
                ConnectInfo(loopback()),
                web_headers(),
                Json(RecoveryRequest::Start {
                    ticket: ticket.to_owned(),
                    mem_epoch: epoch,
                    session_id: id,
                    profile: profile.into(),
                    feishu_scope: Some(scope),
                }),
            )
            .await;
            assert_eq!(
                response.status(),
                StatusCode::OK,
                "{:?}",
                json_response(response).await
            );
        }
    };
    let event = |message_id: &str, chat_id: &str| {
        json!({"type":feishu_process::EVENT,"message_type":"text","message_id":message_id,
        "sender_id":"ou_usera","sender_type":"user","chat_type":"group","chat_id":chat_id,
        "content":"@Bot A question","mentions":[{"id":"ou_bota","key":"@_user_1","name":"Bot A"}]})
    };
    // Wait for the next admitted request of this Agent beyond `known`.
    let admit = |state: &AppState, id: &str, known: Vec<String>| {
        let state = state.clone();
        let id = id.to_owned();
        async move {
            let deadline = Instant::now() + std::time::Duration::from_secs(5);
            loop {
                if let Some(admitted) = agent_api::test_api::admitted(&state, &id)
                    .into_iter()
                    .find(|(key, _, _)| !known.contains(key))
                {
                    break admitted;
                }
                assert!(Instant::now() < deadline, "group request was not admitted");
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        }
    };

    connect(private.clone()).await;
    let first = link_id().unwrap();
    // Adding IDs needs the per-binding confirmation; nothing is persisted.
    let (status, body) = scope_put(&state, &id, payload(&private, &both, Some(false))).await;
    assert_eq!(
        (status, body["error"].as_str()),
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            Some("feishu_group_confirm_required")
        )
    );
    assert_eq!(link_id(), Some(first));
    // Every refusal is one bounded-log line with its exact code and nothing
    // that names the user's data: no body, profile, App ID or chat ID.
    let log = std::fs::read_to_string(&log_path).unwrap();
    let line = log
        .lines()
        .rfind(|line| line.contains("\"external_access_put\""))
        .unwrap_or_default();
    assert!(
        line.contains("\"outcome\":\"feishu_group_confirm_required\""),
        "{log}"
    );
    for secret in [
        "oc_alpha",
        "oc_beta",
        "team-a",
        "cli_a",
        "feishu_scopes",
        "confirm_group",
    ] {
        assert!(!line.contains(secret), "{secret} leaked into {line}");
    }
    // Over the per-binding bound is refused before any CLI call.
    let over: Vec<String> = (0..=agent_core::session_store::MAX_FEISHU_GROUPS_PER_BINDING)
        .map(|i| format!("oc_{i}"))
        .collect();
    let over_scope = json!({"mode":"private_and_groups","chat_ids":over});
    let mut over_edit = payload(&private, &both, Some(true));
    over_edit["feishu_scopes"][0]["scope"] = over_scope;
    let (status, body) = scope_put(&state, &id, over_edit).await;
    assert_eq!(
        (status, body["error"].as_str()),
        (StatusCode::UNPROCESSABLE_ENTITY, Some("feishu_group_limit"))
    );
    // A duplicate or one-element list is malformed wire (refused by the
    // scope type itself, so the route answers `feishu_group_invalid` as for
    // any malformed `feishu_scopes`); the type-level cases are in Core.
    // The list proves both additions in one walk: alpha on page one, beta
    // behind the cursor, so exactly one traversal of two pages.
    let list_before = cli.calls_containing("im +chat-list --as bot --types group");
    let (status, body) = scope_put(&state, &id, payload(&private, &both, Some(true))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        cli.calls_containing("im +chat-list --as bot --types group") - list_before,
        2
    );
    assert_eq!(
        cli.calls("members/is_in_chat"),
        0,
        "membership is proven by the list only"
    );
    assert_eq!(cli.calls("im chats get"), 0);
    assert_eq!(
        body["feishu_bindings"][0]["scope"],
        json!({"mode":"private_and_groups","chat_ids":["oc_alpha","oc_beta"],"group_names":{"oc_alpha":"Group A","oc_beta":"Group B"}})
    );
    assert_eq!(body["feishu_multi_group_supported"], true);
    assert_eq!(
        body["feishu_running"], false,
        "a saved scope change revokes the old listener"
    );
    assert_eq!(link_id(), None);
    let saved = state.sessions.lock().unwrap()[&id].external_access.clone();
    assert_eq!(saved.feishu_binding(profile).unwrap().scope, both);
    connect(both.clone()).await;
    let both_link = link_id().unwrap();
    // From here on the bot has also joined oc_gamma, which the user never
    // selects in this stretch: a joined-but-unselected group.
    std::fs::write(cli.root.join("third_group"), "").unwrap();
    // A real @ in each selected group is admitted, naming that group.
    cli.push_event(&event("om_multi_a", "oc_alpha"));
    let (request_a, text_a, _) = admit(&state, &id, Vec::new()).await;
    assert!(
        text_a.contains(r#""group_id":"oc_alpha""#) && text_a.contains(r#""group_name":"Group A""#),
        "{text_a}"
    );
    let _ = &request_a;
    cli.push_event(&event("om_multi_b", "oc_beta"));
    let (_, text_b, _) = admit(&state, &id, vec![request_a.clone()]).await;
    assert!(
        text_b.contains(r#""group_id":"oc_beta""#) && text_b.contains(r#""group_name":"Group B""#),
        "{text_b}"
    );
    // A group the user did not select — joined (`oc_gamma`) or not
    // (`oc_x`) — is silently dropped: no admission, no reply, no reaction.
    let admitted_before = agent_api::test_api::admitted(&state, &id).len();
    cli.push_event(&event("om_multi_c", "oc_gamma"));
    cli.push_event(&event("om_multi_x", "oc_x"));
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert_eq!(
        agent_api::test_api::admitted(&state, &id).len(),
        admitted_before
    );
    assert!(cli.replies().is_empty());
    // Order alone is not a change: no confirmation, no CLI, the listener
    // keeps running.
    let reordered = FeishuScope::from_groups(["oc_beta", "oc_alpha"]).unwrap();
    assert_eq!(reordered, both, "canonical: the same set in any order");
    let (status, body) = scope_put(&state, &id, payload(&both, &reordered, None)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(link_id(), Some(both_link));
    assert_eq!(scope_of(&body), both);
    // The discovery slot is held for the whole addition proof, not only
    // at the entry check: park the proof on the CLI's first list page and
    // observe that a metadata listing is refused busy until it releases.
    std::fs::write(cli.root.join("list_hold"), "").unwrap();
    let list_calls = cli.calls_containing("im +chat-list --as bot --types group");
    let wide = FeishuScope::from_groups(["oc_alpha", "oc_beta", "oc_gamma"]).unwrap();
    let saving = {
        let state = state.clone();
        let id = id.clone();
        let (profile, epoch) = (profile.to_owned(), epoch);
        let (prior, next) = (both.clone(), wide.clone());
        tokio::spawn(async move {
            scope_put(
                &state,
                &id,
                json!({
                    "mem_epoch":epoch, "feishu_profiles":[profile],
                    "previous":{"feishu_profiles":[profile],"feishu_scopes":[{"profile":profile,"scope":prior}]},
                    "feishu_scopes":[{"profile":profile,"scope":next,"confirm_group":true}],
                }),
            )
            .await
        })
    };
    // Drive the save until the fake CLI has been asked for the list page.
    let parked = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            if cli.calls_containing("im +chat-list --as bot --types group") > list_calls {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await;
    assert!(parked.is_ok(), "the proof never reached the CLI");
    let listing = feishu_groups(
        State((state.clone(), 0)),
        ConnectInfo(loopback()),
        Path(id.clone()),
        web_headers(),
        Ok(Json(GroupsRequest {
            profile: profile.into(),
            page_token: None,
        })),
    )
    .await;
    assert_eq!(
        listing.status(),
        StatusCode::TOO_MANY_REQUESTS,
        "a listing ran beside an addition proof"
    );
    assert_eq!(
        json_response(listing).await.1["error"],
        "external_access_busy"
    );
    // While that save is in flight it holds the update lock, so a second
    // PUT — even a pure narrowing, which needs no discovery slot — is busy
    // and changes nothing. (The narrowing-needs-no-slot property is proven
    // below, with no save in flight.)
    let (status, body) = scope_put(&state, &id, payload(&wide, &alpha, None)).await;
    assert_eq!(
        (status, body["error"].as_str()),
        (StatusCode::TOO_MANY_REQUESTS, Some("external_access_busy")),
        "the update lock serializes saves"
    );
    std::fs::write(cli.root.join("list_release"), "").unwrap();
    let (status, body) = saving.await.unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(scope_of(&body), wide);
    std::fs::remove_file(cli.root.join("list_hold")).unwrap();
    std::fs::remove_file(cli.root.join("list_release")).unwrap();
    let listing = feishu_groups(
        State((state.clone(), 0)),
        ConnectInfo(loopback()),
        Path(id.clone()),
        web_headers(),
        Ok(Json(GroupsRequest {
            profile: profile.into(),
            page_token: None,
        })),
    )
    .await;
    assert_eq!(
        listing.status(),
        StatusCode::OK,
        "the slot is free once the proof is done"
    );
    // Back to the two-group audience the rest of this test continues from.
    let (status, body) = scope_put(&state, &id, payload(&wide, &both, None)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(link_id(), None);
    connect(both.clone()).await;
    let both_link = link_id().unwrap();
    // A request of THIS {A,B} listener, admitted on the current link, whose
    // reply right must not survive the narrowing below: the narrowing is
    // the only thing that changes between its admission and the check.
    let known: Vec<String> = agent_api::test_api::admitted(&state, &id)
        .into_iter()
        .map(|(key, _, _)| key)
        .collect();
    cli.push_event(&event("om_multi_late", "oc_beta"));
    let (request_late, _, _) = admit(&state, &id, known).await;
    let (context, worker) = agent_api::test_api::request_scope(&state, &request_late);
    let late = agent_api::test_api::reply_event(
        &state,
        &id,
        &request_late,
        "old audience must not receive this",
        true,
    );
    let admitted_before_narrow = agent_api::test_api::admitted(&state, &id).len();
    assert!(admitted_before_narrow >= 1);
    // Narrowing to one group needs no CLI either: prove it with a CLI
    // that answers nothing at all.
    let narrow = payload(&both, &alpha, None);
    std::fs::write(cli.root.join("chat_pages"), "\tnot json").unwrap();
    let list_calls = cli.calls_containing("im +chat-list --as bot --types group");
    let (status, body) = scope_put(&state, &id, narrow).await;
    std::fs::remove_file(cli.root.join("chat_pages")).unwrap();
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        cli.calls_containing("im +chat-list --as bot --types group"),
        list_calls
    );
    assert_eq!(
        body["feishu_bindings"][0]["scope"],
        json!({"mode":"private_and_group","chat_id":"oc_alpha","group_name":"Group A"})
    );
    assert_eq!(link_id(), None);
    assert!(!state.external_access.holds_link(&key, epoch, both_link));
    // The old audience's permits are closed: a late reply records nothing
    // and no request of that audience is still admitted.
    agent_api::record_topic(&state, &id, &context, &worker, late);
    assert!(agent_api::test_api::admitted(&state, &id).is_empty());
    assert!(cli.replies().is_empty());
    connect(alpha.clone()).await;
    assert!(link_id().is_some());
    // Clearing is a narrowing too.
    let (status, body) = scope_put(&state, &id, payload(&alpha, &private, None)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(scope_of(&body), private);
    assert_eq!(*state.mem_epoch.read().unwrap(), epoch);
    assert_eq!(
        body["feishu_bindings"][0]["scope"],
        serde_json::json!({"mode":"private_only"})
    );
}

// ---- Save and connect (opt-in PUT) --------------------------------------

/// One opted-in PUT body: the whole list, the prior picture and the App ID
/// the user saw for every profile this save will start.
#[cfg(unix)]
fn connect_put_body(epoch: u64, previous: &[&str], next: &[&str], expected: Value) -> Value {
    let mut body = json!({
        "mem_epoch": epoch,
        "previous": {"feishu_profiles": previous},
        "feishu_profiles": next,
        "save_and_connect": true,
    });
    if !expected.is_null() {
        body["expected_app_ids"] = expected;
    }
    body
}

#[cfg(unix)]
fn binding_row(body: &Value, profile: &str) -> Value {
    body["feishu_bindings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["profile"] == profile)
        .cloned()
        .unwrap_or_else(|| panic!("no binding row for {profile}: {body}"))
}

/// The primary action: the save lands and the binding the user added is
/// running in the same PUT, through the verified start (one consumer child,
/// the reconnect intent persisted). The response is the ordinary projection
/// with the per-binding status; nothing else is added to it.
#[cfg(unix)]
#[tokio::test]
async fn save_and_connect_starts_the_binding_the_save_added() {
    let cli = FakeCli::install();
    let state = crate::server::tests::routing_test_state();
    sessions_with(&state, |_| ExternalAccessSettings::default(), 1);
    let epoch = *state.mem_epoch.read().unwrap();
    let (status, body) = scope_put(
        &state,
        "session-0",
        connect_put_body(epoch, &[], &["team-a"], json!({"team-a": "cli_a"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["feishu_save_and_connect_supported"], true);
    assert_eq!(body["feishu_bindings"].as_array().unwrap().len(), 1);
    let row = binding_row(&body, "team-a");
    assert_eq!(row["app_id"], "cli_a");
    assert_eq!(
        row["running"], true,
        "adopted before the projection: {body}"
    );
    assert_eq!(row["error"], Value::Null);
    assert!(state
        .external_access
        .running_binding("session-0", "team-a", epoch));
    assert_eq!(consume_children(&cli), 1, "exactly one consumer child");
    let store = current_session_store(&state).unwrap();
    let stored = store.load_session("session-0").unwrap().unwrap();
    assert_eq!(
        stored.external_access.feishu_bindings()[0]
            .app_id
            .as_deref(),
        Some("cli_a")
    );
    assert!(stored.external_access.reconnect_requested("team-a"));
    assert_eq!(
        body.as_object()
            .unwrap()
            .keys()
            .filter(|k| k.contains("connect"))
            .count(),
        1,
        "only the capability flag is added: no summary arrays"
    );
}

/// A plain save (no flag) is unchanged: the binding is saved and nothing
/// starts, even though the body could have carried the opt-in.
#[cfg(unix)]
#[tokio::test]
async fn a_save_without_the_opt_in_still_starts_nothing() {
    let cli = FakeCli::install();
    let state = crate::server::tests::routing_test_state();
    sessions_with(&state, |_| ExternalAccessSettings::default(), 1);
    let epoch = *state.mem_epoch.read().unwrap();
    let mut body = connect_put_body(epoch, &[], &["team-a"], json!({"team-a": "cli_a"}));
    body.as_object_mut().unwrap().remove("save_and_connect");
    body.as_object_mut().unwrap().remove("expected_app_ids");
    let (status, body) = scope_put(&state, "session-0", body).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(binding_row(&body, "team-a")["running"], false);
    assert!(state.external_access.locked().unwrap().bindings.is_empty());
    assert_eq!(consume_children(&cli), 0);
}

/// Only what changed starts: a retained binding whose scope changed in the
/// PUT connects, an unchanged sibling (offline, saved) is left alone, and
/// the response shows each truthfully. The user confirms the broadening
/// as before and echoes the App ID seen for the changed binding.
#[cfg(unix)]
#[tokio::test]
async fn save_and_connect_starts_a_scope_change_but_not_an_unchanged_sibling() {
    let cli = FakeCli::install();
    let state = crate::server::tests::routing_test_state();
    sessions_with(
        &state,
        |_| saved_feishu_many(&[("team-a", "cli_a"), ("team-b", "cli_b")]),
        1,
    );
    let epoch = *state.mem_epoch.read().unwrap();
    let prior = FeishuScope::PrivateOnly;
    let narrowed_or_reordered = FeishuScope::PrivateOnly;
    let alpha = FeishuScope::PrivateAndGroup {
        chat_id: "oc_alpha".into(),
    };
    let body = json!({
        "mem_epoch": epoch,
        "save_and_connect": true,
        "expected_app_ids": {"team-a": "cli_a"},
        "feishu_scopes": [
            {"profile": "team-a", "scope": alpha, "confirm_group": true},
            {"profile": "team-b", "scope": narrowed_or_reordered},
        ],
        "previous": {
            "feishu_profiles": ["team-a", "team-b"],
            "feishu_scopes": [
                {"profile": "team-a", "scope": prior},
                {"profile": "team-b", "scope": prior},
            ],
        },
    });
    let (status, body) = scope_put(&state, "session-0", body).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(binding_row(&body, "team-a")["running"], true, "{body}");
    assert_eq!(
        binding_row(&body, "team-b")["running"],
        false,
        "unchanged: left offline"
    );
    assert!(state
        .external_access
        .running_binding("session-0", "team-a", epoch));
    assert!(!state
        .external_access
        .running_binding("session-0", "team-b", epoch));
    assert_eq!(consume_children(&cli), 1);
    let saved = state.sessions.lock().unwrap()["session-0"]
        .external_access
        .clone();
    assert_eq!(saved.feishu_binding("team-a").unwrap().scope, alpha);
}

/// An unchanged binding that is already running keeps its child across an
/// opted-in save that names exactly the saved list: nothing restarts, the
/// same consumer keeps running.
#[cfg(unix)]
#[tokio::test]
async fn an_unchanged_running_binding_keeps_its_child_across_save_and_connect() {
    let cli = FakeCli::install();
    let state = crate::server::tests::routing_test_state();
    sessions_with(&state, |_| saved_feishu("team-a", "cli_a"), 1);
    let epoch = *state.mem_epoch.read().unwrap();
    let body = claim_recovery(&state, Purpose::Manual).await.unwrap();
    let ticket = body["ticket"].as_str().unwrap().to_owned();
    let started = recover(
        State((state.clone(), 0)),
        ConnectInfo(loopback()),
        web_headers(),
        Json(start_request(&ticket, epoch, "session-0", "team-a")),
    )
    .await;
    assert_eq!(started.status(), StatusCode::OK);
    let pid = state.external_access.locked().unwrap().bindings[&Key::new("session-0", "team-a")]
        .link
        .as_ref()
        .unwrap()
        .pid_for_test();
    // The list names exactly what is saved; no binding changed.
    let (status, body) = scope_put(
        &state,
        "session-0",
        connect_put_body(epoch, &["team-a"], &["team-a"], Value::Null),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(binding_row(&body, "team-a")["running"], true);
    assert_eq!(
        state.external_access.locked().unwrap().bindings[&Key::new("session-0", "team-a")]
            .link
            .as_ref()
            .unwrap()
            .pid_for_test(),
        pid,
        "the same child, not a replacement"
    );
    assert_eq!(consume_children(&cli), 1);
}

/// A save that only removes bindings starts nothing and keeps the others.
#[cfg(unix)]
#[tokio::test]
async fn a_remove_only_save_and_connect_starts_nothing() {
    let cli = FakeCli::install();
    let state = crate::server::tests::routing_test_state();
    sessions_with(
        &state,
        |_| saved_feishu_many(&[("team-a", "cli_a"), ("team-b", "cli_b")]),
        1,
    );
    let epoch = *state.mem_epoch.read().unwrap();
    let (status, body) = scope_put(
        &state,
        "session-0",
        connect_put_body(epoch, &["team-a", "team-b"], &["team-a"], Value::Null),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["feishu_bindings"].as_array().unwrap().len(), 1);
    assert_eq!(binding_row(&body, "team-a")["running"], false);
    assert_eq!(consume_children(&cli), 0);
}

/// The opt-in without any binding field names nothing to connect: refused
/// before anything is saved.
#[cfg(unix)]
#[tokio::test]
async fn save_and_connect_without_bindings_is_refused_and_saves_nothing() {
    let cli = FakeCli::install();
    let state = crate::server::tests::routing_test_state();
    sessions_with(&state, |_| saved_feishu("team-a", "cli_a"), 1);
    let epoch = *state.mem_epoch.read().unwrap();
    let (status, body) = scope_put(
        &state,
        "session-0",
        json!({"mem_epoch": epoch, "general_enabled": true, "save_and_connect": true,
               "previous": {"feishu_profiles": ["team-a"], "general_enabled": false}}),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"], "save_and_connect_without_bindings");
    assert_eq!(
        state.sessions.lock().unwrap()["session-0"]
            .external_access
            .general_enabled,
        None,
        "the General flag in the refused PUT did not land"
    );
    assert_eq!(consume_children(&cli), 0);
}

/// More start targets than one save may activate: refused before the
/// persist. The derivation is a pure function of the saved and the next
/// settings, so the bound is checked where it is decided; the handler
/// applies it before the persist (see `apply_update`).
#[test]
fn too_many_start_targets_are_refused_before_anything_is_saved() {
    let saved = ExternalAccessSettings::default();
    let next = saved_feishu_many(&[
        ("team-a", "cli_a"),
        ("team-b", "cli_b"),
        ("team-c", "cli_c"),
        ("team-d", "cli_d"),
        ("team-e", "cli_e"),
    ]);
    let targets = start_targets(&saved, &next);
    assert_eq!(targets.len(), 5, "every added binding is a start target");
    let (status, code) = check_connect_limit(&targets).unwrap_err();
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(code, "feishu_connect_limit");
    // Exactly the bound is accepted, and an unchanged binding is never a
    // target even when the save names it.
    let four = saved_feishu_many(&[
        ("team-a", "cli_a"),
        ("team-b", "cli_b"),
        ("team-c", "cli_c"),
        ("team-d", "cli_d"),
    ]);
    assert_eq!(start_targets(&saved, &four).len(), 4);
    assert_eq!(check_connect_limit(&start_targets(&saved, &four)), Ok(()));
    let unchanged = start_targets(&four, &four);
    assert!(unchanged.is_empty());
    // A retained binding whose scope changed is a target; one re-identified
    // under the same name is one too (the list path only reaches it through
    // an explicit re-add).
    let mut rescoped = four.clone();
    // `team-b` is the second binding: it lives in `feishu_bindings`.
    assert_eq!(rescoped.feishu_bindings[0].profile, "team-b");
    rescoped.feishu_bindings[0].set_scope(FeishuScope::PrivateAndGroup {
        chat_id: "oc_alpha".into(),
    });
    let targets = start_targets(&four, &rescoped);
    assert_eq!(
        targets
            .iter()
            .map(|t| t.profile.as_str())
            .collect::<Vec<_>>(),
        ["team-b"]
    );
}

/// The identity pin: a new profile whose displayed App ID is missing is
/// refused, and one that no longer matches is refused as a mismatch. In both
/// cases nothing is saved and nothing starts.
#[cfg(unix)]
#[tokio::test]
async fn a_new_binding_connects_only_with_the_app_id_the_user_saw() {
    let cli = FakeCli::install();
    let state = crate::server::tests::routing_test_state();
    sessions_with(&state, |_| ExternalAccessSettings::default(), 1);
    let epoch = *state.mem_epoch.read().unwrap();
    let (status, body) = scope_put(
        &state,
        "session-0",
        connect_put_body(epoch, &[], &["team-a"], Value::Null),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"], "feishu_app_id_expected");
    let (status, body) = scope_put(
        &state,
        "session-0",
        connect_put_body(epoch, &[], &["team-a"], json!({"team-a": "cli_other"})),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"], "feishu_profile_mismatch");
    assert!(state.sessions.lock().unwrap()["session-0"]
        .external_access
        .feishu_bindings()
        .is_empty());
    assert_eq!(consume_children(&cli), 0);
}

/// A stale tab cannot connect a bot it did not see: the saved row names App
/// B for a profile the tab still believes is App A; the scope edit passes the
/// ordinary staleness check (same names), yet the pin refuses the start.
#[cfg(unix)]
#[tokio::test]
async fn a_stale_tab_cannot_connect_a_reidentified_binding() {
    let cli = FakeCli::install();
    let state = crate::server::tests::routing_test_state();
    sessions_with(&state, |_| saved_feishu("team-a", "cli_b"), 1);
    let epoch = *state.mem_epoch.read().unwrap();
    let prior = FeishuScope::PrivateOnly;
    let alpha = FeishuScope::PrivateAndGroup {
        chat_id: "oc_alpha".into(),
    };
    let body = json!({
        "mem_epoch": epoch,
        "save_and_connect": true,
        "expected_app_ids": {"team-a": "cli_a"},
        "feishu_scopes": [{"profile": "team-a", "scope": alpha, "confirm_group": true}],
        "previous": {"feishu_profiles": ["team-a"], "feishu_scopes": [{"profile": "team-a", "scope": prior}]},
    });
    let (status, body) = scope_put(&state, "session-0", body).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"], "feishu_profile_mismatch");
    let saved = state.sessions.lock().unwrap()["session-0"]
        .external_access
        .clone();
    assert_eq!(
        saved.feishu_binding("team-a").unwrap().scope,
        prior,
        "scope unchanged"
    );
    assert_eq!(consume_children(&cli), 0);
}

/// A start that fails after the save is durable: the binding is saved, shows
/// `running:false` with the activation code on its row, the sibling is
/// untouched, and the code is in the runtime log under its own route.
#[cfg(unix)]
#[tokio::test]
async fn a_failed_start_after_the_save_is_saved_disconnected_with_its_code() {
    let cli = FakeCli::install();
    std::fs::write(cli.root.join("consume_fail"), "").unwrap();
    let mut state = crate::server::tests::routing_test_state();
    let log_path = cli.root.join("runtime.log");
    state.runtime_log =
        crate::runtime_log::RuntimeLog::with_path_and_limit(log_path.clone(), 64 * 1024);
    sessions_with(&state, |_| ExternalAccessSettings::default(), 1);
    let epoch = *state.mem_epoch.read().unwrap();
    let (status, body) = scope_put(
        &state,
        "session-0",
        connect_put_body(epoch, &[], &["team-a"], json!({"team-a": "cli_a"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "the save itself succeeded: {body}");
    let row = binding_row(&body, "team-a");
    assert_eq!(row["app_id"], "cli_a", "saved with its App ID");
    assert_eq!(row["running"], false);
    let error = row["error"].as_str().unwrap_or_default();
    assert!(
        error.starts_with("feishu_") && !error.is_empty(),
        "the activation code on the row: {error}"
    );
    let saved = state.sessions.lock().unwrap()["session-0"]
        .external_access
        .clone();
    assert_eq!(saved.feishu_bindings()[0].app_id.as_deref(), Some("cli_a"));
    assert!(!state
        .external_access
        .running_binding("session-0", "team-a", epoch));
    let (lines, deadline) = (
        Vec::<Value>::new(),
        std::time::Instant::now() + std::time::Duration::from_secs(10),
    );
    let mut lines = lines;
    while lines
        .iter()
        .all(|line| line["stage"] != "external_access_put")
    {
        lines = std::fs::read_to_string(&log_path)
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect();
        assert!(
            std::time::Instant::now() < deadline,
            "no PUT line yet: {lines:?}"
        );
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    let connect_line = lines
        .iter()
        .find(|line| line["stage"] == "external_access_connect")
        .expect("one line per start");
    assert_eq!(connect_line["fields"]["outcome"], error);
    assert!(lines
        .iter()
        .any(|line| line["stage"] == "external_access_put" && line["fields"]["outcome"] == "ok"));
}

/// The accepted save is owned by the Host, not by the HTTP handler: with
/// the start paused, the client's future is dropped (the handler is
/// cancelled) — the save still finishes its activation, the binding runs,
/// and the log says the client was gone.
#[cfg(unix)]
#[tokio::test]
async fn a_client_that_leaves_mid_save_does_not_cancel_the_accepted_work() {
    let cli = FakeCli::install();
    let mut state = crate::server::tests::routing_test_state();
    let log_path = cli.root.join("runtime.log");
    state.runtime_log =
        crate::runtime_log::RuntimeLog::with_path_and_limit(log_path.clone(), 64 * 1024);
    sessions_with(&state, |_| ExternalAccessSettings::default(), 1);
    let epoch = *state.mem_epoch.read().unwrap();
    let release = test_api::pause_before_spawn(&state);
    let handler = tokio::spawn({
        let state = state.clone();
        let update: Update = serde_json::from_value(connect_put_body(
            epoch,
            &[],
            &["team-a"],
            json!({"team-a": "cli_a"}),
        ))
        .unwrap();
        async move {
            put(
                State((state, 0)),
                ConnectInfo(loopback()),
                Path("session-0".to_owned()),
                Query(AuthQuery { token: None }),
                web_headers(),
                Ok(Json(update)),
            )
            .await
        }
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !test_api::start_is_paused(&state) && std::time::Instant::now() < deadline {
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert!(
        test_api::start_is_paused(&state),
        "the save reached its pause"
    );
    // The save is durable already; the client goes away: its handler is
    // dropped, response never read.
    assert_eq!(
        state.sessions.lock().unwrap()["session-0"]
            .external_access
            .feishu_bindings()[0]
            .app_id
            .as_deref(),
        Some("cli_a")
    );
    handler.abort();
    let _ = handler.await;
    release.send(()).await.unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !state
        .external_access
        .running_binding("session-0", "team-a", epoch)
        && std::time::Instant::now() < deadline
    {
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert!(
        state
            .external_access
            .running_binding("session-0", "team-a", epoch),
        "the owned task finished the activation after the client left"
    );
    assert_eq!(consume_children(&cli), 1);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        // The log writer may land the file a moment after the line is
        // recorded; a missing file is simply "not yet".
        let lines: Vec<Value> = std::fs::read_to_string(&log_path)
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect();
        if lines.iter().any(|line| {
            line["stage"] == "external_access_put" && line["fields"]["outcome"] == "ok_detached"
        }) {
            assert!(lines
                .iter()
                .any(|line| line["stage"] == "external_access_connect"
                    && line["fields"]["outcome"] == "ok"));
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "no detached line: {lines:?}"
        );
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    // The update gate is free again: a second save is not refused as busy.
    let (status, _) = scope_put(
        &state,
        "session-0",
        connect_put_body(epoch, &["team-a"], &["team-a"], Value::Null),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(consume_children(&cli), 1, "the retry-PUT started nothing");
}

/// The capability is advertised on the plain GET, so a Web client gates the
/// primary action on it instead of probing with a PUT.
#[cfg(unix)]
#[tokio::test]
async fn get_advertises_save_and_connect_support() {
    let cli = FakeCli::install();
    let state = crate::server::tests::routing_test_state();
    sessions_with(&state, |_| saved_feishu("team-a", "cli_a"), 1);
    let response = get(
        State((state.clone(), 0)),
        ConnectInfo(loopback()),
        Path("session-0".to_owned()),
        Query(AuthQuery { token: None }),
        web_headers(),
    )
    .await;
    let (status, body) = json_response(response).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["feishu_save_and_connect_supported"], true);
    assert_eq!(consume_children(&cli), 0);
}

/// The direct new-bot setup: one PUT adds a bot AND selects one of its
/// groups (consent and the displayed App ID in the same PUT). The binding
/// is saved with the proven group audience and started under exactly that
/// audience — not under the private scope the list alone would have saved
/// (that start would be refused at `saved_binding_matches` and the row
/// would show saved-but-disconnected). The real consumer child of the new
/// bot is the proof that the activation used the saved authority.
#[cfg(unix)]
#[tokio::test]
async fn save_and_connect_adds_a_bot_with_its_group_in_one_put() {
    let cli = FakeCli::install();
    let state = crate::server::tests::routing_test_state();
    sessions_with(&state, |_| saved_feishu("team-a", "cli_a"), 1);
    let id = "session-0";
    let epoch = *state.mem_epoch.read().unwrap();
    let alpha = FeishuScope::PrivateAndGroup {
        chat_id: "oc_alpha".into(),
    };
    let body = json!({
        "mem_epoch": epoch,
        "save_and_connect": true,
        "expected_app_ids": {"team-b": "cli_b"},
        "feishu_profiles": ["team-a", "team-b"],
        // The client echoes the complete saved scope list as it saw it.
        "previous": {
            "feishu_profiles": ["team-a"],
            "feishu_scopes": [{"profile": "team-a", "scope": FeishuScope::PrivateOnly}],
        },
        "feishu_scopes": [{"profile": "team-b", "scope": alpha, "confirm_group": true}],
    });
    let (status, body) = scope_put(&state, id, body).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let row = binding_row(&body, "team-b");
    assert_eq!(row["app_id"], "cli_b");
    assert_eq!(
        projected_scope(&row["scope"]),
        Some(alpha.clone()),
        "saved with the proven group audience: {body}"
    );
    assert_eq!(
        row["running"], true,
        "started under the saved audience: {body}"
    );
    assert_eq!(row["error"], Value::Null);
    assert_eq!(
        consume_children(&cli),
        1,
        "one consumer child, for the new bot"
    );
    assert!(
        cli.calls_containing("team-b event consume im.message.receive_v1 --as bot --dry-run") >= 1
    );
    assert!(state.external_access.running_binding(id, "team-b", epoch));
    assert_eq!(
        binding_row(&body, "team-a")["running"],
        false,
        "the sibling is untouched"
    );
}

/// An existing, previously offline bot whose scope the PUT changes is
/// connected in the same PUT, under the new authority: the owner's real @
/// in the added group is admitted through the connection the save started,
/// and a joined-but-unselected group stays silent. (This is the one path a
/// legacy scope save leaves "saved, not running".)
#[cfg(unix)]
#[tokio::test]
async fn save_and_connect_of_a_scope_change_serves_the_added_group() {
    use crate::server::agent_api;
    let cli = FakeCli::install();
    let state = crate::server::tests::routing_test_state();
    // Admission runs a real Turn, so the Agent needs a real worker with a
    // real working directory (the fixture the other admission tests use).
    let id = crate::server::tests::register_real_worker(&state, "FEISHU_SAVE_CONNECT_SCOPE");
    state
        .sessions
        .lock()
        .unwrap()
        .get_mut(&id)
        .unwrap()
        .external_access = saved_feishu("team-a", "cli_a");
    let epoch = *state.mem_epoch.read().unwrap();
    let prior = FeishuScope::PrivateOnly;
    let alpha = FeishuScope::PrivateAndGroup {
        chat_id: "oc_alpha".into(),
    };
    let body = json!({
        "mem_epoch": epoch,
        "save_and_connect": true,
        "expected_app_ids": {"team-a": "cli_a"},
        "feishu_scopes": [{"profile": "team-a", "scope": alpha, "confirm_group": true}],
        "previous": {"feishu_profiles": ["team-a"], "feishu_scopes": [{"profile": "team-a", "scope": prior}]},
    });
    // Before: the binding is saved and offline, exactly what a legacy scope
    // save leaves behind.
    assert!(!state.external_access.running_binding(&id, "team-a", epoch));
    let (status, body) = scope_put(&state, &id, body).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(binding_row(&body, "team-a")["running"], true, "{body}");
    assert_eq!(consume_children(&cli), 1);
    // The owner's @ in the added group is admitted through the connection
    // the save started.
    let known = agent_api::test_api::admitted(&state, &id)
        .into_iter()
        .map(|(k, _, _)| k)
        .collect::<Vec<_>>();
    cli.push_event(
        &json!({"type":feishu_process::EVENT,"message_type":"text","message_id":"om_scope_alpha",
        "sender_id":"ou_usera","sender_type":"user","chat_type":"group","chat_id":"oc_alpha",
        "content":"@Bot A question","mentions":[{"id":"ou_bota","key":"@_user_1","name":"Bot A"}]}),
    );
    let deadline = Instant::now() + std::time::Duration::from_secs(5);
    let (_, text, _) = loop {
        if let Some(admitted) = agent_api::test_api::admitted(&state, &id)
            .into_iter()
            .find(|(key, _, _)| !known.contains(key))
        {
            break admitted;
        }
        assert!(
            Instant::now() < deadline,
            "the @ in the added group was not admitted"
        );
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    };
    assert!(
        text.contains("\"type\":\"group\"") && text.ends_with("question"),
        "{text}"
    );
    // A joined but unselected group is not in the audience: nothing admitted.
    let known = agent_api::test_api::admitted(&state, &id)
        .into_iter()
        .map(|(k, _, _)| k)
        .collect::<Vec<_>>();
    cli.push_event(
        &json!({"type":feishu_process::EVENT,"message_type":"text","message_id":"om_silent_beta",
        "sender_id":"ou_usera","sender_type":"user","chat_type":"group","chat_id":"oc_beta",
        "content":"@Bot A silent","mentions":[{"id":"ou_bota","key":"@_user_1","name":"Bot A"}]}),
    );
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let after = agent_api::test_api::admitted(&state, &id);
    assert!(
        after.iter().all(|(key, _, _)| known.contains(key)),
        "the unselected group was not admitted: {after:?}"
    );
}
