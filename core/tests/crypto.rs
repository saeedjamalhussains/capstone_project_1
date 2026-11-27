use tsbtchain::MAX_DATA_LEN;
use tsbtchain::ballot::{
    BALLOT_LEN, BALLOTS_PER_BLOCK, Ballot, BallotError, BallotKey, decode_block, encode_block,
};
use tsbtchain::identity::{DEI_LEN, ElectionSecret, derive_dei};

const ELECTION: [u8; 32] = [7; 32];

#[test]
fn dei_is_deterministic_and_normalized() {
    let secret = ElectionSecret::generate();
    let a = derive_dei(&secret, &ELECTION, "AB1001").unwrap();
    assert_eq!(a.len(), DEI_LEN);
    assert_eq!(tsbtchain::to_hex(&a).len(), 128);
    assert_eq!(derive_dei(&secret, &ELECTION, " ab1001 ").unwrap(), a);
    assert_ne!(derive_dei(&secret, &ELECTION, "AB1002").unwrap(), a);
    assert_eq!(derive_dei(&secret, &ELECTION, "AB 1001"), None);
}

#[test]
fn dei_changes_with_election_and_secret() {
    let secret = ElectionSecret::from_bytes([1; 32]);
    let a = derive_dei(&secret, &ELECTION, "AB1001").unwrap();
    assert_ne!(derive_dei(&secret, &[8; 32], "AB1001").unwrap(), a);
    let other = ElectionSecret::from_bytes([2; 32]);
    assert_ne!(derive_dei(&other, &ELECTION, "AB1001").unwrap(), a);
    assert_eq!(format!("{secret:?}"), "ElectionSecret(<redacted>)");
}

#[test]
fn ballot_round_trips_and_has_fixed_size() {
    let key = BallotKey::generate();
    for choice in 0..4 {
        let ballot = Ballot::seal(&key, &ELECTION, choice);
        assert_eq!(ballot.to_bytes().len(), BALLOT_LEN);
        assert_eq!(ballot.open(&key, &ELECTION), Ok(choice));
    }
    let a = Ballot::seal(&key, &ELECTION, 0);
    let b = Ballot::seal(&key, &ELECTION, 0);
    assert_ne!(a.id, b.id);
    assert_ne!(a.to_bytes(), b.to_bytes());
}

#[test]
fn ballot_rejects_wrong_key_election_or_tampering() {
    let key = BallotKey::generate();
    let ballot = Ballot::seal(&key, &ELECTION, 1);
    assert_eq!(
        ballot.open(&BallotKey::generate(), &ELECTION),
        Err(BallotError::DecryptFailed)
    );
    assert_eq!(ballot.open(&key, &[8; 32]), Err(BallotError::DecryptFailed));

    let mut bytes = ballot.to_bytes();
    bytes[BALLOT_LEN - 1] ^= 1;
    let tampered = Ballot::from_bytes(&bytes).unwrap();
    assert_eq!(
        tampered.open(&key, &ELECTION),
        Err(BallotError::DecryptFailed)
    );

    let mut moved = ballot.to_bytes();
    moved[0] ^= 1;
    let moved = Ballot::from_bytes(&moved).unwrap();
    assert_eq!(moved.open(&key, &ELECTION), Err(BallotError::DecryptFailed));
}

#[test]
fn blocks_pack_and_unpack_ballots() {
    let key = BallotKey::generate();
    let ballots: Vec<_> = (0..10)
        .map(|i| Ballot::seal(&key, &ELECTION, i % 3))
        .collect();
    let data = encode_block(&ballots);
    assert_eq!(decode_block(&data).unwrap(), ballots);

    let full: Vec<_> = (0..BALLOTS_PER_BLOCK)
        .map(|_| Ballot::seal(&key, &ELECTION, 0))
        .collect();
    assert!(encode_block(&full).len() <= MAX_DATA_LEN);
    const { assert!(BALLOTS_PER_BLOCK > 800) };

    assert_eq!(decode_block(b"junk"), Err(BallotError::Malformed));
    let mut truncated = data.clone();
    truncated.pop();
    assert_eq!(decode_block(&truncated), Err(BallotError::Malformed));
}
