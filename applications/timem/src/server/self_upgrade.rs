//! In-app self upgrade: download the prebuilt release archive for this
//! platform, verify its sha256 sidecar, stage and validate the new binary,
//! then replace the running executable. MEM workspaces, sessions,
//! credentials, and user configuration are never touched.
//!
//! Flow: check -> apply (download -> verify -> stage -> validate -> replace)
//! -> prelaunch -> pending_restart. The verified child waits on a private
//! pipe until the previous Host finishes graceful shutdown.

use serde::Serialize;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::AsyncWriteExt;

const DEFAULT_REPOSITORY: &str = "moliam/TimemAi";
const CHECK_TIMEOUT: Duration = Duration::from_secs(20);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(600);
/// 256 MiB hard cap for release archives. A release binary is tens of MiB.
const MAX_ARCHIVE_BYTES: u64 = 256 * 1024 * 1024;
const MAX_SIDECAR_BYTES: u64 = 4 * 1024;
const STAGED_VERIFY_TIMEOUT: Duration = Duration::from_secs(30);
const DOWNLOAD_PROGRESS_STEP_PERCENT: u64 = 1;
const BACKUP_RETENTION: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "snake_case", tag = "phase")]
pub(crate) enum UpgradePhase {
    Idle,
    Checking,
    NoUpdate {
        current_version: String,
    },
    UpdateAvailable {
        current_version: String,
        remote_version: String,
    },
    Downloading {
        remote_version: String,
        percent: u8,
    },
    Verifying {
        remote_version: String,
    },
    Staging {
        remote_version: String,
    },
    Applying {
        remote_version: String,
    },
    PendingRestart {
        current_version: String,
        pending_version: String,
    },
    Failed {
        error: String,
    },
}

impl UpgradePhase {
    fn is_busy(&self) -> bool {
        matches!(
            self,
            Self::Checking
                | Self::Downloading { .. }
                | Self::Verifying { .. }
                | Self::Staging { .. }
                | Self::Applying { .. }
                | Self::PendingRestart { .. }
        )
    }
}

/// Shared upgrade runtime state plus the captured executable path. The
/// executable path is captured at process start because `current_exe`
/// becomes unreliable after the running file is renamed or replaced.
#[derive(Debug)]
pub(crate) struct UpgradeRuntime {
    shared: Mutex<UpgradeShared>,
    pub(crate) executable_path: Option<PathBuf>,
}

#[derive(Debug)]
struct UpgradeShared {
    phase: UpgradePhase,
    successor: Option<std::process::Child>,
}

impl Default for UpgradeShared {
    fn default() -> Self {
        Self {
            phase: UpgradePhase::Idle,
            successor: None,
        }
    }
}

pub(crate) type SharedUpgradeRuntime = Arc<UpgradeRuntime>;

pub(crate) fn new_upgrade_runtime(executable_path: Option<PathBuf>) -> SharedUpgradeRuntime {
    Arc::new(UpgradeRuntime {
        shared: Mutex::new(UpgradeShared {
            phase: UpgradePhase::Idle,
            successor: None,
        }),
        executable_path,
    })
}

fn lock_shared(runtime: &UpgradeRuntime) -> std::sync::MutexGuard<'_, UpgradeShared> {
    runtime
        .shared
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub(crate) fn snapshot_phase(runtime: &UpgradeRuntime) -> UpgradePhase {
    lock_shared(runtime).phase.clone()
}

pub(crate) fn set_phase(runtime: &UpgradeRuntime, phase: UpgradePhase) {
    lock_shared(runtime).phase = phase;
}

/// Claims the busy transition if the current phase is idle-ish. Returns the
/// phase to install before the background work starts, or `None` when an
/// operation is already running.
pub(crate) fn try_begin(runtime: &UpgradeRuntime, busy: UpgradePhase) -> Option<UpgradePhase> {
    let mut shared = lock_shared(runtime);
    if shared.phase.is_busy() {
        return None;
    }
    shared.phase = busy.clone();
    Some(busy)
}

pub(crate) fn current_workspace_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

pub(crate) fn upgrade_repository() -> String {
    std::env::var("TIMEM_UPGRADE_REPOSITORY")
        .ok()
        .filter(|value| valid_repository(value))
        .unwrap_or_else(|| DEFAULT_REPOSITORY.to_string())
}

pub(crate) fn valid_repository(value: &str) -> bool {
    !value.is_empty()
        && !value.contains("//")
        && !value.starts_with('/')
        && !value.ends_with('/')
        && value.split('/').count() == 2
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '/'))
}

pub(crate) fn upgrade_base_url() -> String {
    std::env::var("TIMEM_UPGRADE_BASE_URL")
        .ok()
        .map(|custom| custom.trim().trim_end_matches('/').to_string())
        .filter(|custom| !custom.is_empty())
        .unwrap_or_else(|| format!("https://github.com/{}", upgrade_repository()))
}

