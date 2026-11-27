//! Practical Byzantine Fault Tolerance (Castro & Liskov, 1999) with four validator nodes.
//!
//! With `n = 4` nodes the cluster tolerates `f = 1` faulty node and needs a quorum of
//! `2f + 1 = 3`. Every [`Node`] holds only its own signing key and its own replica of the
//! chain; nodes talk only through signed messages, and every node checks every message it
//! receives. The [`Cluster`] is just the network between them: it delivers messages and never
//! signs anything. A round runs the three PBFT phases:
//! 1. PRE-PREPARE: the leader for this height proposes a block holding the requested batch.
//! 2. PREPARE: each node that accepts the block broadcasts a signed PREPARE for its hash.
//! 3. COMMIT: a node that sees a quorum of valid PREPAREs broadcasts a signed COMMIT; a quorum
//!    of valid COMMITs is the block's certificate, and every live node appends the block.
//!
//! The leader rotates with the block height; if a round fails (crashed or byzantine leader),
//! the next node leads a retry, a simplified view change. A node can be set to
//! [`NodeState::Crashed`] (silent) or [`NodeState::Byzantine`] (proposes altered blocks and
//! signs the wrong hash) to demonstrate fault tolerance.
//!
//! On the polling station the four nodes share one machine; on the planned offline appliance
//! each node is its own box and the network is the wired link.
//!
//! The page log uses plain words for the phases: "propose" (pre-prepare), "check" (prepare)
//! and "agree" (commit), and numbers nodes from 1 ("Computer 1" is node 0).

use crate::{Block, Blockchain, ChainError, Hash, to_hex};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use rand_core::OsRng;
use std::fmt;

pub const NODES: usize = 4;
pub const FAULTS: usize = 1;
pub const QUORUM: usize = 2 * FAULTS + 1;

const PREPARE_DOMAIN: &[u8] = b"TSBTCHAIN/PBFT-PREPARE/v1";
const COMMIT_DOMAIN: &[u8] = b"TSBTCHAIN/PBFT-COMMIT/v1";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeState {
    Honest,
    Crashed,
    Byzantine,
}

impl NodeState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Honest => "honest",
            Self::Crashed => "crashed",
            Self::Byzantine => "byzantine",
        }
    }

    /// A plain-language name for the web page.
    pub fn label(self) -> &'static str {
        match self {
            Self::Honest => "working",
            Self::Crashed => "switched off",
            Self::Byzantine => "cheating",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "honest" => Some(Self::Honest),
            "crashed" => Some(Self::Crashed),
            "byzantine" => Some(Self::Byzantine),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PbftError {
    InvalidCertificate { height: u64 },
    CertificateCount,
    Chain(ChainError),
}

impl fmt::Display for PbftError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidCertificate { height } => {
                write!(f, "commit certificate for block {height} is invalid")
            }
            Self::CertificateCount => write!(f, "every block after genesis needs one certificate"),
            Self::Chain(err) => write!(f, "{err}"),
        }
    }
}

impl std::error::Error for PbftError {}

impl From<ChainError> for PbftError {
    fn from(err: ChainError) -> Self {
        Self::Chain(err)
    }
}

/// A signed PREPARE or COMMIT message from one node.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitSignature {
    pub validator: u8,
    pub signature: [u8; 64],
}

/// Proof that a quorum of nodes committed a block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Certificate {
    pub height: u64,
    pub block_hash: Hash,
    pub signatures: Vec<CommitSignature>,
}

impl Certificate {
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(8 + 32 + 1 + self.signatures.len() * 65);
        out.extend_from_slice(&self.height.to_be_bytes());
        out.extend_from_slice(&self.block_hash);
        out.push(self.signatures.len() as u8);
        for sig in &self.signatures {
            out.push(sig.validator);
            out.extend_from_slice(&sig.signature);
        }
        out
    }

    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let height = u64::from_be_bytes(bytes.get(..8)?.try_into().ok()?);
        let block_hash = bytes.get(8..40)?.try_into().ok()?;
        let count = *bytes.get(40)? as usize;
        let rest = bytes.get(41..)?;
        if rest.len() != count * 65 {
            return None;
        }
        let signatures = rest
            .as_chunks::<65>()
            .0
            .iter()
            .map(|chunk| CommitSignature {
                validator: chunk[0],
                signature: chunk[1..].try_into().expect("64-byte signature"),
            })
            .collect();
        Some(Self {
            height,
            block_hash,
            signatures,
        })
    }
}

