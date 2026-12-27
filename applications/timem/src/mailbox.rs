//! Cross-instance session mailboxes.
//!
//! Every session owns exactly one mailbox whose name is globally unique on
//! this machine. Mail crosses timem process (and mem-directory) boundaries
//! through a shared user-level spool directory: a sender atomically drops a
//! JSON envelope into the recipient's directory, and the recipient's host
//! watcher injects the mail into the session's next model request (or starts
//! a fresh turn when idle). Plain filesystem semantics keep the mechanism
//! instance-agnostic; an inotify-backed watcher can replace the poll loop
//! later without changing the on-disk envelope format.

use serde::{Deserialize, Serialize};
use std::collections::hash_map::DefaultHasher;
use std::collections::BTreeSet;
use std::fs;
use std::hash::{Hash, Hasher};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// One mail envelope as it travels through the spool directory.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MailboxMail {
    pub id: String,
    pub from: String,
    pub to: String,
    pub msg: String,
    pub created_at_ms: u128,
    /// Max seconds the mail may wait unconsumed in the recipient's inbox
    /// before the recipient's runtime forces it into the next model request
    /// (the mail then counts as read); -1 waits indefinitely.
    #[serde(default = "default_queue_timeout", alias = "max_wait_secs")]
    pub queue_timeout_secs: i64,
    /// Sender-side deadline for the read receipt; -1 waits indefinitely.
    #[serde(default = "default_resp_timeout")]
    pub resp_timeout_secs: i64,
    /// "mail" (default) or "receipt" (delivery acknowledgement).
    #[serde(default = "default_mail_kind")]
    pub kind: String,
    /// For receipts: the id of the mail this receipt acknowledges.
    #[serde(default)]
    pub receipt_for: Option<String>,
    /// For receipts: `read` (legacy default), `timeout`, `discarded`, or
    /// `failed`. Keeping the status structured lets the sender apply
    /// idempotent ledger transitions instead of parsing display text.
    #[serde(default)]
    pub receipt_status: Option<String>,
    /// All recipients of a team/multi/reply mail (canonical ids, sender
    /// excluded). Empty for direct mail and for envelopes written before
    /// team mail existed, so older hosts keep parsing the same files.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recipients: Vec<String>,
    /// Legacy field, always `false` from this version on. It once marked a
    /// group mail delivered without waking the reader (`mention` policy);
    /// wake-up now follows the recipient list. Kept so envelopes written by
    /// older hosts still parse, and written `false` so they still load there.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub silent: bool,
}

fn default_queue_timeout() -> i64 {
    agent_core::host::MAILBOX_DEFAULT_QUEUE_TIMEOUT_SECS
}

fn default_resp_timeout() -> i64 {
    agent_core::host::MAILBOX_DEFAULT_RESP_TIMEOUT_SECS
}

fn default_mail_kind() -> String {
    "mail".to_string()
}

/// User-level spool root shared by every timem instance of this user: mail
/// crosses instance boundaries through the shared filesystem, not through
/// in-process channels.
pub fn mailbox_spool_root() -> PathBuf {
    if let Ok(home) = std::env::var("HOME") {
        if !home.trim().is_empty() {
            return Path::new(&home).join(".timem").join("mailboxes");
        }
    }
    std::env::temp_dir().join("timem-mailboxes")
}

pub fn mailbox_spool_dir(spool_root: &Path, mailbox_name: &str) -> PathBuf {
    spool_root.join(sanitize_mailbox_component(mailbox_name))
}

fn sanitize_mailbox_component(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// The bare id of a mailbox address: 6 lowercase base36 characters. For
/// sessions it equals the compact session id, so one id addresses the
/// session/agent and all of its mailbox resources.
pub fn is_compact_mailbox_id(id: &str) -> bool {
    id.len() == 6
        && id
            .chars()
            .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit())
}

