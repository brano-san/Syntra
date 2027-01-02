pub mod program;
pub mod proto;
pub mod frame;
pub mod client;
pub mod server;
pub mod local;
pub mod usage;
pub mod wsl;
mod account;
mod process;
mod requests;
mod resolve;
mod error;

pub use client::{HostEvent, HostHandle};
pub use requests::regular::{icon_file, icon_entries};
pub use requests::unfinished_copy;

use proto::{HostError, HostErrorKind};

impl HostError {
    pub(crate) fn new(kind: HostErrorKind, message: &'static str) -> Self {
        Self { kind, message: message.into() }
    }

    pub fn cancelled() -> Self {
        Self::new(HostErrorKind::Cancelled, "cancelled")
    }
}

impl std::error::Error for HostError {}
