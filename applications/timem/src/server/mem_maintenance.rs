//! MEM-scoped settings, temporary-data retention, and idle capacity maintenance.
//!
//! Functional scope:
//! - persist and validate MEM retention/capacity settings;
//! - enumerate and safely delete bounded temporary-file candidates;
//! - prune temporary history/audit data and old conversation turns;
//! - checkpoint active runtime and run maintenance only while the MEM is idle.
//!
//! Constraints:
//! - file formats, error codes, capacity choices, scan bounds, and eviction order
//!   are compatibility contracts and must not change during internal refactors;
//! - filesystem scans run only on explicit commands or the existing idle worker;
//! - the global Host mutation barrier and a second idle check prevent maintenance
//!   from overlapping accepted work or a MEM switch;
//! - this module does not own Session/Turn lifecycle semantics.

use super::*;

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
struct PersistedTemporaryMaintenanceState {
    #[serde(default)]
    accumulated_runtime_ms: u64,
}

#[derive(Debug, Clone)]
pub(super) struct TemporaryMaintenanceRuntimeState {
    pub(super) accumulated_runtime: Duration,
    pub(super) checkpoint_started_at: Instant,
}

impl TemporaryMaintenanceRuntimeState {
    fn from_persisted(state: PersistedTemporaryMaintenanceState) -> Self {
        Self {
            accumulated_runtime: Duration::from_millis(state.accumulated_runtime_ms),
            checkpoint_started_at: Instant::now(),
        }
    }

    pub(super) fn checkpoint(&mut self, now: Instant) {
        self.accumulated_runtime = self
            .accumulated_runtime
            .saturating_add(now.saturating_duration_since(self.checkpoint_started_at));
        self.checkpoint_started_at = now;
    }

    fn persisted(&self) -> PersistedTemporaryMaintenanceState {
        PersistedTemporaryMaintenanceState {
            accumulated_runtime_ms: u64::try_from(self.accumulated_runtime.as_millis())
                .unwrap_or(u64::MAX),
        }
    }
}

pub(super) fn temporary_maintenance_state_path(memory_dir: &Path) -> PathBuf {
    memory_dir.join("temporary_maintenance_state.json")
}

#[allow(dead_code)]
pub(super) fn load_temporary_maintenance_runtime_state(
    memory_dir: &Path,
) -> Result<TemporaryMaintenanceRuntimeState, String> {
    load_temporary_maintenance_runtime_state_with_diagnostic(memory_dir).map(|(state, _)| state)
}

/// [`load_temporary_maintenance_runtime_state`] with the damage it set
/// aside, if any. A file that is not JSON is moved aside (kept) and the
/// defaults are used; a file that cannot be read is left in place and the
/// defaults are used, so the product starts either way and the user is
/// told. Retention state is bookkeeping, never the user's only copy.
pub(super) fn load_temporary_maintenance_runtime_state_with_diagnostic(
    memory_dir: &Path,
) -> Result<(TemporaryMaintenanceRuntimeState, Option<MemFileDiagnostic>), String> {
    let path = temporary_maintenance_state_path(memory_dir);
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok((
                TemporaryMaintenanceRuntimeState::from_persisted(Default::default()),
                None,
            ))
        }
        Err(_) => {
            // Unreadable: set it aside if the directory allows a rename, so
            // the next save cannot land on a file whose content is unknown.
            let backup_path = quarantine_corrupt_mem_file(&path);
            return Ok((
                TemporaryMaintenanceRuntimeState::from_persisted(Default::default()),
                Some(MemFileDiagnostic {
                    file: path,
                    backup_path,
                    reason: "temporary_maintenance_state_read_failed".into(),
                }),
            ));
        }
    };
    match serde_json::from_slice::<PersistedTemporaryMaintenanceState>(&bytes) {
        Ok(persisted) => Ok((
            TemporaryMaintenanceRuntimeState::from_persisted(persisted),
            None,
        )),
        Err(_) => {
            let backup_path = quarantine_corrupt_mem_file(&path);
            eprintln!(
                "[timem_web_warning] temporary_maintenance_state_corruption_quarantined file={} backup={}",
                path.display(),
                backup_path.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| "none".into())
            );
            Ok((
                TemporaryMaintenanceRuntimeState::from_persisted(Default::default()),
                Some(MemFileDiagnostic {
                    file: path,
                    backup_path,
                    reason: "temporary_maintenance_state_parse_failed".into(),
                }),
            ))
        }
    }
}

/// Moves a damaged MEM file aside as `<name>.corrupt-backup-<timestamp>`
/// beside the original, so nothing the user had is deleted and the path can
/// be shown. `None` when the rename itself failed (the file is left as is).
pub(super) fn quarantine_corrupt_mem_file(path: &Path) -> Option<PathBuf> {
    let suffix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let backup = path.with_file_name(format!(
        "{}.corrupt-backup-{suffix}",
        path.file_name()?.to_str()?
    ));
    match std::fs::rename(path, &backup) {
        Ok(()) => {
            // A rename keeps the file's mode: an unreadable file (0o000)
            // must not stay unreadable as a backup, or the user cannot
            // restore from it by hand. The owner gets it back, nobody else.
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&backup, std::fs::Permissions::from_mode(0o600));
            }
            Some(backup)
        }
        Err(_) => None,
    }
}

