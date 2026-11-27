//! Measurements for the paper. Ignored by default; run with
//! `cargo test --release --test bench -- --ignored --nocapture --test-threads=1`.

use std::time::Instant;
use tsbtchain::Blockchain;
use tsbtchain::ballot::{BALLOTS_PER_BLOCK, Ballot, BallotKey, decode_block, encode_block};
use tsbtchain::identity::{ElectionSecret, derive_dei};
use tsbtchain::pbft::{Cluster, generate_keys};
use tsbtchain::store::Store;

const GENESIS: &[u8] = b"benchmark election";

fn build(ballots: usize, key: &BallotKey) -> (Cluster, [u8; 32 * 4]) {
    let keys = generate_keys();
    let mut key_bytes = [0u8; 128];
    for (i, k) in keys.iter().enumerate() {
        key_bytes[i * 32..(i + 1) * 32].copy_from_slice(&k.to_bytes());
    }
    let chain = Blockchain::new(0, GENESIS.to_vec()).unwrap();
    let mut cluster = Cluster::new(keys, chain, vec![]).unwrap();
    let id = cluster.chain().chain_id();
    let mut left = ballots;
    while left > 0 {
        let n = left.min(BALLOTS_PER_BLOCK);
        let batch: Vec<_> = (0..n)
            .map(|i| Ballot::seal(key, &id, (i % 3) as u8))
            .collect();
        cluster.propose(encode_block(&batch)).committed.unwrap();
        left -= n;
    }
    (cluster, key_bytes)
}

#[test]
#[ignore]
fn startup_validation_and_tally() {
    let key = BallotKey::generate();
    for ballots in [10_000, 100_000] {
        let (cluster, key_bytes) = build(ballots, &key);
        let blocks = cluster.chain().blocks().to_vec();
        let certs = cluster.certificates().to_vec();

        let started = Instant::now();
        let chain = Blockchain::from_blocks(blocks, 0, GENESIS.to_vec()).unwrap();
        let keys = std::array::from_fn(|i| {
            ed25519_dalek::SigningKey::from_bytes(
                &key_bytes[i * 32..(i + 1) * 32].try_into().unwrap(),
            )
        });
        let rebuilt = Cluster::new(keys, chain, certs).unwrap();
        let validate = started.elapsed();

        let started = Instant::now();
        let id = rebuilt.chain().chain_id();
        let mut counts = [0u64; 3];
        for block in &rebuilt.chain().blocks()[1..] {
            for ballot in decode_block(&block.data).unwrap() {
                counts[ballot.open(&key, &id).unwrap() as usize] += 1;
            }
        }
        let tally = started.elapsed();
        assert_eq!(counts.iter().sum::<u64>(), ballots as u64);
        println!(
            "{ballots} ballots in {} blocks: re-validate chain + certificates {:.1} ms, tally {:.1} ms",
            rebuilt.chain().blocks().len() - 1,
            validate.as_secs_f64() * 1e3,
            tally.as_secs_f64() * 1e3
        );
    }
}

#[test]
#[ignore]
fn pbft_round_time() {
    let key = BallotKey::generate();
    let chain = Blockchain::new(0, GENESIS.to_vec()).unwrap();
    let mut cluster = Cluster::new(generate_keys(), chain, vec![]).unwrap();
    let id = cluster.chain().chain_id();
    let rounds = 50;
    let batch: Vec<_> = (0..BALLOTS_PER_BLOCK)
        .map(|_| Ballot::seal(&key, &id, 0))
        .collect();
    let data = encode_block(&batch);
    let started = Instant::now();
    for _ in 0..rounds {
        cluster.propose(data.clone()).committed.unwrap();
    }
    println!(
        "PBFT round with a full block ({BALLOTS_PER_BLOCK} ballots): {:.2} ms average over {rounds} rounds",
        started.elapsed().as_secs_f64() * 1e3 / rounds as f64
    );
}

#[test]
#[ignore]
fn vote_latency_on_disk() {
    let dir = std::env::temp_dir().join(format!("tsbtchain-bench-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut store = Store::open(&dir.join("bench.db")).unwrap();
    let secret = ElectionSecret::generate();
    let key = BallotKey::generate();
    let election = [1u8; 32];
    let voters = 500;
    let now = 1_000_000;

    let started = Instant::now();
    for n in 0..voters {
        let dei = derive_dei(&secret, &election, &format!("V{n}")).unwrap();
        let token = store.issue_token(&dei, now, 120).unwrap();
        let ballot = Ballot::seal(&key, &election, 0);
        store.burn_and_record(token.code, &ballot, now).unwrap();
    }
    let per_voter = started.elapsed().as_secs_f64() * 1e3 / voters as f64;
    assert_eq!(store.voted_count().unwrap(), voters as u64);
    println!(
        "Issue token + atomic burn per voter (SQLite, synchronous=FULL): {per_voter:.2} ms average over {voters} voters (~{:.0} voters/s)",
        1e3 / per_voter
    );
    let _ = std::fs::remove_dir_all(&dir);
}