pub(crate) fn platform_target() -> &'static str {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => "x86_64-pc-windows-msvc",
        ("macos", "aarch64") => "aarch64-apple-darwin",
        ("macos", "x86_64") => "x86_64-apple-darwin",
        ("linux", "x86_64") => "x86_64-unknown-linux-gnu",
        _ => "unsupported-target",
    }
}

pub(crate) fn staged_binary_name() -> &'static str {
    if cfg!(windows) {
        "timem.exe"
    } else {
        "timem"
    }
}

pub(crate) fn asset_names(release_tag: &str) -> (String, String) {
    let archive = format!("timem-{release_tag}-{}.tar.gz", platform_target());
    let sidecar = format!("{archive}.sha256");
    (archive, sidecar)
}

pub(crate) fn asset_download_url(base_url: &str, release_tag: &str, asset: &str) -> String {
    format!("{base_url}/releases/download/{release_tag}/{asset}")
}

pub(crate) fn latest_redirect_url(base_url: &str) -> String {
    format!("{base_url}/releases/latest")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Version3 {
    major: u64,
    minor: u64,
    patch: u64,
}

pub(crate) fn parse_release_version(tag: &str) -> Option<Version3> {
    let trimmed = tag.strip_prefix('v').unwrap_or(tag);
    let mut parts = trimmed.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next().unwrap_or("0").parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some(Version3 {
        major,
        minor,
        patch,
    })
}

pub(crate) fn remote_is_newer(remote: &str, current: &str) -> bool {
    match (
        parse_release_version(remote),
        parse_release_version(current),
    ) {
        (Some(remote), Some(current)) => remote > current,
        _ => false,
    }
}

fn http_client(timeout: Duration) -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .timeout(timeout)
        .redirect(reqwest::redirect::Policy::limited(10))
        .user_agent(format!(
            "timem-self-upgrade/{}",
            current_workspace_version()
        ))
        .build()
        .map_err(|error| format!("http_client_build_failed:{error}"))
}

/// Resolves the latest release tag by following the `/releases/latest`
/// redirect, exactly like the shell upgrade script.
pub(crate) async fn resolve_latest_tag(base_url: &str) -> Result<String, String> {
    let client = http_client(CHECK_TIMEOUT)?;
    let response = client
        .get(latest_redirect_url(base_url))
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|error| format!("latest_release_request_failed:{}", error.without_url()))?;
    let final_url = response.url().as_str().trim_end_matches('/');
    let tag = final_url.rsplit('/').next().unwrap_or("");
    if tag.starts_with('v') && parse_release_version(tag).is_some() {
        Ok(tag.to_string())
    } else {
        Err("latest_release_tag_unresolved".into())
    }
}

// A detached task has no caller to observe a panic. Report it through the
// same state as ordinary failures instead of leaving all later requests busy.
pub(super) async fn supervise_operation(
    runtime: &UpgradeRuntime,
    operation: impl std::future::Future<Output = ()>,
) {
    use futures_util::FutureExt;
    if std::panic::AssertUnwindSafe(operation)
        .catch_unwind()
        .await
        .is_err()
    {
        let mut shared = lock_shared(runtime);
        if shared.phase.is_busy() && shared.successor.is_none() {
            shared.phase = UpgradePhase::Failed {
                error: "upgrade_task_panicked".into(),
            };
        }
    }
}

pub(super) fn start_check(shared: &SharedUpgradeRuntime) -> bool {
    if try_begin(shared, UpgradePhase::Checking).is_none() {
        return false;
    }
    let runtime = shared.clone();
    tokio::spawn(async move {
        supervise_operation(&runtime, run_check(&runtime)).await;
    });
    true
}

async fn run_check(runtime: &UpgradeRuntime) {
    let current = current_workspace_version().to_string();
    match resolve_latest_tag(&upgrade_base_url()).await {
        Ok(tag) if remote_is_newer(&tag, &current) => set_phase(
            runtime,
            UpgradePhase::UpdateAvailable {
                current_version: current,
                remote_version: tag,
            },
        ),
        Ok(_) => set_phase(
            runtime,
            UpgradePhase::NoUpdate {
                current_version: current,
            },
        ),
        Err(error) => set_phase(runtime, UpgradePhase::Failed { error }),
    }
}

pub(super) fn start_apply(state: &super::AppState) -> bool {
    let initial = UpgradePhase::Downloading {
        remote_version: String::new(),
        percent: 0,
    };
    if try_begin(&state.upgrade, initial).is_none() {
        return false;
    }
    let state = state.clone();
    tokio::spawn(async move {
        supervise_operation(&state.upgrade, run_apply(&state)).await;
    });
    true
}

async fn run_apply(state: &super::AppState) {
    let shared = &state.upgrade;
    match apply_flow(state).await {
        Ok((tag, child)) => {
            let mut guard = lock_shared(shared);
            guard.successor = Some(child);
            guard.phase = UpgradePhase::PendingRestart {
                current_version: current_workspace_version().into(),
                pending_version: tag,
            };
            drop(guard);
            state.restart_notify.notify_one();
        }
        Err(error) => set_phase(shared, UpgradePhase::Failed { error }),
    }
}

