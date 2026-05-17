use super::browser::{send_command, BrowserInner};
use super::protocol::CdpError;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::sleep;

pub struct Page {
    inner: Arc<BrowserInner>,
    #[allow(dead_code)]
    target_id: String,
    session_id: String,
}

impl Page {
    pub(super) fn new(inner: Arc<BrowserInner>, target_id: String, session_id: String) -> Self {
        Self {
            inner,
            target_id,
            session_id,
        }
    }

    pub(super) async fn enable_domains(&self) -> Result<(), CdpError> {
        self.send("Page.enable", None).await?;
        self.send("DOM.enable", None).await?;
        self.send("Runtime.enable", None).await?;
        Ok(())
    }

    async fn send(
        &self,
        method: &str,
        params: Option<serde_json::Value>,
    ) -> Result<serde_json::Value, CdpError> {
        send_command(&self.inner, method, params, Some(&self.session_id)).await
    }

    pub async fn navigate(&self, url: &str) -> Result<(), CdpError> {
        self.send(
            "Page.navigate",
            Some(serde_json::json!({ "url": url })),
        )
        .await?;
        // Poll readyState until "complete" or a timeout. Cheap stand-in for Page.loadEventFired.
        for _ in 0..100 {
            let state = self.eval("document.readyState").await?;
            if state.as_str() == Some("complete") {
                return Ok(());
            }
            sleep(Duration::from_millis(150)).await;
        }
        Ok(())
    }

    pub async fn current_url(&self) -> Result<String, CdpError> {
        Ok(self
            .eval("window.location.href")
            .await?
            .as_str()
            .unwrap_or("")
            .to_string())
    }

    /// Evaluate a JS expression in the page and return the resulting JSON value.
    pub async fn eval(&self, expression: &str) -> Result<serde_json::Value, CdpError> {
        let result = self
            .send(
                "Runtime.evaluate",
                Some(serde_json::json!({
                    "expression": expression,
                    "returnByValue": true,
                    "awaitPromise": true,
                })),
            )
            .await?;
        Ok(result
            .get("result")
            .and_then(|r| r.get("value"))
            .cloned()
            .unwrap_or(serde_json::Value::Null))
    }

    /// Click an element by CSS selector. Returns Ok(false) if no element matched.
    pub async fn click(&self, selector: &str) -> Result<bool, CdpError> {
        let escaped = json_string_escape(selector);
        let expr = format!(
            "(() => {{ const el = document.querySelector({escaped}); if (!el) return false; el.click(); return true; }})()"
        );
        Ok(self.eval(&expr).await?.as_bool().unwrap_or(false))
    }

    /// Type into an element by CSS selector. Returns Ok(false) if no element matched.
    pub async fn type_into(&self, selector: &str, text: &str) -> Result<bool, CdpError> {
        let sel = json_string_escape(selector);
        let val = json_string_escape(text);
        let expr = format!(
            "(() => {{ \
                const el = document.querySelector({sel}); \
                if (!el) return false; \
                el.focus(); \
                const proto = Object.getPrototypeOf(el); \
                const setter = Object.getOwnPropertyDescriptor(proto, 'value')?.set; \
                if (setter) setter.call(el, {val}); else el.value = {val}; \
                el.dispatchEvent(new Event('input', {{ bubbles: true }})); \
                el.dispatchEvent(new Event('change', {{ bubbles: true }})); \
                return true; \
            }})()"
        );
        Ok(self.eval(&expr).await?.as_bool().unwrap_or(false))
    }

    /// Wait up to `timeout` for the selector to appear. Returns true if found.
    pub async fn wait_for_selector(
        &self,
        selector: &str,
        timeout: Duration,
    ) -> Result<bool, CdpError> {
        let deadline = tokio::time::Instant::now() + timeout;
        let sel = json_string_escape(selector);
        let expr = format!("!!document.querySelector({sel})");
        loop {
            if self.eval(&expr).await?.as_bool().unwrap_or(false) {
                return Ok(true);
            }
            if tokio::time::Instant::now() >= deadline {
                return Ok(false);
            }
            sleep(Duration::from_millis(200)).await;
        }
    }

    /// Capture a full-page PNG screenshot and return the raw bytes.
    pub async fn screenshot(&self) -> Result<Vec<u8>, CdpError> {
        let result = self
            .send(
                "Page.captureScreenshot",
                Some(serde_json::json!({ "format": "png" })),
            )
            .await?;
        let data = result
            .get("data")
            .and_then(|v| v.as_str())
            .ok_or_else(|| CdpError::Remote {
                code: -1,
                message: "no data in Page.captureScreenshot result".into(),
            })?;
        use base64::Engine;
        base64::engine::general_purpose::STANDARD
            .decode(data)
            .map_err(|e| CdpError::Remote {
                code: -1,
                message: format!("base64 decode: {e}"),
            })
    }
}

fn json_string_escape(s: &str) -> String {
    serde_json::Value::String(s.to_string()).to_string()
}
