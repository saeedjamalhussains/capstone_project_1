//! The gRPC layer over a real private Unix socket: a happy path and the error-code mapping.

use hyper_util::rt::TokioIo;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use tonic::Code;
use tonic::transport::{Endpoint, Server};
use tower::service_fn;
use tsbtchain::engine::{Config, Station};
use tsbtchain::rpc::pb::core_client::CoreClient;
use tsbtchain::rpc::{bind_private, pb, service};

const VOTERS: &str = "voter_id,voter_name\nAB1001,Asha Rao\nAB1002,Imran Khan\n";

async fn start() -> (CoreClient<tonic::transport::Channel>, PathBuf) {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    // Short path: Unix socket paths are limited to about 100 bytes.
    let dir = PathBuf::from(format!("/tmp/tsbt-rpc-{}-{}", std::process::id(), COUNTER.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&dir);
    let config = Config { socket: dir.join("c.sock"), data_dir: dir.clone(), token_ttl_secs: 120, seal_interval_secs: 10 };
    let station = Station::open(&config).unwrap();
    let incoming = bind_private(&config.socket).unwrap();
    tokio::spawn(Server::builder().add_service(service(station)).serve_with_incoming(incoming));
    let path = config.socket.clone();
    let channel = Endpoint::try_from("http://core.local")
        .unwrap()
        .connect_with_connector(service_fn(move |_| {
            let path = path.clone();
            async move { tokio::net::UnixStream::connect(path).await.map(TokioIo::new) }
        }))
        .await
        .unwrap();
    (CoreClient::new(channel), dir)
}

#[tokio::test]
async fn socket_is_private_and_a_vote_goes_through() {
    let (mut c, dir) = start().await;
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(dir.join("c.sock")).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);

    let e = c
        .create_election(pb::CreateElectionRequest {
            title: "RPC".into(),
            candidates: vec!["A".into(), "B".into()],
            voter_csv: VOTERS.into(),
            starts_at: None,
            ends_at: None,
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!((e.status.as_str(), e.voters, e.starts_at), ("draft", 2, None));
    c.start(pb::ElectionRef { id: e.id.clone() }).await.unwrap();

    let v = c
        .verify(pb::VerifyRequest { election_id: e.id.clone(), voter_id: "AB1001".into(), voter_name: "Asha Rao".into() })
        .await
        .unwrap()
        .into_inner();
    assert!(v.verified && v.token.len() == 7 && v.expires_in > 0);
    let r = c
        .vote(pb::VoteRequest { election_id: e.id.clone(), token: v.token.clone(), choice: 1 })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(r.receipt.len(), 64);

    let sealed = c.seal(pb::ElectionRef { id: e.id.clone() }).await.unwrap().into_inner();
    assert_eq!(sealed.committed_height, Some(1));
    let found = c.receipt(pb::ReceiptRequest { ballot: r.receipt }).await.unwrap().into_inner();
    assert_eq!((found.status.as_str(), found.height), ("on_chain", Some(1)));
    let chain = c.chain(pb::ElectionRef { id: e.id.clone() }).await.unwrap().into_inner();
    assert_eq!((chain.height, chain.blocks[0].signers.len()), (1, 4));
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn engine_errors_map_to_grpc_codes() {
    let (mut c, dir) = start().await;
    let missing = pb::ElectionRef { id: "0123456789abcdef".into() };
    assert_eq!(c.chain(missing.clone()).await.unwrap_err().code(), Code::NotFound);
    let bad = c
        .create_election(pb::CreateElectionRequest { title: "".into(), candidates: vec![], voter_csv: VOTERS.into(), ..Default::default() })
        .await
        .unwrap_err();
    assert_eq!(bad.code(), Code::InvalidArgument);

    let e = c
        .create_election(pb::CreateElectionRequest { title: "E".into(), candidates: vec!["A".into(), "B".into()], voter_csv: VOTERS.into(), ..Default::default() })
        .await
        .unwrap()
        .into_inner();
    let not_open = c
        .verify(pb::VerifyRequest { election_id: e.id.clone(), voter_id: "AB1001".into(), voter_name: "Asha Rao".into() })
        .await
        .unwrap_err();
    assert_eq!(not_open.code(), Code::FailedPrecondition);
    assert_eq!(c.results(pb::ElectionRef { id: e.id }).await.unwrap_err().code(), Code::PermissionDenied);
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn a_voter_list_near_the_upload_limit_is_accepted() {
    let (mut c, dir) = start().await;
    // About 4.3 MB: under the gateway's 5 MB upload limit, over gRPC's 4 MB default.
    let mut csv = String::from("voter_id,voter_name\n");
    for i in 0..200_000 {
        csv.push_str(&format!("AB{i:06},Voter {i}\n"));
    }
    assert!(csv.len() > 4 << 20 && csv.len() < 5 << 20, "{}", csv.len());
    let e = c
        .create_election(pb::CreateElectionRequest { title: "Big".into(), candidates: vec!["A".into(), "B".into()], voter_csv: csv, ..Default::default() })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(e.voters, 200_000);
    let _ = std::fs::remove_dir_all(dir);
}
