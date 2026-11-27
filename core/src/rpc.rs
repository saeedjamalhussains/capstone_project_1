//! The gRPC face of the security core, served on a private Unix socket.
//!
//! Only the Go gateway talks to this socket. It is created with mode 0600 inside the 0700 data
//! directory, and connections from any other user are dropped. The gateway checks the admin
//! login before it calls an admin method. No method returns a key, a DEI or a plaintext ballot.

use crate::engine::{self, CoreError, CoreResult, Kind, NewElection, Outcome, ReceiptStatus, Station, now};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tokio_stream::StreamExt;
use tokio_stream::wrappers::UnixListenerStream;
use tonic::{Request, Response, Status};

pub mod pb {
    tonic::include_proto!("tsbt.v1");
}

use pb::core_server::{Core, CoreServer};

impl From<CoreError> for Status {
    fn from(err: CoreError) -> Self {
        let msg = err.message;
        match err.kind {
            Kind::BadRequest => Status::invalid_argument(msg),
            Kind::NotFound => Status::not_found(msg),
            Kind::Conflict => Status::failed_precondition(msg),
            Kind::Forbidden => Status::permission_denied(msg),
            Kind::TooManyRequests => Status::resource_exhausted(msg),
            Kind::Unavailable => Status::unavailable(msg),
            Kind::Internal => Status::internal(msg),
        }
    }
}

/// Runs database and PBFT work on the blocking thread pool, so a slow disk write or a long
/// PBFT round never stalls the async workers that answer other requests.
async fn blocking<T: Send + 'static>(work: impl FnOnce() -> CoreResult<T> + Send + 'static) -> Result<Response<T>, Status> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|_| Status::internal("the core hit an unexpected error"))?
        .map(Response::new)
        .map_err(Status::from)
}

fn election(s: engine::Summary) -> pb::Election {
    pb::Election {
        id: s.id,
        title: s.title,
        candidates: s.candidates,
        status: s.status.into(),
        declared: s.declared,
        label: s.label.into(),
        created_at: s.created_at,
        starts_at: s.starts_at,
        ends_at: s.ends_at,
        voters: s.voters,
        votes: s.votes,
    }
}

fn validators(v: engine::ValidatorsView) -> pb::ValidatorsView {
    pb::ValidatorsView {
        nodes: v.nodes.into_iter().map(|n| pb::Node { id: n.id, state: n.state.into(), height: n.height }).collect(),
        quorum: v.quorum,
        faults_tolerated: v.faults_tolerated,
        last_round: v.last_round,
        last_round_micros: v.last_round_micros,
        active_tokens: v.active_tokens,
        startup_millis: v.startup_millis,
    }
}

pub struct CoreService {
    station: Arc<Station>,
}

impl CoreService {
    pub fn new(station: Arc<Station>) -> Self {
        Self { station }
    }

    fn st(&self) -> Arc<Station> {
        self.station.clone()
    }
}

#[tonic::async_trait]
impl Core for CoreService {
    async fn list_elections(&self, _: Request<pb::Empty>) -> Result<Response<pb::ElectionList>, Status> {
        let s = self.st();
        blocking(move || Ok(pb::ElectionList { elections: s.list(now())?.into_iter().map(election).collect() })).await
    }

    async fn verify(&self, req: Request<pb::VerifyRequest>) -> Result<Response<pb::VerifyResponse>, Status> {
        let (s, r) = (self.st(), req.into_inner());
        blocking(move || {
            Ok(match s.with(&r.election_id, |e| e.verify(&r.voter_id, &r.voter_name, now()))? {
                engine::Verification::No => pb::VerifyResponse { verified: false, token: String::new(), expires_in: 0 },
                engine::Verification::Yes { token, expires_in } => pb::VerifyResponse { verified: true, token, expires_in },
            })
        })
        .await
    }

    async fn vote(&self, req: Request<pb::VoteRequest>) -> Result<Response<pb::VoteResponse>, Status> {
        let (s, r) = (self.st(), req.into_inner());
        let choice = usize::try_from(r.choice).unwrap_or(usize::MAX);
        blocking(move || {
            let receipt = s.vote(&r.election_id, &r.token, choice, now())?;
            Ok(pb::VoteResponse { receipt, status: "pending".into() })
        })
        .await
    }