/// Strips the canonical address prefix (`id_`) and returns the bare id.
/// Anything else passes through unchanged so acquired names are never
/// corrupted. Legacy `mb-` addresses are not an accepted input form: they
/// exist only until the one-time startup migration renames them, so a
/// literal `mb-...` input resolves to nothing instead of an old address.
pub fn normalize_mailbox_id(name: &str) -> String {
    name.strip_prefix("id_").unwrap_or(name).to_string()
}

/// Canonical user-facing mailbox address: `id_{bare}` for compact ids. Other
/// inputs are returned unchanged; callers keep working with whatever shape
/// they already own instead of minting a second address.
pub fn canonical_mailbox_id(name: &str) -> String {
    let bare = normalize_mailbox_id(name);
    if is_compact_mailbox_id(&bare) {
        format!("id_{bare}")
    } else {
        name.to_string()
    }
}

/// Startup migration: legacy `mb-{compact}` spool directories are renamed to
/// their canonical `id_{compact}` location. A target that already exists is
/// kept untouched so both directories survive instead of overwriting mail.
/// Returns the number of directories migrated.
pub fn migrate_prefixed_mailbox_dirs(spool_root: &Path) -> usize {
    let Ok(entries) = std::fs::read_dir(spool_root) else {
        return 0;
    };
    let mut migrated = 0;
    for entry in entries.flatten() {
        let file_name = entry.file_name();
        let Some(name) = file_name.to_str() else {
            continue;
        };
        let Some(bare) = name.strip_prefix("mb-") else {
            continue;
        };
        if !is_compact_mailbox_id(bare) {
            continue;
        }
        let target = mailbox_spool_dir(spool_root, &format!("id_{bare}"));
        if target.exists() {
            continue;
        }
        if std::fs::rename(entry.path(), &target).is_ok() {
            migrated += 1;
        }
    }
    migrated
}

/// One-time startup sweep: every legacy `mb-...` spool directory that no
/// stored session claims moves to its `id_...` canonical location without
/// waiting for the first UI connect. Directories whose name appears in
/// `claimed` (the stored mailbox.json addresses) are left for the identity
/// migration, which must keep its own rewrite order. A target that already
/// exists is kept untouched so both directories survive. Returns the number
/// of directories migrated.
pub fn migrate_unclaimed_mailbox_dirs(spool_root: &Path, claimed: &BTreeSet<String>) -> usize {
    let Ok(entries) = std::fs::read_dir(spool_root) else {
        return 0;
    };
    let mut migrated = 0;
    for entry in entries.flatten() {
        let file_name = entry.file_name();
        let Some(name) = file_name.to_str() else {
            continue;
        };
        let Some(legacy) = name.strip_prefix("mb-") else {
            continue;
        };
        if legacy.is_empty() || claimed.contains(name) {
            continue;
        }
        let target = mailbox_spool_dir(spool_root, &format!("id_{legacy}"));
        if target.exists() {
            continue;
        }
        if std::fs::rename(entry.path(), &target).is_ok() {
            migrated += 1;
        }
    }
    migrated
}