/// [`load_web_mem_settings`] with the damage it set aside. Only a file that
/// is not JSON (`mem_settings_parse_failed`) is moved aside; a file that
/// cannot be read (`mem_settings_read_failed`) is left in place; either way
/// the defaults are used and the start reports it. A settings file from a
/// newer build or with a torn metadata block is still refused: that is a
/// version or defect problem, not a damaged file the user can be told to
/// restore from a backup.
pub(super) fn load_web_mem_settings_with_diagnostic(
    memory_dir: &Path,
    debug: bool,
) -> Result<(ManagedMemSettings, Option<MemFileDiagnostic>), String> {
    let path = web_mem_settings_path(memory_dir);
    match load_web_mem_settings(memory_dir, debug) {
        Ok(settings) => Ok((settings, None)),
        Err(error) if error == "mem_settings_parse_failed" => {
            let backup_path = quarantine_corrupt_mem_file(&path);
            eprintln!(
                "[timem_web_warning] mem_settings_corruption_quarantined file={} backup={}",
                path.display(),
                backup_path
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "none".into())
            );
            let settings = load_web_mem_settings(memory_dir, debug)?;
            Ok((
                settings,
                Some(MemFileDiagnostic {
                    file: path,
                    backup_path,
                    reason: error,
                }),
            ))
        }
        Err(error) if error == "mem_settings_read_failed" => {
            // The file cannot be read (permissions, I/O, not a regular
            // file). A rename only needs the directory, so it is still
            // set aside like a corrupt file; when even that fails the
            // start is refused as before, so a settings file is never
            // overwritten by defaults while its content is still unknown.
            let backup_path = quarantine_corrupt_mem_file(&path).ok_or(error)?;
            eprintln!(
                "[timem_web_warning] mem_settings_unreadable_quarantined file={} backup={}",
                path.display(),
                backup_path.display()
            );
            let settings = load_web_mem_settings(memory_dir, debug)?;
            Ok((
                settings,
                Some(MemFileDiagnostic {
                    file: path,
                    backup_path: Some(backup_path),
                    reason: "mem_settings_read_failed".into(),
                }),
            ))
        }
        Err(error) => Err(error),
    }
}

pub(super) fn save_temporary_maintenance_runtime_state(
    memory_dir: &Path,
    state: &TemporaryMaintenanceRuntimeState,
) -> Result<(), String> {
    let mut payload = serde_json::to_vec_pretty(&state.persisted())
        .map_err(|_| "temporary_maintenance_state_serialize_failed".to_string())?;
    payload.push(b'\n');
    agent_core::atomic_write_file(&temporary_maintenance_state_path(memory_dir), &payload)
        .map_err(|_| "temporary_maintenance_state_write_failed".to_string())
}

pub(super) fn checkpoint_temporary_maintenance_runtime(
    mem: &mut WebMemState,
    now: Instant,
) -> Result<Duration, String> {
    // A Host that no longer holds a lease on its directory writes nothing:
    // the background checkpoint must not land in the peer's directory.
    if let Some(reason) = mem.unavailable.as_deref() {
        return Err(reason.to_string());
    }
    mem.temporary_maintenance.checkpoint(now);
    save_temporary_maintenance_runtime_state(&mem.layout.memory_dir(), &mem.temporary_maintenance)?;
    Ok(mem.temporary_maintenance.accumulated_runtime)
}

