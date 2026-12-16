pub mod clock;
pub mod config;
pub mod event;
pub mod healthcheck;
pub mod http;
pub mod node;
pub mod peers;
pub mod timeline;

use std::future::Future;

use tokio::net::TcpListener;

pub use config::Config;
pub use http::{AppState, router};

pub async fn serve(
    listener: TcpListener,
    config: &Config,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> std::io::Result<()> {
    let app = router(AppState::new(config));
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown)
        .await
}
