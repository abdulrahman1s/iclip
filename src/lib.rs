//! Shares the clipboard between an iPhone and a Wayland desktop, in two parts:
//!
//! - `bridge` holds the pairing key and talks to the phone. It runs as its own
//!   system user and also decodes everything the phone sends.
//! - `session` runs in the desktop session and holds nothing. The two exchange
//!   only plain text and images (`wire`).
//!
//! `pair` and `mount` run rarely: once per phone, and after the phone restarts.
//!
//! The pasteboard protocol follows continuity-rs (Copyright (c) 2026 ksc98, MIT).

pub mod bridge;
pub mod decode;
pub mod mount;
pub mod pair;
pub mod pasteboard;
pub mod session;
pub mod tunnel;
pub mod wire;