/// Machine-locally unique, short and typeable: `id_xxxxxx` (6 lowercase
/// base36 characters, 36^6 = 2,176,782,336 combinations). The scheduler
/// additionally retries when a generated name is already taken on this
/// machine, so collisions are practically impossible while the address stays
/// easy to read, say out loud and type.
pub fn generate_mailbox_name() -> String {
    const ALPHABET: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let mix = nanos ^ (std::process::id() as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    let mut value = mix ^ (mix >> 32);
    let mut suffix = [0u8; 6];
    for slot in suffix.iter_mut() {
        *slot = ALPHABET[(value % ALPHABET.len() as u64) as usize];
        value /= ALPHABET.len() as u64;
    }
    format!("id_{}", std::str::from_utf8(&suffix).unwrap_or("000000"))
}

/// Short mail id: `mail_` + 6 base36 chars hashed from (body, created_at_ms,
/// recipient mailbox, per-draw secure randomness). Every draw mixes fresh
/// entropy, so two instances hashing the same content for the same recipient
/// in the same millisecond still get different ids; senders additionally
/// retry on a spool or ledger collision, keeping ids practically unique
/// across instances while short and typeable.
pub fn generate_mail_id(msg: &str, created_at_ms: u128, mailbox_id: &str) -> String {
    const ALPHABET: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut hasher = DefaultHasher::new();
    msg.hash(&mut hasher);
    created_at_ms.hash(&mut hasher);
    mailbox_id.hash(&mut hasher);
    // Per-draw secure randomness: even identical (content, time, mailbox)
    // inputs on different instances produce different ids.
    let mut random = [0u8; 8];
    if agent_core::os::fill_secure_random(&mut random).is_err() {
        // Entropy fallback: nanos mixed with the process id.
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0);
        random =
            (nanos ^ (std::process::id() as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)).to_le_bytes();
    }
    hasher.write(&random);
    let mut value = hasher.finish();
    let mut suffix = [0u8; 6];
    for slot in suffix.iter_mut() {
        *slot = ALPHABET[(value % ALPHABET.len() as u64) as usize];
        value /= ALPHABET.len() as u64;
    }
    format!("mail_{}", std::str::from_utf8(&suffix).unwrap_or("000000"))
}

/// Full spool envelope path for one mail id in one mailbox directory.
pub fn mail_envelope_path(spool_root: &Path, mailbox_name: &str, id: &str) -> PathBuf {
    mailbox_spool_dir(spool_root, mailbox_name).join(format!("mail_{id}.json"))
}

/// True when the recipient's spool already holds an envelope with this id.
pub fn spool_contains_mail(spool_root: &Path, mailbox_name: &str, id: &str) -> bool {
    mail_envelope_path(spool_root, mailbox_name, id).exists()
}

/// Picks a mailbox name whose spool directory is not taken yet, retrying a
/// bounded number of times before falling back to one more draw.
pub fn acquire_mailbox_name(spool_root: &Path) -> String {
    acquire_mailbox_name_with(spool_root, generate_mailbox_name)
}

fn acquire_mailbox_name_with(spool_root: &Path, mut generate: impl FnMut() -> String) -> String {
    for _ in 0..8 {
        let name = generate();
        if !mailbox_exists(spool_root, &name) {
            return name;
        }
    }
    generate()
}

pub fn mailbox_exists(spool_root: &Path, mailbox_name: &str) -> bool {
    mailbox_spool_dir(spool_root, mailbox_name).is_dir()
}

const MAX_ENVELOPE_BYTES: u64 = 1024 * 1024;
static NEXT_SPOOL_STAGE: AtomicU64 = AtomicU64::new(0);

fn valid_component(value: &str) -> bool {
    !value.is_empty() && value.len() <= 128 && value == sanitize_mailbox_component(value)
}

