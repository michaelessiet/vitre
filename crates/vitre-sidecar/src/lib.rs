//! Node sidecar lifecycle for Vitre: spawn with the stdin bootstrap envelope,
//! readiness polling, and a restart-with-backoff supervisor. Ported from the
//! Tauri experiment's `backend.rs`
//! (`feat/desktop-tauri-m2:apps/desktop-tauri/src-tauri/src/backend.rs`).
//!
//! `VITRE_SIDECAR_BINARY` swaps Node for a native sidecar binary with the same protocol, such
//! as the Uni gateway in `apps/server-uni`; Node stays the default.

mod spawn;
mod supervisor;

pub use spawn::{
    BackendInfo, GATEWAY_NODE_ENV, GATEWAY_SERVER_ENTRY_ENV, SIDECAR_BINARY_ENV, Sidecar,
    SidecarConfig,
};
pub use supervisor::{Supervisor, SupervisorStatus};
