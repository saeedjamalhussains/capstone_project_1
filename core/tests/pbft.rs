use tsbtchain::Blockchain;
use tsbtchain::pbft::{
    Certificate, Cluster, NodeState, PbftError, QUORUM, generate_keys, verify_certificate,
};

fn cluster() -> Cluster {
    let chain = Blockchain::new(0, b"pbft test election".to_vec()).unwrap();
    Cluster::new(generate_keys(), chain, vec![]).unwrap()
}

fn signers(cert: &Certificate) -> Vec<u8> {
    cert.signatures.iter().map(|s| s.validator).collect()
}

#[test]
fn honest_cluster_commits_with_quorum() {
    let mut cluster = cluster();
    let result = cluster.propose(b"batch 1".to_vec());
    let (block, cert) = result.committed.expect("committed");
    assert_eq!(block.index, 1);
    assert_eq!(block.data, b"batch 1");
    assert_eq!(cert.signatures.len(), 4);
    assert!(cluster.is_valid());
    assert!((0..4).all(|n| cluster.replica_height(n) == 1));
    assert!(result.log.iter().any(|l| l.contains("Step 1")));
    assert!(result.log.iter().any(|l| l.contains("Step 3")));
}

#[test]
fn tolerates_one_crashed_node_and_it_catches_up() {
    let mut cluster = cluster();
    cluster.set_state(2, NodeState::Crashed);
    let (_, cert) = cluster
        .propose(b"batch".to_vec())
        .committed
        .expect("committed");
    assert_eq!(signers(&cert), vec![0, 1, 3]);
    assert_eq!(cluster.replica_height(2), 0);

    let log = cluster.set_state(2, NodeState::Honest);
    assert_eq!(cluster.replica_height(2), 1);
    assert!(log.iter().any(|l| l.contains("caught up")));
}

#[test]
fn tolerates_one_byzantine_replica() {
    let mut cluster = cluster();
    cluster.set_state(3, NodeState::Byzantine);
    let (_, cert) = cluster
        .propose(b"batch".to_vec())
        .committed
        .expect("committed");
    assert!(!signers(&cert).contains(&3));
    assert!(cert.signatures.len() >= QUORUM);
}

#[test]
fn byzantine_leader_is_replaced_by_view_change() {
    let mut cluster = cluster();
    // Block 1's first leader is V1.
    cluster.set_state(1, NodeState::Byzantine);
    let result = cluster.propose(b"real batch".to_vec());
    let (block, _) = result.committed.expect("committed after view change");
    assert_eq!(block.data, b"real batch");
    assert!(
        result
            .log
            .iter()
            .any(|l| l.contains("next computer takes over"))
    );
    assert!(result.log.iter().any(|l| l.contains("rejected the block")));
}

#[test]
fn crashed_leader_is_replaced_by_view_change() {
    let mut cluster = cluster();
    cluster.set_state(1, NodeState::Crashed);
    let result = cluster.propose(b"batch".to_vec());
    assert!(result.committed.is_some());
    assert!(result.log.iter().any(|l| l.contains("time out")));
}

#[test]
fn two_faulty_nodes_stop_commits_until_restored() {
    let mut cluster = cluster();
    cluster.set_state(0, NodeState::Crashed);
    cluster.set_state(3, NodeState::Byzantine);
    let result = cluster.propose(b"batch".to_vec());
    assert!(result.committed.is_none());
    assert_eq!(cluster.chain().tip().index, 0);
    assert!(result.log.last().unwrap().contains("not saved"));

    cluster.set_state(0, NodeState::Honest);
    assert!(cluster.propose(b"batch".to_vec()).committed.is_some());
}

#[test]
fn rejects_forged_certificates() {
    let mut cluster = cluster();
    let (block, cert) = cluster.propose(b"batch".to_vec()).committed.unwrap();
    let keys = cluster.public_keys().to_vec();
    let id = cluster.chain().chain_id();
    assert!(verify_certificate(&keys, &id, &block, &cert));

    let mut forged = cert.clone();
    forged.signatures[0].signature[0] ^= 1;
    assert!(!verify_certificate(&keys, &id, &block, &forged));

    let mut short = cert.clone();
    short.signatures.truncate(QUORUM - 1);
    assert!(!verify_certificate(&keys, &id, &block, &short));

    let mut repeated = cert.clone();
    repeated.signatures = vec![cert.signatures[0].clone(); 3];
    assert!(!verify_certificate(&keys, &id, &block, &repeated));

    let mut other_block = block.clone();
    other_block.data = b"altered".to_vec();
    other_block.hash = other_block.compute_hash();
    assert!(!verify_certificate(&keys, &id, &other_block, &cert));

    assert_eq!(
        Certificate::from_bytes(&cert.to_bytes()),
        Some(cert.clone())
    );
}

#[test]
fn rebuilding_with_a_bad_certificate_fails() {
    let mut cluster = cluster();
    let (_, cert) = cluster.propose(b"batch".to_vec()).committed.unwrap();
    let mut forged = cert;
    forged.signatures.truncate(2);
    assert_eq!(
        Cluster::new(generate_keys(), cluster.chain().clone(), vec![forged]).err(),
        Some(PbftError::InvalidCertificate { height: 1 })
    );
    assert_eq!(
        Cluster::new(generate_keys(), cluster.chain().clone(), vec![]).err(),
        Some(PbftError::CertificateCount)
    );
}

#[test]
fn failed_save_changes_nothing_in_memory() {
    let mut cluster = cluster();
    let result = cluster.propose_with(b"batch".to_vec(), |_, _| Err("disk full"));
    assert!(result.committed.is_none());
    assert_eq!(cluster.chain().tip().index, 0);
    assert!((0..4).all(|n| cluster.replica_height(n) == 0));
    assert!(result.log.iter().any(|l| l.contains("disk full")));
    // The same batch can be saved once the disk works again, exactly once.
    assert_eq!(cluster.propose(b"batch".to_vec()).committed.unwrap().0.index, 1);
}