fn read_envelope(path: &Path) -> io::Result<MailboxMail> {
    if !fs::symlink_metadata(path)?.is_file() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(MAX_ENVELOPE_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_ENVELOPE_BYTES {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mail: MailboxMail = serde_json::from_slice(&bytes)?;
    if !valid_component(&mail.id)
        || !valid_component(&mail.to)
        || !valid_component(&mail.from)
        || !matches!(mail.kind.as_str(), "mail" | "receipt")
    {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(mail)
}

/// Publish only a complete envelope and never replace an occupied letter ID.
pub fn write_mail(spool_root: &Path, mail: &MailboxMail) -> Result<(), String> {
    if !valid_component(&mail.id) || !valid_component(&mail.to) || !valid_component(&mail.from) {
        return Err("mailbox_invalid_envelope_identity".into());
    }
    let dir = mailbox_spool_dir(spool_root, &mail.to);
    fs::create_dir_all(&dir).map_err(|_| "mailbox_spool_create_failed")?;
    let bytes = serde_json::to_vec(mail).map_err(|_| "mailbox_mail_serialize_failed")?;
    if bytes.len() as u64 > MAX_ENVELOPE_BYTES {
        return Err("mailbox_envelope_capacity".into());
    }
    let seq = NEXT_SPOOL_STAGE.fetch_add(1, Ordering::Relaxed);
    let temporary = dir.join(format!(
        ".mail-stage-{}-{}-{seq}",
        std::process::id(),
        generate_mail_id("stage", mail.created_at_ms, &mail.to)
    ));
    let final_path = mail_envelope_path(spool_root, &mail.to, &mail.id);
    let mut options = fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(&temporary)
        .map_err(|_| "mailbox_mail_write_failed")?;
    let written = file.write_all(&bytes).and_then(|_| file.sync_all());
    drop(file);
    let published = match written.and_then(|()| fs::hard_link(&temporary, &final_path)) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            if read_envelope(&final_path).is_ok_and(|existing| existing == *mail) {
                Ok(())
            } else {
                Err("mailbox_envelope_id_conflict")
            }
        }
        Err(_) => Err("mailbox_mail_write_failed"),
    };
    if let Err(error) = fs::remove_file(temporary) {
        eprintln!(
            "[timem_web_warning] mailbox_stage_cleanup_failed kind={:?}",
            error.kind()
        );
    }
    published?;
    #[cfg(unix)]
    fs::File::open(&dir)
        .and_then(|dir| dir.sync_all())
        .map_err(|_| "mailbox_spool_sync_failed")?;
    Ok(())
}

/// Startup identity migration edits an existing envelope after moving its
/// mailbox directory. Ordinary cross-instance senders never use this path.
pub(crate) fn rewrite_migrated_envelope(path: &Path, mail: &MailboxMail) -> Result<(), String> {
    let bytes = serde_json::to_vec(mail).map_err(|_| "mailbox_mail_serialize_failed")?;
    agent_core::atomic_write_file(path, &bytes).map_err(|_| "mailbox_mail_migrate_failed".into())
}

/// Reads every complete envelope currently sitting in one mailbox directory.
/// Corrupt or partial files are skipped so one bad drop cannot block a queue.
pub fn scan_mails(spool_dir: &Path) -> Vec<(PathBuf, MailboxMail)> {
    let Ok(entries) = fs::read_dir(spool_dir) else {
        return Vec::new();
    };
    let mut mails = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if !name.starts_with("mail_") || !name.ends_with(".json") {
            continue;
        }
        if let Ok(mail) = read_envelope(&path) {
            mails.push((path, mail));
        }
    }
    mails.sort_by(|left, right| {
        left.1
            .created_at_ms
            .cmp(&right.1.created_at_ms)
            .then_with(|| left.1.id.cmp(&right.1.id))
    });
    mails
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(label: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("timem_mailbox_test_{label}_{nanos}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn sample(id: &str, to: &str) -> MailboxMail {
        MailboxMail {
            id: id.to_string(),
            from: "mb-sender".to_string(),
            to: to.to_string(),
            msg: "hello".to_string(),
            created_at_ms: 1,
            queue_timeout_secs: 300,
            resp_timeout_secs: -1,
            kind: "mail".to_string(),
            receipt_for: None,
            receipt_status: None,
            recipients: Vec::new(),
            silent: false,
        }
    }

    #[test]
    fn mail_ids_are_short_base36_and_distinct_per_draw() {
        let id = generate_mail_id("hello", 1_700_000_000_000, "mb-target");
        assert!(id.starts_with("mail_"));
        assert_eq!(id.len(), 11, "mail_ plus 6 base36 chars keeps it typeable");
        assert!(
            id[5..]
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()),
            "{id}"
        );
        // Every draw mixes fresh randomness, so even the same
        // (content, time, mailbox) on another instance yields a new id.
        let redraw = generate_mail_id("hello", 1_700_000_000_000, "mb-target");
        assert_ne!(redraw, id);
        assert_ne!(
            generate_mail_id("hello", 1_700_000_000_001, "mb-target"),
            id
        );
        assert_ne!(generate_mail_id("hello", 1_700_000_000_000, "mb-other"), id);
        assert_ne!(
            generate_mail_id("hellp", 1_700_000_000_000, "mb-target"),
            id
        );
    }

    #[test]
    fn spool_collision_check_reports_existing_envelope_ids() {
        let root = temp_root("idcollide");
        write_mail(&root, &sample("a1", "mb-target")).unwrap();
        assert!(spool_contains_mail(&root, "mb-target", "a1"));
        assert!(!spool_contains_mail(&root, "mb-target", "a2"));
        // Spool directories are per-recipient: the same id in another
        // mailbox is a different envelope and never collides on disk.
        assert!(!spool_contains_mail(&root, "mb-other", "a1"));
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn concurrent_spool_writers_never_replace_a_different_envelope() {
        let root = temp_root("concurrent_publish");
        let mut other = sample("same-id", "mb-target");
        other.msg = "different body".into();
        let mail = sample("same-id", "mb-target");
        let barrier = std::sync::Barrier::new(2);
        let publish = |mail: &MailboxMail| {
            barrier.wait();
            write_mail(&root, mail)
        };
        let (first, second) = std::thread::scope(|scope| {
            let first = scope.spawn(|| publish(&mail));
            let second = scope.spawn(|| publish(&other));
            (first.join().unwrap(), second.join().unwrap())
        });
        let winner = match (first, second) {
            (Ok(()), Err(error)) if error == "mailbox_envelope_id_conflict" => mail,
            (Err(error), Ok(())) if error == "mailbox_envelope_id_conflict" => other,
            results => panic!("expected one winner and one conflict: {results:?}"),
        };
        write_mail(&root, &winner).unwrap();
        let inbox = mailbox_spool_dir(&root, "mb-target");
        let envelopes = scan_mails(&inbox);
        assert_eq!(envelopes.len(), 1);
        assert_eq!(envelopes[0].1, winner);
        assert_eq!(fs::read_dir(inbox).unwrap().count(), 1);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn spool_ignores_invalid_identity_and_oversized_envelopes() {
        let root = temp_root("invalid_envelopes");
        let inbox = mailbox_spool_dir(&root, "mb-target");
        fs::create_dir_all(&inbox).unwrap();
        let invalid = sample("../bad", "mb-target");
        assert_eq!(
            write_mail(&root, &invalid).unwrap_err(),
            "mailbox_invalid_envelope_identity"
        );
        fs::write(
            inbox.join("mail_invalid.json"),
            serde_json::to_vec(&invalid).unwrap(),
        )
        .unwrap();
        let mut oversized = sample("oversized", "mb-target");
        oversized.msg = "x".repeat(MAX_ENVELOPE_BYTES as usize);
        assert_eq!(
            write_mail(&root, &oversized).unwrap_err(),
            "mailbox_envelope_capacity"
        );
        fs::write(
            inbox.join("mail_oversized.json"),
            serde_json::to_vec(&oversized).unwrap(),
        )
        .unwrap();
        let good = sample("good", "mb-target");
        write_mail(&root, &good).unwrap();
        let envelopes = scan_mails(&inbox);
        assert_eq!(envelopes.len(), 1);
        assert_eq!(envelopes[0].1, good);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn mail_round_trips_through_the_spool() {
        let root = temp_root("roundtrip");
        write_mail(&root, &sample("a1", "mb-target")).unwrap();
        let mails = scan_mails(&mailbox_spool_dir(&root, "mb-target"));
        assert_eq!(mails.len(), 1);
        assert_eq!(mails[0].1.id, "a1");
        assert_eq!(mails[0].1.msg, "hello");
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn scan_skips_corrupt_envelopes_and_foreign_files() {
        let root = temp_root("corrupt");
        let dir = mailbox_spool_dir(&root, "mb-target");
        fs::create_dir_all(&dir).unwrap();
        write_mail(&root, &sample("a1", "mb-target")).unwrap();
        fs::write(dir.join("mail_bad.json"), b"{not json").unwrap();
        fs::write(dir.join("notes.txt"), b"ignored").unwrap();
        let mails = scan_mails(&dir);
        assert_eq!(mails.len(), 1);
        assert_eq!(mails[0].1.id, "a1");
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn generated_names_are_short_prefixed_and_unique() {
        let first = generate_mailbox_name();
        assert!(first.starts_with("id_"));
        assert_eq!(first.len(), 9, "id_ plus 6 base36 chars keeps it typeable");
        assert_eq!(first, canonical_mailbox_id(&first));
        assert!(
            first[3..]
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()),
            "{first}"
        );
        let mut duplicate = false;
        for _ in 0..64 {
            duplicate |= generate_mailbox_name() == first;
        }
        assert!(!duplicate);
    }

    #[test]
    fn acquire_retries_taken_names_and_falls_back_gracefully() {
        let root = temp_root("acquire");
        std::fs::create_dir_all(mailbox_spool_dir(&root, "mb-taken")).unwrap();
        let mut calls = 0u32;
        let picked = acquire_mailbox_name_with(&root, || {
            calls += 1;
            if calls == 1 {
                "mb-taken".to_string()
            } else {
                "mb-free".to_string()
            }
        });
        assert_eq!(picked, "mb-free", "a taken name must be retried");
        assert_eq!(calls, 2);

        // Every draw taken: the last resort still returns a usable name.
        let picked = acquire_mailbox_name_with(&root, || "mb-taken".to_string());
        assert_eq!(picked, "mb-taken");
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn mailbox_ids_normalize_and_canonicalize_compatibly() {
        // The canonical prefix is the only normalized one.
        assert_eq!(normalize_mailbox_id("id_6lal8v"), "6lal8v");
        assert_eq!(normalize_mailbox_id("6lal8v"), "6lal8v");
        // Legacy mb- addresses are not an input form: they pass through
        // verbatim and resolve to nothing after the one-time migration.
        assert_eq!(normalize_mailbox_id("mb-6lal8v"), "mb-6lal8v");
        // Unknown shapes pass through so acquired names stay intact.
        assert_eq!(normalize_mailbox_id("team-inbox"), "team-inbox");
        assert_eq!(normalize_mailbox_id("weird name"), "weird name");
        // Only compact ids mint a canonical address; others are preserved.
        assert_eq!(canonical_mailbox_id("6lal8v"), "id_6lal8v");
        assert_eq!(canonical_mailbox_id("id_6lal8v"), "id_6lal8v");
        assert_eq!(canonical_mailbox_id("mb-6lal8v"), "mb-6lal8v");
        assert_eq!(canonical_mailbox_id("team-inbox"), "team-inbox");
        assert_eq!(canonical_mailbox_id(""), "");
        assert!(is_compact_mailbox_id("6lal8v"));
        assert!(!is_compact_mailbox_id("6lal8V"));
        assert!(!is_compact_mailbox_id("6lal8"));
    }

    #[test]
    fn startup_migration_renames_legacy_spool_dirs_without_overwrites() {
        let root = temp_root("migratedirs");
        // Legacy compact dirs migrate to their canonical location.
        let legacy = mailbox_spool_dir(&root, "mb-abc123");
        fs::create_dir_all(&legacy).unwrap();
        // A foreign mb- name that is not a compact id stays untouched.
        let foreign = mailbox_spool_dir(&root, "mb-team-inbox");
        fs::create_dir_all(&foreign).unwrap();
        // A canonical dir already in place blocks the rename: both survive.
        let claimed = mailbox_spool_dir(&root, "id_dead00");
        fs::create_dir_all(&claimed).unwrap();
        let legacy_claimed = mailbox_spool_dir(&root, "mb-dead00");
        fs::create_dir_all(&legacy_claimed).unwrap();

        let migrated = migrate_prefixed_mailbox_dirs(&root);
        assert_eq!(migrated, 1, "only the unclaimed compact dir moves");
        assert!(mailbox_spool_dir(&root, "id_abc123").is_dir());
        assert!(!legacy.is_dir());
        assert!(foreign.is_dir(), "non-compact mb- names stay");
        assert!(mailbox_spool_dir(&root, "id_dead00").is_dir());
        assert!(legacy_claimed.is_dir(), "claimed target keeps both dirs");

        // Idempotent: nothing left to migrate.
        assert_eq!(migrate_prefixed_mailbox_dirs(&root), 0);
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn startup_sweep_moves_only_unclaimed_legacy_dirs() {
        let root = temp_root("sweepunclaimed");
        let mut claimed = BTreeSet::new();
        claimed.insert("mb-lived".to_string());
        // A claimed directory stays for the identity migration to rename.
        fs::create_dir_all(mailbox_spool_dir(&root, "mb-lived")).unwrap();
        // Unclaimed compact and non-compact legacy dirs both move to id_.
        fs::create_dir_all(mailbox_spool_dir(&root, "mb-orphan1")).unwrap();
        fs::create_dir_all(mailbox_spool_dir(&root, "mb-3ec13409ab245091")).unwrap();
        // A canonical target already in place blocks the rename: both survive.
        fs::create_dir_all(mailbox_spool_dir(&root, "id_orphan2")).unwrap();
        fs::create_dir_all(mailbox_spool_dir(&root, "mb-orphan2")).unwrap();

        let migrated = migrate_unclaimed_mailbox_dirs(&root, &claimed);
        assert_eq!(migrated, 2, "claimed and blocked targets stay");
        assert!(mailbox_spool_dir(&root, "mb-lived").is_dir());
        assert!(mailbox_spool_dir(&root, "id_orphan1").is_dir());
        assert!(mailbox_spool_dir(&root, "id_3ec13409ab245091").is_dir());
        assert!(mailbox_spool_dir(&root, "id_orphan2").is_dir());
        assert!(mailbox_spool_dir(&root, "mb-orphan2").is_dir());

        // Idempotent: nothing left to migrate.
        assert_eq!(migrate_unclaimed_mailbox_dirs(&root, &claimed), 0);
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn receipt_kind_round_trips_and_legacy_envelopes_default_to_mail() {
        let root = temp_root("receipt");
        let mut receipt = sample("a1", "mb-target");
        receipt.kind = "receipt".to_string();
        receipt.receipt_for = Some("a0".to_string());
        receipt.receipt_status = Some("read".to_string());
        write_mail(&root, &receipt).unwrap();
        let mails = scan_mails(&mailbox_spool_dir(&root, "mb-target"));
        assert_eq!(mails.len(), 1);
        assert_eq!(mails[0].1.kind, "receipt");
        assert_eq!(mails[0].1.receipt_for.as_deref(), Some("a0"));
        assert_eq!(mails[0].1.receipt_status.as_deref(), Some("read"));

        // Envelopes written before the kind field existed keep mail semantics.
        let legacy_dir = mailbox_spool_dir(&root, "mb-legacy");
        fs::create_dir_all(&legacy_dir).unwrap();
        fs::write(
            legacy_dir.join("mail_legacy.json"),
            br#"{"id":"l1","from":"mb-s","to":"mb-legacy","msg":"hi","created_at_ms":1,"max_wait_secs":-1}"#,
        )
        .unwrap();
        let mails = scan_mails(&legacy_dir);
        assert_eq!(mails.len(), 1);
        assert_eq!(mails[0].1.kind, "mail");
        assert_eq!(mails[0].1.receipt_for, None);
        assert_eq!(mails[0].1.receipt_status, None);
        // Legacy envelopes carry only max_wait_secs: it maps to the queue
        // timeout, while the sender-side read deadline takes the default.
        assert_eq!(mails[0].1.queue_timeout_secs, -1);
        assert_eq!(
            mails[0].1.resp_timeout_secs,
            agent_core::host::MAILBOX_DEFAULT_RESP_TIMEOUT_SECS
        );
        fs::remove_dir_all(&root).ok();
    }
}
