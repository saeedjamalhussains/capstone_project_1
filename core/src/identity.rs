//! Dynamic Election Identities (DEI).
//!
//! A DEI is a one-time pseudonym for one voter in one election:
//! `SHA3-512(domain ‖ election_secret ‖ election_id ‖ len ‖ normalized voter_id)`.
//! The same voter always gets the same DEI within an election, so double voting is caught,
//! but the DEI reveals nothing about the voter and differs between elections. The secret salt
//! stops anyone holding the voter roll from recomputing DEIs by brute force.

use crate::Hash;
use crate::roll::normalize_voter_id;
use sha3::{Digest, Sha3_512};

pub const DEI_LEN: usize = 64;
pub type Dei = [u8; DEI_LEN];

const DEI_DOMAIN: &[u8] = b"TSBTCHAIN/DEI/v1";

crate::secret_key!(
    /// The per-election salt that keeps DEIs from being recomputed from the voter roll.
    ElectionSecret
);

/// Derives the voter's DEI, or `None` if the voter ID is malformed.
pub fn derive_dei(secret: &ElectionSecret, election_id: &Hash, voter_id: &str) -> Option<Dei> {
    let id = normalize_voter_id(voter_id)?;
    let mut hasher = Sha3_512::new();
    hasher.update(DEI_DOMAIN);
    hasher.update(secret.0);
    hasher.update(election_id);
    hasher.update((id.len() as u64).to_be_bytes());
    hasher.update(id.as_bytes());
    Some(hasher.finalize().into())
}
