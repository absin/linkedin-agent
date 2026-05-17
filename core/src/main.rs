use anyhow::Result;
use clap::Parser;
use linkedin_agent_core::{config::Config, run};
use tracing_subscriber::EnvFilter;

#[derive(Debug, Clone, clap::ValueEnum)]
enum Mode {
    Server,
    Desktop,
}

#[derive(Debug, Parser)]
#[command(name = "linkedin-agent", version)]
struct Args {
    #[arg(long, value_enum, default_value_t = Mode::Server)]
    mode: Mode,
}

#[tokio::main]
async fn main() -> Result<()> {
    let _ = dotenvy::dotenv();

    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")))
        .init();

    let args = Args::parse();
    let config = Config::from_env()?;

    match args.mode {
        Mode::Server => run::server(config).await,
        Mode::Desktop => {
            anyhow::bail!("desktop mode is not implemented yet (see architecture-spec §10.1)");
        }
    }
}
