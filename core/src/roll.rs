//! Voter verification against a voter roll loaded from CSV.
//!
//! A voter presents a voter ID and name; [`VoterRoll::verify`] answers yes or no.
//! Fingerprint and iris checks will become further conditions for a yes once that
//! hardware is available; for now the ID and name are the only factors.
//!
//! Privacy properties:
//! - Names are kept only as domain-separated SHA-256 hashes after loading.
//! - Every failure (unknown ID, wrong name, malformed input) is the same `No`, so a caller
//!   cannot tell whether an ID exists.
//! - Errors report CSV line numbers, never the offending ID or name.

use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fmt;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use unicode_normalization::UnicodeNormalization;

pub const MAX_VOTER_ID_LEN: usize = 64;
pub const MAX_NAME_LEN: usize = 128;

const HEADER: [&str; 2] = ["voter_id", "voter_name"];
const NAME_DOMAIN: &[u8] = b"TSBTCHAIN/ROLL-NAME/v1";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Yes,
    No,
}

impl fmt::Display for Verdict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Yes => write!(f, "yes"),
            Self::No => write!(f, "no"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RollError {
    Io(String),
    Csv { line: u64 },
    InvalidHeader,
    InvalidVoterId { line: u64 },
    InvalidName { line: u64 },
    DuplicateVoterId { line: u64 },
    Empty,
}

impl fmt::Display for RollError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(reason) => write!(f, "could not read voter roll: {reason}"),
            Self::Csv { line } => write!(f, "malformed CSV on line {line}"),
            Self::InvalidHeader => write!(f, "header must be exactly voter_id,voter_name"),
            Self::InvalidVoterId { line } => write!(
                f,
                "invalid voter ID on line {line}: use 1-{MAX_VOTER_ID_LEN} letters, digits, '-' or '_'"
            ),
            Self::InvalidName { line } => write!(
                f,
                "invalid name on line {line}: use 1-{MAX_NAME_LEN} characters with no control characters"
            ),
            Self::DuplicateVoterId { line } => {
                write!(f, "voter ID on line {line} is already listed")
            }
            Self::Empty => write!(f, "voter roll has no voters"),
        }
    }
}

impl std::error::Error for RollError {}

type NameHash = [u8; 32];

#[derive(Clone)]
pub struct VoterRoll {
    voters: HashMap<String, NameHash>,
}

impl fmt::Debug for VoterRoll {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VoterRoll")
            .field("voters", &self.voters.len())
            .finish()
    }
}

impl VoterRoll {
    pub fn from_path(path: &Path) -> Result<Self, RollError> {
        let file = File::open(path).map_err(|e| RollError::Io(e.to_string()))?;
        Self::from_csv(file)
    }

    /// Loads a roll with header `voter_id,voter_name`, rejecting the whole file on any bad row.
    pub fn from_csv(reader: impl Read) -> Result<Self, RollError> {
        let mut reader = csv::Reader::from_reader(reader);
        let header = reader.headers().map_err(csv_error)?;
        if header.is_empty() {
            return Err(RollError::Empty);
        }
        if header.len() != HEADER.len()
            || header
                .iter()
                .zip(HEADER)
                .any(|(got, want)| got.trim() != want)
        {
            return Err(RollError::InvalidHeader);
        }

        let mut voters = HashMap::new();
        for record in reader.records() {
            let record = record.map_err(csv_error)?;
            let line = record.position().map_or(0, |p| p.line());
            let id = normalize_voter_id(&record[0]).ok_or(RollError::InvalidVoterId { line })?;
            let name = normalize_name(&record[1]).ok_or(RollError::InvalidName { line })?;
            if voters.insert(id, hash_name(&name)).is_some() {
                return Err(RollError::DuplicateVoterId { line });
            }
        }
        if voters.is_empty() {
            return Err(RollError::Empty);
        }
        Ok(Self { voters })
    }

    /// Serializes the roll as voter IDs and name hashes only (no names), sorted by ID:
    /// repeated `id_len:u8 ‖ id ‖ name_hash[32]`.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut entries: Vec<_> = self.voters.iter().collect();
        entries.sort();
        let mut out = Vec::with_capacity(entries.len() * (1 + 16 + 32));
        for (id, hash) in entries {
            out.push(id.len() as u8);
            out.extend_from_slice(id.as_bytes());
            out.extend_from_slice(hash);
        }
        out
    }

    /// Restores a roll saved with [`VoterRoll::to_bytes`], validating every entry.
    pub fn from_bytes(mut bytes: &[u8]) -> Result<Self, RollError> {
        let mut voters = HashMap::new();
        while let Some((&len, rest)) = bytes.split_first() {
            let len = len as usize;
            let (id, rest) = rest
                .split_at_checked(len)
                .ok_or(RollError::Csv { line: 0 })?;
            let (hash, rest) = rest
                .split_at_checked(32)
                .ok_or(RollError::Csv { line: 0 })?;
            let id = std::str::from_utf8(id).map_err(|_| RollError::InvalidVoterId { line: 0 })?;
            if normalize_voter_id(id).as_deref() != Some(id) {
                return Err(RollError::InvalidVoterId { line: 0 });
            }
            let hash: NameHash = hash.try_into().expect("split at 32 bytes");
            if voters.insert(id.to_string(), hash).is_some() {
                return Err(RollError::DuplicateVoterId { line: 0 });
            }
            bytes = rest;
        }
        if voters.is_empty() {
            return Err(RollError::Empty);
        }
        Ok(Self { voters })
    }

    pub fn len(&self) -> usize {
        self.voters.len()
    }

    pub fn is_empty(&self) -> bool {
        self.voters.is_empty()
    }

    /// The normalized voter IDs on the roll, in sorted order.
    pub fn ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = self.voters.keys().cloned().collect();
        ids.sort();
        ids
    }

    /// Answers whether `voter_id` is on the roll under `voter_name`.
    pub fn verify(&self, voter_id: &str, voter_name: &str) -> Verdict {
        let (Some(id), Some(name)) = (normalize_voter_id(voter_id), normalize_name(voter_name))
        else {
            return Verdict::No;
        };
        match self.voters.get(&id) {
            Some(expected) if crate::constant_time_eq(expected, &hash_name(&name)) => Verdict::Yes,
            _ => Verdict::No,
        }
    }
}

fn csv_error(err: csv::Error) -> RollError {
    match err.kind() {
        csv::ErrorKind::Io(e) => RollError::Io(e.to_string()),
        _ => RollError::Csv {
            line: err.position().map_or(0, |p| p.line()),
        },
    }
}

/// Trims and uppercases an ID made of ASCII letters, digits, '-' and '_'.
pub fn normalize_voter_id(raw: &str) -> Option<String> {
    let id = raw.trim();
    let valid = (1..=MAX_VOTER_ID_LEN).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    valid.then(|| id.to_ascii_uppercase())
}

/// Trims, collapses inner spaces, lowercases, and Unicode-NFC-normalizes a name without
/// control characters, so composed and decomposed accents ("é" vs "e\u{301}") match.
fn normalize_name(raw: &str) -> Option<String> {
    if raw.chars().any(char::is_control) {
        return None;
    }
    let lowered = raw
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    let name: String = lowered.nfc().collect();
    (1..=MAX_NAME_LEN)
        .contains(&name.chars().count())
        .then_some(name)
}

fn hash_name(name: &str) -> NameHash {
    let mut hasher = Sha256::new();
    hasher.update(NAME_DOMAIN);
    hasher.update(name.as_bytes());
    hasher.finalize().into()
}