#[derive(Clone, Debug)]
pub struct RoundResult {
    pub committed: Option<(Block, Certificate)>,
    pub log: Vec<String>,
}

pub fn generate_keys() -> [SigningKey; NODES] {
    std::array::from_fn(|_| SigningKey::generate(&mut OsRng))
}

fn phase_message(domain: &[u8], chain_id: &Hash, height: u64, block_hash: &Hash) -> Vec<u8> {
    let mut message = Vec::with_capacity(domain.len() + 32 + 8 + 32);
    message.extend_from_slice(domain);
    message.extend_from_slice(chain_id);
    message.extend_from_slice(&height.to_be_bytes());
    message.extend_from_slice(block_hash);
    message
}

/// Counts distinct nodes with a valid signature over `message`; `None` if any entry is
/// malformed (unknown node, repeated node or bad signature).
fn count_valid(
    public_keys: &[VerifyingKey],
    message: &[u8],
    votes: &[CommitSignature],
) -> Option<usize> {
    let mut seen = [false; NODES];
    for vote in votes {
        let index = vote.validator as usize;
        let key = public_keys.get(index)?;
        if std::mem::replace(&mut seen[index], true) {
            return None;
        }
        key.verify_strict(message, &Signature::from_bytes(&vote.signature))
            .ok()?;
    }
    Some(votes.len())
}

/// Checks that `cert` holds a quorum of distinct, valid commit signatures for `block`.
pub fn verify_certificate(
    public_keys: &[VerifyingKey],
    chain_id: &Hash,
    block: &Block,
    cert: &Certificate,
) -> bool {
    if cert.height != block.index || cert.block_hash != block.hash {
        return false;
    }
    let message = phase_message(COMMIT_DOMAIN, chain_id, block.index, &block.hash);
    count_valid(public_keys, &message, &cert.signatures).is_some_and(|n| n >= QUORUM)
}

/// One validator node: its own key, its own replica, and the public keys of its peers.
struct Node {
    id: u8,
    key: SigningKey,
    peers: Vec<VerifyingKey>,
    state: NodeState,
    replica: Blockchain,
}

impl Node {
    fn name(&self) -> String {
        format!("Computer {}", self.id + 1)
    }

    fn sign(&self, domain: &[u8], height: u64, hash: &Hash) -> CommitSignature {
        let message = phase_message(domain, &self.replica.chain_id(), height, hash);
        CommitSignature {
            validator: self.id,
            signature: self.key.sign(&message).to_bytes(),
        }
    }

    /// PRE-PREPARE (leader): builds the block for the request. A cheating leader alters it.
    fn pre_prepare(&self, request: &[u8]) -> Result<Block, ChainError> {
        let mut data = request.to_vec();
        if self.state == NodeState::Byzantine {
            data.push(0xFF);
        }
        self.replica.next_block(data)
    }

    /// PREPARE: accepts a proposal only if it extends this replica and holds exactly the
    /// request the node was sent. A cheating node signs a different hash.
    fn prepare(&self, block: &Block, request: &[u8]) -> Option<CommitSignature> {
        match self.state {
            NodeState::Crashed => None,
            NodeState::Byzantine => Some(self.sign(PREPARE_DOMAIN, block.index, &[0xAB; 32])),
            NodeState::Honest => (self.replica.validate_next(block).is_ok()
                && block.data == request)
                .then(|| self.sign(PREPARE_DOMAIN, block.index, &block.hash)),
        }
    }

    /// COMMIT: sent only after checking a quorum of valid PREPAREs for this exact block.
    fn commit(&self, block: &Block, prepares: &[CommitSignature]) -> Option<CommitSignature> {
        if self.state != NodeState::Honest {
            return (self.state == NodeState::Byzantine)
                .then(|| self.sign(COMMIT_DOMAIN, block.index, &[0xAB; 32]));
        }
        let message = phase_message(
            PREPARE_DOMAIN,
            &self.replica.chain_id(),
            block.index,
            &block.hash,
        );
        let valid = prepares
            .iter()
            .filter(|p| count_valid(&self.peers, &message, std::slice::from_ref(p)).is_some())
            .count();
        (valid >= QUORUM).then(|| self.sign(COMMIT_DOMAIN, block.index, &block.hash))
    }

