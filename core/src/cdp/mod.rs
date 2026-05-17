//! Chrome DevTools Protocol client.
//!
//! See `docs/architecture-spec.md` §4.3 and §6.
//!
//! Scope for MVP: launch Chromium with a per-account `--user-data-dir`, connect to
//! its CDP WebSocket, and expose the minimum surface used by `automation::send_connection_request`
//! (navigate, click, type, screenshot, eval).

mod browser;
mod page;
mod protocol;

pub use browser::{profile_dir_for, Browser};
pub use page::Page;
pub use protocol::CdpError;
