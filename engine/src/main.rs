use std::env;
use std::process::ExitCode;

use anyhow::{Result, bail};
use tokio::signal::unix::{Signal, SignalKind, signal};

mod apple_usb;
mod direct;
mod direct_video;
mod preview;
mod session;
mod stock_portal;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Clone,
    Extend,
}

impl Mode {
    fn parse(value: &str) -> Option<Self> {
        match value {
            "clone" => Some(Self::Clone),
            "extend" => Some(Self::Extend),
            _ => None,
        }
    }
}

struct Shutdown {
    int: Signal,
    term: Signal,
    hup: Signal,
}

impl Shutdown {
    fn new() -> std::io::Result<Self> {
        Ok(Self {
            int: signal(SignalKind::interrupt())?,
            term: signal(SignalKind::terminate())?,
            hup: signal(SignalKind::hangup())?,
        })
    }

    async fn wait(&mut self) {
        tokio::select! {
            _ = self.int.recv() => {},
            _ = self.term.recv() => {},
            _ = self.hup.recv() => {},
        }
    }
}

const USAGE: &str = "Usage: duet-engine serve|watch [--details]|status|clone|extend|disconnect|probe-usb|probe-direct|probe-stock-portal|preview {clone|extend}|--version";

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("duet-engine: {err:#}");
            ExitCode::FAILURE
        }
    }
}

async fn run() -> Result<()> {
    let args: Vec<String> = env::args().skip(1).collect();
    match args.as_slice() {
        [command] => match command.as_str() {
            "serve" => session::serve().await,
            "watch" => session::watch(false).await,
            "status" => session::status().await,
            "clone" | "extend" => session::start(command).await,
            "disconnect" => session::stop().await,
            "probe-usb" => apple_usb::probe(),
            "probe-direct" => direct::probe(),
            "probe-stock-portal" => stock_portal::probe().await,
            "--version" => {
                println!(
                    "duet-engine {} (quick-actions-v1)",
                    env!("CARGO_PKG_VERSION")
                );
                Ok(())
            }
            "help" | "--help" | "-h" => {
                println!("{USAGE}");
                Ok(())
            }
            _ => bail!("{USAGE}"),
        },
        [command, option] if command == "watch" && option == "--details" => {
            session::watch(true).await
        }
        [command, mode] if command == "preview" => match Mode::parse(mode) {
            Some(mode) => preview::run(mode).await,
            None => bail!("{USAGE}"),
        },
        _ => bail!("{USAGE}"),
    }
}