pub(super) fn take_successor(runtime: &UpgradeRuntime) -> Result<std::process::Child, String> {
    lock_shared(runtime)
        .successor
        .take()
        .ok_or_else(|| "upgrade_successor_missing".to_string())
}

async fn apply_flow(state: &super::AppState) -> Result<(String, std::process::Child), String> {
    let shared = &state.upgrade;
    let current_version = current_workspace_version();
    let Some(executable) = shared.executable_path.clone() else {
        return Err("executable_path_unavailable".to_string());
    };
    if platform_target() == "unsupported-target" {
        return Err("unsupported_upgrade_platform".to_string());
    }
    let base = upgrade_base_url();
    let tag = resolve_latest_tag(&base).await?;
    if !remote_is_newer(&tag, current_version) {
        return Err(format!("remote_not_newer:{tag}"));
    }
    set_phase(
        shared,
        UpgradePhase::Downloading {
            remote_version: tag.clone(),
            percent: 0,
        },
    );
    let (archive_name, sidecar_name) = asset_names(&tag);
    let stage_dir = stage_directory(&executable);
    tokio::fs::create_dir(&stage_dir)
        .await
        .map_err(|error| format!("stage_dir_create_failed:{error}"))?;
    let result = staged_apply(
        state,
        &base,
        &tag,
        &stage_dir,
        &archive_name,
        &sidecar_name,
        &executable,
    )
    .await;
    if let Err(error) = tokio::fs::remove_dir_all(&stage_dir).await {
        eprintln!("[timem_upgrade] stage_cleanup_failed:{error}");
    }
    result.map(|child| (tag, child))
}

async fn staged_apply(
    state: &super::AppState,
    base: &str,
    tag: &str,
    stage_dir: &Path,
    archive_name: &str,
    sidecar_name: &str,
    executable: &Path,
) -> Result<std::process::Child, String> {
    let shared = &state.upgrade;
    let sidecar_url = asset_download_url(base, tag, sidecar_name);
    let sidecar_text = download_text(&sidecar_url, MAX_SIDECAR_BYTES).await?;
    let expected = parse_sha256_sidecar(&sidecar_text)
        .ok_or_else(|| "malformed_checksum_sidecar".to_string())?;
    let archive_path = stage_dir.join(archive_name);
    let archive_url = asset_download_url(base, tag, archive_name);
    let progress_runtime = shared.clone();
    let progress_tag = tag.to_string();
    download_to_file(&archive_url, &archive_path, &move |percent| {
        set_phase(
            &progress_runtime,
            UpgradePhase::Downloading {
                remote_version: progress_tag.clone(),
                percent,
            },
        );
    })
    .await?;
    set_phase(
        shared,
        UpgradePhase::Verifying {
            remote_version: tag.to_string(),
        },
    );
    let runtime = shared.clone();
    let tag = tag.to_owned();
    let stage_dir = stage_dir.to_owned();
    let executable = executable.to_owned();
    let mut args = state.restart_args.as_ref().clone();
    let port = state.listen_port.load(std::sync::atomic::Ordering::SeqCst);
    if port == 0 {
        return Err("upgrade_listener_unavailable".into());
    }
    if super::WebLaunchOptions::parse(&args)?.port.is_none() {
        args.extend(["--port".to_string(), port.to_string()]);
    }
    let token = state.restart_public_token.clone();
    tokio::task::spawn_blocking(move || {
        let actual = sha256_file(&archive_path)?;
        if actual != expected {
            return Err(format!(
                "checksum_mismatch:expected={expected}:actual={actual}"
            ));
        }
        set_phase(
            &runtime,
            UpgradePhase::Staging {
                remote_version: tag.clone(),
            },
        );
        let staged = extract_staged_binary(&archive_path, &stage_dir)?;
        verify_staged_binary(&staged)?;
        set_phase(
            &runtime,
            UpgradePhase::Applying {
                remote_version: tag.clone(),
            },
        );
        install_and_launch(&staged, &executable, &args, token.as_deref(), &tag)
    })
    .await
    .map_err(|_| "upgrade_worker_failed")?
}

pub(crate) fn stage_directory(executable: &Path) -> PathBuf {
    let parent = executable.parent().unwrap_or_else(|| Path::new("."));
    parent.join(format!(".timem-upgrade-stage-{}", std::process::id()))
}

pub(crate) fn parse_sha256_sidecar(sidecar: &str) -> Option<String> {
    let first = sidecar.split_whitespace().next()?;
    let valid = first.len() == 64 && first.chars().all(|c| c.is_ascii_hexdigit());
    if valid {
        Some(first.to_ascii_lowercase())
    } else {
        None
    }
}

#[cfg(test)]
pub(crate) fn sha256_bytes(bytes: &[u8]) -> String {
    use ring::digest::{digest, SHA256};
    let sum = digest(&SHA256, bytes);
    hex_lower(sum.as_ref())
}

