//! The local app. `desk` holds what the screens do; `server` (feature) puts it on 127.0.0.1.
pub mod desk;
#[cfg(feature = "server")]
pub mod server;
