//! SQLite persistence: Time-Bound Soulbound Tokens (TSBT), the voted set, pending ballots,
//! and committed blocks with their PBFT certificates.
//!
//! - A TSBT is a 7-digit code bound to one DEI in this database. There is no transfer
//!   operation, and it expires at a fixed time.
//! - Issuing and burning are single `BEGIN IMMEDIATE` transactions. The burn is a conditional
//!   `DELETE … WHERE code = ? AND expires_at > now` that must remove exactly one row, so
//!   concurrent requests with the same token cannot both succeed, even across connections.
//! - Unlinkability: `voted` is keyed by DEI and `pending_ballots` by random ballot ID, both
//!   `WITHOUT ROWID` and without timestamps, so neither records insertion order, and
//!   `secure_delete` overwrites deleted token rows.

use crate::ballot::{Ballot, BallotId};
use crate::identity::Dei;
use crate::pbft::Certificate;
use crate::{Block, Hash};
use rand_core::{OsRng, RngCore};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use std::fmt;
use std::path::Path;
use std::time::Duration;

pub const TOKEN_MIN: u32 = 1_000_000;
pub const TOKEN_MAX: u32 = 9_999_999;
pub const MAX_ACTIVE_TOKENS: u32 = 20;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StoreError {
    AlreadyVoted,
    TokenActive,
    StationBusy,
    InvalidToken,
    Corrupt(String),
    Db(String),
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AlreadyVoted => write!(f, "you have already voted"),
            Self::TokenActive => write!(
                f,
                "you already have a voting code; use it, or wait for it to run out and try again"
            ),
            Self::StationBusy => write!(f, "this booth is busy; please try again in a minute"),
            Self::InvalidToken => write!(f, "wrong voting code, or it has run out of time"),
            Self::Corrupt(reason) => write!(f, "stored data is corrupt: {reason}"),
            Self::Db(reason) => write!(f, "database error: {reason}"),
        }
    }
}

impl std::error::Error for StoreError {}

impl From<rusqlite::Error> for StoreError {
    fn from(err: rusqlite::Error) -> Self {
        Self::Db(err.to_string())
    }
}

pub type Result<T> = std::result::Result<T, StoreError>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IssuedToken {
    pub code: u32,
    pub expires_at: u64,
}