fn hex_lower(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

pub(crate) fn sha256_file(path: &Path) -> Result<String, String> {
    use ring::digest::{Context, SHA256};
    let mut file =
        std::fs::File::open(path).map_err(|error| format!("open_for_checksum_failed:{error}"))?;
    let mut context = Context::new(&SHA256);
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|error| format!("checksum_read_failed:{error}"))?;
        if read == 0 {
            break;
        }
        context.update(&buffer[..read]);
    }
    Ok(hex_lower(context.finish().as_ref()))
}

/// Downloads `url` into `destination` while reporting progress as a percent
/// of the announced content length.
pub(crate) async fn download_to_file(
    url: &str,
    destination: &Path,
    on_progress: &(dyn Fn(u8) + Send + Sync),
) -> Result<(), String> {
    let client = http_client(DOWNLOAD_TIMEOUT)?;
    let response = client
        .get(url)
        .send()
        .await
        .map_err(|error| format!("download_request_failed:{}", error.without_url()))?
        .error_for_status()
        .map_err(|error| format!("download_http_status:{}", error.without_url()))?;
    let total = response.content_length();
    if let Some(total) = total {
        if total > MAX_ARCHIVE_BYTES {
            return Err(format!("archive_too_large:{total}>{}", MAX_ARCHIVE_BYTES));
        }
    }
    let file = tokio::fs::File::create_new(destination)
        .await
        .map_err(|error| format!("download_file_create_failed:{error}"))?;
    let mut writer = tokio::io::BufWriter::new(file);
    let mut downloaded: u64 = 0;
    let mut last_percent = 0_u64;
    let mut response = response;
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|error| format!("download_read_failed:{}", error.without_url()))?
    {
        downloaded += chunk.len() as u64;
        if downloaded > MAX_ARCHIVE_BYTES {
            return Err(format!(
                "archive_too_large:{downloaded}>{}",
                MAX_ARCHIVE_BYTES
            ));
        }
        writer
            .write_all(&chunk)
            .await
            .map_err(|error| format!("download_write_failed:{error}"))?;
        if let Some(total) = total.filter(|total| *total > 0) {
            let percent = (downloaded * 100 / total).min(100);
            if percent >= last_percent + DOWNLOAD_PROGRESS_STEP_PERCENT {
                last_percent = percent;
                on_progress(percent as u8);
            }
        }
    }
    writer
        .flush()
        .await
        .map_err(|error| format!("download_flush_failed:{error}"))?;
    writer
        .get_ref()
        .sync_all()
        .await
        .map_err(|error| format!("download_sync_failed:{error}"))?;
    if downloaded == 0 {
        return Err("download_empty_body".to_string());
    }
    Ok(())
}

pub(crate) async fn download_text(url: &str, max_bytes: u64) -> Result<String, String> {
    let client = http_client(CHECK_TIMEOUT)?;
    let response = client
        .get(url)
        .send()
        .await
        .map_err(|error| format!("request_failed:{}", error.without_url()))?
        .error_for_status()
        .map_err(|error| format!("http_status:{}", error.without_url()))?;
    let mut response = response;
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|error| format!("read_failed:{}", error.without_url()))?
    {
        if (bytes.len() as u64).saturating_add(chunk.len() as u64) > max_bytes {
            return Err(format!("response_too_large:limit={max_bytes}"));
        }
        bytes.extend_from_slice(&chunk);
    }
    String::from_utf8(bytes).map_err(|_| "response_not_utf8".to_string())
}

/// Extracts only the expected binary member from the release tar.gz into
/// `destination_dir`. Only a regular file whose member name is exactly the
/// expected binary name is unpacked, so hostile member names (`../`,
/// absolute paths, symlinks) can never escape or replace anything.
pub(crate) fn extract_staged_binary(
    archive: &Path,
    destination_dir: &Path,
) -> Result<PathBuf, String> {
    let file =
        std::fs::File::open(archive).map_err(|error| format!("archive_open_failed:{error}"))?;
    let gz = flate2::read::GzDecoder::new(file);
    let mut tar = tar::Archive::new(gz);
    let expected = staged_binary_name();
    let mut found: Option<PathBuf> = None;
    let entries = tar
        .entries()
        .map_err(|error| format!("archive_read_failed:{error}"))?;
    for entry in entries {
        let mut entry = entry.map_err(|error| format!("archive_entry_read_failed:{error}"))?;
        let path = entry
            .path()
            .map_err(|error| format!("archive_entry_path_failed:{error}"))?
            .to_path_buf();
        let Some(name) = path.to_str() else {
            continue;
        };
        if name != expected {
            continue;
        }
        if !entry.header().entry_type().is_file() {
            return Err("archive_binary_not_regular_file".to_string());
        }
        if entry.size() > MAX_ARCHIVE_BYTES {
            return Err(format!(
                "staged_binary_too_large:{}>{MAX_ARCHIVE_BYTES}",
                entry.size()
            ));
        }
        if found.is_some() {
            return Err("archive_duplicate_binary".to_string());
        }
        std::fs::create_dir_all(destination_dir)
            .map_err(|error| format!("stage_dir_create_failed:{error}"))?;
        let destination = destination_dir.join(expected);
        entry
            .unpack(&destination)
            .map_err(|error| format!("staged_unpack_failed:{error}"))?;
        found = Some(destination);
    }
    let staged = found.ok_or_else(|| format!("archive_missing_binary:{expected}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let metadata = std::fs::metadata(&staged)
            .map_err(|error| format!("staged_metadata_failed:{error}"))?;
        let mut permissions = metadata.permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&staged, permissions)
            .map_err(|error| format!("staged_chmod_failed:{error}"))?;
    }
    Ok(staged)
}

