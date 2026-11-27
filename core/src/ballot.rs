//! Encrypted, fixed-size ballots and their packing into block data.
//!
//! A ballot is `ballot_id[32] ‖ nonce[24] ‖ XChaCha20-Poly1305(choice)[17]`. The ballot ID is
//! random (it is the voter's receipt) and is not derived from the voter's token, which is short
//! enough to brute-force out of a hash. The associated data binds each ciphertext to its
//! election and ballot ID, so ciphertexts cannot be moved. Every ballot is the same size, so a
//! choice cannot be guessed from length.

use crate::{Hash, MAX_DATA_LEN};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use std::fmt;

pub const BALLOT_ID_LEN: usize = 32;
const NONCE_LEN: usize = 24;
const CIPHERTEXT_LEN: usize = 1 + 16;
pub const BALLOT_LEN: usize = BALLOT_ID_LEN + NONCE_LEN + CIPHERTEXT_LEN;

const BLOCK_MAGIC: &[u8; 4] = b"TSBT";
const BLOCK_HEADER_LEN: usize = BLOCK_MAGIC.len() + 4;
pub const BALLOTS_PER_BLOCK: usize = (MAX_DATA_LEN - BLOCK_HEADER_LEN) / BALLOT_LEN;
pub const MAX_CANDIDATES: usize = 64;

const AAD_DOMAIN: &[u8] = b"TSBTCHAIN/BALLOT-AAD/v1";

pub type BallotId = [u8; BALLOT_ID_LEN];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BallotError {
    Malformed,
    DecryptFailed,
}

impl fmt::Display for BallotError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Malformed => write!(f, "ballot data is malformed"),
            Self::DecryptFailed => write!(f, "ballot failed to decrypt or was altered"),
        }
    }
}

impl std::error::Error for BallotError {}

crate::secret_key!(
    /// The election's ballot encryption key (XChaCha20-Poly1305).
    BallotKey
);

impl BallotKey {
    fn cipher(&self) -> XChaCha20Poly1305 {
        XChaCha20Poly1305::new(&self.0.into())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ballot {
    pub id: BallotId,
    nonce: [u8; NONCE_LEN],
    ciphertext: [u8; CIPHERTEXT_LEN],
}

impl Ballot {
    /// Encrypts `choice` (a candidate index) under a fresh random ballot ID and nonce.
    pub fn seal(key: &BallotKey, election_id: &Hash, choice: u8) -> Self {
        let id: BallotId = crate::random();
        let nonce: [u8; NONCE_LEN] = crate::random();
        let aad = aad(election_id, &id);
        let sealed = key
            .cipher()
            .encrypt(
                XNonce::from_slice(&nonce),
                Payload {
                    msg: &[choice],
                    aad: &aad,
                },
            )
            .expect("encrypting one byte cannot fail");
        let ciphertext = sealed
            .try_into()
            .expect("one byte plus a 16-byte tag is 17 bytes");
        Self {
            id,
            nonce,
            ciphertext,
        }
    }

    pub fn open(&self, key: &BallotKey, election_id: &Hash) -> Result<u8, BallotError> {
        let aad = aad(election_id, &self.id);
        let plain = key
            .cipher()
            .decrypt(
                XNonce::from_slice(&self.nonce),
                Payload {
                    msg: &self.ciphertext,
                    aad: &aad,
                },
            )
            .map_err(|_| BallotError::DecryptFailed)?;
        match plain.as_slice() {
            [choice] => Ok(*choice),
            _ => Err(BallotError::Malformed),
        }
    }

    pub fn to_bytes(&self) -> [u8; BALLOT_LEN] {
        let mut out = [0; BALLOT_LEN];
        out[..BALLOT_ID_LEN].copy_from_slice(&self.id);
        out[BALLOT_ID_LEN..BALLOT_ID_LEN + NONCE_LEN].copy_from_slice(&self.nonce);
        out[BALLOT_ID_LEN + NONCE_LEN..].copy_from_slice(&self.ciphertext);
        out
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, BallotError> {
        if bytes.len() != BALLOT_LEN {
            return Err(BallotError::Malformed);
        }
        let (id, rest) = bytes.split_at(BALLOT_ID_LEN);
        let (nonce, ciphertext) = rest.split_at(NONCE_LEN);
        Ok(Self {
            id: id.try_into().expect("split at ballot id length"),
            nonce: nonce.try_into().expect("split at nonce length"),
            ciphertext: ciphertext.try_into().expect("remaining ciphertext length"),
        })
    }
}

fn aad(election_id: &Hash, id: &BallotId) -> Vec<u8> {
    let mut aad = Vec::with_capacity(AAD_DOMAIN.len() + 32 + BALLOT_ID_LEN);
    aad.extend_from_slice(AAD_DOMAIN);
    aad.extend_from_slice(election_id);
    aad.extend_from_slice(id);
    aad
}

/// Packs ballots into block data: `"TSBT" ‖ count:u32 ‖ ballots`.
pub fn encode_block(ballots: &[Ballot]) -> Vec<u8> {
    assert!(
        ballots.len() <= BALLOTS_PER_BLOCK,
        "too many ballots for one block"
    );
    let mut data = Vec::with_capacity(BLOCK_HEADER_LEN + ballots.len() * BALLOT_LEN);
    data.extend_from_slice(BLOCK_MAGIC);
    data.extend_from_slice(&(ballots.len() as u32).to_be_bytes());
    for ballot in ballots {
        data.extend_from_slice(&ballot.to_bytes());
    }
    data
}

pub fn decode_block(data: &[u8]) -> Result<Vec<Ballot>, BallotError> {
    let (header, body) = data
        .split_at_checked(BLOCK_HEADER_LEN)
        .ok_or(BallotError::Malformed)?;
    if &header[..4] != BLOCK_MAGIC {
        return Err(BallotError::Malformed);
    }
    let count = u32::from_be_bytes(header[4..].try_into().expect("4-byte count")) as usize;
    if count > BALLOTS_PER_BLOCK || body.len() != count * BALLOT_LEN {
        return Err(BallotError::Malformed);
    }
    body.as_chunks::<BALLOT_LEN>()
        .0
        .iter()
        .map(|chunk| Ballot::from_bytes(chunk))
        .collect()
}
