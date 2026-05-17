pub mod accounts;
pub mod auth;
pub mod error;
pub mod tasks;
pub mod ws;

use crate::config::Config;
use crate::scheduler::{Event, Scheduler};
use anyhow::Result;
use axum::{
    routing::{get, post},
    Router,
};
use sqlx::PgPool;
use std::sync::Arc;
use tokio::sync::broadcast;
use tower_http::trace::TraceLayer;

pub struct AppState {
    pub config: Config,
    pub pool: PgPool,
    pub scheduler: Scheduler,
    pub events: broadcast::Sender<Event>,
}

pub type SharedState = Arc<AppState>;

pub async fn serve(state: SharedState) -> Result<()> {
    let app = Router::new()
        .route("/signup", post(auth::signup))
        .route("/login", post(auth::login))
        .route(
            "/accounts",
            post(accounts::create).get(accounts::list),
        )
        .route("/accounts/:id", get(accounts::get))
        .route("/accounts/:id/verify", post(accounts::verify))
        .route("/tasks", post(tasks::create))
        .route("/tasks/:id", get(tasks::get))
        .route("/tasks/:id/start", post(tasks::start))
        .route("/ws", get(ws::handler))
        .layer(TraceLayer::new_for_http())
        .with_state(state.clone());

    let addr: std::net::SocketAddr = state.config.bind_addr.parse()?;
    tracing::info!(%addr, "server listening");
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app).await?;
    Ok(())
}