/// Runs the staged binary with `--help` and requires exit code 0 so a
/// truncated or wrong-platform archive is never swapped in. The child is
/// bounded by a timeout so a hostile staged binary cannot hang the server.
pub(crate) fn verify_staged_binary(staged: &Path) -> Result<(), String> {
    let mut child = std::process::Command::new(staged)
        .arg("--help")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|error| format!("staged_binary_spawn_failed:{error}"))?;
    let deadline = std::time::Instant::now() + STAGED_VERIFY_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(status)) => return Err(format!("staged_binary_verify_failed:{status}")),
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(25))
            }
            result => {
                stop_child(&mut child)?;
                return Err(if result.is_err() {
                    "staged_binary_wait_failed"
                } else {
                    "staged_binary_verify_timeout"
                }
                .into());
            }
        }
    }
}

fn stop_child(child: &mut std::process::Child) -> Result<(), String> {
    drop(child.stdin.take());
    if child
        .try_wait()
        .map_err(|_| "successor_wait_failed")?
        .is_none()
    {
        child.kill().map_err(|_| "successor_stop_failed")?;
        child.wait().map_err(|_| "successor_wait_failed")?;
    }
    Ok(())
}

fn install_and_launch(
    staged: &Path,
    executable: &Path,
    args: &[String],
    token: Option<&str>,
    tag: &str,
) -> Result<std::process::Child, String> {
    let ready = staged.with_file_name("successor.ready");
    let backup = replace_executable(staged, executable)?;
    match launch_successor(executable, args, token, tag, &ready) {
        Ok(child) => Ok(child),
        Err(error) => {
            std::fs::rename(&backup, executable)
                .map_err(|rollback| format!("{error}:rollback_failed:{rollback}"))?;
            Err(error)
        }
    }
}