    async fn receipt(&self, req: Request<pb::ReceiptRequest>) -> Result<Response<pb::ReceiptResponse>, Status> {
        let (s, r) = (self.st(), req.into_inner());
        blocking(move || {
            Ok(match s.receipt(&r.ballot)? {
                None => pb::ReceiptResponse { status: "not_found".into(), ..Default::default() },
                Some(found) => {
                    let (status, height) = match found.status {
                        ReceiptStatus::OnChain { height } => ("on_chain", Some(height)),
                        ReceiptStatus::Pending => ("pending", None),
                    };
                    pb::ReceiptResponse { status: status.into(), height, election_id: found.election_id, election: found.election }
                }
            })
        })
        .await
    }

    async fn chain(&self, req: Request<pb::ElectionRef>) -> Result<Response<pb::ChainView>, Status> {
        let (s, id) = (self.st(), req.into_inner().id);
        blocking(move || {
            let c = s.with(&id, |e| e.chain_view(now()))?;
            Ok(pb::ChainView {
                election: Some(election(c.election)),
                chain_id: c.chain_id,
                height: c.height,
                blocks: c
                    .blocks
                    .into_iter()
                    .map(|b| pb::Block {
                        height: b.height,
                        hash: b.hash,
                        prev_hash: b.prev_hash,
                        timestamp: b.timestamp,
                        ballots: b.ballots,
                        signers: b.signers.into_iter().map(u32::from).collect(),
                    })
                    .collect(),
                pending: c.pending,
            })
        })
        .await
    }

    async fn audit(&self, req: Request<pb::ElectionRef>) -> Result<Response<pb::AuditReport>, Status> {
        let (s, id) = (self.st(), req.into_inner().id);
        blocking(move || {
            let a = s.with(&id, |e| e.audit())?;
            Ok(pb::AuditReport {
                chain_valid: a.chain_valid,
                ballots_well_formed: a.ballots_well_formed,
                ballots_on_chain: a.ballots_on_chain,
                pending: a.pending,
                voters_marked_voted: a.voters_marked_voted,
                counts_consistent: a.counts_consistent,
                audit_millis: a.audit_millis,
            })
        })
        .await
    }

    async fn results(&self, req: Request<pb::ElectionRef>) -> Result<Response<pb::ResultView>, Status> {
        let (s, id) = (self.st(), req.into_inner().id);
        blocking(move || {
            let r = s.with(&id, |e| e.results())?;
            let mut out = pb::ResultView { title: r.title, ..Default::default() };
            match r.outcome {
                Outcome::NoVotes => out.outcome = "no_votes".into(),
                Outcome::Tie(tied) => {
                    out.outcome = "tie".into();
                    out.tied = tied;
                }
                Outcome::Winner { name, margin } => {
                    out.outcome = "winner".into();
                    out.winner = name;
                    out.margin = margin;
                }
            }
            Ok(out)
        })
        .await
    }

    async fn admin_status(&self, _: Request<pb::Empty>) -> Result<Response<pb::AdminStatusView>, Status> {
        let a = self.station.admin_status(now());
        Ok(Response::new(pb::AdminStatusView { lockout_secs: a.lockout_secs, recent_wrong_codes: a.recent_wrong_codes }))
    }

    async fn create_election(&self, req: Request<pb::CreateElectionRequest>) -> Result<Response<pb::Election>, Status> {
        let (s, r) = (self.st(), req.into_inner());
        blocking(move || {
            let new = NewElection { title: r.title, candidates: r.candidates, voter_csv: r.voter_csv, starts_at: r.starts_at, ends_at: r.ends_at };
            s.create(new, now()).map(election)
        })
        .await
    }

    async fn set_voters(&self, req: Request<pb::SetVotersRequest>) -> Result<Response<pb::Election>, Status> {
        let (s, r) = (self.st(), req.into_inner());
        blocking(move || {
            let roll = engine::parse_voters(&r.voter_csv)?;
            s.admin(&r.election_id, |e, _| e.set_voters(roll, &r.voter_csv)).map(election)
        })
        .await
    }

    async fn set_schedule(&self, req: Request<pb::SetScheduleRequest>) -> Result<Response<pb::Election>, Status> {
        let (s, r) = (self.st(), req.into_inner());
        blocking(move || s.admin(&r.election_id, |e, now| e.set_schedule(r.starts_at, r.ends_at, now)).map(election)).await
    }

    async fn start(&self, req: Request<pb::ElectionRef>) -> Result<Response<pb::Election>, Status> {
        let (s, id) = (self.st(), req.into_inner().id);
        blocking(move || s.admin(&id, |e, _| e.start()).map(election)).await
    }

    async fn end(&self, req: Request<pb::ElectionRef>) -> Result<Response<pb::Election>, Status> {
        let (s, id) = (self.st(), req.into_inner().id);
        blocking(move || s.admin(&id, |e, _| e.end()).map(election)).await
    }

