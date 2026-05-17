use super::page::Page;
use super::protocol::{CdpError, Request, Response, VersionResponse};
use futures::{SinkExt, StreamExt};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::process::{Child, Command};
use tokio::sync::{mpsc, oneshot, Mutex};
use tokio::time::sleep;
use tokio_tungstenite::tungstenite::Message;

/// A running Chromium subprocess with an open CDP WebSocket.
pub struct Browser {
    process: Child,
    pub(super) inner: Arc<BrowserInner>,
}

pub(super) struct BrowserInner {
    next_id: AtomicU64,
    pending: Mutex<HashMap<u64, oneshot::Sender<Result<serde_json::Value, CdpError>>>>,
    out_tx: mpsc::UnboundedSender<String>,
}

impl Browser {
    pub async fn launch(
        chromium: &Path,
        user_data_dir: &Path,
        headless: bool,
    ) -> Result<Self, CdpError> {
        tokio::fs::create_dir_all(user_data_dir).await?;
        let port = pick_free_port().await?;

        let mut cmd = Command::new(chromium);
        cmd.arg(format!("--remote-debugging-port={port}"))
            .arg(format!("--user-data-dir={}", user_data_dir.display()))
            .arg("--no-first-run")
            .arg("--no-default-browser-check")
            .arg("--disable-features=Translate")
            .arg("--disable-blink-features=AutomationControlled")
            .kill_on_drop(true);

        if headless {
            cmd.arg("--headless=new");
        }

        let process = cmd
            .spawn()
            .map_err(|e| CdpError::LaunchFailed(e.to_string()))?;

        let ws_url = wait_for_endpoint(port).await?;
        let (ws, _) = tokio_tungstenite::connect_async(&ws_url).await?;
        let (mut sink, mut stream) = ws.split();

        let (out_tx, mut out_rx) = mpsc::unbounded_channel::<String>();
        let inner = Arc::new(BrowserInner {
            next_id: AtomicU64::new(1),
            pending: Mutex::new(HashMap::new()),
            out_tx,
        });

        // Outgoing writer.
        tokio::spawn(async move {
            while let Some(msg) = out_rx.recv().await {
                if sink.send(Message::Text(msg)).await.is_err() {
                    break;
                }
            }
        });

        // Incoming reader.
        let inner_for_reader = inner.clone();
        tokio::spawn(async move {
            while let Some(Ok(msg)) = stream.next().await {
                if let Message::Text(text) = msg {
                    if let Ok(resp) = serde_json::from_str::<Response>(&text) {
                        if let Some(id) = resp.id {
                            let mut pending = inner_for_reader.pending.lock().await;
                            if let Some(tx) = pending.remove(&id) {
                                let result = if let Some(err) = resp.error {
                                    Err(CdpError::Remote {
                                        code: err.code,
                                        message: err.message,
                                    })
                                } else {
                                    Ok(resp.result.unwrap_or(serde_json::Value::Null))
                                };
                                let _ = tx.send(result);
                            }
                        }
                        // Events (method present, no id) are ignored for MVP.
                    }
                }
            }
        });

        Ok(Browser { process, inner })
    }

    pub async fn send(
        &self,
        method: &str,
        params: Option<serde_json::Value>,
    ) -> Result<serde_json::Value, CdpError> {
        send_command(&self.inner, method, params, None).await
    }

    /// Open a new tab and return a Page bound to its target session.
    pub async fn new_page(&self) -> Result<Page, CdpError> {
        let result = self
            .send(
                "Target.createTarget",
                Some(serde_json::json!({ "url": "about:blank" })),
            )
            .await?;
        let target_id = result
            .get("targetId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| CdpError::Remote {
                code: -1,
                message: "Target.createTarget returned no targetId".into(),
            })?
            .to_string();

        let attach = self
            .send(
                "Target.attachToTarget",
                Some(serde_json::json!({ "targetId": target_id, "flatten": true })),
            )
            .await?;
        let session_id = attach
            .get("sessionId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| CdpError::Remote {
                code: -1,
                message: "Target.attachToTarget returned no sessionId".into(),
            })?
            .to_string();

        let page = Page::new(self.inner.clone(), target_id, session_id);
        page.enable_domains().await?;
        Ok(page)
    }

    pub async fn shutdown(mut self) {
        let _ = self.send("Browser.close", None).await;
        let _ = self.process.kill().await;
    }
}

pub(super) async fn send_command(
    inner: &BrowserInner,
    method: &str,
    params: Option<serde_json::Value>,
    session_id: Option<&str>,
) -> Result<serde_json::Value, CdpError> {
    let id = inner.next_id.fetch_add(1, Ordering::Relaxed);
    let req = Request {
        id,
        method,
        params,
        session_id,
    };
    let payload = serde_json::to_string(&req)?;

    let (tx, rx) = oneshot::channel();
    inner.pending.lock().await.insert(id, tx);

    inner
        .out_tx
        .send(payload)
        .map_err(|_| CdpError::ConnectionClosed)?;

    match tokio::time::timeout(Duration::from_secs(30), rx).await {
        Ok(Ok(result)) => result,
        Ok(Err(_)) => Err(CdpError::ConnectionClosed),
        Err(_) => {
            inner.pending.lock().await.remove(&id);
            Err(CdpError::Timeout)
        }
    }
}

async fn pick_free_port() -> Result<u16, CdpError> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();
    drop(listener);
    Ok(port)
}

async fn wait_for_endpoint(port: u16) -> Result<String, CdpError> {
    let url = format!("http://127.0.0.1:{port}/json/version");
    let client = reqwest::Client::new();
    let mut last_err = String::new();
    for _ in 0..50 {
        match client.get(&url).send().await {
            Ok(resp) => {
                let body: VersionResponse = resp.json().await?;
                return Ok(body.web_socket_debugger_url);
            }
            Err(e) => last_err = e.to_string(),
        }
        sleep(Duration::from_millis(200)).await;
    }
    Err(CdpError::EndpointUnreachable(last_err))
}

/// Convenience: build the per-account `--user-data-dir` path.
pub fn profile_dir_for(account_profiles_dir: &Path, account_id: uuid::Uuid) -> PathBuf {
    account_profiles_dir.join(account_id.to_string())
}
