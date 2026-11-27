//! TSBTChain: a private blockchain for elections.
//!
//! This module is the chain itself. Security properties:
//! - Every block commits to its parent, its data, and its position via domain-separated SHA-256.
//! - Optional proof-of-work: rewriting history means redoing the work for every later block.
//!   Under PBFT ([`pbft`]) the difficulty can be 0, since commit certificates protect blocks.
//! - The genesis hash identifies the chain; its data (a random election nonce, title and
//!   candidates) makes it unique, and blocks from a chain with another genesis are rejected.
//! - Every block, local or received, goes through the same full validation before it is appended.

pub mod ballot;
pub mod engine;
pub mod identity;
pub mod pbft;
pub mod roll;
pub mod rpc;
pub mod store;

use rand_core::{OsRng, RngCore};
use sha2::{Digest, Sha256};
use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

pub type Hash = [u8; 32];

pub const MAX_DATA_LEN: usize = 64 * 1024;
pub const MAX_DIFFICULTY: u32 = 32;
/// How far into the future a block timestamp may be, in seconds.
pub const MAX_FUTURE_DRIFT: u64 = 2 * 60 * 60;

const BLOCK_DOMAIN: &[u8] = b"TSBTCHAIN/BLOCK/v1";

pub fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn from_hex(hex: &str) -> Option<Vec<u8>> {
    if !hex.len().is_multiple_of(2) {
        return None;
    }
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok())
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChainError {
    InvalidDifficulty,
    InvalidGenesis,
    InvalidIndex,
    InvalidPrevHash,
    InvalidTimestamp,
    InvalidHash,
    InsufficientWork,
    DataTooLarge,
    MiningExhausted,
}

impl fmt::Display for ChainError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidDifficulty => write!(
                f,
                "difficulty must match the chain and be at most {MAX_DIFFICULTY}"
            ),
            Self::InvalidGenesis => write!(f, "genesis block does not match"),
            Self::InvalidIndex => write!(f, "block index is not the next height"),
            Self::InvalidPrevHash => write!(f, "block does not link to the chain tip"),
            Self::InvalidTimestamp => write!(f, "block timestamp is out of range"),
            Self::InvalidHash => write!(f, "block hash does not match its contents"),
            Self::InsufficientWork => write!(f, "block hash does not meet the difficulty"),
            Self::DataTooLarge => write!(f, "block data exceeds {MAX_DATA_LEN} bytes"),
            Self::MiningExhausted => write!(f, "no nonce satisfied the difficulty"),
        }
    }
}

impl std::error::Error for ChainError {}

pub type Result<T> = std::result::Result<T, ChainError>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    pub index: u64,
    pub timestamp: u64,
    pub prev_hash: Hash,
    pub difficulty: u32,
    pub data: Vec<u8>,
    pub nonce: u64,
    pub hash: Hash,
}

impl Block {
    /// Searches for a nonce whose block hash meets `difficulty`.
    pub fn mine(
        index: u64,
        timestamp: u64,
        prev_hash: Hash,
        difficulty: u32,
        data: Vec<u8>,
    ) -> Result<Self> {
        let prefix = header_hasher(index, timestamp, &prev_hash, difficulty, &data);
        for nonce in 0..=u64::MAX {
            let hash = finish_hash(&prefix, nonce);
            if leading_zero_bits(&hash) >= difficulty {
                return Ok(Self {
                    index,
                    timestamp,
                    prev_hash,
                    difficulty,
                    data,
                    nonce,
                    hash,
                });
            }
        }
        Err(ChainError::MiningExhausted)
    }

    pub fn compute_hash(&self) -> Hash {
        let prefix = header_hasher(
            self.index,
            self.timestamp,
            &self.prev_hash,
            self.difficulty,
            &self.data,
        );
        finish_hash(&prefix, self.nonce)
    }

    fn genesis(difficulty: u32, data: Vec<u8>) -> Self {
        // No work required; the genesis data (e.g. a random election nonce) makes the
        // genesis hash, and so the chain id, unique to one chain.
        let mut block = Self {
            index: 0,
            timestamp: 0,
            prev_hash: [0; 32],
            difficulty,
            data,
            nonce: 0,
            hash: [0; 32],
        };
        block.hash = block.compute_hash();
        block
    }
}

fn header_hasher(
    index: u64,
    timestamp: u64,
    prev_hash: &Hash,
    difficulty: u32,
    data: &[u8],
) -> Sha256 {
    let mut hasher = Sha256::new();
    hasher.update(BLOCK_DOMAIN);
    hasher.update(index.to_be_bytes());
    hasher.update(timestamp.to_be_bytes());
    hasher.update(prev_hash);
    hasher.update(difficulty.to_be_bytes());
    hasher.update((data.len() as u64).to_be_bytes());
    hasher.update(data);
    hasher
}

fn finish_hash(prefix: &Sha256, nonce: u64) -> Hash {
    let mut hasher = prefix.clone();
    hasher.update(nonce.to_be_bytes());
    hasher.finalize().into()
}