    /// Appends a block after checking its commit certificate itself.
    fn apply(&mut self, block: &Block, cert: &Certificate) -> bool {
        self.state != NodeState::Crashed
            && verify_certificate(&self.peers, &self.replica.chain_id(), block, cert)
            && self.replica.add_block(block.clone()).is_ok()
    }
}

/// The four nodes and the network between them, plus the committed chain and certificates.
pub struct Cluster {
    nodes: Vec<Node>,
    public_keys: Vec<VerifyingKey>,
    chain: Blockchain,
    certificates: Vec<Certificate>,
}

impl Cluster {
    /// Builds a cluster on an already-validated chain, checking every block's certificate.
    pub fn new(
        keys: [SigningKey; NODES],
        chain: Blockchain,
        certificates: Vec<Certificate>,
    ) -> Result<Self, PbftError> {
        if certificates.len() + 1 != chain.blocks().len() {
            return Err(PbftError::CertificateCount);
        }
        let public_keys: Vec<_> = keys.iter().map(SigningKey::verifying_key).collect();
        let chain_id = chain.chain_id();
        for (block, cert) in chain.blocks()[1..].iter().zip(&certificates) {
            if !verify_certificate(&public_keys, &chain_id, block, cert) {
                return Err(PbftError::InvalidCertificate {
                    height: block.index,
                });
            }
        }
        let nodes = keys
            .into_iter()
            .enumerate()
            .map(|(id, key)| Node {
                id: id as u8,
                key,
                peers: public_keys.clone(),
                state: NodeState::Honest,
                replica: chain.clone(),
            })
            .collect();
        Ok(Self {
            nodes,
            public_keys,
            chain,
            certificates,
        })
    }

    pub fn chain(&self) -> &Blockchain {
        &self.chain
    }

    pub fn certificates(&self) -> &[Certificate] {
        &self.certificates
    }

    pub fn public_keys(&self) -> &[VerifyingKey] {
        &self.public_keys
    }

    pub fn state(&self, node: usize) -> NodeState {
        self.nodes[node].state
    }

    /// The height of each node's own replica.
    pub fn replica_height(&self, node: usize) -> u64 {
        self.nodes[node].replica.tip().index
    }

    /// Re-validates the committed chain and every certificate from genesis.
    pub fn is_valid(&self) -> bool {
        self.chain.is_valid()
            && self.certificates.len() + 1 == self.chain.blocks().len()
            && self.chain.blocks()[1..]
                .iter()
                .zip(&self.certificates)
                .all(|(block, cert)| {
                    verify_certificate(&self.public_keys, &self.chain.chain_id(), block, cert)
                })
    }

    pub fn set_state(&mut self, node: usize, state: NodeState) -> Vec<String> {
        let mut log = vec![format!(
            "Computer {} is now {} (was {})",
            node + 1,
            state.label(),
            self.nodes[node].state.label()
        )];
        self.nodes[node].state = state;
        log.extend(self.catch_up());
        log
    }

    /// Sends every live node the blocks it missed; each node checks every certificate itself.
    pub fn catch_up(&mut self) -> Vec<String> {
        let mut log = Vec::new();
        for node in &mut self.nodes {
            if node.state == NodeState::Crashed {
                continue;
            }
            let start = node.replica.tip().index;
            while node.replica.tip().index < self.chain.tip().index {
                let height = node.replica.tip().index as usize + 1;
                if !node.apply(&self.chain.blocks()[height], &self.certificates[height - 1]) {
                    log.push(format!(
                        "{} could not check block {height} while catching up",
                        node.name()
                    ));
                    break;
                }
            }
            let end = node.replica.tip().index;
            if end > start {
                log.push(format!(
                    "{} caught up from {start} to {end} blocks, checking each one",
                    node.name()
                ));
            }
        }
        log
    }

    /// Runs PBFT rounds until `request` commits; see [`Cluster::propose_with`].
    pub fn propose(&mut self, request: Vec<u8>) -> RoundResult {
        self.propose_with(request, |_, _| Ok::<(), std::convert::Infallible>(()))
    }

