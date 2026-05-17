//! `send_connection_request` task implementation.
//!
//! See `docs/tech-spec.md` §5.1 for the executor behaviour contract.
//!
//! LinkedIn DOM selectors change frequently. The constants below are best-effort
//! starting points; expect to iterate against the live site.

use super::{launch_browser_for_account, TaskFailure};
use crate::config::Config;
use crate::db::accounts::Account;
use crate::db::tasks::Task;
use serde::Deserialize;
use serde_json::json;
use sqlx::PgPool;
use std::time::Duration;

#[derive(Debug, Deserialize)]
struct Payload {
    target_url: String,
    #[serde(default)]
    message: Option<String>,
}

pub async fn execute(
    _pool: &PgPool,
    config: &Config,
    account: &Account,
    task: &Task,
) -> Result<serde_json::Value, TaskFailure> {
    let payload: Payload = serde_json::from_value(task.payload.clone())
        .map_err(|e| TaskFailure::Failed(json!({ "reason": format!("bad payload: {e}") })))?;

    if let Some(msg) = &payload.message {
        if msg.chars().count() > 300 {
            return Err(TaskFailure::Failed(json!({
                "reason": "message exceeds 300 characters"
            })));
        }
    }

    let browser = launch_browser_for_account(config, account)
        .await
        .map_err(|e| TaskFailure::Failed(json!({ "reason": format!("launch: {e}") })))?;

    let page = browser
        .new_page()
        .await
        .map_err(|e| TaskFailure::Failed(json!({ "reason": format!("new page: {e}") })))?;

    page.navigate(&payload.target_url)
        .await
        .map_err(|e| TaskFailure::Failed(json!({ "reason": format!("navigate: {e}") })))?;

    // If we landed on a login page the session is gone.
    let url = page.current_url().await.unwrap_or_default();
    if url.contains("/login") || url.contains("/uas/login") || url.contains("/checkpoint/") {
        browser.shutdown().await;
        return Err(TaskFailure::Blocked(
            json!({ "reason": "session_expired", "landed_on": url }),
        ));
    }

    // Find a Connect button. LinkedIn surfaces it either directly on the action bar
    // or inside the "More" dropdown — try the action-bar first.
    let connect_selectors = [
        "button[aria-label^='Invite'][aria-label*='connect']",
        "button[aria-label*='Connect']",
    ];

    let mut clicked = false;
    for sel in connect_selectors {
        if page.wait_for_selector(sel, Duration::from_secs(5)).await.unwrap_or(false)
            && page.click(sel).await.unwrap_or(false)
        {
            clicked = true;
            break;
        }
    }

    if !clicked {
        browser.shutdown().await;
        return Err(TaskFailure::Failed(json!({
            "reason": "connect_unavailable",
            "target_url": payload.target_url,
        })));
    }

    // Modal should now be open. If a message was provided, click "Add a note".
    if let Some(message) = payload.message.as_deref() {
        if page
            .wait_for_selector(
                "button[aria-label='Add a note']",
                Duration::from_secs(5),
            )
            .await
            .unwrap_or(false)
        {
            let _ = page.click("button[aria-label='Add a note']").await;
            if page
                .wait_for_selector("#custom-message", Duration::from_secs(5))
                .await
                .unwrap_or(false)
            {
                let _ = page.type_into("#custom-message", message).await;
            }
        }
    }

    // Click "Send" / "Send now" / "Send without a note".
    let send_selectors = [
        "button[aria-label='Send invitation']",
        "button[aria-label='Send now']",
        "button[aria-label*='Send']",
    ];
    let mut sent = false;
    for sel in send_selectors {
        if page.click(sel).await.unwrap_or(false) {
            sent = true;
            break;
        }
    }

    browser.shutdown().await;

    if !sent {
        return Err(TaskFailure::Failed(json!({
            "reason": "send_button_not_found",
        })));
    }

    Ok(json!({
        "sent_at": chrono::Utc::now(),
        "target_url": payload.target_url,
        "with_message": payload.message.is_some(),
    }))
}
