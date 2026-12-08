//! Audit log (docs/PLAN.md, "Audit log"; AGENTS.md rule 8).
//!
//! One SQLite row per question: when, a keyed hash of the session and of the visitor's
//! address, the redacted question and answer, what happened, latency and token counts.
//! - Text is redacted (`redact::redact`) before it is written.
//! - Addresses are stored only as HMAC hashes. The hashing key is derived per calendar
//!   month (UTC) from a master key in a 0600 file, so it rotates on its own and hashes
//!   from different months can't be linked.
//! - Rows older than `retention_days` (at most 30) are deleted; `secure_delete` makes
//!   SQLite overwrite them on disk.
//! - The database file is created mode 0600, and the API refuses to start if anyone but
//!   its owner can read it.
//!
//! Writes go to one background thread through a bounded queue, so a slow disk never
//! holds up an answer. If the queue is full a record is dropped and a warning logged.

pub mod redact;

use std::fs::{DirBuilder, OpenOptions};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};

use rusqlite::{Connection, params};
use tokio::sync::oneshot;
use tokio::time::Instant;
use tracing::{info, warn};

use crate::client::ClientKey;
use crate::secrets::Secret;
use crate::util::{hmac_parts, to_hex, unix_now};

const QUEUE: usize = 1024;
/// Hex characters kept from each hash (128 bits).
const HASH_HEX: usize = 32;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS chats (
    id            INTEGER PRIMARY KEY,
    ts            INTEGER NOT NULL,  -- Unix seconds, UTC
    session       TEXT NOT NULL,     -- keyed hash of the session id
    client        TEXT NOT NULL,     -- keyed hash of the IPv4 address or IPv6 /64
    question      TEXT NOT NULL,     -- redacted
    answer        TEXT NOT NULL,     -- redacted
    outcome       TEXT NOT NULL,
    refused       INTEGER NOT NULL,
    guard_hit     INTEGER NOT NULL,
    canary        INTEGER NOT NULL,
    latency_ms    INTEGER NOT NULL,
    prompt_tokens INTEGER,
    output_tokens INTEGER
);
CREATE INDEX IF NOT EXISTS chats_ts ON chats (ts);
";

#[derive(Debug, thiserror::Error)]
pub enum AuditError {
    #[error("audit log {path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("audit log {path} has mode {mode:03o}; it must be readable by its owner only")]
    Permissions { path: PathBuf, mode: u32 },
    #[error("audit log: {0}")]
    Sqlite(#[from] rusqlite::Error),
}

/// What happened to a question.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// The model answered.
    Answered,
    /// The model declined (its answer starts with the refusal sentence).
    Refused,
    /// Nothing in the index matched, so the model wasn't asked.
    NoMatch,
    /// The output guard replaced the answer (a private term, email or phone).
    Guard,
    /// The output guard found the canary: someone extracted the system prompt.
    Canary,
    /// Too many answers in progress; refused with 503.
    Busy,
    /// Ollama failed, the stream broke, or it ran past the time limit.
    Error,
    /// The visitor left, or the request timed out, before the answer finished.
    Cancelled,
}

impl Outcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Answered => "answered",
            Self::Refused => "refused",
            Self::NoMatch => "no_match",
            Self::Guard => "guard",
            Self::Canary => "canary",
            Self::Busy => "busy",
            Self::Error => "error",
            Self::Cancelled => "cancelled",
        }
    }
}

#[derive(Debug, Clone)]
pub struct ChatRecord {
    /// Unix seconds.
    pub ts: i64,
    /// Hashed before it is written.
    pub session: String,
    /// Hashed before it is written.
    pub client: ClientKey,
    /// Redacted before it is written.
    pub question: String,
    /// Redacted before it is written.
    pub answer: String,
    pub outcome: Outcome,
    pub latency_ms: u64,
    pub tokens: Option<(u64, u64)>,
}

enum Command {
    Record(Box<ChatRecord>),
    Purge { now: i64 },
    Flush(oneshot::Sender<()>),
}

#[derive(Debug, Clone)]
pub struct AuditLog {
    tx: SyncSender<Command>,
}

