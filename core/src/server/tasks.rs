use super::auth::AuthUser;
use super::error::{ApiError, ApiResult};
use super::SharedState;
use crate::db::{accounts, tasks as db_tasks};
use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Deserialize)]
pub struct CreateTask {
    pub account_id: Uuid,
    pub kind: String,
    pub payload: serde_json::Value,
}

#[derive(Debug, Serialize)]
pub struct TaskAck {
    pub task_id: Uuid,
    pub status: db_tasks::TaskStatus,
}

#[derive(Debug, Serialize)]
pub struct TaskDetail {
    #[serde(flatten)]
    pub task: db_tasks::Task,
    pub recent_events: Vec<db_tasks::ActionLogEntry>,
}

pub async fn create(
    State(state): State<SharedState>,
    AuthUser(user_id): AuthUser,
    Json(req): Json<CreateTask>,
) -> ApiResult<(StatusCode, Json<TaskAck>)> {
    if req.kind != "send_connection_request" {
        return Err(ApiError::BadRequest(format!(
            "unsupported task kind: {} (MVP supports 'send_connection_request' only)",
            req.kind
        )));
    }

    accounts::find(&state.pool, user_id, req.account_id)
        .await?
        .ok_or(ApiError::NotFound)?;

    let task = db_tasks::create(
        &state.pool,
        user_id,
        req.account_id,
        &req.kind,
        &req.payload,
    )
    .await?;

    Ok((
        StatusCode::CREATED,
        Json(TaskAck {
            task_id: task.id,
            status: task.status,
        }),
    ))
}

pub async fn start(
    State(state): State<SharedState>,
    AuthUser(user_id): AuthUser,
    Path(id): Path<Uuid>,
) -> ApiResult<(StatusCode, Json<TaskAck>)> {
    let task = db_tasks::find(&state.pool, user_id, id)
        .await?
        .ok_or(ApiError::NotFound)?;
    if task.status != db_tasks::TaskStatus::Created {
        return Err(ApiError::Conflict(format!(
            "task is in status {:?}, only 'created' tasks can be started",
            task.status
        )));
    }
    db_tasks::set_status(&state.pool, task.id, db_tasks::TaskStatus::Queued, None).await?;
    let queued = db_tasks::Task {
        status: db_tasks::TaskStatus::Queued,
        ..task
    };
    state.scheduler.enqueue_task(queued);

    Ok((
        StatusCode::ACCEPTED,
        Json(TaskAck {
            task_id: id,
            status: db_tasks::TaskStatus::Queued,
        }),
    ))
}

pub async fn get(
    State(state): State<SharedState>,
    AuthUser(user_id): AuthUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<TaskDetail>> {
    let task = db_tasks::find(&state.pool, user_id, id)
        .await?
        .ok_or(ApiError::NotFound)?;
    let recent_events = db_tasks::recent_events_for_task(&state.pool, id, 20).await?;
    Ok(Json(TaskDetail { task, recent_events }))
}
