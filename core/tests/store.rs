use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Barrier};
use tsbtchain::Blockchain;
use tsbtchain::ballot::{Ballot, BallotKey};
use tsbtchain::identity::Dei;
use tsbtchain::pbft::{Cluster, generate_keys};
use tsbtchain::store::{GuessGuard, MAX_ACTIVE_TOKENS, Store, StoreError, TOKEN_MAX, TOKEN_MIN};

const NOW: u64 = 1_000_000;
const TTL: u64 = 120;
const ELECTION: [u8; 32] = [3; 32];

fn temp_db() -> PathBuf {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "tsbtchain-store-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("test.db")
}

fn dei(n: u8) -> Dei {
    [n; 64]
}

fn ballot() -> Ballot {
    Ballot::seal(&BallotKey::from_bytes([9; 32]), &ELECTION, 0)
}

#[test]
fn issues_unique_seven_digit_tokens_up_to_the_station_limit() {
    let mut store = Store::open(&temp_db()).unwrap();
    let mut codes = Vec::new();
    for n in 0..MAX_ACTIVE_TOKENS as u8 {
        let token = store.issue_token(&dei(n), NOW, TTL).unwrap();
        assert!((TOKEN_MIN..=TOKEN_MAX).contains(&token.code));
        assert_eq!(format!("{:07}", token.code).len(), 7);
        assert_eq!(token.expires_at, NOW + TTL);
        codes.push(token.code);
    }
    codes.sort();
    codes.dedup();
    assert_eq!(codes.len(), MAX_ACTIVE_TOKENS as usize);
    assert_eq!(
        store.issue_token(&dei(200), NOW, TTL),
        Err(StoreError::StationBusy)
    );
    // Once tokens expire, the station frees up.
    assert!(store.issue_token(&dei(200), NOW + TTL, TTL).is_ok());
}

#[test]
fn one_active_token_per_voter() {
    let mut store = Store::open(&temp_db()).unwrap();
    store.issue_token(&dei(1), NOW, TTL).unwrap();
    assert_eq!(
        store.issue_token(&dei(1), NOW + 1, TTL),
        Err(StoreError::TokenActive)
    );
}

#[test]
fn expired_token_is_rejected_and_voter_can_get_a_new_one() {
    let mut store = Store::open(&temp_db()).unwrap();
    let token = store.issue_token(&dei(1), NOW, TTL).unwrap();
    assert_eq!(
        store.burn_and_record(token.code, &ballot(), NOW + TTL),
        Err(StoreError::InvalidToken)
    );
    let fresh = store.issue_token(&dei(1), NOW + TTL, TTL).unwrap();
    assert!(
        store
            .burn_and_record(fresh.code, &ballot(), NOW + TTL + 1)
            .is_ok()
    );
}

#[test]
fn burned_token_is_destroyed_and_voter_is_marked() {
    let mut store = Store::open(&temp_db()).unwrap();
    let token = store.issue_token(&dei(1), NOW, TTL).unwrap();
    let wrong = if token.code == TOKEN_MIN {
        TOKEN_MAX
    } else {
        TOKEN_MIN
    };
    assert_eq!(
        store.burn_and_record(wrong, &ballot(), NOW),
        Err(StoreError::InvalidToken)
    );
    store.burn_and_record(token.code, &ballot(), NOW).unwrap();
    assert_eq!(
        store.burn_and_record(token.code, &ballot(), NOW),
        Err(StoreError::InvalidToken)
    );
    assert_eq!(
        store.issue_token(&dei(1), NOW, TTL),
        Err(StoreError::AlreadyVoted)
    );
    assert!(store.has_voted(&dei(1)).unwrap());
    assert!(!store.has_voted(&dei(2)).unwrap());
    assert_eq!(store.voted_count().unwrap(), 1);
    assert_eq!(store.pending_count().unwrap(), 1);
    assert_eq!(store.active_tokens(NOW).unwrap(), 0);
}

