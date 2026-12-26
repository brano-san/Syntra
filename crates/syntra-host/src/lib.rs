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
        use syntra_core::phrase;
        let message = match self.kind {
            HostErrorKind::NotFound => phrase!("File or program not found", "Файл или программа не найдены"),
            HostErrorKind::PermissionDenied => phrase!("Access denied", "Нет доступа"),
            HostErrorKind::AlreadyExists => phrase!("File already exists", "Файл уже существует"),
            HostErrorKind::ForeignExecutable => phrase!("The program belongs to another system", "Программа предназначена для другой системы"),
            HostErrorKind::TargetMismatch => phrase!("WSL distribution or user changed", "Дистрибутив или пользователь WSL изменился"),
            HostErrorKind::TooLarge => phrase!("The host limit was reached", "Достигнут лимит исполнителя"),
            HostErrorKind::Cancelled => phrase!("Operation cancelled", "Операция отменена"),
            HostErrorKind::OutcomeUnknown => phrase!("Connection lost before confirmation", "Связь потеряна до подтверждения"),
            HostErrorKind::Unsupported => phrase!("Operation not supported by this host", "Исполнитель не поддерживает эту операцию"),
            HostErrorKind::Io => phrase!("Host input or output failed", "Ошибка ввода или вывода исполнителя"),
        };
        if self.message.starts_with('\u{1e}') {
            f.write_str(&self.message)
        } else {
            write!(f, "{message} ({})", self.message)
        }
    }
}

impl std::error::Error for HostError {}