fn launch_successor(
    executable: &Path,
    args: &[String],
    token: Option<&str>,
    tag: &str,
    ready: &Path,
) -> Result<std::process::Child, String> {
    use std::process::{Command, Stdio};
    let log = executable.with_file_name(".timem-restart.log");
    let mut options = std::fs::OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let stderr = options.open(log).map_err(|_| "successor_log_open_failed")?;
    let mut command = Command::new(executable);
    command
        .args(args)
        .env("TIMEM_WEB_RESTARTED", "1")
        .env("TIMEM_UPGRADE_READY_FILE", ready)
        .env_remove("TIMEM_WEB_RESTART_TOKEN")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(stderr);
    if let Some(token) = token {
        command.env("TIMEM_WEB_RESTART_TOKEN", token);
    }
    let mut child = command
        .spawn()
        .map_err(|error| format!("successor_launch_failed:{error}"))?;
    let deadline = std::time::Instant::now() + STAGED_VERIFY_TIMEOUT;
    let error = loop {
        match child.try_wait() {
            Ok(Some(status)) => return Err(format!("successor_start_failed:{status}")),
            Err(_) => break "successor_wait_failed",
            Ok(None) => (),
        }
        if std::time::Instant::now() >= deadline {
            break "successor_handshake_timeout";
        }
        match std::fs::File::open(ready) {
            Ok(file) => {
                let mut message = String::new();
                if file.take(128).read_to_string(&mut message).is_err() {
                    break "successor_handshake_invalid";
                }
                if message.ends_with('\n') {
                    let Some((pid, version)) = message.trim_end().split_once(' ') else {
                        break "successor_handshake_invalid";
                    };
                    if pid.parse::<u32>().ok() != Some(child.id())
                        || parse_release_version(version) != parse_release_version(tag)
                    {
                        break "successor_handshake_mismatch";
                    }
                    return Ok(child);
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(_) => break "successor_handshake_failed",
        }
        std::thread::sleep(Duration::from_millis(25));
    };
    stop_child(&mut child)?;
    Err(error.into())
}

fn timestamp_label() -> String {
    chrono::Local::now().format("%Y%m%d-%H%M%S").to_string()
}

fn backup_path(executable: &Path, kind: &str) -> PathBuf {
    let file_name = executable
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("timem");
    let parent = executable.parent().unwrap_or_else(|| Path::new("."));
    parent.join(format!("{file_name}.{kind}.{}", timestamp_label()))
}

/// Swaps `staged` in for the currently running executable.
///
/// Unix: rename replaces the running binary atomically; the previous binary
/// is preserved as `<name>.bak.<timestamp>` for manual rollback.
/// Windows: the running `.exe` cannot be replaced but can be renamed; the
/// old file is renamed to `<name>.old.<timestamp>` first and restored if
/// moving the staged file in fails.
pub(crate) fn replace_executable(staged: &Path, executable: &Path) -> Result<PathBuf, String> {
    let backup = backup_path(executable, "bak");
    std::fs::copy(executable, &backup).map_err(|error| format!("backup_failed:{error}"))?;
    #[cfg(unix)]
    let move_result = std::fs::rename(staged, executable);
    #[cfg(windows)]
    let move_result = {
        let old = backup_path(executable, "old");
        match std::fs::rename(executable, &old) {
            Ok(()) => match std::fs::rename(staged, executable) {
                Ok(()) => Ok(()),
                Err(error) => {
                    std::fs::rename(&old, executable).map_err(|rollback| {
                        format!("replace_failed:{error}:rollback_failed:{rollback}")
                    })?;
                    Err(error)
                }
            },
            Err(error) => Err(error),
        }
    };
    match move_result {
        Ok(()) => Ok(backup),
        Err(error) => {
            let _ = std::fs::remove_file(&backup);
            Err(format!("replace_failed:{error}"))
        }
    }
}

/// Best-effort removal of upgrade leftovers (`.bak.*` / `.old.*`) next to the
/// running executable. Backups newer than the retention window are kept for
/// manual rollback.
///
/// The age is taken from the timestamp embedded in the backup file name (the
/// `<timestamp_label>` recorded when the backup was created). File mtimes are
/// inherited from the source binary by copy/rename, so a backup of a release
/// binary built days ago would otherwise look expired the moment it is
/// created, destroying the rollback path of the upgrade that just produced
/// it. File mtimes are only used for foreign names without a valid embedded
/// stamp.
pub(crate) fn cleanup_upgrade_leftovers(executable: &Path) {
    let Some(parent) = executable.parent() else {
        return;
    };
    let Some(stem) = executable.file_name().and_then(|name| name.to_str()) else {
        return;
    };
    let cutoff = std::time::SystemTime::now()
        .checked_sub(BACKUP_RETENTION)
        .unwrap_or(std::time::UNIX_EPOCH);
    let Ok(entries) = std::fs::read_dir(parent) else {
        return;
    };
    for entry in entries.flatten() {
        let Some(name) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        if !name.starts_with(stem) || (!name.contains(".bak.") && !name.contains(".old.")) {
            continue;
        }
        let entry_time = match name
            .split_once(".bak.")
            .or_else(|| name.split_once(".old."))
            .and_then(|(_, stamp)| backup_stamp_system_time(stamp))
        {
            Some(stamped_time) => Some(stamped_time),
            None => entry
                .metadata()
                .ok()
                .and_then(|metadata| metadata.modified().ok()),
        };
        if let Some(modified) = entry_time {
            if modified >= cutoff {
                continue;
            }
        }
        let _ = std::fs::remove_file(entry.path());
    }
}

/// Parses the `%Y%m%d-%H%M%S` label embedded in a backup file name into a
/// `SystemTime` in the local time zone. Returns `None` for foreign names so
/// callers fall back to the file mtime.
fn backup_stamp_system_time(stamp: &str) -> Option<std::time::SystemTime> {
    let naive = chrono::NaiveDateTime::parse_from_str(stamp, "%Y%m%d-%H%M%S").ok()?;
    use chrono::TimeZone;
    let local = chrono::Local.from_local_datetime(&naive).single()?;
    Some(local.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "timem-self-upgrade-test-{}-{label}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn cleanup_keeps_backups_whose_filename_stamp_is_fresh_despite_stale_mtime() {
        let dir = temp_dir("cleanup-fresh-stamp");
        let executable = dir.join("timem.exe");
        std::fs::write(&executable, b"#!/bin/sh\necho current\n").unwrap();
        // Simulate an externally created backup: copy/rename inherits the file
        // mtime from a binary built far in the past, while the embedded
        // filename stamp records the real creation moment (now).
        let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S").to_string();
        let fresh_backup = dir.join(format!("timem.exe.bak.{stamp}"));
        std::fs::write(&fresh_backup, b"#!/bin/sh\necho old\n").unwrap();
        let stale_time =
            std::time::SystemTime::now() - std::time::Duration::from_secs(30 * 24 * 60 * 60);
        {
            let handle = std::fs::File::options()
                .write(true)
                .open(&fresh_backup)
                .unwrap();
            handle
                .set_times(std::fs::FileTimes::new().set_modified(stale_time))
                .unwrap();
        }
        let stale_backup = dir.join("timem.exe.bak.20200101-000000");
        std::fs::write(&stale_backup, b"#!/bin/sh\necho stale\n").unwrap();
        cleanup_upgrade_leftovers(&executable);
        assert!(
            fresh_backup.exists(),
            "a backup whose embedded stamp is fresh must survive cleanup"
        );
        assert!(
            !stale_backup.exists(),
            "a backup with an expired embedded stamp must be pruned"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parses_release_versions_numerically() {
        assert_eq!(
            parse_release_version("v2.10.0"),
            Some(Version3 {
                major: 2,
                minor: 10,
                patch: 0
            })
        );
        assert_eq!(
            parse_release_version("2.6"),
            Some(Version3 {
                major: 2,
                minor: 6,
                patch: 0
            })
        );
        assert_eq!(parse_release_version("v2.6.0.1"), None);
        assert_eq!(parse_release_version("latest"), None);
    }

    #[test]
    fn numeric_version_order_beats_lexicographic() {
        assert!(remote_is_newer("v2.10.0", "v2.9.0"));
        assert!(!remote_is_newer("v2.9.0", "v2.10.0"));
        assert!(remote_is_newer("v3.0.0", "v2.99.99"));
        assert!(!remote_is_newer("v2.6.0", "v2.6.0"));
        assert!(!remote_is_newer("garbage", "v2.6.0"));
    }

    #[test]
    fn sidecar_parsing_accepts_only_hex_digests() {
        assert_eq!(
            parse_sha256_sidecar(
                "ABCDEF0123456789abcdef0123456789abcdef0123456789abcdef0123456789  timem.tar.gz\n"
            )
            .as_deref(),
            Some("abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789")
        );
        assert_eq!(parse_sha256_sidecar("short  file"), None);
        assert_eq!(parse_sha256_sidecar(""), None);
        assert_eq!(
            parse_sha256_sidecar(
                "zfffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff"
            ),
            None
        );
    }

    #[test]
    fn asset_names_follow_the_release_layout() {
        let (archive, sidecar) = asset_names("v9.9.9");
        assert_eq!(
            archive,
            format!("timem-v9.9.9-{}.tar.gz", platform_target())
        );
        assert_eq!(sidecar, format!("{archive}.sha256"));
    }

    #[test]
    fn repository_validation_rejects_injection() {
        assert!(valid_repository("moliam/TimemAi"));
        assert!(!valid_repository("moliam/TimemAi/extra"));
        assert!(!valid_repository("/moliam/TimemAi"));
        assert!(!valid_repository("moliam//TimemAi"));
        assert!(!valid_repository(""));
        assert!(!valid_repository("evil@example.com/TimemAi"));
    }

    #[test]
    fn sha256_file_matches_bytes_hash() {
        let dir = temp_dir("sha");
        let file = dir.join("payload.bin");
        std::fs::write(&file, b"timem self upgrade checksum").unwrap();
        assert_eq!(
            sha256_file(&file).unwrap(),
            sha256_bytes(b"timem self upgrade checksum")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    fn write_archive(dir: &Path, members: &[(&str, &[u8])]) -> PathBuf {
        let archive = dir.join("asset.tar.gz");
        let file = std::fs::File::create(&archive).unwrap();
        let encoder = flate2::write::GzEncoder::new(file, flate2::Compression::default());
        let mut builder = tar::Builder::new(encoder);
        for (name, bytes) in members {
            let mut header = tar::Header::new_gnu();
            header.set_size(bytes.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            builder
                .append_data(&mut header, name, std::io::Cursor::new(bytes))
                .unwrap();
        }
        builder.into_inner().unwrap().finish().unwrap();
        archive
    }

    #[cfg(unix)]
    fn executable_script(dir: &Path, name: &str, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join(name);
        std::fs::write(&path, body).unwrap();
        let mut permissions = std::fs::metadata(&path).unwrap().permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&path, permissions).unwrap();
        path
    }

    #[cfg(unix)]
    #[test]
    fn extract_only_the_expected_binary_member() {
        let dir = temp_dir("extract");
        let archive = write_archive(
            &dir,
            &[
                ("README-ASSETS.txt", b"docs" as &[u8]),
                ("timem", b"#!/bin/sh\nexit 0\n"),
                ("nested/timem", b"#!/bin/sh\nexit 1\n"),
            ],
        );
        let staged_dir = dir.join("staged");
        let staged = extract_staged_binary(&archive, &staged_dir).unwrap();
        assert_eq!(staged, staged_dir.join("timem"));
        assert_eq!(
            std::fs::read(&staged).unwrap(),
            b"#!/bin/sh\nexit 0\n".to_vec()
        );
        assert!(!staged_dir.join("README-ASSETS.txt").exists());
        assert!(!staged_dir.join("nested").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn extract_rejects_missing_and_duplicate_binaries() {
        let dir = temp_dir("extract-missing");
        let archive = write_archive(&dir, &[("other.txt", b"no binary")]);
        let err = extract_staged_binary(&archive, &dir.join("staged")).unwrap_err();
        assert!(err.starts_with("archive_missing_binary:"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn staged_binary_verification_requires_help_success() {
        let dir = temp_dir("verify");
        let good = executable_script(&dir, "good", "#!/bin/sh\nexit 0\n");
        let bad = executable_script(&dir, "bad", "#!/bin/sh\nexit 3\n");
        assert_eq!(verify_staged_binary(&good), Ok(()));
        assert!(verify_staged_binary(&bad)
            .unwrap_err()
            .starts_with("staged_binary_verify_failed"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn upgrade_bad_download_and_checksum_never_replace_or_restart() {
        use axum::{http::StatusCode, routing::get, Router};
        let app = Router::new()
            .route(
                "/releases/download/v999.0.0/check",
                get(|| async { "0".repeat(64) }),
            )
            .route(
                "/releases/download/v999.0.0/large",
                get(|| async { "x".repeat(4097) }),
            )
            .route(
                "/releases/download/v999.0.0/archive",
                get(|| async { "invalid" }),
            )
            .fallback(|| async { StatusCode::NOT_FOUND });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let state = crate::server::tests::routing_test_state();
        state
            .listen_port
            .store(18080, std::sync::atomic::Ordering::SeqCst);
        let dir = temp_dir("download");
        let exe = dir.join("installed");
        std::fs::write(&exe, b"original").unwrap();
        for (name, sidecar, reason) in [
            ("missing", "check", "download_http_status"),
            ("archive", "large", "response_too_large"),
            ("archive", "check", "checksum_mismatch"),
        ] {
            let error = staged_apply(&state, &base, "v999.0.0", &dir, name, sidecar, &exe)
                .await
                .unwrap_err();
            assert!(error.starts_with(reason), "{error}");
            assert_eq!(std::fs::read(&exe).unwrap(), b"original");
            assert!(take_successor(&state.upgrade).is_err());
        }
        assert!(
            tokio::time::timeout(Duration::from_millis(10), state.restart_notify.notified())
                .await
                .is_err()
        );
        server.abort();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn upgrade_failed_successor_restores_installed_binary() {
        for (script, reason) in [
            (
                "#!/bin/sh\nif [ \"$1\" = --help ]; then exit 0; fi\nexit 17\n",
                "successor_start_failed",
            ),
            (
                "#!/bin/sh\necho \"$$ 1.0.0\" > \"$TIMEM_UPGRADE_READY_FILE\"\nread value\n",
                "successor_handshake_mismatch",
            ),
            ("#!/bin/sh\nexit 0\n", "successor_launch_failed"),
        ] {
            let dir = temp_dir("rollback");
            let installed = executable_script(&dir, "timem", "original");
            let staged = executable_script(&dir, "candidate", script);
            if reason == "successor_launch_failed" {
                // Executable text without a shebang can run via /bin/sh on macOS.
                // Deny execution so spawn itself fails, not the running child.
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o600)).unwrap();
            } else if reason == "successor_start_failed" {
                verify_staged_binary(&staged).unwrap();
            }
            let error = install_and_launch(&staged, &installed, &[], None, "v2.0.0").unwrap_err();
            assert!(error.starts_with(reason), "{error}");
            assert_eq!(std::fs::read(&installed).unwrap(), b"original");
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    #[cfg(unix)]
    #[test]
    fn replace_swaps_executable_and_keeps_backup() {
        let dir = temp_dir("replace");
        let executable = executable_script(&dir, "timem", "#!/bin/sh\necho old\n");
        let staged_dir = dir.join("stage");
        std::fs::create_dir_all(&staged_dir).unwrap();
        let staged = executable_script(&staged_dir, "timem", "#!/bin/sh\necho new\n");
        replace_executable(&staged, &executable).unwrap();
        assert_eq!(
            std::fs::read(&executable).unwrap(),
            b"#!/bin/sh\necho new\n".to_vec()
        );
        assert!(!staged.exists());
        let backups: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter(|entry| {
                entry
                    .file_name()
                    .to_str()
                    .is_some_and(|name| name.starts_with("timem.bak."))
            })
            .collect();
        assert_eq!(backups.len(), 1);
        assert_eq!(
            std::fs::read(backups[0].path()).unwrap(),
            b"#!/bin/sh\necho old\n".to_vec()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn phase_busy_tracking_covers_active_operations_only() {
        assert!(!UpgradePhase::Idle.is_busy());
        assert!(!UpgradePhase::NoUpdate {
            current_version: "2.6.0".into()
        }
        .is_busy());
        assert!(!UpgradePhase::UpdateAvailable {
            current_version: "2.6.0".into(),
            remote_version: "v2.7.0".into()
        }
        .is_busy());
        assert!(!UpgradePhase::Failed { error: "x".into() }.is_busy());
        assert!(UpgradePhase::Checking.is_busy());
        assert!(UpgradePhase::Downloading {
            remote_version: "v2.7.0".into(),
            percent: 10
        }
        .is_busy());
        assert!(UpgradePhase::PendingRestart {
            current_version: "2.6.0".into(),
            pending_version: "v2.7.0".into()
        }
        .is_busy());
    }

    #[test]
    fn try_begin_rejects_concurrent_operations() {
        let runtime = new_upgrade_runtime(None);
        assert!(try_begin(&runtime, UpgradePhase::Checking).is_some());
        assert!(try_begin(&runtime, UpgradePhase::Checking).is_none());
        set_phase(
            &runtime,
            UpgradePhase::Failed {
                error: "done".into(),
            },
        );
        assert!(try_begin(&runtime, UpgradePhase::Checking).is_some());
    }
}
