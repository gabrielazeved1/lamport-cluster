use std::io::IsTerminal;
use std::process::ExitCode;

use lamport_node::{Config, healthcheck, serve};
use tokio::net::TcpListener;
use tracing::{error, info};
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> ExitCode {
    if std::env::args().any(|a| a == "--healthcheck") {
        let port = std::env::var("PORT")
            .ok()
            .and_then(|p| p.parse().ok())
            .unwrap_or(8080);
        return if healthcheck::probe(port) {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }

    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .with_target(false)
        .with_ansi(std::io::stdout().is_terminal())
        .init();

    let config = match Config::from_env() {
        Ok(c) => c,
        Err(e) => {
            error!("configuração inválida: {e}");
            return ExitCode::from(2);
        }
    };

    let listener = match TcpListener::bind(("0.0.0.0", config.port)).await {
        Ok(l) => l,
        Err(e) => {
            error!(porta = config.port, "não foi possível abrir a porta: {e}");
            return ExitCode::FAILURE;
        }
    };

    let peers: Vec<u32> = config.peers.keys().copied().collect();
    info!(no = config.node_id, porta = config.port, ?peers, "nó no ar");

    match serve(listener, &config, shutdown_signal()).await {
        Ok(()) => {
            info!(no = config.node_id, "encerrado");
            ExitCode::SUCCESS
        }
        Err(e) => {
            error!("servidor falhou: {e}");
            ExitCode::FAILURE
        }
    }
}

// docker stop envia sigterm ao pid 1; sem isso o contêiner só morre no sigkill
async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let term = async {
        if let Ok(mut s) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            s.recv().await;
        }
    };
    #[cfg(not(unix))]
    let term = std::future::pending::<()>();

    tokio::select! {
        () = ctrl_c => {},
        () = term => {},
    }
}
