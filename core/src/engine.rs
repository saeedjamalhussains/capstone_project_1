//! The election engine of the security core. One station hosts many elections; each election
//! is fully separate, with its own voter list, database, chain, 4-node PBFT cluster, keys and
//! voting codes, stored under `data/elections/<id>/`. Nothing here knows about HTTP: the gRPC
//! layer (`rpc.rs`) exposes these operations to the Go gateway, and no secret ever leaves.
//!
//! Election lifecycle: Draft → Open → Ended. The admin starts and ends voting, or sets optional
//! start and end times that the core's own tick applies.

use crate::ballot::{
    BALLOTS_PER_BLOCK, Ballot, BallotId, BallotKey, MAX_CANDIDATES, decode_block, encode_block,
};
use crate::identity::{ElectionSecret, derive_dei};
use crate::pbft::{self, Cluster, NODES, NodeState, QUORUM};
use crate::roll::{Verdict, VoterRoll, normalize_voter_id};
use crate::store::{GuessGuard, Store, StoreError};
pub use crate::now;
use crate::{Blockchain, from_hex, to_hex};
use ed25519_dalek::SigningKey;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, RwLock};
use std::time::Instant;

/// Proof-of-work is off: PBFT commit certificates protect blocks instead.
pub const DIFFICULTY: u32 = 0;
const DB_FILE: &str = "tsbtchain.db";
const ELECTIONS_DIR: &str = "elections";
const MAX_CHAIN_VIEW: usize = 100;

#[derive(Clone, Debug)]
pub struct Config {
    pub data_dir: PathBuf,
    /// The private Unix socket the gateway connects to.
    pub socket: PathBuf,
    pub token_ttl_secs: u64,
    pub seal_interval_secs: u64,
}

impl Config {
    pub fn from_env() -> Result<Self, String> {
        let var = |name: &str| std::env::var(name).ok().filter(|v| !v.trim().is_empty());
        let number = |name: &str, default: u64| -> Result<u64, String> {
            var(name).map_or(Ok(default), |v| {
                v.trim()
                    .parse()
                    .map_err(|_| format!("{name} must be a whole number"))
            })
        };
        let data_dir: PathBuf = var("TSBT_DATA_DIR").unwrap_or_else(|| "data".into()).into();
        let config = Self {
            socket: var("TSBT_CORE_SOCKET").map_or_else(|| data_dir.join("core.sock"), Into::into),
            data_dir,
            token_ttl_secs: number("TSBT_TOKEN_TTL_SECS", 120)?,
            seal_interval_secs: number("TSBT_SEAL_INTERVAL_SECS", 10)?,
        };
        config.validate()?;
        Ok(config)
    }

    pub fn validate(&self) -> Result<(), String> {
        if !(30..=900).contains(&self.token_ttl_secs) {
            return Err("TSBT_TOKEN_TTL_SECS must be between 30 and 900".into());
        }
        if self.seal_interval_secs == 0 {
            return Err("TSBT_SEAL_INTERVAL_SECS must be at least 1".into());
        }
        Ok(())
    }
}

/// The election description committed in the genesis block.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ElectionInfo {
    pub version: u32,
    pub election_nonce: String,
    pub title: String,
    pub candidates: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Draft,
    Open,
    Ended,
}

impl Status {
    fn as_str(self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::Open => "open",
            Self::Ended => "ended",
        }
    }

    fn parse(value: &[u8]) -> Option<Self> {
        match value {
            b"draft" => Some(Self::Draft),
            b"open" => Some(Self::Open),
            b"ended" => Some(Self::Ended),
            _ => None,
        }
    }
}

/// What kind of failure an engine call had. The gRPC layer maps it to a status code and the
/// gateway maps that to HTTP.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    BadRequest,
    NotFound,
    Conflict,
    Forbidden,
    TooManyRequests,
    Unavailable,
    Internal,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CoreError {
    pub kind: Kind,
    pub message: String,
}

impl CoreError {
    pub fn new(kind: Kind, message: impl Into<String>) -> Self {
        Self { kind, message: message.into() }
    }

    fn bad(message: impl Into<String>) -> Self {
        Self::new(Kind::BadRequest, message)
    }

    fn conflict(message: impl Into<String>) -> Self {
        Self::new(Kind::Conflict, message)
    }

    fn internal(message: impl Into<String>) -> Self {
        Self::new(Kind::Internal, message)
    }
}

impl fmt::Display for CoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for CoreError {}

