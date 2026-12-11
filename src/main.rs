mod attachments;
mod browser;
mod cli;
mod commands;
mod context;
mod data;
mod drafts;
mod paths;
mod reuse;
mod session;

use std::{io::Write, process::ExitCode};

use clap::Parser;

const EXIT_FAILED: u8 = 1;
const EXIT_NOT_LOGGED_IN: u8 = 3;
const EXIT_INTERRUPTED: u8 = 130;

#[tokio::main]
async fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn,chromiumoxide=error")),
        )
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .without_time()
        .init();

    let cli = cli::Cli::parse();
    // Chrome outlives us if we just exit, so every way out ends in `shutdown`.
    let result = tokio::select! {
        result = commands::run(cli.command) => Some(result),
        () = interrupted() => None,
    };
    session::shutdown().await;

    match result {
        Some(Ok(output)) => {
            let mut stdout = std::io::stdout().lock();
            // A reader that stops early, such as `head`, is not an error.
            let _ = writeln!(stdout, "{output}");
            ExitCode::SUCCESS
        }
        Some(Err(error)) => {
            let (code, exit) = if session::is_not_logged_in(&error) {
                ("not_logged_in", EXIT_NOT_LOGGED_IN)
            } else {
                ("failed", EXIT_FAILED)
            };
            eprintln!(
                "{}",
                serde_json::json!({ "ok": false, "code": code, "error": format!("{error:#}") })
            );
            ExitCode::from(exit)
        }
        None => {
            eprintln!(
                "{}",
                serde_json::json!({
                    "ok": false,
                    "code": "interrupted",
                    "error": "interrupted; a confirmed write may already have reached Fagbrev.io"
                })
            );
            ExitCode::from(EXIT_INTERRUPTED)
        }
    }
}

#[cfg(unix)]
async fn interrupted() {
    use tokio::signal::unix::{SignalKind, signal};
    match signal(SignalKind::terminate()) {
        Ok(mut terminate) => {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = terminate.recv() => {}
            }
        }
        Err(_) => {
            let _ = tokio::signal::ctrl_c().await;
        }
    }
}

#[cfg(not(unix))]
async fn interrupted() {
    let _ = tokio::signal::ctrl_c().await;
}