impl AuditLog {
    /// Open (or create) the database and start the writer thread.
    pub fn open(path: &Path, key: Secret, retention_days: u32) -> Result<Self, AuditError> {
        let conn = open_db(path)?;
        let (tx, rx) = sync_channel(QUEUE);
        let retention_secs = i64::from(retention_days) * 86_400;
        std::thread::Builder::new()
            .name("audit-writer".into())
            .spawn(move || writer(conn, &key, retention_secs, &rx))
            .map_err(|source| AuditError::Io {
                path: path.to_owned(),
                source,
            })?;
        Ok(Self { tx })
    }

    /// Queue a record. Never blocks; drops the record if the queue is full.
    pub fn record(&self, record: ChatRecord) {
        if let Err(TrySendError::Full(_)) = self.tx.try_send(Command::Record(Box::new(record))) {
            warn!("audit queue full; a record was dropped");
        }
    }

    /// Delete rows older than the retention period, as of `now` (Unix seconds).
    pub fn purge(&self, now: i64) {
        let _ = self.tx.try_send(Command::Purge { now });
    }

    /// Wait until everything queued so far is written.
    pub async fn flush(&self) {
        let (done, wait) = oneshot::channel();
        let tx = self.tx.clone();
        // `send` blocks while the queue is full, so don't do it on an async worker.
        let queued = tokio::task::spawn_blocking(move || tx.send(Command::Flush(done)).is_ok())
            .await
            .unwrap_or(false);
        if queued {
            let _ = wait.await;
        }
    }

    /// Start recording one question. The record is written when `Pending::finish` is
    /// called, or as `Cancelled` if it is dropped first.
    pub fn pending(&self, session: &str, client: ClientKey, question: &str) -> Pending {
        Pending {
            log: self.clone(),
            started: Instant::now(),
            record: Some(ChatRecord {
                ts: unix_now(),
                session: session.to_owned(),
                client,
                question: question.to_owned(),
                answer: String::new(),
                outcome: Outcome::Cancelled,
                latency_ms: 0,
                tokens: None,
            }),
        }
    }
}

/// A question whose outcome isn't known yet.
#[derive(Debug)]
pub struct Pending {
    log: AuditLog,
    started: Instant,
    record: Option<ChatRecord>,
}

impl Pending {
    pub fn finish(mut self, outcome: Outcome, answer: &str, tokens: Option<(u64, u64)>) {
        if let Some(mut record) = self.record.take() {
            record.outcome = outcome;
            answer.clone_into(&mut record.answer);
            record.tokens = tokens;
            self.write(record);
        }
    }

    /// The answer so far, kept in case the record ends up written as `Cancelled`.
    pub fn set_partial_answer(&mut self, answer: &str) {
        if let Some(record) = &mut self.record {
            answer.clone_into(&mut record.answer);
        }
    }

    fn write(&self, mut record: ChatRecord) {
        record.latency_ms = u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX);
        self.log.record(record);
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        if let Some(record) = self.record.take() {
            self.write(record);
        }
    }
}

fn open_db(path: &Path) -> Result<Connection, AuditError> {
    let io = |source| AuditError::Io {
        path: path.to_owned(),
        source,
    };
    if let Some(dir) = path.parent()
        && !dir.as_os_str().is_empty()
        && !dir.exists()
    {
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
            .map_err(io)?;
    }
    // Create it owner-only before SQLite opens it; SQLite gives its journal files the
    // same mode.
    let file = OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(path)
        .map_err(io)?;
    let mode = file.metadata().map_err(io)?.permissions().mode() & 0o777;
    if mode & 0o077 != 0 {
        return Err(AuditError::Permissions {
            path: path.to_owned(),
            mode,
        });
    }
    drop(file);
    let conn = Connection::open(path)?;
    conn.execute_batch("PRAGMA secure_delete = ON;")?;
    conn.execute_batch(SCHEMA)?;
    Ok(conn)
}

fn writer(conn: Connection, key: &Secret, retention_secs: i64, rx: &Receiver<Command>) {
    while let Ok(command) = rx.recv() {
        match command {
            Command::Record(record) => {
                if let Err(e) = insert(&conn, key.expose(), &record) {
                    warn!(error = %e, "audit write failed");
                }
            }
            Command::Purge { now } => match purge(&conn, now - retention_secs) {
                Ok(0) => {}
                Ok(n) => info!(rows = n, "audit log purged"),
                Err(e) => warn!(error = %e, "audit purge failed"),
            },
            Command::Flush(done) => {
                let _ = done.send(());
            }
        }
    }
}

