//! One bounded, transactional store in each Session's existing directory.
//! Artifact bytes are immutable. Publication only opens read access: a second
//! explicit publish can produce a second stream event without copying bytes.
use crate::{
    diagram,
    session_store::{validate_session_id, SessionStore},
};
use ring::rand::{SecureRandom, SystemRandom};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use serde::Serialize;
use std::{fs, time::Duration};

const MAX_ITEMS: usize = 2048;
const MAX_BYTES: usize = 16 * 1024 * 1024;
const MISSING: &str = "artifact_not_found";

#[derive(Debug, Serialize)]
pub struct DiagramArtifact {
    pub id: String,
    pub format: String,
    pub source: String,
    pub published: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
}

pub(crate) fn reference(id: &str) -> String {
    format!("```timem-artifact\n{id}\n```")
}

fn db_error(error: rusqlite::Error) -> &'static str {
    match error.sqlite_error_code() {
        Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked) => {
            "artifact_store_busy"
        }
        _ => "artifact_store_failure",
    }
}

fn check_id(id: &str) -> Result<(), &'static str> {
    if !diagram::valid_id(id) {
        return Err("invalid_artifact_id");
    }
    Ok(())
}

fn load(
    db: &Connection,
    session: &str,
    id: &str,
    published_only: bool,
) -> Result<DiagramArtifact, &'static str> {
    let (format, source, published): (String, String, bool) = db.query_row(
        "SELECT format, source, published FROM diagrams WHERE session=?1 AND id=?2 AND (published=1 OR ?3=0)
         AND format IN ('svg','mermaid') AND length(CAST(source AS BLOB)) BETWEEN 1 AND 36000",
        params![session, id, published_only],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    ).optional().map_err(db_error)?.ok_or(MISSING)?;
    let (width, height) = match format.as_str() {
        "svg" => {
            let (w, h) = diagram::validate(&source).map_err(|_| "artifact_corrupt")?;
            (Some(w), Some(h))
        }
        "mermaid" if diagram::valid_mermaid_size(&source) => (None, None),
        _ => return Err("artifact_corrupt"),
    };
    Ok(DiagramArtifact {
        id: id.into(),
        format,
        source,
        published,
        width,
        height,
    })
}

impl SessionStore {
    fn artifact_db(&self, session: &str, flags: OpenFlags) -> Result<Connection, &'static str> {
        validate_session_id(session).map_err(|_| "invalid_session_id")?;
        let parent = self.sessions_dir();
        let dir = parent.join(session);
        // Do not create a Session (or bring a deleted Session back) from a tool call.
        for path in [&parent, &dir] {
            if !fs::symlink_metadata(path).is_ok_and(|m| m.is_dir()) {
                return Err("artifact_session_unavailable");
            }
        }
        // SQLITE_OPEN_NOFOLLOW rejects a database path with ANY symlinked path
        // component (SQLITE_CANTOPEN_SYMLINK, extended 1550), not only a symlink
        // in the final component. macOS reaches Session directories through
        // symlinked roots (`/var` -> `/private/var`, `/tmp` -> `/private/tmp`, or a
        // user-chosen symlinked MEM root), so resolve the directory first and keep
        // NOFOLLOW protecting the file component itself.
        let dir = fs::canonicalize(&dir).map_err(|_| "artifact_store_unavailable")?;
        let path = dir.join("artifacts.sqlite");
        match fs::symlink_metadata(&path) {
            Ok(m) if m.is_file() => (),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if !flags.contains(OpenFlags::SQLITE_OPEN_CREATE) {
                    return Err(MISSING);
                }
            }
            _ => return Err("artifact_store_unavailable"),
        }
        let db = Connection::open_with_flags(path, flags | OpenFlags::SQLITE_OPEN_NOFOLLOW)
            .map_err(db_error)?;
        db.busy_timeout(Duration::from_secs(1)).map_err(db_error)?;
        db.execute_batch("PRAGMA trusted_schema=OFF;")
            .map_err(db_error)?;
        Ok(db)
    }

    pub(crate) fn save_diagram(
        &self,
        session: &str,
        format: &str,
        source: &str,
    ) -> Result<String, &'static str> {
        let mut nonce = [0u8; 16];
        SystemRandom::new()
            .fill(&mut nonce)
            .map_err(|_| "artifact_id_unavailable")?;
        let id = format!("art_{:032x}", u128::from_be_bytes(nonce));
        let mut db = self.artifact_db(
            session,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE,
        )?;
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(db_error)?;
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS diagrams(
            id TEXT PRIMARY KEY, session TEXT NOT NULL, format TEXT NOT NULL,
            source TEXT NOT NULL, published INTEGER NOT NULL DEFAULT 0);",
        )
        .map_err(db_error)?;
        let (count, bytes): (usize, usize) = tx
            .query_row(
                "SELECT count(*), coalesce(sum(length(CAST(source AS BLOB))),0) FROM diagrams",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map_err(db_error)?;
        if count >= MAX_ITEMS || bytes.saturating_add(source.len()) > MAX_BYTES {
            return Err("artifact_store_full");
        }
        tx.execute(
            "INSERT INTO diagrams(id,session,format,source) VALUES (?1,?2,?3,?4)",
            params![id, session, format, source],
        )
        .map_err(db_error)?;
        tx.commit().map_err(db_error)?;
        Ok(id)
    }

    pub(crate) fn publish_diagram(&self, session: &str, id: &str) -> Result<String, &'static str> {
        check_id(id)?;
        let mut db = self.artifact_db(session, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(db_error)?;
        let image = load(&tx, session, id, false)?;
        tx.execute(
            "UPDATE diagrams SET published=1 WHERE session=?1 AND id=?2",
            params![session, id],
        )
        .map_err(db_error)?;
        tx.commit().map_err(db_error)?;
        Ok(image.format)
    }

    // Model reads are Session-scoped, including drafts; unlike a browser read,
    // this neither requires nor grants publication.
    pub(crate) fn read_artifact(
        &self,
        session: &str,
        id: &str,
    ) -> Result<DiagramArtifact, &'static str> {
        check_id(id)?;
        let db = self.artifact_db(session, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        load(&db, session, id, false)
    }

    pub fn published_diagram(
        &self,
        session: &str,
        id: &str,
    ) -> Result<DiagramArtifact, &'static str> {
        check_id(id)?;
        let db = self.artifact_db(session, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        load(&db, session, id, true)
    }
}