impl From<StoreError> for CoreError {
    fn from(err: StoreError) -> Self {
        let kind = match err {
            StoreError::AlreadyVoted | StoreError::TokenActive => Kind::Conflict,
            StoreError::StationBusy => Kind::Unavailable,
            StoreError::InvalidToken => Kind::BadRequest,
            StoreError::Corrupt(_) | StoreError::Db(_) => Kind::Internal,
        };
        Self::new(kind, err.to_string())
    }
}

pub type CoreResult<T> = Result<T, CoreError>;

/// A vote failure; a wrong code counts towards the station's lockout.
enum VoteError {
    Api(CoreError),
    WrongCode,
}

impl From<CoreError> for VoteError {
    fn from(err: CoreError) -> Self {
        Self::Api(err)
    }
}

impl From<StoreError> for VoteError {
    fn from(err: StoreError) -> Self {
        match err {
            StoreError::InvalidToken => Self::WrongCode,
            other => Self::Api(other.into()),
        }
    }
}

fn secret_bytes<const N: usize>(store: &Store, key: &str) -> Result<[u8; N], String> {
    store
        .get_meta(key)
        .map_err(|e| e.to_string())?
        .and_then(|v| v.try_into().ok())
        .ok_or_else(|| format!("stored {key} is missing or corrupt"))
}

fn get_time(store: &Store, key: &str) -> Result<Option<u64>, String> {
    let value = store.get_meta(key).map_err(|e| e.to_string())?;
    match value.as_deref() {
        None | Some([]) => Ok(None),
        Some(bytes) => bytes
            .try_into()
            .map(|b| Some(u64::from_be_bytes(b)))
            .map_err(|_| format!("stored {key} is corrupt")),
    }
}

fn set_time(store: &Store, key: &str, value: Option<u64>) -> Result<(), StoreError> {
    match value {
        Some(t) => store.set_meta(key, &t.to_be_bytes()),
        None => store.set_meta(key, &[]),
    }
}

