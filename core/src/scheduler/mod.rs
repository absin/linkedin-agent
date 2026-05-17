//! In-memory single-worker scheduler for the MVP.
//!
//! Architecture-spec §5 describes a queue / delay engine / rate limiter. MVP only
//! implements the queue and runs tasks one at a time. Daily action limits and the
//! human-simulation delays described in §6.2 will move here later.

use crate::automation::{login, run_task};
use crate::config::Config;
use crate::db::accounts::{Account, AccountStatus};
use crate::db::tasks::{self, Task, TaskStatus};
use serde::Serialize;
use sqlx::PgPool;
use tokio::sync::{broadcast, mpsc};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type")]
pub enum Event {
    TaskUpdate {
        task_id: Uuid,
        status: TaskStatus,
    },
    AccountUpdate {
        account_id: Uuid,
        status: AccountStatus,
    },
}

#[derive(Debug)]
enum Job {
    Task(Task),
    VerifyAccount {
        account: Account,
        password: Option<String>,
    },
}

#[derive(Clone)]
pub struct Scheduler {
    tx: mpsc::UnboundedSender<Job>,
}

impl Scheduler {
    pub fn start(pool: PgPool, config: Config, events: broadcast::Sender<Event>) -> Self {
        let (tx, mut rx) = mpsc::unbounded_channel::<Job>();

        tokio::spawn(async move {
            while let Some(job) = rx.recv().await {
                match job {
                    Job::Task(task) => {
                        if let Err(e) = run_task(&pool, &config, &events, &task).await {
                            tracing::error!(task_id = %task.id, error = %e, "task run failed");
                            let _ = tasks::set_status(
                                &pool,
                                task.id,
                                TaskStatus::Failed,
                                Some(&serde_json::json!({ "reason": e.to_string() })),
                            )
                            .await;
                        }
                    }
                    Job::VerifyAccount { account, password } => {
                        if let Err(e) =
                            login::verify(&pool, &config, &events, &account, password.as_deref())
                                .await
                        {
                            tracing::error!(account_id = %account.id, error = %e, "verify failed");
                        }
                    }
                }
            }
        });

        Self { tx }
    }

    pub fn enqueue_task(&self, task: Task) -> bool {
        self.tx.send(Job::Task(task)).is_ok()
    }

    pub fn enqueue_verify(&self, account: Account, password: Option<String>) -> bool {
        self.tx
            .send(Job::VerifyAccount { account, password })
            .is_ok()
    }
}
