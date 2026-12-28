use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct WebInstanceInfo {
    pub pid: u32,
    #[serde(default)]
    pub launch_parent_pid: Option<u32>,
    pub port: Option<u16>,
    pub token: Option<String>,
    pub browser_url: Option<String>,
    pub public_access: bool,
    pub started_at_ms: u128,
}

impl WebInstanceInfo {
    pub fn starting() -> Self {
        Self {
            pid: std::process::id(),
            launch_parent_pid: crate::os::current_launch_parent_pid(),
            port: None,
            token: None,
            browser_url: None,
            public_access: false,
            started_at_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis(),
        }
    }
}

#[derive(Debug)]
pub(crate) struct WebInstanceLease {
    /// `None` once the lease was released on purpose (the Host lost the
    /// directory to another process and must not keep writing into it).
    file: Option<File>,
    #[cfg(test)]
    path: PathBuf,
    info: WebInstanceInfo,
}

/// Test-only: makes the next publish fail after the lock is held, as a full
/// disk would; the lease is then dropped by the caller's `?`, which
/// releases the lock.
#[cfg(test)]
pub(crate) static FAIL_NEXT_PUBLISH: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Test-only: makes the next permission tightening of a held lease fail, as a
/// filesystem that refuses the mode change would. The failure happens after
/// the OS lock is held (asserted at that moment) and the dropped handle
/// releases the lock again.
#[cfg(test)]
pub(crate) static FAIL_NEXT_LEASE_PERMISSIONS: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Why a lease could not be taken, with the stage it failed at: the caller
/// classifies by this value, never by an error text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LeaseAcquireFailure {
    /// Another process holds the path's OS lease; nothing was taken here.
    Contended,
    /// Failed before the OS lock was held (the lease file could not be opened
    /// or locked): whether that path belongs to someone else is unproven.
    BeforeLock(String),
    /// The OS lock WAS held, then the held lease failed to initialise
    /// (permissions, or the first publication). The failed handle was
    /// dropped, which released the lock again.
    AfterLock(String),
}

impl LeaseAcquireFailure {
    /// The code this failure is reported as to plain callers (startup,
    /// handoff): `web_instance_in_use` for contention, the step's own message
    /// otherwise.
    pub(crate) fn message(&self) -> String {
        match self {
            Self::Contended => "web_instance_in_use".to_string(),
            Self::BeforeLock(message) | Self::AfterLock(message) => message.clone(),
        }
    }
}

/// Tightens the permissions of a lease file whose OS lock this process just
/// took. The platform call is a separate step from `open_diagnostic_file_lease`
/// on purpose: a failure here is a failure of the held lease, never "the lease
/// was not obtained". The file handle is dropped by the caller, which releases
/// the lock again.
fn tighten_held_lease(lock_path: &Path, file: &File) -> Result<(), String> {
    #[cfg(test)]
    if FAIL_NEXT_LEASE_PERMISSIONS.swap(false, std::sync::atomic::Ordering::SeqCst) {
        // The OS lock must really be held at this moment: a second lease
        // attempt on the same path from this process cannot take it.
        let probe = agent_core::os::open_diagnostic_file_lease(lock_path);
        assert!(
            matches!(&probe, Err(error) if error.kind() == std::io::ErrorKind::WouldBlock),
            "the injected lease-permission failure must happen while the OS lock is held"
        );
        return Err("lease_permission_test_injected".to_string());
    }
    let _ = lock_path;
    agent_core::os::tighten_lease_permissions(file).map_err(|error| error.to_string())
}

impl WebInstanceLease {
    pub fn acquire(instance_path: &Path) -> Result<Self, String> {
        Self::acquire_with(instance_path, || {}).map_err(|failure| failure.message())
    }

    /// `acquire`, telling the caller the moment the OS lock is held and
    /// returning the failure's stage (`LeaseAcquireFailure`): a caller whose
    /// rollback decision depends on "is the lease held" reads it from there,
    /// never from an error text. A failure after the lock drops the
    /// half-built lease here, which releases the lock again.
    pub fn acquire_with(
        instance_path: &Path,
        on_lock_held: impl FnOnce(),
    ) -> Result<Self, LeaseAcquireFailure> {
        let lock_path = instance_path.to_path_buf();
        let file = agent_core::os::open_diagnostic_file_lease(&lock_path).map_err(|error| {
            if error.kind() == std::io::ErrorKind::WouldBlock {
                LeaseAcquireFailure::Contended
            } else {
                LeaseAcquireFailure::BeforeLock(format!("web_instance_lock_open_failed:{error}"))
            }
        })?;
        // The OS lock is held from here on. The caller's phase advances before
        // the steps below, so a failure there is a held lease that failed to
        // initialise, not a lease that was never taken.
        on_lock_held();
        if let Err(error) = tighten_held_lease(&lock_path, &file) {
            return Err(LeaseAcquireFailure::AfterLock(format!(
                "web_instance_lock_init_failed:{error}"
            )));
        }

        let info = WebInstanceInfo::starting();
        let mut instance_lock = Self {
            file: Some(file),
            #[cfg(test)]
            path: lock_path,
            info: info.clone(),
        };
        instance_lock
            .publish(&info)
            .map_err(LeaseAcquireFailure::AfterLock)?;
        Ok(instance_lock)
    }