fn temporary_maintenance_hint_exists(mem: &WebMemState) -> bool {
    agent_core::api_audit_maintenance_hint_path(&mem.layout.api_audit_file()).exists()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub(super) struct WebMemSettings {
    pub(super) temporary_retention_days: Option<u16>,
    pub(super) temporary_capacity_bytes: Option<u64>,
    pub(super) conversation_capacity_bytes: Option<u64>,
    pub(super) mailbox_capacity_bytes: Option<u64>,
    #[serde(default = "default_model_tool_result_bytes")]
    pub(super) model_tool_result_bytes: usize,
    pub(super) context_compress_threshold_percent: u8,
    pub(super) restore_prompt_context_on_startup: bool,
    /// Replay the model reasoning into the next prompt context. Default on:
    /// the reasoning strengthens the task, at the cost of extra tokens.
    pub(super) include_reasoning_in_context: bool,
    pub(super) system_cpu_cap_percent: f64,
    pub(super) system_mem_cap_percent: f64,
    pub(super) system_cpu_cap_enabled: bool,
    pub(super) system_mem_cap_enabled: bool,
}

impl Default for WebMemSettings {
    fn default() -> Self {
        Self::for_debug(false)
    }
}

impl WebMemSettings {
    fn for_debug(debug: bool) -> Self {
        Self {
            temporary_retention_days: default_mem_temporary_retention_days(),
            temporary_capacity_bytes: Some(if debug {
                MEM_CAPACITY_512_MB
            } else {
                MEM_CAPACITY_128_MB
            }),
            conversation_capacity_bytes: Some(MEM_CAPACITY_128_MB),
            mailbox_capacity_bytes: default_mem_mailbox_capacity_bytes(),
            model_tool_result_bytes: default_model_tool_result_bytes(),
            context_compress_threshold_percent: default_context_compress_threshold_percent(),
            restore_prompt_context_on_startup: default_restore_prompt_context_on_startup(),
            include_reasoning_in_context: default_include_reasoning_in_context(),
            system_cpu_cap_percent: default_system_cpu_cap_percent(),
            system_mem_cap_percent: default_system_mem_cap_percent(),
            system_cpu_cap_enabled: default_system_cap_enabled(),
            system_mem_cap_enabled: default_system_cap_enabled(),
        }
    }
}

const fn default_system_cap_enabled() -> bool {
    true
}

pub(super) const fn default_model_tool_result_bytes() -> usize {
    agent_core::DEFAULT_MODEL_TOOL_RESULT_BYTES
}

pub(super) fn validate_model_tool_result_bytes(max_bytes: usize) -> Result<(), String> {
    agent_core::validate_model_tool_result_bytes(max_bytes)
}

pub(super) const fn default_context_compress_threshold_percent() -> u8 {
    agent_core::DEFAULT_CONTEXT_COMPRESS_THRESHOLD_PERCENT
}

fn default_system_cpu_cap_percent() -> f64 {
    agent_core::resource_caps::system_cpu_cap_percent_default_from_env()
}

fn default_system_mem_cap_percent() -> f64 {
    agent_core::resource_caps::system_mem_cap_percent_default_from_env()
}

fn validate_system_resource_cap_percent(percent: f64, field: &str) -> Result<(), String> {
    if percent.is_finite() && percent > 0.0 && percent <= 100.0 {
        Ok(())
    } else {
        Err(format!("{field}_invalid"))
    }
}

pub(super) const fn default_restore_prompt_context_on_startup() -> bool {
    true
}

pub(super) const fn default_include_reasoning_in_context() -> bool {
    false
}

pub(super) fn validate_context_compress_threshold_percent(percent: u8) -> Result<(), String> {
    agent_core::validate_context_compress_threshold_percent(percent).map(|_| ())
}

pub(super) fn default_mem_temporary_retention_days() -> Option<u16> {
    Some(DEFAULT_MEM_TEMPORARY_RETENTION_DAYS)
}

pub(super) fn validate_mem_temporary_retention_days(days: Option<u16>) -> Result<(), String> {
    if matches!(days, None | Some(1 | 5 | 10)) {
        Ok(())
    } else {
        Err("mem_temporary_retention_days_invalid".to_string())
    }
}

pub(super) fn validate_mem_temporary_capacity_bytes(bytes: Option<u64>) -> Result<(), String> {
    if matches!(
        bytes,
        None | Some(
            MEM_CAPACITY_128_MB
                | MEM_CAPACITY_256_MB
                | MEM_CAPACITY_512_MB
                | MEM_CAPACITY_1_GB
                | MEM_CAPACITY_5_GB
        )
    ) {
        Ok(())
    } else {
        Err("mem_temporary_capacity_bytes_invalid".to_string())
    }
}

pub(super) const fn default_mem_mailbox_capacity_bytes() -> Option<u64> {
    Some(MEM_CAPACITY_128_MB)
}

pub(super) fn validate_mem_mailbox_capacity_bytes(bytes: Option<u64>) -> Result<(), String> {
    if matches!(
        bytes,
        None | Some(
            MEM_CAPACITY_32_MB
                | MEM_CAPACITY_64_MB
                | MEM_CAPACITY_128_MB
                | MEM_CAPACITY_256_MB
                | MEM_CAPACITY_512_MB
                | MEM_CAPACITY_1_GB
        )
    ) {
        Ok(())
    } else {
        Err("mem_mailbox_capacity_bytes_invalid".to_string())
    }
}

pub(super) fn validate_mem_conversation_capacity_bytes(bytes: Option<u64>) -> Result<(), String> {
    if matches!(
        bytes,
        None | Some(
            MEM_CAPACITY_128_MB
                | MEM_CAPACITY_512_MB
                | MEM_CAPACITY_1_GB
                | MEM_CAPACITY_5_GB
                | MEM_CAPACITY_20_GB
        )
    ) {
        Ok(())
    } else {
        Err("mem_conversation_capacity_bytes_invalid".to_string())
    }
}

fn validate_web_mem_settings(settings: &WebMemSettings) -> Result<(), String> {
    validate_mem_temporary_retention_days(settings.temporary_retention_days)?;
    validate_mem_temporary_capacity_bytes(settings.temporary_capacity_bytes)?;
    validate_mem_conversation_capacity_bytes(settings.conversation_capacity_bytes)?;
    validate_mem_mailbox_capacity_bytes(settings.mailbox_capacity_bytes)?;
    validate_model_tool_result_bytes(settings.model_tool_result_bytes)?;
    validate_context_compress_threshold_percent(settings.context_compress_threshold_percent)?;
    validate_system_resource_cap_percent(
        settings.system_cpu_cap_percent,
        "system_cpu_cap_percent",
    )?;
    validate_system_resource_cap_percent(settings.system_mem_cap_percent, "system_mem_cap_percent")
}

pub(super) fn web_mem_settings_path(memory_dir: &Path) -> PathBuf {
    memory_dir.join("mem_settings.json")
}

pub(super) type ManagedMemSettings = agent_core::fixed_settings::FixedSettings<WebMemSettings>;

impl agent_core::fixed_settings::FixedSchema for WebMemSettings {
    const VERSION: u32 = 1;
    const ALIASES: &'static [(&'static str, &'static str)] =
        &[("history_retention_days", "temporary_retention_days")];
    fn validate(&self) -> Result<(), String> {
        validate_web_mem_settings(self)
    }
}

pub(super) fn mem_settings_error(error: String) -> String {
    if error.starts_with("settings_") {
        format!("mem_{error}")
    } else {
        error
    }
}

pub(super) fn load_web_mem_settings(
    memory_dir: &Path,
    debug: bool,
) -> Result<ManagedMemSettings, String> {
    ManagedMemSettings::load(
        web_mem_settings_path(memory_dir),
        WebMemSettings::for_debug(debug),
    )
    .map_err(mem_settings_error)
}

/// Re-read after lease handoff: the previous owner could have saved while we waited.
pub(super) fn align_owned_settings(mem: &mut WebMemState, debug: bool) -> Result<(), String> {
    let dir = mem.layout.memory_dir();
    let mut settings = load_web_mem_settings(&dir, debug)?;
    ChatLibrary::new(&dir).align_settings()?;
    settings.commit().map_err(mem_settings_error)?;
    mem.settings = settings;
    Ok(())
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct TemporaryRetentionResult {
    pub(super) history_events: usize,
    pub(super) api_audit_events: usize,
}

fn temporary_file_name(name: &str) -> bool {
    name.ends_with(".tmp") || name.contains(".tmp-") || name.starts_with("tmp-")
}

fn modified_at_ms(metadata: &std::fs::Metadata) -> i64 {
    metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|duration| i64::try_from(duration.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or_default()
}

fn mem_temporary_item_precedes(left: &MemTemporaryItem, right: &MemTemporaryItem) -> bool {
    left.bytes > right.bytes || (left.bytes == right.bytes && left.path < right.path)
}

fn retain_top_mem_temporary_item(items: &mut Vec<MemTemporaryItem>, item: MemTemporaryItem) {
    if items.len() < MAX_MEM_TEMPORARY_ITEMS {
        items.push(item);
        return;
    }
    let Some((smallest_index, smallest)) =
        items.iter().enumerate().min_by(|(_, left), (_, right)| {
            left.bytes
                .cmp(&right.bytes)
                .then_with(|| right.path.cmp(&left.path))
        })
    else {
        return;
    };
    if mem_temporary_item_precedes(&item, smallest) {
        items[smallest_index] = item;
    }
}

fn collect_named_temporary_files(root: &Path) -> Result<Vec<MemTemporaryItem>, String> {
    fn visit(
        root: &Path,
        dir: &Path,
        depth: usize,
        visited: &mut usize,
        out: &mut Vec<MemTemporaryItem>,
    ) -> Result<(), String> {
        if depth > MAX_MEM_TEMPORARY_SCAN_DEPTH || *visited >= MAX_MEM_TEMPORARY_SCAN_ENTRIES {
            return Ok(());
        }
        for entry in
            std::fs::read_dir(dir).map_err(|_| "mem_temporary_items_read_failed".to_string())?
        {
            if *visited >= MAX_MEM_TEMPORARY_SCAN_ENTRIES {
                break;
            }
            *visited = visited.saturating_add(1);
            let entry = entry.map_err(|_| "mem_temporary_items_read_failed".to_string())?;
            let file_type = entry
                .file_type()
                .map_err(|_| "mem_temporary_items_metadata_failed".to_string())?;
            if file_type.is_symlink() {
                continue;
            }
            let path = entry.path();
            if file_type.is_dir() {
                if entry.file_name().to_str() != Some("shell_jobs") {
                    visit(root, &path, depth.saturating_add(1), visited, out)?;
                }
                continue;
            }
            if !file_type.is_file() {
                continue;
            }
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            if !temporary_file_name(name) {
                continue;
            }
            // Metadata is the comparatively expensive filesystem operation. Read it only
            // after the cheap directory-entry type and filename checks identify a candidate.
            let metadata = entry
                .metadata()
                .map_err(|_| "mem_temporary_items_metadata_failed".to_string())?;
            let relative = path
                .strip_prefix(root)
                .map_err(|_| "mem_temporary_item_path_invalid".to_string())?;
            let relative = relative
                .to_str()
                .ok_or_else(|| "mem_temporary_item_path_invalid".to_string())?
                .replace('\\', "/");
            out.push(MemTemporaryItem {
                id: format!("file:{relative}"),
                path: relative,
                kind: "temporary_file".to_string(),
                bytes: metadata.len(),
                modified_at_ms: modified_at_ms(&metadata),
                deletable: true,
                delete_reason: None,
            });
        }
        Ok(())
    }
    let mut items = Vec::new();
    let mut visited = 0usize;
    if root.exists() {
        visit(root, root, 0, &mut visited, &mut items)?;
    }
    Ok(items)
}

pub(super) fn mem_temporary_usage_at(memory_dir: &Path) -> Result<u64, String> {
    Ok(all_mem_temporary_items_at(memory_dir)?
        .iter()
        .fold(0_u64, |total, item| total.saturating_add(item.bytes)))
}

fn all_mem_temporary_items_at(memory_dir: &Path) -> Result<Vec<MemTemporaryItem>, String> {
    collect_named_temporary_files(memory_dir)
}

pub(super) fn list_mem_temporary_items_at(
    memory_dir: &Path,
) -> Result<Vec<MemTemporaryItem>, String> {
    let mut all = all_mem_temporary_items_at(memory_dir)?;
    let mut items = Vec::with_capacity(MAX_MEM_TEMPORARY_ITEMS);
    for item in all.drain(..) {
        retain_top_mem_temporary_item(&mut items, item);
    }
    items.sort_by(|left, right| {
        right
            .bytes
            .cmp(&left.bytes)
            .then_with(|| left.path.cmp(&right.path))
    });
    Ok(items)
}

fn safe_temporary_relative_path(value: &str) -> Result<PathBuf, String> {
    let path = Path::new(value);
    if path.as_os_str().is_empty()
        || path.is_absolute()
        || path
            .components()
            .any(|component| !matches!(component, std::path::Component::Normal(_)))
    {
        return Err("mem_temporary_item_path_invalid".to_string());
    }
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| "mem_temporary_item_path_invalid".to_string())?;
    if !temporary_file_name(name) {
        return Err("mem_temporary_item_not_deletable".to_string());
    }
    Ok(path.to_path_buf())
}

pub(super) fn delete_mem_temporary_items_at(
    memory_dir: &Path,
    ids: &[String],
) -> Result<usize, String> {
    if ids.is_empty() || ids.len() > 100 {
        return Err("mem_temporary_item_selection_invalid".to_string());
    }
    let selected = ids.iter().collect::<BTreeSet<_>>();
    if selected.len() != ids.len() {
        return Err("mem_temporary_item_selection_invalid".to_string());
    }
    let current = all_mem_temporary_items_at(memory_dir)?;
    let available = current
        .iter()
        .map(|item| (item.id.as_str(), item))
        .collect::<std::collections::BTreeMap<_, _>>();
    let canonical_root = std::fs::canonicalize(memory_dir)
        .map_err(|_| "mem_temporary_item_path_invalid".to_string())?;
    let mut file_paths = Vec::new();
    for id in ids {
        let item = available
            .get(id.as_str())
            .ok_or_else(|| "mem_temporary_item_not_found".to_string())?;
        if !item.deletable {
            return Err("mem_temporary_item_not_deletable".to_string());
        }
        let relative = id
            .strip_prefix("file:")
            .ok_or_else(|| "mem_temporary_item_id_invalid".to_string())?;
        let path = memory_dir.join(safe_temporary_relative_path(relative)?);
        let metadata = std::fs::symlink_metadata(&path).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                "mem_temporary_item_not_found".to_string()
            } else {
                "mem_temporary_item_metadata_failed".to_string()
            }
        })?;
        if metadata.file_type().is_symlink() || !metadata.is_file() {
            return Err("mem_temporary_item_not_deletable".to_string());
        }
        let canonical = std::fs::canonicalize(&path)
            .map_err(|_| "mem_temporary_item_path_invalid".to_string())?;
        if !canonical.starts_with(&canonical_root) {
            return Err("mem_temporary_item_path_invalid".to_string());
        }
        file_paths.push(path);
    }
    for path in &file_paths {
        std::fs::remove_file(path).map_err(|_| "mem_temporary_item_delete_failed".to_string())?;
    }
    Ok(file_paths.len())
}