fn private_dir(path: &Path) -> Result<(), String> {
    std::fs::create_dir_all(path).map_err(|e| format!("cannot create {}: {e}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

pub fn valid_election_id(id: &str) -> bool {
    id.len() == 16 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Settings for a new election, as sent by the admin panel.
#[derive(Clone, Debug, Deserialize)]
pub struct NewElection {
    pub title: String,
    pub candidates: Vec<String>,
    pub voter_csv: String,
    #[serde(default)]
    pub starts_at: Option<u64>,
    #[serde(default)]
    pub ends_at: Option<u64>,
}

fn validate_settings(title: &str, candidates: &[String]) -> CoreResult<()> {
    if title.is_empty() || title.chars().count() > 120 || title.chars().any(char::is_control) {
        return Err(CoreError::bad("the election name must be 1-120 characters"));
    }
    if !(2..=MAX_CANDIDATES).contains(&candidates.len()) {
        return Err(CoreError::bad(format!(
            "list between 2 and {MAX_CANDIDATES} candidates"
        )));
    }
    let mut seen = HashSet::new();
    for candidate in candidates {
        if candidate.is_empty()
            || candidate.chars().count() > 64
            || candidate.chars().any(char::is_control)
        {
            return Err(CoreError::bad("each candidate name must be 1-64 characters"));
        }
        if !seen.insert(candidate.to_lowercase()) {
            return Err(CoreError::bad("each candidate must have a different name"));
        }
    }
    Ok(())
}

fn validate_schedule(starts_at: Option<u64>, ends_at: Option<u64>, now: u64) -> CoreResult<()> {
    if let Some(end) = ends_at {
        if end <= now {
            return Err(CoreError::bad("the end time must be in the future"));
        }
        if starts_at.is_some_and(|start| start >= end) {
            return Err(CoreError::bad("the end time must be after the start time"));
        }
    }
    Ok(())
}

pub fn parse_voters(csv: &str) -> CoreResult<VoterRoll> {
    VoterRoll::from_csv(csv.as_bytes()).map_err(|e| CoreError::bad(format!("voter list: {e}")))
}

/// An election as shown to people (no secrets).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Summary {
    pub id: String,
    pub title: String,
    pub candidates: Vec<String>,
    pub status: &'static str,
    pub declared: bool,
    pub label: &'static str,
    pub created_at: u64,
    pub starts_at: Option<u64>,
    pub ends_at: Option<u64>,
    pub voters: u64,
    pub votes: u64,
}

/// The answer to a voter check: a 7-digit code when the voter is on the roll.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verification {
    No,
    Yes { token: String, expires_in: u64 },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    NoVotes,
    Tie(Vec<String>),
    Winner { name: String, margin: u64 },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResultView {
    pub title: String,
    pub outcome: Outcome,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlockView {
    pub height: u64,
    pub hash: String,
    pub prev_hash: String,
    pub timestamp: u64,
    pub ballots: u64,
    pub signers: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChainView {
    pub election: Summary,
    pub chain_id: String,
    pub height: u64,
    pub blocks: Vec<BlockView>,
    pub pending: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReceiptStatus {
    OnChain { height: u64 },
    Pending,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Receipt {
    pub status: ReceiptStatus,
    pub election_id: String,
    pub election: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuditReport {
    pub chain_valid: bool,
    pub ballots_well_formed: bool,
    pub ballots_on_chain: u64,
    pub pending: u64,
    pub voters_marked_voted: u64,
    pub counts_consistent: bool,
    pub audit_millis: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeView {
    pub id: u32,
    pub state: &'static str,
    pub height: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValidatorsView {
    pub nodes: Vec<NodeView>,
    pub quorum: u32,
    pub faults_tolerated: u32,
    pub last_round: Vec<String>,
    pub last_round_micros: Option<u64>,
    pub active_tokens: u64,
    pub startup_millis: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AdminStatus {
    pub lockout_secs: Option<u64>,
    pub recent_wrong_codes: u64,
}

/// The stored copy of the uploaded voter list, kept for the admin export.
const ROSTER: &str = "roster";

/// One voter in the admin export.
pub struct VoterRow {
    pub voter_id: String,
    pub voter_name: String,
    pub voted: bool,
}

pub struct Election {
    id: String,
    store: Store,
    roll: VoterRoll,
    cluster: Cluster,
    secret: ElectionSecret,
    ballot_key: BallotKey,
    info: ElectionInfo,
    ttl: u64,
    status: Status,
    /// The result is hidden until the admin declares it, even after voting ends.
    declared: bool,
    created_at: u64,
    starts_at: Option<u64>,
    ends_at: Option<u64>,
    last_round: Vec<String>,
    last_round_micros: Option<u128>,
    startup_millis: u128,
}

impl Election {
    /// Creates a new draft election in `dir` with fresh keys and a unique genesis block.
    fn create(
        dir: &Path,
        id: &str,
        new: &NewElection,
        roll: &VoterRoll,
        ttl: u64,
        now: u64,
    ) -> Result<Self, String> {
        private_dir(dir)?;
        let store = Store::open(&dir.join(DB_FILE)).map_err(|e| e.to_string())?;
        let nonce: [u8; 32] = crate::random();
        let info = ElectionInfo {
            version: 1,
            election_nonce: to_hex(&nonce),
            title: new.title.clone(),
            candidates: new.candidates.clone(),
        };
        let genesis = serde_json::to_vec(&info).map_err(|e| e.to_string())?;
        let keys: Vec<u8> = pbft::generate_keys()
            .iter()
            .flat_map(|k| k.to_bytes())
            .collect();
        let save = |key: &str, value: &[u8]| store.set_meta(key, value).map_err(|e| e.to_string());
        save("dei_secret", ElectionSecret::generate().as_bytes())?;
        save("ballot_key", BallotKey::generate().as_bytes())?;
        save("validator_keys", &keys)?;
        save("roll", &roll.to_bytes())?;
        save(ROSTER, new.voter_csv.as_bytes())?;
        save("status", Status::Draft.as_str().as_bytes())?;
        save("created_at", &now.to_be_bytes())?;
        set_time(&store, "starts_at", new.starts_at).map_err(|e| e.to_string())?;
        set_time(&store, "ends_at", new.ends_at).map_err(|e| e.to_string())?;
        // Saved last: an election without a genesis is incomplete and ignored at startup.
        save("genesis", &genesis)?;
        drop(store);
        Self::open(dir, id, ttl)
    }

    /// Loads an election, re-validating its whole chain and every PBFT certificate.
    fn open(dir: &Path, id: &str, ttl: u64) -> Result<Self, String> {
        let started = Instant::now();
        let store = Store::open(&dir.join(DB_FILE)).map_err(|e| e.to_string())?;
        let genesis = store
            .get_meta("genesis")
            .map_err(|e| e.to_string())?
            .ok_or("the election was never fully created")?;
        let info: ElectionInfo = serde_json::from_slice(&genesis)
            .map_err(|_| "stored election description is corrupt".to_string())?;
        let roll_bytes = store
            .get_meta("roll")
            .map_err(|e| e.to_string())?
            .ok_or("stored voter list is missing")?;
        let roll = VoterRoll::from_bytes(&roll_bytes)
            .map_err(|e| format!("stored voter list is corrupt: {e}"))?;
        let secret = ElectionSecret::from_bytes(secret_bytes(&store, "dei_secret")?);
        let ballot_key = BallotKey::from_bytes(secret_bytes(&store, "ballot_key")?);
        let key_bytes: [u8; 32 * NODES] = secret_bytes(&store, "validator_keys")?;
        let keys: [SigningKey; NODES] = std::array::from_fn(|i| {
            SigningKey::from_bytes(
                &key_bytes[i * 32..(i + 1) * 32]
                    .try_into()
                    .expect("32 bytes"),
            )
        });

        let stored = store.load_blocks().map_err(|e| e.to_string())?;
        let base = Blockchain::new(DIFFICULTY, genesis.clone()).map_err(|e| e.to_string())?;
        let mut blocks = vec![base.blocks()[0].clone()];
        let mut certificates = Vec::with_capacity(stored.len());
        for (block, cert) in stored {
            if decode_block(&block.data).is_err() {
                return Err(format!("block {} does not hold valid ballots", block.index));
            }
            blocks.push(block);
            certificates.push(cert);
        }
        let chain = Blockchain::from_blocks(blocks, DIFFICULTY, genesis)
            .map_err(|e| format!("stored chain failed validation: {e}"))?;
        let cluster = Cluster::new(keys, chain, certificates)
            .map_err(|e| format!("stored chain failed PBFT verification: {e}"))?;
        let status = store
            .get_meta("status")
            .map_err(|e| e.to_string())?
            .and_then(|v| Status::parse(&v))
            .ok_or("stored election status is corrupt")?;

        let declared = store
            .get_meta("declared")
            .map_err(|e| e.to_string())?
            .is_some();

        Ok(Self {
            id: id.to_string(),
            declared,
            created_at: get_time(&store, "created_at")?.unwrap_or(0),
            starts_at: get_time(&store, "starts_at")?,
            ends_at: get_time(&store, "ends_at")?,
            store,
            roll,
            cluster,
            secret,
            ballot_key,
            info,
            ttl,
            status,
            last_round: Vec::new(),
            last_round_micros: None,
            startup_millis: started.elapsed().as_millis(),
        })
    }

    fn election_id(&self) -> crate::Hash {
        self.cluster.chain().chain_id()
    }

    fn ballots_on_chain(&self) -> usize {
        self.cluster.chain().blocks()[1..]
            .iter()
            .filter_map(|b| decode_block(&b.data).ok())
            .map(|ballots| ballots.len())
            .sum()
    }

    /// The status shown to people: draft, scheduled, open, ending or ended.
    fn label(&self, now: u64) -> &'static str {
        match self.status {
            Status::Draft if self.starts_at.is_some() => "scheduled",
            Status::Draft => "draft",
            Status::Open if self.ends_at.is_some_and(|end| end <= now) => "ending",
            Status::Open => "open",
            Status::Ended => "ended",
        }
    }

    fn accepting(&self, now: u64) -> CoreResult<()> {
        match self.status {
            Status::Draft => Err(CoreError::conflict("voting has not started yet")),
            Status::Ended => Err(CoreError::conflict("voting has ended")),
            Status::Open if self.ends_at.is_some_and(|end| end <= now) => {
                Err(CoreError::conflict("voting has ended"))
            }
            Status::Open => Ok(()),
        }
    }

    pub fn summary(&self, now: u64) -> CoreResult<Summary> {
        Ok(Summary {
            id: self.id.clone(),
            title: self.info.title.clone(),
            candidates: self.info.candidates.clone(),
            status: self.status.as_str(),
            declared: self.declared,
            label: self.label(now),
            created_at: self.created_at,
            starts_at: self.starts_at,
            ends_at: self.ends_at,
            voters: self.roll.len() as u64,
            votes: self.store.voted_count()?,
        })
    }

    pub fn verify(&mut self, voter_id: &str, voter_name: &str, now: u64) -> CoreResult<Verification> {
        self.accepting(now)?;
        // Fingerprint and iris checks will be further conditions here once hardware exists.
        if self.roll.verify(voter_id, voter_name) == Verdict::No {
            return Ok(Verification::No);
        }
        let dei = derive_dei(&self.secret, &self.election_id(), voter_id)
            .ok_or_else(|| CoreError::bad("this voter ID is not valid"))?;
        let token = self.store.issue_token(&dei, now, self.ttl)?;
        Ok(Verification::Yes {
            token: format!("{:07}", token.code),
            expires_in: token.expires_at - now,
        })
    }

    fn vote(&mut self, token: &str, choice: usize, now: u64) -> Result<String, VoteError> {
        self.accepting(now)?;
        if choice >= self.info.candidates.len() {
            return Err(CoreError::bad("please pick a candidate").into());
        }
        let token = token.trim();
        let code = (token.len() == 7 && token.bytes().all(|b| b.is_ascii_digit()))
            .then(|| token.parse::<u32>().ok())
            .flatten()
            .ok_or(VoteError::WrongCode)?;
        let ballot = Ballot::seal(&self.ballot_key, &self.election_id(), choice as u8);
        self.store.burn_and_record(code, &ballot, now)?;
        if self.store.pending_count()? >= BALLOTS_PER_BLOCK as u64 {
            self.seal()?;
        }
        Ok(to_hex(&ballot.id))
    }

    /// Commits up to one block of waiting ballots through PBFT. Returns the new height.
    pub fn seal(&mut self) -> CoreResult<Option<u64>> {
        let ballots = self.store.pending_ballots(BALLOTS_PER_BLOCK)?;
        if ballots.is_empty() {
            return Ok(None);
        }
        let ids: Vec<BallotId> = ballots.iter().map(|b| b.id).collect();
        let started = Instant::now();
        let store = &mut self.store;
        let mut save_error = None;
        // The block is written to disk before the chain in memory changes, so a failed write
        // can never leave the same votes waiting to be put into a second block.
        let result = self.cluster.propose_with(encode_block(&ballots), |block, cert| {
            store
                .commit_block(block, cert, &ids)
                .inspect_err(|e| save_error = Some(e.clone()))
        });
        self.last_round_micros = Some(started.elapsed().as_micros());
        self.last_round = result.log;
        if let Some(err) = save_error {
            return Err(err.into());
        }
        Ok(result.committed.map(|(block, _)| block.index))
    }

    fn set_status(&mut self, status: Status) -> CoreResult<()> {
        self.store.set_meta("status", status.as_str().as_bytes())?;
        self.status = status;
        Ok(())
    }

    pub fn start(&mut self) -> CoreResult<()> {
        if self.status != Status::Draft {
            return Err(CoreError::conflict("voting has already started"));
        }
        self.set_status(Status::Open)
    }

    pub fn end(&mut self) -> CoreResult<()> {
        match self.status {
            Status::Draft => return Err(CoreError::conflict("voting has not started yet")),
            Status::Ended => return Err(CoreError::conflict("voting has already ended")),
            Status::Open => {}
        }
        while self.store.pending_count()? > 0 {
            if self.seal()?.is_none() {
                return Err(CoreError::conflict(
                    "cannot end voting yet: some votes are waiting and fewer than 3 checking \
                     computers are working; fix them first",
                ));
            }
        }
        self.store.clear_tokens()?;
        self.set_status(Status::Ended)
    }

    pub fn set_voters(&mut self, roll: VoterRoll, csv: &str) -> CoreResult<()> {
        if self.status != Status::Draft {
            return Err(CoreError::conflict(
                "the voter list can only change before voting starts",
            ));
        }
        self.store.set_meta("roll", &roll.to_bytes())?;
        self.store.set_meta(ROSTER, csv.as_bytes())?;
        self.roll = roll;
        Ok(())
    }

    /// The voter list for the admin export: each voter's ID, name and whether they voted.
    /// Elections made before names were kept export the IDs with empty names.
    pub fn export_voters(&self) -> CoreResult<Vec<VoterRow>> {
        let id = self.election_id();
        let rows: Vec<(String, String)> = match self.store.get_meta(ROSTER)? {
            Some(bytes) => {
                let mut reader = csv::Reader::from_reader(bytes.as_slice());
                reader
                    .records()
                    .filter_map(Result::ok)
                    .filter_map(|r| {
                        let voter = normalize_voter_id(r.get(0)?)?;
                        let name = r.get(1)?.split_whitespace().collect::<Vec<_>>().join(" ");
                        Some((voter, name))
                    })
                    .collect()
            }
            None => self.roll.ids().into_iter().map(|v| (v, String::new())).collect(),
        };
        rows.into_iter()
            .map(|(voter_id, voter_name)| {
                let dei = derive_dei(&self.secret, &id, &voter_id)
                    .ok_or_else(|| CoreError::internal("stored voter ID is not valid"))?;
                Ok(VoterRow { voted: self.store.has_voted(&dei)?, voter_id, voter_name })
            })
            .collect()
    }

    pub fn set_schedule(
        &mut self,
        starts_at: Option<u64>,
        ends_at: Option<u64>,
        now: u64,
    ) -> CoreResult<()> {
        let starts_at = match self.status {
            Status::Ended => return Err(CoreError::conflict("voting has already ended")),
            Status::Draft => starts_at,
            Status::Open if starts_at.is_some() && starts_at != self.starts_at => {
                return Err(CoreError::conflict(
                    "the start time cannot change after voting has started",
                ));
            }
            Status::Open => self.starts_at,
        };
        validate_schedule(starts_at, ends_at, now)?;
        set_time(&self.store, "starts_at", starts_at)?;
        set_time(&self.store, "ends_at", ends_at)?;
        self.starts_at = starts_at;
        self.ends_at = ends_at;
        Ok(())
    }

    /// Applies the schedule: opens a draft whose start time has come, ends an open election
    /// whose end time has passed (retrying while the checking computers lack a quorum).
    fn tick(&mut self, now: u64) {
        match self.status {
            Status::Draft if self.starts_at.is_some_and(|start| start <= now) => {
                let _ = self.start();
            }
            Status::Open if self.ends_at.is_some_and(|end| end <= now) => {
                let _ = self.end();
            }
            _ => {}
        }
    }

    /// Decrypts and counts every ballot. Only used to work out the declared result;
    /// per-candidate counts are never sent to anyone.
    fn tally(&self) -> CoreResult<Vec<u64>> {
        let mut counts = vec![0u64; self.info.candidates.len()];
        for block in &self.cluster.chain().blocks()[1..] {
            let ballots =
                decode_block(&block.data).map_err(|e| CoreError::internal(e.to_string()))?;
            for ballot in ballots {
                let choice = ballot
                    .open(&self.ballot_key, &self.election_id())
                    .map_err(|e| CoreError::internal(e.to_string()))?;
                *counts
                    .get_mut(choice as usize)
                    .ok_or_else(|| CoreError::internal("a vote names no candidate"))? += 1;
            }
        }
        Ok(counts)
    }

    /// Declares the result of an ended election, making it visible to everyone.
    pub fn declare(&mut self) -> CoreResult<()> {
        match self.status {
            Status::Ended if self.declared => {
                Err(CoreError::conflict("the result is already declared"))
            }
            Status::Ended => {
                self.store.set_meta("declared", b"1")?;
                self.declared = true;
                Ok(())
            }
            _ => Err(CoreError::conflict("end voting before declaring the result")),
        }
    }

    /// The declared result: only who won and by how many votes, never the full counts.
    pub fn results(&self) -> CoreResult<ResultView> {
        if !self.declared {
            let message = if self.status == Status::Ended {
                "the result has not been declared yet"
            } else {
                "the result will be declared after voting ends"
            };
            return Err(CoreError::new(Kind::Forbidden, message));
        }
        let counts = self.tally()?;
        let top = counts.iter().copied().max().unwrap_or(0);
        if top == 0 {
            return Ok(ResultView { title: self.info.title.clone(), outcome: Outcome::NoVotes });
        }
        let leaders: Vec<String> = self
            .info
            .candidates
            .iter()
            .zip(&counts)
            .filter(|(_, votes)| **votes == top)
            .map(|(name, _)| name.clone())
            .collect();
        if leaders.len() > 1 {
            return Ok(ResultView { title: self.info.title.clone(), outcome: Outcome::Tie(leaders) });
        }
        let runner_up = counts
            .iter()
            .copied()
            .filter(|&v| v < top)
            .max()
            .unwrap_or(0);
        Ok(ResultView {
            title: self.info.title.clone(),
            outcome: Outcome::Winner { name: leaders[0].clone(), margin: top - runner_up },
        })
    }

    pub fn chain_view(&self, now: u64) -> CoreResult<ChainView> {
        let chain = self.cluster.chain();
        let blocks = chain
            .blocks()
            .iter()
            .rev()
            .take(MAX_CHAIN_VIEW)
            .map(|block| BlockView {
                height: block.index,
                hash: to_hex(&block.hash),
                prev_hash: to_hex(&block.prev_hash),
                timestamp: block.timestamp,
                ballots: match block.index {
                    0 => 0,
                    _ => decode_block(&block.data).map_or(0, |b| b.len() as u64),
                },
                signers: match block.index {
                    0 => Vec::new(),
                    h => self.cluster.certificates()[h as usize - 1]
                        .signatures
                        .iter()
                        .map(|s| s.validator)
                        .collect(),
                },
            })
            .collect();
        Ok(ChainView {
            election: self.summary(now)?,
            chain_id: to_hex(&self.election_id()),
            height: chain.tip().index,
            blocks,
            pending: self.store.pending_count()?,
        })
    }

    /// Where a ballot is, if it belongs to this election.
    fn receipt(&self, id: &BallotId) -> CoreResult<Option<Receipt>> {
        let found = |status| Receipt {
            status,
            election_id: self.id.clone(),
            election: self.info.title.clone(),
        };
        for block in &self.cluster.chain().blocks()[1..] {
            if let Ok(ballots) = decode_block(&block.data)
                && ballots.iter().any(|b| b.id == *id)
            {
                return Ok(Some(found(ReceiptStatus::OnChain { height: block.index })));
            }
        }
        Ok(self.store.is_pending(id)?.then(|| found(ReceiptStatus::Pending)))
    }

    pub fn audit(&self) -> CoreResult<AuditReport> {
        let started = Instant::now();
        let chain_valid = self.cluster.is_valid();
        let ballots_decode = self.cluster.chain().blocks()[1..]
            .iter()
            .all(|b| decode_block(&b.data).is_ok());
        let on_chain = self.ballots_on_chain() as u64;
        let pending = self.store.pending_count()?;
        let voted = self.store.voted_count()?;
        Ok(AuditReport {
            chain_valid,
            ballots_well_formed: ballots_decode,
            ballots_on_chain: on_chain,
            pending,
            voters_marked_voted: voted,
            counts_consistent: on_chain + pending == voted,
            audit_millis: started.elapsed().as_millis() as u64,
        })
    }

    pub fn validators_view(&self, now: u64) -> ValidatorsView {
        ValidatorsView {
            nodes: (0..NODES)
                .map(|node| NodeView {
                    id: node as u32,
                    state: self.cluster.state(node).as_str(),
                    height: self.cluster.replica_height(node),
                })
                .collect(),
            quorum: QUORUM as u32,
            faults_tolerated: pbft::FAULTS as u32,
            last_round: self.last_round.clone(),
            last_round_micros: self.last_round_micros.map(|m| m as u64),
            active_tokens: self.store.active_tokens(now).unwrap_or(0),
            startup_millis: self.startup_millis as u64,
        }
    }

    /// Sets one node's state and catches the others up; returns the updated view.
    pub fn set_validator(&mut self, node: usize, state: &str, now: u64) -> CoreResult<ValidatorsView> {
        let state = NodeState::parse(state)
            .ok_or_else(|| CoreError::bad("choose working, switched off or cheating"))?;
        if node >= NODES {
            return Err(CoreError::new(Kind::NotFound, "there is no such computer"));
        }
        self.last_round = self.cluster.set_state(node, state);
        Ok(self.validators_view(now))
    }
}

/// One polling station: many elections, one admin account, one wrong-code lockout.
pub struct Station {
    elections_dir: PathBuf,
    ttl: u64,
    elections: RwLock<BTreeMap<String, Arc<Mutex<Election>>>>,
    guard: Mutex<GuessGuard>,
    pub startup_millis: u128,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

impl Station {
    /// Loads every election in the data directory; refuses to start if any fails its checks.
    pub fn open(config: &Config) -> Result<Arc<Self>, String> {
        config.validate()?;
        let started = Instant::now();
        private_dir(&config.data_dir)?;
        let elections_dir = config.data_dir.join(ELECTIONS_DIR);
        private_dir(&elections_dir)?;
        let mut elections = BTreeMap::new();
        let entries = std::fs::read_dir(&elections_dir)
            .map_err(|e| format!("cannot read {}: {e}", elections_dir.display()))?;
        for entry in entries.flatten() {
            let id = entry.file_name().to_string_lossy().to_string();
            if !valid_election_id(&id) || !entry.path().join(DB_FILE).exists() {
                continue;
            }
            match Election::open(&entry.path(), &id, config.token_ttl_secs) {
                Ok(election) => {
                    elections.insert(id, Arc::new(Mutex::new(election)));
                }
                Err(err) if err == "the election was never fully created" => {}
                Err(err) => return Err(format!("election {id}: {err}")),
            }
        }
        Ok(Arc::new(Self {
            elections_dir,
            ttl: config.token_ttl_secs,
            elections: RwLock::new(elections),
            guard: Mutex::new(GuessGuard::new()),
            startup_millis: started.elapsed().as_millis(),
        }))
    }

    fn all(&self) -> Vec<Arc<Mutex<Election>>> {
        self.elections
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .cloned()
            .collect()
    }

    fn get(&self, id: &str) -> CoreResult<Arc<Mutex<Election>>> {
        let not_found = || CoreError::new(Kind::NotFound, "there is no such election");
        if !valid_election_id(id) {
            return Err(not_found());
        }
        self.elections
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(id)
            .cloned()
            .ok_or_else(not_found)
    }

    pub fn election_count(&self) -> usize {
        self.elections
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .len()
    }

    pub fn list(&self, now: u64) -> CoreResult<Vec<Summary>> {
        let mut summaries = Vec::new();
        for election in self.all() {
            summaries.push(lock(&election).summary(now)?);
        }
        summaries.sort_by_key(|s| std::cmp::Reverse(s.created_at));
        Ok(summaries)
    }

    pub fn create(&self, new: NewElection, now: u64) -> CoreResult<Summary> {
        let title = new.title.trim().to_string();
        let candidates: Vec<String> = new
            .candidates
            .iter()
            .map(|c| c.trim().to_string())
            .filter(|c| !c.is_empty())
            .collect();
        validate_settings(&title, &candidates)?;
        validate_schedule(new.starts_at, new.ends_at, now)?;
        let roll = parse_voters(&new.voter_csv)?;
        let new = NewElection {
            title,
            candidates,
            ..new
        };

        let id = to_hex(&crate::random::<8>());
        let election = Election::create(
            &self.elections_dir.join(&id),
            &id,
            &new,
            &roll,
            self.ttl,
            now,
        )
        .map_err(CoreError::internal)?;
        let summary = election.summary(now)?;
        self.elections
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id, Arc::new(Mutex::new(election)));
        Ok(summary)
    }

    /// Deletes a draft election and its files. Elections that have opened are kept as records.
    pub fn delete(&self, id: &str) -> CoreResult<()> {
        let election = self.get(id)?;
        let mut map = self.elections.write().unwrap_or_else(|e| e.into_inner());
        if lock(&election).status != Status::Draft {
            return Err(CoreError::conflict(
                "only elections that have not started can be deleted",
            ));
        }
        map.remove(id);
        drop(map);
        drop(election);
        std::fs::remove_dir_all(self.elections_dir.join(id))
            .map_err(|e| CoreError::internal(format!("could not delete the election files: {e}")))
    }

    /// Casts a vote; returns the receipt (the random ballot ID, hex).
    pub fn vote(&self, id: &str, token: &str, choice: usize, now: u64) -> CoreResult<String> {
        if let Some(wait) = lock(&self.guard).locked(now) {
            return Err(CoreError::new(
                Kind::TooManyRequests,
                format!("too many wrong voting codes; voting is locked for {wait} seconds"),
            ));
        }
        let election = self.get(id)?;
        let result = lock(&election).vote(token, choice, now);
        match result {
            Ok(value) => Ok(value),
            Err(VoteError::Api(err)) => Err(err),
            Err(VoteError::WrongCode) => {
                lock(&self.guard).record_failure(now);
                Err(StoreError::InvalidToken.into())
            }
        }
    }

    /// Finds a ballot by receipt in any election; `None` if it is nowhere.
    pub fn receipt(&self, ballot_hex: &str) -> CoreResult<Option<Receipt>> {
        let id: BallotId = from_hex(ballot_hex)
            .and_then(|v| v.try_into().ok())
            .ok_or_else(|| CoreError::bad("a receipt number has 64 letters and digits"))?;
        for election in self.all() {
            if let Some(found) = lock(&election).receipt(&id)? {
                return Ok(Some(found));
            }
        }
        Ok(None)
    }

    /// Applies schedules for every election. Called every second by the server.
    pub fn tick(&self, now: u64) {
        for election in self.all() {
            lock(&election).tick(now);
        }
    }

    /// Saves waiting votes for every open election.
    pub fn seal_all(&self) {
        for election in self.all() {
            let mut election = lock(&election);
            if election.status == Status::Open
                && let Err(err) = election.seal()
            {
                eprintln!(
                    "saving votes for election {} failed: {}",
                    election.id, err.message
                );
            }
        }
    }

    pub fn admin_status(&self, now: u64) -> AdminStatus {
        let guard = lock(&self.guard);
        AdminStatus {
            lockout_secs: guard.locked(now),
            recent_wrong_codes: guard.recent_failures(now) as u64,
        }
    }

    /// Runs `work` on one election while holding its lock.
    pub fn with<T>(&self, id: &str, work: impl FnOnce(&mut Election) -> CoreResult<T>) -> CoreResult<T> {
        let election = self.get(id)?;
        let mut election = lock(&election);
        work(&mut election)
    }

    /// An admin action on one election; answers with its updated summary.
    pub fn admin(
        &self,
        id: &str,
        action: impl FnOnce(&mut Election, u64) -> CoreResult<()>,
    ) -> CoreResult<Summary> {
        let now = now();
        self.with(id, |e| {
            action(e, now)?;
            e.summary(now)
        })
    }
}