#[test]
fn concurrent_burns_of_one_token_succeed_exactly_once() {
    let path = temp_db();
    let code = Store::open(&path)
        .unwrap()
        .issue_token(&dei(1), NOW, TTL)
        .unwrap()
        .code;
    let threads = 16;
    let barrier = Arc::new(Barrier::new(threads));
    let handles: Vec<_> = (0..threads)
        .map(|_| {
            let path = path.clone();
            let barrier = barrier.clone();
            std::thread::spawn(move || {
                let mut store = Store::open(&path).unwrap();
                barrier.wait();
                store.burn_and_record(code, &ballot(), NOW)
            })
        })
        .collect();
    let results: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
    assert!(
        results
            .iter()
            .filter(|r| r.is_err())
            .all(|r| *r == Err(StoreError::InvalidToken))
    );
    let store = Store::open(&path).unwrap();
    assert_eq!(store.pending_count().unwrap(), 1);
    assert_eq!(store.voted_count().unwrap(), 1);
}

#[test]
fn ballots_are_stored_without_any_link_to_the_voter() {
    let path = temp_db();
    let mut store = Store::open(&path).unwrap();
    let token = store.issue_token(&dei(0x5A), NOW, TTL).unwrap();
    store.burn_and_record(token.code, &ballot(), NOW).unwrap();

    let conn = rusqlite::Connection::open(&path).unwrap();
    let columns = |table: &str| -> Vec<String> {
        let mut stmt = conn
            .prepare(&format!("PRAGMA table_info({table})"))
            .unwrap();
        stmt.query_map([], |row| row.get::<_, String>(1))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    assert_eq!(columns("pending_ballots"), ["ballot_id", "ballot"]);
    assert_eq!(columns("voted"), ["dei"]);
    let tokens: i64 = conn
        .query_row("SELECT COUNT(*) FROM tokens", [], |r| r.get(0))
        .unwrap();
    assert_eq!(tokens, 0);
}

#[test]
fn pending_ballots_come_out_sorted_by_random_id() {
    let mut store = Store::open(&temp_db()).unwrap();
    for n in 0..10 {
        let token = store.issue_token(&dei(n), NOW, TTL).unwrap();
        store.burn_and_record(token.code, &ballot(), NOW).unwrap();
    }
    let ids: Vec<_> = store
        .pending_ballots(100)
        .unwrap()
        .iter()
        .map(|b| b.id)
        .collect();
    let mut sorted = ids.clone();
    sorted.sort();
    assert_eq!(ids, sorted);
    assert_eq!(ids.len(), 10);
}

#[test]
fn committed_blocks_round_trip() {
    let mut store = Store::open(&temp_db()).unwrap();
    let chain = Blockchain::new(0, b"store test".to_vec()).unwrap();
    let mut cluster = Cluster::new(generate_keys(), chain, vec![]).unwrap();
    let token = store.issue_token(&dei(1), NOW, TTL).unwrap();
    let ballot = ballot();
    store.burn_and_record(token.code, &ballot, NOW).unwrap();

    let data = tsbtchain::ballot::encode_block(std::slice::from_ref(&ballot));
    let (block, cert) = cluster.propose(data).committed.unwrap();
    store.commit_block(&block, &cert, &[ballot.id]).unwrap();

    assert_eq!(store.pending_count().unwrap(), 0);
    assert_eq!(store.load_blocks().unwrap(), vec![(block, cert)]);
}

#[test]
fn guess_guard_locks_after_five_wrong_tokens() {
    let mut guard = GuessGuard::new();
    for i in 0..4 {
        guard.record_failure(NOW + i);
    }
    assert_eq!(guard.locked(NOW + 4), None);
    guard.record_failure(NOW + 4);
    assert_eq!(guard.locked(NOW + 4), Some(60));
    assert_eq!(guard.locked(NOW + 64), None);

    // Failures spread over more than a minute never lock.
    let mut slow = GuessGuard::new();
    for i in 0..10 {
        slow.record_failure(NOW + i * 61);
        assert_eq!(slow.locked(NOW + i * 61), None);
    }
}