    /// Runs PBFT rounds, rotating the leader, until `request` commits or every leader has
    /// failed. `persist` is called with the agreed block before anything changes in memory;
    /// if it fails, the round is abandoned and nothing is appended, so memory never runs ahead
    /// of what was saved.
    pub fn propose_with<E: fmt::Display>(
        &mut self,
        request: Vec<u8>,
        mut persist: impl FnMut(&Block, &Certificate) -> Result<(), E>,
    ) -> RoundResult {
        let mut log = self.catch_up();
        let height = self.chain.tip().index + 1;
        for attempt in 0..NODES {
            let leader = (height as usize + attempt) % NODES;
            log.push(format!(
                "Saving block {height}, attempt {}, led by Computer {}",
                attempt + 1,
                leader + 1
            ));
            if let Some((block, cert)) = self.round(leader, &request, &mut log) {
                if let Err(err) = persist(&block, &cert) {
                    log.push(format!("  Block {height} could not be saved to disk: {err}"));
                    break;
                }
                self.chain
                    .add_block(block.clone())
                    .expect("agreed block extends the chain");
                self.certificates.push(cert.clone());
                for node in &mut self.nodes {
                    node.apply(&block, &cert);
                }
                log.push(format!("  Block {height} saved"));
                return RoundResult {
                    committed: Some((block, cert)),
                    log,
                };
            }
            if attempt + 1 < NODES {
                log.push("The leader failed, so the next computer takes over".to_string());
            }
        }
        log.push(format!(
            "Block {height} not saved: fewer than {QUORUM} computers are working properly"
        ));
        RoundResult {
            committed: None,
            log,
        }
    }

    /// One attempt: delivers the PBFT messages between nodes and returns the agreed block.
    fn round(
        &self,
        leader: usize,
        request: &[u8],
        log: &mut Vec<String>,
    ) -> Option<(Block, Certificate)> {
        let lead = &self.nodes[leader];
        // PRE-PREPARE
        let block = match lead.state {
            NodeState::Crashed => {
                log.push(format!(
                    "  Step 1 (propose): {} is switched off, so the others time out",
                    lead.name()
                ));
                return None;
            }
            state => match lead.pre_prepare(request) {
                Ok(block) => {
                    let what = if state == NodeState::Byzantine {
                        "is cheating and changes the votes in its block"
                    } else {
                        "suggests"
                    };
                    log.push(format!(
                        "  Step 1 (propose): {} {what} block {} (fingerprint {}…)",
                        lead.name(),
                        block.index,
                        &to_hex(&block.hash)[..16]
                    ));
                    block
                }
                Err(err) => {
                    log.push(format!(
                        "  Step 1 (propose): {} could not make a block: {err}",
                        lead.name()
                    ));
                    return None;
                }
            },
        };

        // PREPARE: every node checks the proposal and broadcasts its signed answer.
        let mut prepares = Vec::new();
        for node in &self.nodes {
            let vote = node.prepare(&block, request);
            log.push(match (node.state, &vote) {
                (NodeState::Crashed, _) => {
                    format!("  Step 2 (check): {} did not answer (switched off)", node.name())
                }
                (NodeState::Byzantine, _) => {
                    format!("  Step 2 (check): {} sent a fake approval", node.name())
                }
                (_, Some(_)) => format!("  Step 2 (check): {} checked the block: OK", node.name()),
                (_, None) => format!(
                    "  Step 2 (check): {} rejected the block: the votes were changed",
                    node.name()
                ),
            });
            prepares.extend(vote);
        }

        // COMMIT: each node commits only after checking a quorum of PREPAREs itself.
        let message = phase_message(
            COMMIT_DOMAIN,
            &self.chain.chain_id(),
            block.index,
            &block.hash,
        );
        let signatures: Vec<CommitSignature> = self
            .nodes
            .iter()
            .filter_map(|node| node.commit(&block, &prepares))
            .filter(|c| count_valid(&self.public_keys, &message, std::slice::from_ref(c)).is_some())
            .collect();
        let cert = Certificate {
            height: block.index,
            block_hash: block.hash,
            signatures,
        };
        if !verify_certificate(&self.public_keys, &self.chain.chain_id(), &block, &cert) {
            log.push(format!(
                "  Step 3 (agree): only {} of the {QUORUM} signatures needed; this attempt fails",
                cert.signatures.len()
            ));
            return None;
        }
        log.push(format!(
            "  Step 3 (agree): {} of {NODES} computers signed ({QUORUM} needed): Computer {}",
            cert.signatures.len(),
            cert.signatures
                .iter()
                .map(|s| (s.validator + 1).to_string())
                .collect::<Vec<_>>()
                .join(", ")
        ));
        Some((block, cert))
    }
}