pub(super) fn oldest_temporary_items_to_evict(
    mut items: Vec<MemTemporaryItem>,
    stable_bytes: u64,
) -> Vec<String> {
    let mut used = items.iter().map(|item| item.bytes).sum::<u64>();
    items.retain(|item| item.deletable);
    items.sort_by_key(|item| (item.modified_at_ms, item.path.clone()));
    let mut delete = Vec::new();
    for item in items {
        if used <= stable_bytes {
            break;
        }
        used = used.saturating_sub(item.bytes);
        delete.push(item.id);
    }
    delete
}

pub(super) fn apply_temporary_retention(
    layout: &RuntimeDataLayout,
    store: &SessionStore,
    days: Option<u16>,
    max_bytes: Option<u64>,
    now_ms: i64,
) -> Result<TemporaryRetentionResult, String> {
    let mut result = TemporaryRetentionResult::default();
    if let Some(days) = days {
        validate_mem_temporary_retention_days(Some(days))?;
        let cutoff_ms = now_ms.saturating_sub(i64::from(days).saturating_mul(MILLIS_PER_DAY));
        for session in store.list_sessions_resilient()?.sessions {
            result.history_events = result.history_events.saturating_add(
                store.prune_temporary_history_events_before(&session.session_id, cutoff_ms)?,
            );
        }
        result.api_audit_events =
            agent_core::prune_api_audit_before(&layout.api_audit_file(), cutoff_ms, now_ms)
                .map_err(|error| format!("api_audit_retention_failed:{error}"))?;
    }
    if let Some(total_bytes) = max_bytes {
        let capacity = RollingCapacity::from_total_bytes(total_bytes)
            .map_err(|_| "mem_temporary_capacity_bytes_invalid".to_string())?;
        let items = all_mem_temporary_items_at(&layout.memory_dir())?;
        let delete = oldest_temporary_items_to_evict(items, capacity.stable_bytes);
        for ids in delete.chunks(100) {
            delete_mem_temporary_items_at(&layout.memory_dir(), ids)?;
        }
    }
    Ok(result)
}

