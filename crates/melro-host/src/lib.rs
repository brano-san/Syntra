pub mod program;
pub mod proto;
pub mod frame;
pub mod client;
pub mod server;
pub mod local;
pub mod wsl;
mod process;
mod requests;
mod resolve;

pub use client::{HostEvent, HostHandle};

use proto::{HostError, HostErrorKind};
use std::io;

impl HostError {
    pub(crate) fn new(kind: HostErrorKind, message: impl Into<String>) -> Self {
        Self { kind, message: message.into() }
    }

    fn cancelled() -> Self {
        Self::new(HostErrorKind::Cancelled, "cancelled")
    }
}

impl From<io::Error> for HostError {
    fn from(error: io::Error) -> Self {
        let kind = match error.kind() {
            io::ErrorKind::NotFound => HostErrorKind::NotFound,
            io::ErrorKind::AlreadyExists => HostErrorKind::AlreadyExists,
            io::ErrorKind::PermissionDenied => HostErrorKind::PermissionDenied,
            _ => HostErrorKind::Io,
        };
        Self::new(kind, error.to_string())
    }
}

impl std::fmt::Display for HostError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for HostError {}
