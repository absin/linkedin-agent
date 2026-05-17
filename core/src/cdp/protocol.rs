use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum CdpError {
    #[error("chromium failed to start: {0}")]
    LaunchFailed(String),

    #[error("could not reach chromium debugging endpoint: {0}")]
    EndpointUnreachable(String),

    #[error("websocket error: {0}")]
    WebSocket(#[from] tokio_tungstenite::tungstenite::Error),

    #[error("cdp returned an error: {code} {message}")]
    Remote { code: i64, message: String },

    #[error("cdp request timed out")]
    Timeout,

    #[error("cdp connection closed unexpectedly")]
    ConnectionClosed,

    #[error("serialization: {0}")]
    Serde(#[from] serde_json::Error),

    #[error("io: {0}")]
    Io(#[from] std::io::Error),

    #[error("http: {0}")]
    Http(#[from] reqwest::Error),
}

#[derive(Debug, Serialize)]
pub(super) struct Request<'a> {
    pub id: u64,
    pub method: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub params: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none", rename = "sessionId")]
    pub session_id: Option<&'a str>,
}

#[allow(dead_code)]
#[derive(Debug, Deserialize)]
pub(super) struct Response {
    pub id: Option<u64>,
    #[serde(default)]
    pub result: Option<serde_json::Value>,
    #[serde(default)]
    pub error: Option<RemoteError>,
    #[serde(default)]
    pub method: Option<String>,
    #[serde(default)]
    pub params: Option<serde_json::Value>,
    #[serde(default, rename = "sessionId")]
    pub session_id: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(super) struct RemoteError {
    pub code: i64,
    pub message: String,
}

#[derive(Debug, Deserialize)]
pub(super) struct VersionResponse {
    #[serde(rename = "webSocketDebuggerUrl")]
    pub web_socket_debugger_url: String,
}
