//! Task executor. See `docs/tech-spec.md` §5 (task kinds) and §6 (lifecycle).

pub mod login;
pub mod send_connection_request;

use crate::cdp::{Browser, CdpError};
use crate::config::Config;
use crate::db::accounts::{self, Account, AccountStatus};
use crate::db::tasks::{self, Task, TaskStatus};
use crate::scheduler::Event;
use anyhow::Result;
use serde_json::json;
use sqlx::PgPool;
use std::path::PathBuf;
use std::time::Duration;
use tokio::sync::broadcast;
use uuid::Uuid;

pub async fn run_task(
    pool: &PgPool,
    config: &Config,
    events: &broadcast::Sender<Event>,
    task: &Task,
) -> Result<()> {
    let account = accounts::find(pool, task.user_id, task.account_id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("account {} not found", task.account_id))?;

    if account.status != AccountStatus::Active {
        let result = json!({ "reason": "account_not_active", "account_status": account.status });
        mark_task(pool, events, task.id, TaskStatus::Blocked, Some(&result)).await?;
        return Ok(());
    }

    mark_task(pool, events, task.id, TaskStatus::Running, None).await?;

    let outcome = match task.kind.as_str() {
        "send_connection_request" => {
            send_connection_request::execute(pool, config, &account, task).await
        }
        other => Err(TaskFailure::Failed(
            json!({ "reason": format!("unknown task kind: {other}") }),
        )),
    };

    match outcome {
        Ok(result) => mark_task(pool, events, task.id, TaskStatus::Done, Some(&result)).await?,
        Err(TaskFailure::Blocked(result)) => {
            mark_task(pool, events, task.id, TaskStatus::Blocked, Some(&result)).await?
        }
        Err(TaskFailure::Failed(result)) => {
            mark_task(pool, events, task.id, TaskStatus::Failed, Some(&result)).await?
        }
    }

    Ok(())
}

async fn mark_task(
    pool: &PgPool,
    events: &broadcast::Sender<Event>,
    id: Uuid,
    status: TaskStatus,
    result: Option<&serde_json::Value>,
) -> Result<()> {
    tasks::set_status(pool, id, status, result).await?;
    tasks::log_action(
        pool,
        Some(id),
        None,
        "status_change",
        Some(&json!({ "status": status, "result": result })),
    )
    .await?;
    let _ = events.send(Event::TaskUpdate {
        task_id: id,
        status,
    });
    Ok(())
}

pub enum TaskFailure {
    Failed(serde_json::Value),
    Blocked(serde_json::Value),
}

pub(crate) async fn launch_browser_for_account(
    config: &Config,
    account: &Account,
) -> Result<Browser, CdpError> {
    let profile_dir: PathBuf = account.profile_dir.clone().into();
    Browser::launch(&config.chromium_path, &profile_dir, false).await
}

#[allow(dead_code)]
pub(crate) async fn human_delay() {
    use rand::Rng;
    let ms = rand::thread_rng().gen_range(800..5000);
    tokio::time::sleep(Duration::from_millis(ms)).await;
}
