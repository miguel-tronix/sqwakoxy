//! Minimal CLI entry point for `sqwakvox-mock-agent`.

use std::env;
use std::process;

use sqwakvox_mock_agent::Config;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() {
    let args: Vec<String> = env::args().collect();
    let config = Config::build(&args).unwrap_or_else(|err| {
        eprintln!("Problem parsing arguments: {err}");
        process::exit(1);
    });

    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(EnvFilter::from_default_env())
        .init();

    if let Err(e) = sqwakvox_mock_agent::run(config).await {
        eprintln!("Application error: {e}");
        process::exit(1);
    }
}