    async fn declare(&self, req: Request<pb::ElectionRef>) -> Result<Response<pb::Election>, Status> {
        let (s, id) = (self.st(), req.into_inner().id);
        blocking(move || s.admin(&id, |e, _| e.declare()).map(election)).await
    }

    async fn delete(&self, req: Request<pb::ElectionRef>) -> Result<Response<pb::Empty>, Status> {
        let (s, id) = (self.st(), req.into_inner().id);
        blocking(move || s.delete(&id).map(|_| pb::Empty {})).await
    }

    async fn seal(&self, req: Request<pb::ElectionRef>) -> Result<Response<pb::SealResponse>, Status> {
        let (s, id) = (self.st(), req.into_inner().id);
        blocking(move || Ok(pb::SealResponse { committed_height: s.with(&id, |e| e.seal())? })).await
    }

    async fn export_voters(&self, req: Request<pb::ElectionRef>) -> Result<Response<pb::VoterExport>, Status> {
        let (s, id) = (self.st(), req.into_inner().id);
        blocking(move || {
            let rows = s.with(&id, |e| e.export_voters())?;
            Ok(pb::VoterExport {
                voters: rows
                    .into_iter()
                    .map(|v| pb::VoterRow { voter_id: v.voter_id, voter_name: v.voter_name, voted: v.voted })
                    .collect(),
            })
        })
        .await
    }

    async fn validators(&self, req: Request<pb::ElectionRef>) -> Result<Response<pb::ValidatorsView>, Status> {
        let (s, id) = (self.st(), req.into_inner().id);
        blocking(move || s.with(&id, |e| Ok(validators(e.validators_view(now()))))).await
    }

    async fn set_validator(&self, req: Request<pb::SetValidatorRequest>) -> Result<Response<pb::ValidatorsView>, Status> {
        let (s, r) = (self.st(), req.into_inner());
        blocking(move || s.with(&r.election_id, |e| e.set_validator(r.node as usize, &r.state, now()).map(validators))).await
    }
}

/// Largest gRPC message the core accepts. The gateway accepts uploads up to 5 MB (a voter list),
/// so this must stay above that; gRPC's own default (4 MB) would refuse large voter lists.
pub const MAX_MESSAGE: usize = 8 << 20;

/// The gRPC service with the core's message limit applied.
pub fn service(station: Arc<Station>) -> CoreServer<CoreService> {
    CoreServer::new(CoreService::new(station)).max_decoding_message_size(MAX_MESSAGE)
}

/// Opens the station and serves it on `config.socket` until Ctrl-C.
pub async fn run(config: engine::Config) -> Result<(), String> {
    let station = Station::open(&config)?;
    eprintln!(
        "TSBTChain core ready: {} election(s) loaded; every chain and certificate re-checked in {} ms",
        station.election_count(),
        station.startup_millis
    );

    // Schedule tick every second; seal waiting votes every `seal_interval_secs`.
    let ticker_station = station.clone();
    let seal_every = config.seal_interval_secs;
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_secs(1));
        let mut seconds = 0u64;
        loop {
            ticker.tick().await;
            let station = ticker_station.clone();
            seconds += 1;
            let seal_now = seconds.is_multiple_of(seal_every);
            let _ = tokio::task::spawn_blocking(move || {
                station.tick(now());
                if seal_now {
                    station.seal_all();
                }
            })
            .await;
        }
    });

    let incoming = bind_private(&config.socket)?;
    eprintln!("Core listening on {}", config.socket.display());
    tonic::transport::Server::builder()
        .add_service(service(station))
        .serve_with_incoming_shutdown(incoming, async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await
        .map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(&config.socket);
    Ok(())
}

/// Binds a Unix socket that only the owning user can open, and drops connections from any
/// other user as a second check.
pub fn bind_private(
    path: &Path,
) -> Result<impl tokio_stream::Stream<Item = std::io::Result<tokio::net::UnixStream>> + use<>, String> {
    if path.exists() {
        std::fs::remove_file(path).map_err(|e| format!("cannot remove old socket {}: {e}", path.display()))?;
    }
    let listener = tokio::net::UnixListener::bind(path).map_err(|e| format!("cannot listen on {}: {e}", path.display()))?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).map_err(|e| e.to_string())?;
    let owner = std::fs::metadata(path).map_err(|e| e.to_string())?.uid();
    Ok(UnixListenerStream::new(listener).filter(move |conn| match conn {
        Ok(stream) => stream.peer_cred().is_ok_and(|c| c.uid() == owner),
        Err(_) => true,
    }))
}
