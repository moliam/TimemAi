//! A fake `lark-cli` that, like the real one, reports `needs_refresh` from
//! `profile list` until a real user-identity call has refreshed the token.
use super::*;
use std::{
    ffi::OsString,
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};
use tokio::sync::{Mutex, MutexGuard};

static ENV_LOCK: Mutex<()> = Mutex::const_new(());
static NEXT_ID: AtomicUsize = AtomicUsize::new(0);

const SCRIPT: &str = r#"printf '%s\n' "$*" >> "$FAKE_DIR/log"
if [ "$1" = "--profile" ]; then shift 2; fi
case "$1" in
  profile)
    if [ -f "$FAKE_DIR/refreshed" ]; then cat "$FAKE_DIR/list_after"; else cat "$FAKE_DIR/list_before"; fi ;;
  api)
    case "$(cat "$FAKE_DIR/api_mode")" in
      ok) : > "$FAKE_DIR/refreshed"; echo '{"ok":true}' ;;
      not_ok) echo '{"ok":false}' ;;
      *) echo '{"ok":false}' >&2; exit 1 ;;
    esac ;;
  *) exit 1 ;;
esac
"#;

const LAPSED: &str =
    r#"[{"name":"team-a","appId":"cli_aaaa","user":"A","tokenStatus":"needs_refresh"}]"#;
const VALID: &str = r#"[{"name":"team-a","appId":"cli_aaaa","user":"A","tokenStatus":"valid"}]"#;

struct FakeCli {
    root: PathBuf,
    previous_cli: Option<OsString>,
    _env: MutexGuard<'static, ()>,
}

impl FakeCli {
    /// `before` is what `profile list` reports until a user call succeeded,
    /// `after` from then on; `api_mode` is `ok`, `not_ok` (exit 0) or `fail`.
    async fn install(before: &str, after: &str, api_mode: &str) -> Self {
        let env = ENV_LOCK.lock().await;
        let root = std::env::temp_dir().join(format!(
            "timem-feishu-process-{}-{}",
            std::process::id(),
            NEXT_ID.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("list_before"), before).unwrap();
        std::fs::write(root.join("list_after"), after).unwrap();
        std::fs::write(root.join("api_mode"), api_mode).unwrap();
        let path = root.join("lark-cli");
        std::fs::write(
            &path,
            format!("#!/bin/sh\nFAKE_DIR='{}'\n{SCRIPT}", root.display()),
        )
        .unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        let previous_cli = std::env::var_os("TIMEM_FEISHU_CLI_PATH");
        std::env::set_var("TIMEM_FEISHU_CLI_PATH", &path);
        Self {
            root,
            previous_cli,
            _env: env,
        }
    }

    fn api_calls(&self) -> usize {
        std::fs::read_to_string(self.root.join("log"))
            .unwrap_or_default()
            .lines()
            .filter(|line| line.ends_with(&format!("api GET {USER_INFO} --as user --json")))
            .count()
    }
}

impl Drop for FakeCli {
    fn drop(&mut self) {
        match &self.previous_cli {
            Some(value) => std::env::set_var("TIMEM_FEISHU_CLI_PATH", value),
            None => std::env::remove_var("TIMEM_FEISHU_CLI_PATH"),
        }
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[tokio::test]
async fn refreshes_a_lapsed_user_sign_in_once_and_reports_it_ready() {
    let cli = FakeCli::install(LAPSED, VALID, "ok").await;
    let listed = profiles().await.unwrap();
    assert_eq!(listed.len(), 1);
    assert!(listed[0].ready);
    assert_eq!(listed[0].token_status.as_deref(), Some("valid"));
    assert_eq!(cli.api_calls(), 1);
    // Once the CLI itself reports the sign-in as valid, listing stays a pure read.
    let listed = profiles().await.unwrap();
    assert!(listed[0].ready);
    assert_eq!(cli.api_calls(), 1);
}

#[tokio::test]
async fn keeps_a_lapsed_profile_unready_when_the_refresh_call_does_not_succeed() {
    for mode in ["fail", "not_ok"] {
        let cli = FakeCli::install(LAPSED, VALID, mode).await;
        let listed = profiles().await.unwrap();
        assert!(!listed[0].ready);
        assert_eq!(listed[0].token_status.as_deref(), Some("needs_refresh"));
        assert_eq!(cli.api_calls(), 1, "{mode}");
    }
}

#[tokio::test]
async fn bounds_refresh_calls_per_list() {
    let profile = |i: usize| {
        format!(r#"{{"name":"team-{i}","appId":"cli_{i:04}","tokenStatus":"needs_refresh"}}"#)
    };
    let six = format!("[{}]", (0..6).map(profile).collect::<Vec<_>>().join(","));
    let cli = FakeCli::install(&six, &six, "fail").await;
    let listed = profiles().await.unwrap();
    assert_eq!(listed.len(), 6);
    assert!(listed.iter().all(|p| !p.ready));
    assert_eq!(cli.api_calls(), REFRESH_BUDGET);
}

#[test]
fn consumer_gate_accepts_cold_bus_but_rejects_conflict_and_unknown_state() {
    use serde_json::json;
    for (row, expected) in [
        (json!({"status":"not_running", "running":false}), Ok(())),
        (json!({"running":true, "active_consumers":0}), Ok(())),
        (
            json!({"running":true, "active_consumers":1}),
            Err("feishu_consumer_conflict"),
        ),
        // `active_consumers` is omitempty: a daemon that is still up without
        // consumers (idle up to 30 s after the previous Host exited) reports
        // `running: true` and no count; `event consume` reuses that bus.
        (
            json!({"status":"running", "running":true, "pid":42, "uptime_sec":7}),
            Ok(()),
        ),
        (
            json!({"status":"orphan", "running":false}),
            Err("feishu_cli_incompatible"),
        ),
        (
            json!({"status":"not_running", "running":false, "active_consumers":null}),
            Err("feishu_cli_incompatible"),
        ),
        // A running daemon whose count is `null` (not omitted) is still unknown.
        (
            json!({"status":"running", "running":true, "active_consumers":null}),
            Err("feishu_cli_incompatible"),
        ),
        // Neither running nor an explicit cold bus: still unknown.
        (
            json!({"status":"starting", "running":false}),
            Err("feishu_cli_incompatible"),
        ),
        // `not_running` without an explicit `running: false` is not a cold bus.
        (
            json!({"status":"not_running"}),
            Err("feishu_cli_incompatible"),
        ),
    ] {
        let mut row = row;
        row["app_id"] = json!("cli_test");
        let status = json!({"apps":[row]});
        assert_eq!(check_no_consumer(&status, "cli_test"), expected, "{status}");
        assert_eq!(
            check_no_consumer(&status, "cli_other"),
            Err("feishu_profile_mismatch")
        );
    }
}
