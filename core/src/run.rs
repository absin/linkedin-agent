use crate::{config::Config, db, migrations, scheduler::Scheduler, server};
use anyhow::Result;
use std::sync::Arc;
use tokio::sync::broadcast;

pub async fn server(config: Config) -> Result<()> {
    let pool = db::connect(&config.database_url).await?;
    migrations::run(&pool).await?;

    tokio::fs::create_dir_all(&config.account_profiles_dir).await?;

    let (events_tx, _) = broadcast::channel(256);
    let scheduler = Scheduler::start(pool.clone(), config.clone(), events_tx.clone());

    let state = Arc::new(server::AppState {
        config: config.clone(),
        pool,
        scheduler,
        events: events_tx,
    });

    server::serve(state).await
}