fn leading_zero_bits(hash: &Hash) -> u32 {
    let mut bits = 0;
    for byte in hash {
        if *byte == 0 {
            bits += 8;
        } else {
            return bits + byte.leading_zeros();
        }
    }
    bits
}

/// Seconds since the Unix epoch.
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// `N` bytes from the operating system's secure random source.
pub fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    OsRng.fill_bytes(&mut bytes);
    bytes
}

/// Compares secrets without an early exit, so timing does not reveal where they differ.
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let diff = a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y));
    std::hint::black_box(diff) == 0
}

/// Declares a 32-byte secret key type that is random by default and never printed.
macro_rules! secret_key {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(Clone)]
        pub struct $name([u8; 32]);

        impl $name {
            pub fn generate() -> Self {
                Self($crate::random())
            }

            pub fn from_bytes(bytes: [u8; 32]) -> Self {
                Self(bytes)
            }

            pub fn as_bytes(&self) -> &[u8; 32] {
                &self.0
            }
        }

        impl std::fmt::Debug for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                write!(f, "{}(<redacted>)", stringify!($name))
            }
        }
    };
}
pub(crate) use secret_key;

#[derive(Clone, Debug)]
pub struct Blockchain {
    blocks: Vec<Block>,
    difficulty: u32,
}

impl Blockchain {
    pub fn new(difficulty: u32, genesis_data: Vec<u8>) -> Result<Self> {
        if difficulty > MAX_DIFFICULTY {
            return Err(ChainError::InvalidDifficulty);
        }
        if genesis_data.len() > MAX_DATA_LEN {
            return Err(ChainError::DataTooLarge);
        }
        Ok(Self {
            blocks: vec![Block::genesis(difficulty, genesis_data)],
            difficulty,
        })
    }

    /// Rebuilds a chain from untrusted blocks, validating every one against the expected genesis.
    pub fn from_blocks(blocks: Vec<Block>, difficulty: u32, genesis_data: Vec<u8>) -> Result<Self> {
        let mut chain = Self::new(difficulty, genesis_data)?;
        let mut blocks = blocks.into_iter();
        if blocks.next().as_ref() != Some(chain.tip()) {
            return Err(ChainError::InvalidGenesis);
        }
        for block in blocks {
            chain.add_block(block)?;
        }
        Ok(chain)
    }

    pub fn chain_id(&self) -> Hash {
        self.blocks[0].hash
    }

    pub fn blocks(&self) -> &[Block] {
        &self.blocks
    }

    pub fn tip(&self) -> &Block {
        self.blocks.last().expect("chain always contains genesis")
    }

    pub fn genesis_data(&self) -> &[u8] {
        &self.blocks[0].data
    }

    /// Mines `data` into a new block on the tip.
    pub fn add_data(&mut self, data: Vec<u8>) -> Result<&Block> {
        let block = self.next_block(data)?;
        self.add_block(block)?;
        Ok(self.tip())
    }

    /// Mines `data` into a block that would extend the tip, without appending it.
    pub fn next_block(&self, data: Vec<u8>) -> Result<Block> {
        if data.len() > MAX_DATA_LEN {
            return Err(ChainError::DataTooLarge);
        }
        let tip = self.tip();
        Block::mine(
            tip.index + 1,
            now().max(tip.timestamp),
            tip.hash,
            self.difficulty,
            data,
        )
    }

    /// Fully validates a block against the current tip, then appends it.
    pub fn add_block(&mut self, block: Block) -> Result<()> {
        self.validate_next(&block)?;
        self.blocks.push(block);
        Ok(())
    }

    /// Fully validates a block as the next block on the tip, without appending it.
    pub fn validate_next(&self, block: &Block) -> Result<()> {
        let tip = self.tip();
        if block.index != tip.index + 1 {
            return Err(ChainError::InvalidIndex);
        }
        if block.prev_hash != tip.hash {
            return Err(ChainError::InvalidPrevHash);
        }
        if block.timestamp < tip.timestamp
            || block.timestamp > now().saturating_add(MAX_FUTURE_DRIFT)
        {
            return Err(ChainError::InvalidTimestamp);
        }
        if block.difficulty != self.difficulty {
            return Err(ChainError::InvalidDifficulty);
        }
        if block.data.len() > MAX_DATA_LEN {
            return Err(ChainError::DataTooLarge);
        }
        if block.hash != block.compute_hash() {
            return Err(ChainError::InvalidHash);
        }
        if leading_zero_bits(&block.hash) < self.difficulty {
            return Err(ChainError::InsufficientWork);
        }
        Ok(())
    }

    /// Re-validates the whole chain from genesis.
    pub fn is_valid(&self) -> bool {
        Self::from_blocks(
            self.blocks.clone(),
            self.difficulty,
            self.genesis_data().to_vec(),
        )
        .is_ok()
    }
}