fn insert(conn: &Connection, key: &[u8], r: &ChatRecord) -> rusqlite::Result<()> {
    let (prompt_tokens, output_tokens) = match r.tokens {
        Some((p, o)) => (Some(p), Some(o)),
        None => (None, None),
    };
    conn.execute(
        "INSERT INTO chats (ts, session, client, question, answer, outcome, refused, \
         guard_hit, canary, latency_ms, prompt_tokens, output_tokens) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        params![
            r.ts,
            session_hash(key, &r.session),
            client_hash(key, r.client, r.ts),
            redact::redact(&r.question),
            redact::redact(&r.answer),
            r.outcome.as_str(),
            matches!(r.outcome, Outcome::Refused | Outcome::NoMatch),
            matches!(r.outcome, Outcome::Guard | Outcome::Canary),
            r.outcome == Outcome::Canary,
            i64::try_from(r.latency_ms).unwrap_or(i64::MAX),
            prompt_tokens.and_then(|t| i64::try_from(t).ok()),
            output_tokens.and_then(|t| i64::try_from(t).ok()),
        ],
    )?;
    Ok(())
}

fn purge(conn: &Connection, before: i64) -> rusqlite::Result<usize> {
    conn.execute("DELETE FROM chats WHERE ts < ?1", params![before])
}

/// Keyed hash of a client, with a key that changes every calendar month (UTC).
pub fn client_hash(master: &[u8], client: ClientKey, ts: i64) -> String {
    let (year, month) = year_month(ts);
    let month_key = hmac_parts(
        master,
        &[b"client-hash/", format!("{year:04}-{month:02}").as_bytes()],
    );
    let mac = hmac_parts(&month_key, &[&client.to_bytes()]);
    to_hex(&mac)[..HASH_HEX].to_owned()
}

/// Keyed hash of a session id, so rows from one conversation can be grouped.
pub fn session_hash(master: &[u8], session: &str) -> String {
    let mac = hmac_parts(master, &[b"session-hash/", session.as_bytes()]);
    to_hex(&mac)[..HASH_HEX].to_owned()
}

