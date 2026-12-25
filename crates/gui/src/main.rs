//! Entry point for the Sqwakvox XFCE Rust GUI Presenter.

use std::process;

use sqwakvox_gui::Config;
use tracing_subscriber::EnvFilter;

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::from_default_env())
        .init();

    let args: Vec<String> = std::env::args().skip(1).collect();
    let config = Config::build(&args);

    if let Err(err) = sqwakvox_gui::run(config) {
        eprintln!("Application error: {err}");
        process::exit(1);
    }
}
