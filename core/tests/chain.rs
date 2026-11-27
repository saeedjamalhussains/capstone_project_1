use tsbtchain::*;

const DIFFICULTY: u32 = 8;
const GENESIS: &[u8] = b"test election";

fn chain_with(records: &[&str]) -> Blockchain {
    let mut chain = Blockchain::new(DIFFICULTY, GENESIS.to_vec()).unwrap();
    for record in records {
        chain.add_data(record.as_bytes().to_vec()).unwrap();
    }
    chain
}

#[test]
fn appends_linked_blocks() {
    let chain = chain_with(&["first", "second"]);
    let blocks = chain.blocks();
    assert_eq!(blocks.len(), 3);
    assert_eq!(blocks[1].prev_hash, blocks[0].hash);
    assert_eq!(blocks[2].prev_hash, blocks[1].hash);
    assert_eq!(blocks[2].data, b"second");
    assert!(chain.is_valid());
}

#[test]
fn rejects_tampered_data() {
    let mut blocks = chain_with(&["pay 10"]).blocks().to_vec();
    blocks[1].data = b"pay 1000".to_vec();
    assert_eq!(
        Blockchain::from_blocks(blocks, DIFFICULTY, GENESIS.to_vec()).unwrap_err(),
        ChainError::InvalidHash
    );
}

#[test]
fn rejects_rewritten_history() {
    let mut blocks = chain_with(&["pay 10", "later"]).blocks().to_vec();
    let old = &blocks[1];
    blocks[1] = Block::mine(
        1,
        old.timestamp,
        old.prev_hash,
        DIFFICULTY,
        b"pay 1000".to_vec(),
    )
    .unwrap();
    assert_eq!(
        Blockchain::from_blocks(blocks, DIFFICULTY, GENESIS.to_vec()).unwrap_err(),
        ChainError::InvalidPrevHash
    );
}

#[test]
fn rejects_block_without_work() {
    let mut chain = chain_with(&[]);
    let tip = chain.tip();
    let mut block =
        Block::mine(tip.index + 1, tip.timestamp, tip.hash, 0, b"cheap".to_vec()).unwrap();
    block.difficulty = DIFFICULTY;
    while block.compute_hash()[0] == 0 {
        block.nonce += 1;
    }
    block.hash = block.compute_hash();
    assert_eq!(
        chain.add_block(block).unwrap_err(),
        ChainError::InsufficientWork
    );
}

#[test]
fn rejects_wrong_position_and_time() {
    let mut chain = chain_with(&["first"]);
    let tip = chain.tip().clone();

    let skipped = Block::mine(tip.index + 2, tip.timestamp, tip.hash, DIFFICULTY, vec![]).unwrap();
    assert_eq!(
        chain.add_block(skipped).unwrap_err(),
        ChainError::InvalidIndex
    );

    let past = Block::mine(
        tip.index + 1,
        tip.timestamp - 1,
        tip.hash,
        DIFFICULTY,
        vec![],
    )
    .unwrap();
    assert_eq!(
        chain.add_block(past).unwrap_err(),
        ChainError::InvalidTimestamp
    );

    let future = Block::mine(tip.index + 1, u64::MAX, tip.hash, DIFFICULTY, vec![]).unwrap();
    assert_eq!(
        chain.add_block(future).unwrap_err(),
        ChainError::InvalidTimestamp
    );
}

#[test]
fn rejects_oversized_data() {
    let mut chain = chain_with(&[]);
    assert_eq!(
        chain.add_data(vec![0; MAX_DATA_LEN + 1]).unwrap_err(),
        ChainError::DataTooLarge
    );
}

#[test]
fn rejects_foreign_genesis_and_bad_difficulty() {
    let other = Blockchain::new(DIFFICULTY + 1, GENESIS.to_vec()).unwrap();
    assert_ne!(other.chain_id(), chain_with(&[]).chain_id());
    assert_eq!(
        Blockchain::from_blocks(other.blocks().to_vec(), DIFFICULTY, GENESIS.to_vec()).unwrap_err(),
        ChainError::InvalidGenesis
    );
    assert_eq!(
        Blockchain::from_blocks(vec![], DIFFICULTY, GENESIS.to_vec()).unwrap_err(),
        ChainError::InvalidGenesis
    );
    assert_eq!(
        Blockchain::new(MAX_DIFFICULTY + 1, vec![]).unwrap_err(),
        ChainError::InvalidDifficulty
    );
}

#[test]
fn genesis_data_makes_chain_ids_unique() {
    let a = Blockchain::new(DIFFICULTY, b"election A".to_vec()).unwrap();
    let b = Blockchain::new(DIFFICULTY, b"election B".to_vec()).unwrap();
    assert_ne!(a.chain_id(), b.chain_id());
    assert_eq!(
        Blockchain::from_blocks(a.blocks().to_vec(), DIFFICULTY, b"election B".to_vec())
            .unwrap_err(),
        ChainError::InvalidGenesis
    );
    assert_eq!(
        Blockchain::new(DIFFICULTY, vec![0; MAX_DATA_LEN + 1]).unwrap_err(),
        ChainError::DataTooLarge
    );
}

#[test]
fn next_block_validates_without_appending() {
    let chain = chain_with(&["first"]);
    let block = chain.next_block(b"second".to_vec()).unwrap();
    assert!(chain.validate_next(&block).is_ok());
    assert_eq!(chain.blocks().len(), 2);
}
