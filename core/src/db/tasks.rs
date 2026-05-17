use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    Created,
    Queued,
    Running,
    Done,
    Failed,
    Blocked,
}

impl TaskStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Blocked => "blocked",
        }
    }
}

impl std::str::FromStr for TaskStatus {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "created" => Ok(Self::Created),
            "queued" => Ok(Self::Queued),
            "running" => Ok(Self::Running),
            "done" => Ok(Self::Done),
            "failed" => Ok(Self::Failed),
            "blocked" => Ok(Self::Blocked),
            other => Err(format!("invalid task status: {other}")),
        }
    }
}

impl sqlx::Type<sqlx::Postgres> for TaskStatus {
    fn type_info() -> sqlx::postgres::PgTypeInfo {
        <str as sqlx::Type<sqlx::Postgres>>::type_info()
    }
    fn compatible(ty: &sqlx::postgres::PgTypeInfo) -> bool {
        <str as sqlx::Type<sqlx::Postgres>>::compatible(ty)
    }
}

impl sqlx::Encode<'_, sqlx::Postgres> for TaskStatus {
    fn encode_by_ref(
        &self,
        buf: &mut sqlx::postgres::PgArgumentBuffer,
    ) -> Result<sqlx::encode::IsNull, sqlx::error::BoxDynError> {
        <&str as sqlx::Encode<'_, sqlx::Postgres>>::encode_by_ref(&self.as_str(), buf)
    }
}

impl<'r> sqlx::Decode<'r, sqlx::Postgres> for TaskStatus {
    fn decode(value: sqlx::postgres::PgValueRef<'r>) -> Result<Self, sqlx::error::BoxDynError> {
        let s = <&str as sqlx::Decode<'r, sqlx::Postgres>>::decode(value)?;
        s.parse().map_err(Into::into)
    }
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct Task {
    pub id: Uuid,
    pub user_id: Uuid,
    pub account_id: Uuid,
    pub kind: String,
    pub payload: serde_json::Value,
    pub status: TaskStatus,
    pub result: Option<serde_json::Value>,
    pub created_at: DateTime<Utc>,
    pub started_at: Option<DateTime<Utc>>,
    pub finished_at: Option<DateTime<Utc>>,
}

pub async fn create(
    pool: &PgPool,
    user_id: Uuid,
    account_id: Uuid,
    kind: &str,
    payload: &serde_json::Value,
) -> sqlx::Result<Task> {
    sqlx::query_as::<_, Task>(
        "INSERT INTO tasks (user_id, account_id, kind, payload, status) \
         VALUES ($1, $2, $3, $4, $5) RETURNING *",
    )
    .bind(user_id)
    .bind(account_id)
    .bind(kind)
    .bind(payload)
    .bind(TaskStatus::Created)
    .fetch_one(pool)
    .await
}

pub async fn find(pool: &PgPool, user_id: Uuid, id: Uuid) -> sqlx::Result<Option<Task>> {
    sqlx::query_as::<_, Task>("SELECT * FROM tasks WHERE id = $1 AND user_id = $2")
        .bind(id)
        .bind(user_id)
        .fetch_optional(pool)
        .await
}

pub async fn set_status(
    pool: &PgPool,
    id: Uuid,
    status: TaskStatus,
    result: Option<&serde_json::Value>,
) -> sqlx::Result<()> {
    let now = Utc::now();
    let (started_at, finished_at) = match status {
        TaskStatus::Running => (Some(now), None),
        TaskStatus::Done | TaskStatus::Failed | TaskStatus::Blocked => (None, Some(now)),
        _ => (None, None),
    };

    sqlx::query(
        "UPDATE tasks \
         SET status = $2, \
             result = COALESCE($3, result), \
             started_at = COALESCE($4, started_at), \
             finished_at = COALESCE($5, finished_at) \
         WHERE id = $1",
    )
    .bind(id)
    .bind(status)
    .bind(result)
    .bind(started_at)
    .bind(finished_at)
    .execute(pool)
    .await?;
    Ok(())
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct ActionLogEntry {
    pub id: i64,
    pub task_id: Option<Uuid>,
    pub account_id: Option<Uuid>,
    pub event: String,
    pub detail: Option<serde_json::Value>,
    pub created_at: DateTime<Utc>,
}

pub async fn log_action(
    pool: &PgPool,
    task_id: Option<Uuid>,
    account_id: Option<Uuid>,
    event: &str,
    detail: Option<&serde_json::Value>,
) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO action_log (task_id, account_id, event, detail) VALUES ($1, $2, $3, $4)",
    )
    .bind(task_id)
    .bind(account_id)
    .bind(event)
    .bind(detail)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn recent_events_for_task(
    pool: &PgPool,
    task_id: Uuid,
    limit: i64,
) -> sqlx::Result<Vec<ActionLogEntry>> {
    sqlx::query_as::<_, ActionLogEntry>(
        "SELECT * FROM action_log WHERE task_id = $1 ORDER BY id DESC LIMIT $2",
    )
    .bind(task_id)
    .bind(limit)
    .fetch_all(pool)
    .await
}
