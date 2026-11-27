//! The TSBTChain security core: keys, identities, voting codes, ballots, PBFT and the chain.
//! It serves gRPC on a private Unix socket; the Go gateway is its only client.

use tsbtchain::engine::Config;
use tsbtchain::rpc::run;

#[tokio::main]
async fn main() {
    let result = match Config::from_env() {
        Ok(config) => run(config).await,
        Err(err) => Err(err),
    };
    if let Err(err) = result {
        eprintln!("error: {err}");
        std::process::exit(1);
    }
}
