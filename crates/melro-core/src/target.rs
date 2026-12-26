use serde::{Deserialize, Serialize};
use std::fmt;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Target {
    Local,
    Wsl { distro: Arc<str> },
}

impl Target {
    pub fn wsl(distro: &str) -> Self {
        Self::Wsl { distro: distro.into() }
    }

    pub fn is_local(&self) -> bool {
        matches!(self, Self::Local)
    }

    pub fn path_style(&self) -> PathStyle {
        match self {
            Self::Local if cfg!(windows) => PathStyle::Windows,
            _ => PathStyle::Posix,
        }
    }
}

impl fmt::Display for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Local => f.write_str("local"),
            Self::Wsl { distro } => write!(f, "wsl:{distro}"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathStyle {
    Windows,
    Posix,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TargetPath {
    pub target: Target,
    pub path: Arc<str>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TargetFacts {
    pub os: String,
    pub distro: Option<String>,
    pub user: String,
    pub home: String,
    pub helper_version: String,
}
