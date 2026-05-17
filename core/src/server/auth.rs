use super::error::{ApiError, ApiResult};
use super::SharedState;
use crate::db::users;
use argon2::password_hash::{rand_core::OsRng, PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::Argon2;
use axum::{
    async_trait,
    extract::{FromRequestParts, State},
    http::request::Parts,
    Json,
};
use chrono::{Duration, Utc};
use jsonwebtoken::{decode, encode, DecodingKey, EncodingKey, Header, Validation};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Deserialize)]
pub struct Credentials {
    pub email: String,
    pub password: String,
}

#[derive(Debug, Serialize)]
pub struct AuthResponse {
    pub user_id: Uuid,
    pub token: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct Claims {
    sub: Uuid,
    exp: i64,
}

pub async fn signup(
    State(state): State<SharedState>,
    Json(creds): Json<Credentials>,
) -> ApiResult<(axum::http::StatusCode, Json<AuthResponse>)> {
    validate_password(&creds.password)?;
    let hash = hash_password(&creds.password)?;
    let user = users::create(&state.pool, &creds.email.to_lowercase(), &hash).await?;
    let token = mint_token(&state, user.id)?;
    Ok((
        axum::http::StatusCode::CREATED,
        Json(AuthResponse {
            user_id: user.id,
            token,
        }),
    ))
}

pub async fn login(
    State(state): State<SharedState>,
    Json(creds): Json<Credentials>,
) -> ApiResult<Json<AuthResponse>> {
    let user = users::find_by_email(&state.pool, &creds.email.to_lowercase())
        .await?
        .ok_or(ApiError::Unauthorized)?;
    verify_password(&creds.password, &user.password_hash)?;
    let token = mint_token(&state, user.id)?;
    Ok(Json(AuthResponse {
        user_id: user.id,
        token,
    }))
}

fn validate_password(p: &str) -> ApiResult<()> {
    if p.len() < 8 {
        return Err(ApiError::BadRequest("password must be at least 8 characters".into()));
    }
    Ok(())
}

fn hash_password(password: &str) -> ApiResult<String> {
    let mut rng = OsRng;
    let salt = SaltString::generate(&mut rng);
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|e| ApiError::Internal(format!("hash: {e}")))
}

fn verify_password(password: &str, hash: &str) -> ApiResult<()> {
    let parsed = PasswordHash::new(hash).map_err(|_| ApiError::Unauthorized)?;
    Argon2::default()
        .verify_password(password.as_bytes(), &parsed)
        .map_err(|_| ApiError::Unauthorized)
}

fn mint_token(state: &SharedState, user_id: Uuid) -> ApiResult<String> {
    let claims = Claims {
        sub: user_id,
        exp: (Utc::now() + Duration::days(7)).timestamp(),
    };
    encode(
        &Header::default(),
        &claims,
        &EncodingKey::from_secret(&state.config.jwt_secret),
    )
    .map_err(|e| ApiError::Internal(format!("jwt: {e}")))
}

/// Extractor for the authenticated user id, decoded from the `Authorization: Bearer …` header.
/// WebSocket upgrades fall back to `?token=…`.
pub struct AuthUser(pub Uuid);

#[async_trait]
impl FromRequestParts<SharedState> for AuthUser {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &SharedState,
    ) -> Result<Self, Self::Rejection> {
        let token = parts
            .headers
            .get(axum::http::header::AUTHORIZATION)
            .and_then(|h| h.to_str().ok())
            .and_then(|h| h.strip_prefix("Bearer ").or_else(|| h.strip_prefix("bearer ")))
            .map(|s| s.to_string())
            .or_else(|| {
                parts.uri.query().and_then(|q| {
                    q.split('&').find_map(|kv| {
                        let mut it = kv.splitn(2, '=');
                        match (it.next(), it.next()) {
                            (Some("token"), Some(v)) => Some(v.to_string()),
                            _ => None,
                        }
                    })
                })
            })
            .ok_or(ApiError::Unauthorized)?;

        let data = decode::<Claims>(
            &token,
            &DecodingKey::from_secret(&state.config.jwt_secret),
            &Validation::default(),
        )
        .map_err(|_| ApiError::Unauthorized)?;

        Ok(AuthUser(data.claims.sub))
    }
}