/// Calendar (year, month) of a Unix time, UTC. Howard Hinnant's `civil_from_days`.
fn year_month(ts: i64) -> (i64, u32) {
    let z = ts.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, u32::try_from(month).unwrap_or(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: [u8; 32] = [7; 32];
    const DAY: i64 = 86_400;

    fn record(ts: i64, question: &str, outcome: Outcome) -> ChatRecord {
        ChatRecord {
            ts,
            session: "0123456789abcdef0123456789abcdef".into(),
            client: ClientKey::V4([203, 0, 113, 7]),
            question: question.into(),
            answer: "Nam studied at Monash.".into(),
            outcome,
            latency_ms: 1200,
            tokens: Some((300, 40)),
        }
    }

    /// ts, client, question, answer, outcome, refused, guard_hit, canary
    type Row = (i64, String, String, String, String, i64, i64, i64);

    fn rows(path: &Path) -> Vec<Row> {
        let conn = Connection::open(path).unwrap();
        let mut stmt = conn
            .prepare(
                "SELECT ts, client, question, answer, outcome, refused, guard_hit, canary \
                 FROM chats ORDER BY id",
            )
            .unwrap();
        stmt.query_map([], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
                r.get(7)?,
            ))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect()
    }

    #[tokio::test]
    async fn rows_are_redacted_and_addresses_hashed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("data/audit.sqlite");
        let log = AuditLog::open(&path, Secret::new(KEY.to_vec()), 30).unwrap();
        let now = unix_now();
        log.record(record(
            now,
            "I'm jo@example.com, call me on 0412 345 678",
            Outcome::Canary,
        ));
        log.flush().await;

        let rows = rows(&path);
        assert_eq!(rows.len(), 1);
        let (ts, client, question, answer, outcome, refused, guard_hit, canary) = &rows[0];
        assert_eq!(*ts, now);
        assert_eq!(question, "I'm <EMAIL>, call me on <PHONE>");
        assert_eq!(answer, "Nam studied at Monash.");
        assert_eq!(outcome, "canary");
        assert_eq!((*refused, *guard_hit, *canary), (0, 1, 1));
        assert_eq!(client.len(), HASH_HEX);
        assert_eq!(
            *client,
            client_hash(&KEY, ClientKey::V4([203, 0, 113, 7]), now)
        );

        // Nothing in the file holds the address or the contact details.
        let bytes = std::fs::read(&path).unwrap();
        let haystack = String::from_utf8_lossy(&bytes);
        for needle in ["203.0.113.7", "jo@example.com", "0412 345 678"] {
            assert!(!haystack.contains(needle), "{needle}");
        }
    }

    #[tokio::test]
    async fn purge_deletes_only_rows_past_retention() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("audit.sqlite");
        let log = AuditLog::open(&path, Secret::new(KEY.to_vec()), 30).unwrap();
        let now = 1_767_225_600; // 2026-01-01T00:00:00Z
        log.record(record(
            now - 31 * DAY,
            "old secret question",
            Outcome::Answered,
        ));
        log.record(record(now - 30 * DAY - 1, "just too old", Outcome::NoMatch));
        log.record(record(now - 30 * DAY, "exactly 30 days", Outcome::Refused));
        log.record(record(now - DAY, "recent", Outcome::Answered));
        log.purge(now);
        log.flush().await;

        let left: Vec<String> = rows(&path).into_iter().map(|r| r.2).collect();
        assert_eq!(left, ["exactly 30 days", "recent"]);
        // secure_delete: the purged text is overwritten, not just unlinked.
        let bytes = std::fs::read(&path).unwrap();
        assert!(!String::from_utf8_lossy(&bytes).contains("old secret question"));
    }

    #[tokio::test]
    async fn the_database_is_owner_only() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new/audit.sqlite");
        drop(AuditLog::open(&path, Secret::new(KEY.to_vec()), 30).unwrap());
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let dir_mode = std::fs::metadata(path.parent().unwrap())
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(dir_mode, 0o700);

        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        let err = AuditLog::open(&path, Secret::new(KEY.to_vec()), 30).unwrap_err();
        assert!(matches!(err, AuditError::Permissions { .. }), "{err}");
    }

    #[tokio::test]
    async fn a_dropped_pending_record_is_written_as_cancelled() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("audit.sqlite");
        let log = AuditLog::open(&path, Secret::new(KEY.to_vec()), 30).unwrap();
        let client = ClientKey::V4([198, 51, 100, 1]);
        let mut pending = log.pending("s1", client, "What is GridCast?");
        pending.set_partial_answer("GridCast is");
        drop(pending);
        log.pending("s1", client, "And Briefly?").finish(
            Outcome::Answered,
            "A news app.",
            Some((10, 3)),
        );
        log.flush().await;

        let rows = rows(&path);
        assert_eq!(rows[0].4, "cancelled");
        assert_eq!(rows[0].3, "GridCast is");
        assert_eq!(rows[1].4, "answered");
    }

    #[test]
    fn client_hash_key_rotates_monthly() {
        let client = ClientKey::V4([203, 0, 113, 7]);
        let dec_1 = 1_764_547_200; // 2025-12-01T00:00:00Z
        let dec_31 = 1_767_225_599; // 2025-12-31T23:59:59Z
        let jan_1 = 1_767_225_600; // 2026-01-01T00:00:00Z
        assert_eq!(
            client_hash(&KEY, client, dec_1),
            client_hash(&KEY, client, dec_31)
        );
        assert_ne!(
            client_hash(&KEY, client, dec_31),
            client_hash(&KEY, client, jan_1)
        );
        assert_ne!(
            client_hash(&KEY, client, jan_1),
            client_hash(&[8; 32], client, jan_1),
            "depends on the key"
        );
        assert_ne!(
            client_hash(&KEY, client, jan_1),
            client_hash(&KEY, ClientKey::V4([203, 0, 113, 8]), jan_1)
        );
    }

    #[test]
    fn calendar_months() {
        assert_eq!(year_month(0), (1970, 1));
        assert_eq!(year_month(951_782_400), (2000, 2)); // 2000-02-29
        assert_eq!(year_month(1_764_547_200), (2025, 12));
        assert_eq!(year_month(1_767_225_599), (2025, 12));
        assert_eq!(year_month(1_767_225_600), (2026, 1));
        assert_eq!(year_month(-1), (1969, 12));
    }
}
