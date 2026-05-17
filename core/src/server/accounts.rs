use super::auth::AuthUser;
use super::error::{ApiError, ApiResult};
use super::SharedState;
use crate::cdp::profile_dir_for;
use crate::db::accounts;
use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Deserialize)]
pub struct CreateAccount {
    pub kind: String,
    pub label: String,
    pub external_email: String,
    pub external_password: String,
}

#[derive(Debug, Deserialize)]
pub struct ReVerify {
    pub external_password: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct AccountAck {
    pub account_id: Uuid,
    pub status: accounts::AccountStatus,
}

pub async fn create(
    State(state): State<SharedState>,
    AuthUser(user_id): AuthUser,
    Json(req): Json<CreateAccount>,
) -> ApiResult<(StatusCode, Json<AccountAck>)> {
    if req.kind != "linkedin" {
        return Err(ApiError::BadRequest(format!(
            "unsupported account kind: {} (MVP supports 'linkedin' only)",
            req.kind
        )));
    }

    let account_id = Uuid::new_v4();
    let profile_dir = profile_dir_for(&state.config.account_profiles_dir, account_id);

    // Insert with a pre-generated id so the profile directory and account row agree.
    let row: accounts::Account = sqlx::query_as::<_, accounts::Account>(
        "INSERT INTO accounts (id, user_id, kind, label, external_email, status, profile_dir) \
         VALUES ($1, $2, $3, $4, $5, $6, $7) RETURNING *",
    )
    .bind(account_id)
    .bind(user_id)
    .bind(&req.kind)
    .bind(&req.label)
    .bind(&req.external_email)
    .bind(accounts::AccountStatus::Pending)
    .bind(profile_dir.to_string_lossy().to_string())
    .fetch_one(&state.pool)
    .await?;

    state
        .scheduler
        .enqueue_verify(row.clone(), Some(req.external_password));

    Ok((
        StatusCode::ACCEPTED,
        Json(AccountAck {
            account_id: row.id,
            status: accounts::AccountStatus::Verifying,
        }),
    ))
}

pub async fn list(
    State(state): State<SharedState>,
    AuthUser(user_id): AuthUser,
) -> ApiResult<Json<Vec<accounts::Account>>> {
    Ok(Json(accounts::list_for_user(&state.pool, user_id).await?))
}

pub async fn get(
    State(state): State<SharedState>,
    AuthUser(user_id): AuthUser,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<accounts::Account>> {
    let account = accounts::find(&state.pool, user_id, id)
        .await?
        .ok_or(ApiError::NotFound)?;
    Ok(Json(account))
}

pub async fn verify(
    State(state): State<SharedState>,
    AuthUser(user_id): AuthUser,
    Path(id): Path<Uuid>,
    Json(req): Json<ReVerify>,
) -> ApiResult<(StatusCode, Json<AccountAck>)> {
    let account = accounts::find(&state.pool, user_id, id)
        .await?
        .ok_or(ApiError::NotFound)?;
    state
        .scheduler
        .enqueue_verify(account.clone(), req.external_password);
    Ok((
        StatusCode::ACCEPTED,
        Json(AccountAck {
            account_id: account.id,
            status: accounts::AccountStatus::Verifying,
        }),
    ))
}