    pub fn read_info(path: impl AsRef<Path>) -> Option<WebInstanceInfo> {
        let raw = std::fs::read(path).ok()?;
        serde_json::from_slice(&raw).ok()
    }

    pub fn publish(&mut self, info: &WebInstanceInfo) -> Result<(), String> {
        let encoded = serde_json::to_vec(info)
            .map_err(|error| format!("web_instance_serialize_failed:{error}"))?;
        #[cfg(test)]
        if FAIL_NEXT_PUBLISH.swap(false, std::sync::atomic::Ordering::SeqCst) {
            return Err("web_instance_write_failed:test_injected".to_string());
        }
        let Some(file) = self.file.as_mut() else {
            return Err("web_instance_lease_released".to_string());
        };
        file.set_len(0)
            .and_then(|_| file.seek(SeekFrom::Start(0)).map(|_| ()))
            .and_then(|_| file.write_all(&encoded))
            .and_then(|_| file.sync_data())
            .map_err(|error| format!("web_instance_write_failed:{error}"))?;
        self.info = info.clone();
        Ok(())
    }

    pub fn info(&self) -> &WebInstanceInfo {
        &self.info
    }

    /// Lets go of the OS lock on purpose and refuses every later publish.
    /// For a Host that lost its directory to another process: it must stop
    /// owning the path before it stops serving it. The registration file
    /// is left alone; its own `Drop` removes it if still owned.
    pub fn release_lock(&mut self) {
        self.file = None;
    }

    /// Whether this process still holds the OS lock on the directory's
    /// registration file. `false` once the lease was released on purpose: a
    /// writer must then treat the directory as not its own (fail closed).
    pub fn lock_held(&self) -> bool {
        self.file.is_some()
    }

    #[cfg(test)]
    pub fn path(&self) -> &Path {
        &self.path
    }
}

#[derive(Debug)]
pub(crate) struct WebInstanceRegistration {
    path: PathBuf,
    record: agent_core::WebInstanceRegistryRecord,
}

impl WebInstanceRegistration {
    pub fn publish(
        registry_dir: &Path,
        memory_dir: &Path,
        info: &WebInstanceInfo,
    ) -> Result<Self, String> {
        agent_core::create_memory_dir(registry_dir)?;
        let registration_id = format!("{}-{}", info.pid, info.started_at_ms);
        let path = registry_dir.join(format!("{registration_id}.json"));
        let record = agent_core::WebInstanceRegistryRecord {
            registration_id,
            memory_dir: memory_dir.to_path_buf(),
            pid: info.pid,
            started_at_ms: info.started_at_ms,
        };
        write_registration(&path, &record)?;
        Ok(Self { path, record })
    }

    pub fn update_memory_dir(&mut self, memory_dir: &Path) -> Result<(), String> {
        let mut next = self.record.clone();
        next.memory_dir = memory_dir.to_path_buf();
        write_registration(&self.path, &next)?;
        self.record = next;
        Ok(())
    }

    fn remove_if_owned(&self) -> Result<(), String> {
        let current = match std::fs::read(&self.path) {
            Ok(raw) => serde_json::from_slice::<agent_core::WebInstanceRegistryRecord>(&raw).ok(),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(format!("web_instance_registry_read_failed:{error}")),
        };
        if current.as_ref() != Some(&self.record) {
            return Ok(());
        }
        match std::fs::remove_file(&self.path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(format!("web_instance_registry_remove_failed:{error}")),
        }
    }

    #[cfg(test)]
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for WebInstanceRegistration {
    fn drop(&mut self) {
        let _ = self.remove_if_owned();
    }
}

fn write_registration(
    path: &Path,
    record: &agent_core::WebInstanceRegistryRecord,
) -> Result<(), String> {
    let payload = serde_json::to_vec(record)
        .map_err(|error| format!("web_instance_registry_serialize_failed:{error}"))?;
    agent_core::atomic_write_file(path, &payload)
        .map_err(|error| format!("web_instance_registry_write_failed:{error}"))
}
