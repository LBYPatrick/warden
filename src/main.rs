mod archive;
mod cli;
mod config;
mod identity;
mod packages;
mod tui;
mod update;

pub use config::{App, Config, write_atomic};
use std::process::ExitCode;

const VERSION: &str = include_str!("../VERSION");

fn truthy(name: &str) -> bool {
    std::env::var(name)
        .is_ok_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
}

fn main() -> ExitCode {
    match cli::run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("warden: {e:#}");
            let code = e
                .downcast_ref::<packages::ChildFailure>()
                .map_or(1, |e| e.code);
            ExitCode::from(u8::try_from(code).unwrap_or(1))
        }
    }
}
