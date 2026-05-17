//! LinkedIn login flow used during account verification.
//!
//! See `docs/product-spec.md` §4 step 3 and `docs/tech-spec.md` §8.
//!
//! Behaviour:
//! 1. Launch Chromium against the account's persisted user-data-dir.
//! 2. Navigate to `linkedin.com/feed`. If the existing session is already
//!    authenticated, we're done — no credentials are typed.
//! 3. Otherwise navigate to the login page, type credentials, and submit.
//! 4. Poll for either: a feed URL (success), a challenge page (`needs_review`),
//!    or persistent error (`failed`).

use crate::cdp::Browser;
use crate::config::Config;
use crate::db::accounts::{self, Account, AccountStatus};
use crate::db::tasks;
use crate::scheduler::Event;
use anyhow::Result;
use serde_json::json;
use sqlx::PgPool;
use std::path::PathBuf;
use std::time::Duration;
use tokio::sync::broadcast;
use tokio::time::sleep;

pub async fn verify(
    pool: &PgPool,
    config: &Config,
    events: &broadcast::Sender<Event>,
    account: &Account,
    external_password: Option<&str>,
) -> Result<()> {
    accounts::update_status(pool, account.id, AccountStatus::Verifying, None).await?;
    let _ = events.send(Event::AccountUpdate {
        account_id: account.id,
        status: AccountStatus::Verifying,
    });

    let profile_dir = PathBuf::from(&account.profile_dir);
    let browser = match Browser::launch(&config.chromium_path, &profile_dir, false).await {
        Ok(b) => b,
        Err(e) => {
            return finish(pool, events, account, AccountStatus::Failed, Some(&e.to_string())).await;
        }
    };

    let outcome = perform_login(&browser, &account.external_email, external_password).await;
    browser.shutdown().await;

    match outcome {
        Outcome::Active => finish(pool, events, account, AccountStatus::Active, None).await,
        Outcome::NeedsReview(reason) => {
            finish(pool, events, account, AccountStatus::NeedsReview, Some(&reason)).await
        }
        Outcome::Failed(reason) => {
            finish(pool, events, account, AccountStatus::Failed, Some(&reason)).await
        }
    }
}

enum Outcome {
    Active,
    NeedsReview(String),
    Failed(String),
}

async fn perform_login(
    browser: &Browser,
    email: &str,
    password: Option<&str>,
) -> Outcome {
    let page = match browser.new_page().await {
        Ok(p) => p,
        Err(e) => return Outcome::Failed(format!("cdp: {e}")),
    };

    if let Err(e) = page.navigate("https://www.linkedin.com/feed/").await {
        return Outcome::Failed(format!("navigate feed: {e}"));
    }

    if matches!(check_state(&page).await, State::Authenticated) {
        return Outcome::Active;
    }

    let Some(password) = password else {
        return Outcome::NeedsReview(
            "no stored session and no password supplied — manually log in via the open Chromium window, then POST /accounts/:id/verify with the password to re-check".into(),
        );
    };

    if let Err(e) = page.navigate("https://www.linkedin.com/login").await {
        return Outcome::Failed(format!("navigate login: {e}"));
    }
    if !page
        .wait_for_selector("#username", Duration::from_secs(15))
        .await
        .unwrap_or(false)
    {
        return Outcome::NeedsReview("login form did not appear".into());
    }

    let _ = page.type_into("#username", email).await;
    let _ = page.type_into("#password", password).await;
    let _ = page.click("button[type=submit]").await;

    // Poll outcome for up to 30s.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    loop {
        sleep(Duration::from_millis(750)).await;
        match check_state(&page).await {
            State::Authenticated => return Outcome::Active,
            State::Challenge(reason) => return Outcome::NeedsReview(reason),
            State::LoginError(reason) => return Outcome::Failed(reason),
            State::Unknown => {
                if tokio::time::Instant::now() >= deadline {
                    return Outcome::NeedsReview(
                        "login state unclear after 30s — finish manually if needed".into(),
                    );
                }
            }
        }
    }
}

enum State {
    Authenticated,
    Challenge(String),
    LoginError(String),
    Unknown,
}

async fn check_state(page: &crate::cdp::Page) -> State {
    let Ok(url) = page.current_url().await else {
        return State::Unknown;
    };

    if url.contains("/feed") || url.contains("/in/") || url.contains("/checkpoint/lg/") {
        if url.contains("/checkpoint/") {
            return State::Challenge(format!("checkpoint at {url}"));
        }
        return State::Authenticated;
    }

    if url.contains("/checkpoint/") || url.contains("/captcha") || url.contains("/uas/login-submit") {
        return State::Challenge(format!("challenge at {url}"));
    }

    // Look for a visible error message on the login form.
    if let Ok(err_text) = page
        .eval(
            "(() => { const e = document.querySelector('#error-for-password, .alert-error'); return e ? e.innerText.trim() : ''; })()",
        )
        .await
    {
        if let Some(text) = err_text.as_str() {
            if !text.is_empty() {
                return State::LoginError(text.to_string());
            }
        }
    }

    State::Unknown
}

async fn finish(
    pool: &PgPool,
    events: &broadcast::Sender<Event>,
    account: &Account,
    status: AccountStatus,
    last_error: Option<&str>,
) -> Result<()> {
    accounts::update_status(pool, account.id, status, last_error).await?;
    tasks::log_action(
        pool,
        None,
        Some(account.id),
        "account_verify",
        Some(&json!({ "status": status, "last_error": last_error })),
    )
    .await?;
    let _ = events.send(Event::AccountUpdate {
        account_id: account.id,
        status,
    });
    Ok(())
}