pub struct Store {
    conn: Connection,
}

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value BLOB NOT NULL) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS tokens (
    code INTEGER PRIMARY KEY CHECK (code BETWEEN 1000000 AND 9999999),
    dei BLOB NOT NULL UNIQUE,
    expires_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS voted (dei BLOB PRIMARY KEY) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS pending_ballots (ballot_id BLOB PRIMARY KEY, ballot BLOB NOT NULL) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS blocks (
    height INTEGER PRIMARY KEY,
    timestamp INTEGER NOT NULL,
    prev_hash BLOB NOT NULL,
    difficulty INTEGER NOT NULL,
    data BLOB NOT NULL,
    nonce INTEGER NOT NULL,
    hash BLOB NOT NULL,
    certificate BLOB NOT NULL
);
";

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        let conn = Connection::open(path)?;
        conn.busy_timeout(Duration::from_secs(10))?;
        conn.execute_batch(
            "PRAGMA secure_delete = ON; PRAGMA foreign_keys = ON; PRAGMA synchronous = FULL;",
        )?;
        conn.execute_batch(SCHEMA)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
        }
        Ok(Self { conn })
    }

    pub fn get_meta(&self, key: &str) -> Result<Option<Vec<u8>>> {
        Ok(self
            .conn
            .query_row("SELECT value FROM meta WHERE key = ?1", [key], |row| {
                row.get(0)
            })
            .optional()?)
    }

    pub fn set_meta(&self, key: &str, value: &[u8]) -> Result<()> {
        self.conn.execute(
            "INSERT INTO meta (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn has_voted(&self, dei: &Dei) -> Result<bool> {
        Ok(self
            .conn
            .query_row("SELECT 1 FROM voted WHERE dei = ?1", [&dei[..]], |_| Ok(()))
            .optional()?
            .is_some())
    }

    pub fn voted_count(&self) -> Result<u64> {
        count(&self.conn, "SELECT COUNT(*) FROM voted")
    }

    pub fn active_tokens(&self, now: u64) -> Result<u64> {
        Ok(self.conn.query_row(
            "SELECT COUNT(*) FROM tokens WHERE expires_at > ?1",
            [now as i64],
            |row| row.get::<_, i64>(0),
        )? as u64)
    }

    /// Issues a 7-digit token bound to `dei`, valid until `now + ttl`.
    pub fn issue_token(&mut self, dei: &Dei, now: u64, ttl: u64) -> Result<IssuedToken> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let voted = tx
            .query_row("SELECT 1 FROM voted WHERE dei = ?1", [&dei[..]], |_| Ok(()))
            .optional()?;
        if voted.is_some() {
            return Err(StoreError::AlreadyVoted);
        }
        tx.execute("DELETE FROM tokens WHERE expires_at <= ?1", [now as i64])?;
        let active = tx
            .query_row(
                "SELECT 1 FROM tokens WHERE dei = ?1",
                [&dei[..]],
                |_| Ok(()),
            )
            .optional()?;
        if active.is_some() {
            return Err(StoreError::TokenActive);
        }
        if count(&tx, "SELECT COUNT(*) FROM tokens")? >= u64::from(MAX_ACTIVE_TOKENS) {
            return Err(StoreError::StationBusy);
        }
        let expires_at = now + ttl;
        let code = loop {
            let code = random_code();
            let taken = tx
                .query_row("SELECT 1 FROM tokens WHERE code = ?1", [code], |_| Ok(()))
                .optional()?;
            if taken.is_none() {
                break code;
            }
        };
        tx.execute(
            "INSERT INTO tokens (code, dei, expires_at) VALUES (?1, ?2, ?3)",
            params![code, &dei[..], expires_at as i64],
        )?;
        tx.commit()?;
        Ok(IssuedToken { code, expires_at })
    }

    /// Atomically burns the token, marks its DEI as voted, and queues the ballot.
    pub fn burn_and_record(&mut self, code: u32, ballot: &Ballot, now: u64) -> Result<()> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let dei: Option<Vec<u8>> = tx
            .query_row(
                "DELETE FROM tokens WHERE code = ?1 AND expires_at > ?2 RETURNING dei",
                params![code, now as i64],
                |row| row.get(0),
            )
            .optional()?;
        let Some(dei) = dei else {
            return Err(StoreError::InvalidToken);
        };
        tx.execute("INSERT INTO voted (dei) VALUES (?1)", [&dei])?;
        tx.execute(
            "INSERT INTO pending_ballots (ballot_id, ballot) VALUES (?1, ?2)",
            params![&ballot.id[..], &ballot.to_bytes()[..]],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Destroys every outstanding token, e.g. when the election closes.
    pub fn clear_tokens(&self) -> Result<()> {
        self.conn.execute("DELETE FROM tokens", [])?;
        Ok(())
    }

    /// Pending ballots ordered by their random ID, so order says nothing about who voted when.
    pub fn pending_ballots(&self, limit: usize) -> Result<Vec<Ballot>> {
        let mut stmt = self
            .conn
            .prepare("SELECT ballot FROM pending_ballots ORDER BY ballot_id LIMIT ?1")?;
        let rows = stmt.query_map([limit as i64], |row| row.get::<_, Vec<u8>>(0))?;
        rows.map(|bytes| {
            Ballot::from_bytes(&bytes?).map_err(|e| StoreError::Corrupt(e.to_string()))
        })
        .collect()
    }

    pub fn pending_count(&self) -> Result<u64> {
        count(&self.conn, "SELECT COUNT(*) FROM pending_ballots")
    }

    pub fn is_pending(&self, ballot_id: &BallotId) -> Result<bool> {
        Ok(self
            .conn
            .query_row(
                "SELECT 1 FROM pending_ballots WHERE ballot_id = ?1",
                [&ballot_id[..]],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    /// Stores a committed block and removes its ballots from the pending pool.
    pub fn commit_block(
        &mut self,
        block: &Block,
        cert: &Certificate,
        ballot_ids: &[BallotId],
    ) -> Result<()> {
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO blocks (height, timestamp, prev_hash, difficulty, data, nonce, hash, certificate)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                block.index as i64,
                block.timestamp as i64,
                &block.prev_hash[..],
                block.difficulty,
                &block.data,
                block.nonce as i64,
                &block.hash[..],
                cert.to_bytes(),
            ],
        )?;
        for id in ballot_ids {
            tx.execute(
                "DELETE FROM pending_ballots WHERE ballot_id = ?1",
                [&id[..]],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Loads committed blocks (after genesis) in height order. Callers must re-validate them.
    pub fn load_blocks(&self) -> Result<Vec<(Block, Certificate)>> {
        let mut stmt = self.conn.prepare(
            "SELECT height, timestamp, prev_hash, difficulty, data, nonce, hash, certificate
             FROM blocks ORDER BY height",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, Vec<u8>>(2)?,
                row.get::<_, u32>(3)?,
                row.get::<_, Vec<u8>>(4)?,
                row.get::<_, i64>(5)?,
                row.get::<_, Vec<u8>>(6)?,
                row.get::<_, Vec<u8>>(7)?,
            ))
        })?;
        rows.map(|row| {
            let (height, timestamp, prev_hash, difficulty, data, nonce, hash, cert) = row?;
            let corrupt = || StoreError::Corrupt(format!("block {height}"));
            let block = Block {
                index: height as u64,
                timestamp: timestamp as u64,
                prev_hash: to_hash(&prev_hash).ok_or_else(corrupt)?,
                difficulty,
                data,
                nonce: nonce as u64,
                hash: to_hash(&hash).ok_or_else(corrupt)?,
            };
            let cert = Certificate::from_bytes(&cert).ok_or_else(corrupt)?;
            Ok((block, cert))
        })
        .collect()
    }
}

fn count(conn: &Connection, sql: &str) -> Result<u64> {
    Ok(conn.query_row(sql, [], |row| row.get::<_, i64>(0))? as u64)
}

fn to_hash(bytes: &[u8]) -> Option<Hash> {
    bytes.try_into().ok()
}

/// A uniformly random code in `TOKEN_MIN..=TOKEN_MAX`, by rejection sampling.
fn random_code() -> u32 {
    let span = TOKEN_MAX - TOKEN_MIN + 1;
    let zone = u32::MAX - (u32::MAX % span);
    loop {
        let value = OsRng.next_u32();
        if value < zone {
            return TOKEN_MIN + value % span;
        }
    }
}

/// Limits token guessing: too many wrong tokens within a window locks voting for a while.
#[derive(Clone, Debug)]
pub struct GuessGuard {
    failures: Vec<u64>,
    locked_until: u64,
}

impl GuessGuard {
    pub const MAX_FAILURES: usize = 5;
    pub const WINDOW_SECS: u64 = 60;
    pub const LOCKOUT_SECS: u64 = 60;

    pub fn new() -> Self {
        Self {
            failures: Vec::new(),
            locked_until: 0,
        }
    }

    /// Seconds left in the current lockout, if voting is locked.
    pub fn locked(&self, now: u64) -> Option<u64> {
        (now < self.locked_until).then(|| self.locked_until - now)
    }

    pub fn record_failure(&mut self, now: u64) {
        self.failures
            .retain(|&t| now.saturating_sub(t) < Self::WINDOW_SECS);
        self.failures.push(now);
        if self.failures.len() >= Self::MAX_FAILURES {
            self.locked_until = now + Self::LOCKOUT_SECS;
            self.failures.clear();
        }
    }

    pub fn recent_failures(&self, now: u64) -> usize {
        self.failures
            .iter()
            .filter(|&&t| now.saturating_sub(t) < Self::WINDOW_SECS)
            .count()
    }
}

impl Default for GuessGuard {
    fn default() -> Self {
        Self::new()
    }
}