pub(super) fn conversation_history_usage(store: &SessionStore) -> Result<u64, String> {
    let sessions = store.list_sessions_resilient()?.sessions;
    let mut used = 0_u64;
    for session in sessions {
        match std::fs::metadata(store.history_path_for_session(&session.session_id)) {
            Ok(metadata) if metadata.is_file() => used = used.saturating_add(metadata.len()),
            Ok(_) => return Err("mem_conversation_usage_read_failed".to_string()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return Err("mem_conversation_usage_read_failed".to_string()),
        }
    }
    Ok(used)
}

fn mailbox_conversation_reserve(state: &AppState) -> Result<u64, String> {
    let _guard = state
        .mem_mail_runtime
        .io_lock
        .lock()
        .map_err(|_| "mem_mail_runtime_poisoned")?;
    let (bytes, _, _) = mem_mail_storage_usage(state)?;
    Ok(bytes)
}

fn conversation_stable_budget(state: &AppState, total_bytes: u64) -> Result<u64, String> {
    let capacity = RollingCapacity::from_total_bytes(total_bytes)
        .map_err(|_| "mem_conversation_capacity_bytes_invalid".to_string())?;
    Ok(capacity
        .stable_bytes
        .saturating_sub(mailbox_conversation_reserve(state)?))
}

/// Dormancy threshold after which a session's archive stops being trimmed by
/// rolling eviction: busy sessions reclaim their own history first, while
/// dormant conversation content is preserved for the user (or an explicit
/// export/warning flow) instead of being silently drained.
const CONVERSATION_DORMANT_AFTER_DAYS: i64 = 14;

/// Ids of sessions with a running or pending turn: eviction never touches
/// their archives so a live turn is never disturbed.
fn running_session_ids(state: &AppState) -> Result<BTreeSet<String>, String> {
    Ok(state
        .sessions
        .lock()
        .map_err(|_| "session_state_poisoned".to_string())?
        .iter()
        .filter_map(|(id, session)| {
            (session.active_turn_id.is_some() || session.pending_turn_id.is_some())
                .then_some(id.clone())
        })
        .collect())
}

pub(super) fn apply_conversation_capacity(
    state: &AppState,
    store: &SessionStore,
    max_bytes: Option<u64>,
) -> Result<u64, String> {
    let Some(total_bytes) = max_bytes else {
        return Ok(0);
    };
    let stable_bytes = conversation_stable_budget(state, total_bytes)?;
    apply_conversation_stable_capacity(state, store, stable_bytes)
}

/// Capacity pass triggered by an explicit capacity change (and reused by the
/// idle pass). Reclaims in reverse value order: process records oldest-first
/// across every archive, then oldest complete turns of non-running sessions
/// that are still active. Running sessions are never touched, and dormant
/// conversation content is never drained automatically.
pub(super) fn apply_conversation_stable_capacity(
    state: &AppState,
    store: &SessionStore,
    stable_bytes: u64,
) -> Result<u64, String> {
    let running = running_session_ids(state)?;
    let mut sessions = store.list_sessions_resilient()?.sessions;
    sessions.sort_by_key(|session| (session.updated_at_ms, session.session_id.clone()));
    // Fail closed: an unreadable history must abort the pass instead of
    // under-reporting usage and leaving the shared quota overcommitted.
    let mut used = conversation_history_usage(store)?;
    let mut removed = 0u64;
    for session in &sessions {
        if used <= stable_bytes {
            break;
        }
        if running.contains(&session.session_id) {
            continue;
        }
        let excess = used.saturating_sub(stable_bytes);
        let reclaimed = store.prune_process_records_oldest(&session.session_id, excess)?;
        used = used.saturating_sub(reclaimed);
        removed = removed.saturating_add(reclaimed);
    }
    let active_cutoff =
        now_ms_i64().saturating_sub(CONVERSATION_DORMANT_AFTER_DAYS.saturating_mul(MILLIS_PER_DAY));
    for session in &sessions {
        if used <= stable_bytes {
            break;
        }
        if running.contains(&session.session_id) || session.updated_at_ms < active_cutoff {
            continue;
        }
        let reclaimed = store
            .prune_oldest_history_turns(&session.session_id, used.saturating_sub(stable_bytes))?;
        used = used.saturating_sub(reclaimed);
        removed = removed.saturating_add(reclaimed);
    }
    Ok(removed)
}

pub(super) fn has_live_mem_work(state: &AppState) -> Result<bool, String> {
    Ok(state
        .sessions
        .lock()
        .map_err(|_| "session_state_poisoned".to_string())?
        .values()
        .any(session_has_live_work_for_mem_switch))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TemporaryMaintenanceAttempt {
    Completed,
    Busy,
}

pub(super) async fn run_idle_temporary_maintenance(
    state: AppState,
) -> Result<TemporaryMaintenanceAttempt, String> {
    // Pruning and deleting inside a directory this Host no longer owns would
    // destroy another process's data; refuse before any scan.
    super::mem_ownership_refusal(&state)?;
    if has_live_mem_work(&state)? {
        return Ok(TemporaryMaintenanceAttempt::Busy);
    }
    let (result_tx, result_rx) = oneshot::channel();
    std::thread::Builder::new()
        .name("timem-web-idle-maintenance".to_string())
        .spawn(move || {
            // Serialize the maintenance pass against every browser mutation.
            // Recheck idleness after acquiring the barrier so a newly queued or
            // started task can never overlap the scan.
            let result = state
                .command_global_barrier
                .write()
                .map_err(|_| "command_global_barrier_poisoned".to_string())
                .and_then(|_guard| {
                    // Waiting for the barrier is not ownership: a reset whose
                    // rollback was refused may have released this Host's lease
                    // while this pass was queued behind it.
                    super::mem_ownership_refusal(&state)?;
                    if has_live_mem_work(&state)? {
                        return Ok(TemporaryMaintenanceAttempt::Busy);
                    }
                    let (layout, store, days, temporary_max_bytes, conversation_max_bytes) = {
                        let mem = state
                            .mem
                            .lock()
                            .map_err(|_| "mem_state_poisoned".to_string())?;
                        (
                            mem.layout.clone(),
                            mem.session_store.clone(),
                            mem.settings.temporary_retention_days,
                            mem.settings.temporary_capacity_bytes,
                            mem.settings.conversation_capacity_bytes,
                        )
                    };
                    apply_temporary_retention(
                        &layout,
                        &store,
                        days,
                        temporary_max_bytes,
                        now_ms_i64(),
                    )?;
                    apply_conversation_stable_capacity_if_configured(
                        &state,
                        &store,
                        conversation_max_bytes,
                    )?;
                    // Reset the same MEM while the global barrier is still held.
                    // This prevents a concurrent MEM switch from redirecting the
                    // completion state or hint removal to a different MEM.
                    complete_temporary_maintenance(&state, Instant::now())?;
                    Ok(TemporaryMaintenanceAttempt::Completed)
                });
            let _ = result_tx.send(result);
        })
        .map_err(|error| format!("temporary_maintenance_worker_spawn_failed:{error}"))?;
    result_rx
        .await
        .map_err(|_| "temporary_maintenance_worker_stopped".to_string())?
}

/// Rolling eviction keeps conversation history within the shared budget by
/// reclaiming content in reverse value order:
/// 1. process records (tool/progress trail) oldest-first across all archives;
/// 2. oldest complete turns of active sessions only — a busy session trims
///    its own archive instead of draining dormant ones;
///
/// Running sessions are left untouched so a live turn is never disturbed, and
/// dormant conversation content is never removed automatically: when the
/// budget still cannot be met, the reclaimed amount is reported short so the
/// excess can be surfaced (settings usage, warnings) instead of silently
/// destroying dialogue.
pub(super) fn apply_conversation_rolling_eviction(
    state: &AppState,
    store: &SessionStore,
    max_bytes: Option<u64>,
) -> Result<u64, String> {
    let Some(total_bytes) = max_bytes else {
        return Ok(0);
    };
    let stable_bytes = conversation_stable_budget(state, total_bytes)?;
    // Fail closed: an unreadable history must abort the pass instead of
    // under-reporting usage and leaving the shared quota overcommitted.
    let mut used = conversation_history_usage(store)?;
    if used <= stable_bytes {
        return Ok(0);
    }
    let running = running_session_ids(state)?;
    let sessions = store.list_sessions_resilient()?.sessions;
    let mut reclaimed_total = 0u64;
    // Phase A: process records (tool/progress trail) oldest-first across
    // every archive; they dominate storage and are never the conversation.
    for session in &sessions {
        if used <= stable_bytes {
            break;
        }
        if running.contains(&session.session_id) {
            continue;
        }
        let excess = used.saturating_sub(stable_bytes);
        let reclaimed = store.prune_process_records_oldest(&session.session_id, excess)?;
        used = used.saturating_sub(reclaimed);
        reclaimed_total = reclaimed_total.saturating_add(reclaimed);
    }
    // Phase B: active sessions trim their own oldest complete turns, so a
    // busy workload reclaims its own archive instead of draining others.
    let active_cutoff =
        now_ms_i64().saturating_sub(CONVERSATION_DORMANT_AFTER_DAYS.saturating_mul(MILLIS_PER_DAY));
    let mut active: Vec<_> = sessions
        .iter()
        .filter(|session| {
            session.updated_at_ms >= active_cutoff && !running.contains(&session.session_id)
        })
        .collect();
    active.sort_by_key(|session| (session.updated_at_ms, session.session_id.clone()));
    for session in active {
        if used <= stable_bytes {
            break;
        }
        let excess = used.saturating_sub(stable_bytes);
        let reclaimed = store.prune_oldest_history_turns(&session.session_id, excess)?;
        used = used.saturating_sub(reclaimed);
        reclaimed_total = reclaimed_total.saturating_add(reclaimed);
    }
    Ok(reclaimed_total)
}

fn apply_conversation_stable_capacity_if_configured(
    state: &AppState,
    store: &SessionStore,
    max_bytes: Option<u64>,
) -> Result<(), String> {
    apply_conversation_rolling_eviction(state, store, max_bytes).map(|_| ())
}

pub(super) fn checkpoint_and_get_temporary_maintenance_trigger(
    state: &AppState,
    now: Instant,
) -> Result<bool, String> {
    let mut mem = state
        .mem
        .lock()
        .map_err(|_| "mem_state_poisoned".to_string())?;
    let accumulated = checkpoint_temporary_maintenance_runtime(&mut mem, now)?;
    Ok(accumulated >= TEMPORARY_MAINTENANCE_INTERVAL || temporary_maintenance_hint_exists(&mem))
}

pub(super) fn complete_temporary_maintenance(state: &AppState, now: Instant) -> Result<(), String> {
    let hint_path = {
        let mut mem = state
            .mem
            .lock()
            .map_err(|_| "mem_state_poisoned".to_string())?;
        if let Some(reason) = mem.unavailable.as_deref() {
            return Err(reason.to_string());
        }
        let completed = TemporaryMaintenanceRuntimeState {
            accumulated_runtime: Duration::ZERO,
            checkpoint_started_at: now,
        };
        // Persist first and only then update memory, so a failed tiny-state write
        // cannot accidentally suppress a still-due maintenance request.
        save_temporary_maintenance_runtime_state(&mem.layout.memory_dir(), &completed)?;
        mem.temporary_maintenance = completed;
        agent_core::api_audit_maintenance_hint_path(&mem.layout.api_audit_file())
    };
    match std::fs::remove_file(hint_path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err("temporary_maintenance_hint_clear_failed".to_string()),
    }
}

pub(super) fn record_idle_temporary_maintenance_failure(state: &AppState, error: &str) {
    let details = json!({ "error": error });
    state
        .runtime_log
        .record("idle_temporary_maintenance_failed", details.clone());
    state
        .lifecycle_diagnostics
        .checkpoint("idle_temporary_maintenance_failed", details);
}

/// One rolling pass under a single MEM epoch read guard: the ownership
/// check, the store and budget it reads, and the deletion it performs all
/// belong to the same generation. The budget and store are read from the live
/// state under that guard, never captured before it: a pass that waited out a
/// reset or switch must act on the workspace that is current now (or not at
/// all), never on the one it saw before.
pub(super) fn run_conversation_rolling_pass(state: &AppState) {
    #[cfg(test)]
    rolling_gate::pass_through();
    // The MEM switch barrier: a reset or switch holds the epoch write for its
    // whole section, so this pass cannot overlap it, and the lease check
    // refuses a directory this Host lost.
    let Ok(_switch) = state.mem_epoch.read() else {
        return;
    };
    if super::mem_ownership_refusal(state).is_err() {
        return;
    }
    let (store, max_bytes) = {
        let Ok(mem) = state.mem.lock() else {
            return;
        };
        (
            mem.session_store.clone(),
            mem.settings.conversation_capacity_bytes,
        )
    };
    let Some(max_bytes) = max_bytes else {
        return;
    };
    match apply_conversation_rolling_eviction(state, &store, Some(max_bytes)) {
        Ok(0) => {}
        // Routine rolling is hygiene, not an actionable anomaly: a
        // busy multi-agent workload reclaims bytes every tick, so a
        // per-tick summary line floods the terminal. Operators opt
        // back in via TIMEM_WEB_HISTORY_ROLLING_LOG=1; real
        // failures keep the dedicated warning below.
        Ok(reclaimed) => {
            if super::env_flag("TIMEM_WEB_HISTORY_ROLLING_LOG") {
                eprintln!(
                    "[timem_web_history_rolling] reclaimed_bytes={reclaimed} budget_bytes={max_bytes}"
                );
            }
        }
        Err(error) => {
            eprintln!("[timem_web_warning] conversation_rolling_eviction_failed error={error}")
        }
    }
}

/// Test-only deterministic hook: a rolling pass announces that it is about to
/// take the MEM epoch guard and waits until the test lets it through, so a
/// reset or switch can be pinned between the pass's start and its guard.
/// Production never arms it.
#[cfg(test)]
pub(crate) mod rolling_gate {
    use std::sync::{Condvar, Mutex};

    static ARMED: Mutex<bool> = Mutex::new(false);
    static ANNOUNCED: Mutex<bool> = Mutex::new(false);
    static ANNOUNCED_CV: Condvar = Condvar::new();
    static RELEASED: Mutex<bool> = Mutex::new(false);
    static RELEASED_CV: Condvar = Condvar::new();

    pub(crate) fn arm() {
        *ANNOUNCED.lock().unwrap() = false;
        *RELEASED.lock().unwrap() = false;
        *ARMED.lock().unwrap() = true;
    }

    pub(crate) fn wait_announced() {
        let mut announced = ANNOUNCED.lock().unwrap();
        while !*announced {
            announced = ANNOUNCED_CV.wait(announced).unwrap();
        }
    }

    pub(crate) fn release() {
        *RELEASED.lock().unwrap() = true;
        RELEASED_CV.notify_all();
    }

    pub(super) fn pass_through() {
        if !*ARMED.lock().unwrap() {
            return;
        }
        {
            let mut announced = ANNOUNCED.lock().unwrap();
            *announced = true;
            ANNOUNCED_CV.notify_all();
        }
        let mut released = RELEASED.lock().unwrap();
        while !*released {
            released = RELEASED_CV.wait(released).unwrap();
        }
        // Reset through the guards already held: locking RELEASED again
        // while holding it would deadlock the pass against itself.
        *released = false;
        drop(released);
        *ARMED.lock().unwrap() = false;
        *ANNOUNCED.lock().unwrap() = false;
    }
}

/// Periodic rolling eviction for conversation history. The idle maintenance
/// loop only runs while the whole instance is quiet, which a long-running
/// multi-agent workload never is, so history grew without bound and the mailbox
/// was the first writer to be refused. This loop is allowed to run while
/// sessions work because it only removes whole oldest turns.
pub(super) fn spawn_conversation_rolling_loop(state: AppState) {
    tokio::spawn(async move {
        loop {
            sleep(CONVERSATION_ROLLING_INTERVAL).await;
            let state_for_task = state.clone();
            let _ = tokio::task::spawn_blocking(move || {
                run_conversation_rolling_pass(&state_for_task);
            })
            .await;
        }
    });
}

/// Runs `task` on the Host's Tokio runtime when the caller is inside one,
/// and otherwise on a dedicated single-thread runtime of its own. The
/// startup caller is the restore thread, which is a plain thread outside the
/// runtime, so it must not depend on `tokio::spawn` finding a reactor.
pub(super) fn spawn_background_future(
    task: impl std::future::Future<Output = ()> + Send + 'static,
) {
    if let Ok(handle) = tokio::runtime::Handle::try_current() {
        handle.spawn(task);
        return;
    }
    let _ = std::thread::Builder::new()
        .name("timem-background-task".to_string())
        .spawn(move || {
            let runtime = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime,
                Err(error) => {
                    eprintln!("[timem_web_warning] background_task_runtime_failed error={error}");
                    return;
                }
            };
            runtime.block_on(task);
        });
}

pub(super) fn spawn_idle_temporary_maintenance_loop(state: AppState) {
    spawn_background_future(async move {
        loop {
            sleep(TEMPORARY_MAINTENANCE_CHECKPOINT_INTERVAL).await;
            let triggered =
                match checkpoint_and_get_temporary_maintenance_trigger(&state, Instant::now()) {
                    Ok(triggered) => triggered,
                    Err(error) => {
                        eprintln!(
                        "[timem_web_warning] temporary_maintenance_checkpoint_failed error={error}"
                    );
                        continue;
                    }
                };
            if !triggered {
                continue;
            }
            loop {
                match run_idle_temporary_maintenance(state.clone()).await {
                    Ok(TemporaryMaintenanceAttempt::Completed) => break,
                    Ok(TemporaryMaintenanceAttempt::Busy) => {
                        // Retry only the cheap live-work check. No checkpoint write and no
                        // full scan occurs while work is active.
                        sleep(TEMPORARY_MAINTENANCE_BUSY_RETRY_INTERVAL).await;
                    }
                    Err(error) => {
                        record_idle_temporary_maintenance_failure(&state, &error);
                        break;
                    }
                }
            }
        }
    });
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(super) struct MemTemporaryItem {
    pub(super) id: String,
    pub(super) path: String,
    pub(super) kind: String,
    pub(super) bytes: u64,
    pub(super) modified_at_ms: i64,
    pub(super) deletable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) delete_reason: Option<String>,
}
