use serde::{Deserialize, Serialize};
use std::fmt;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Target {
    Local,
    Wsl(WslTarget),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WslTarget {
    pub registration: Arc<str>,
    pub user: Arc<str>,
    pub distro: Arc<str>,
}

impl PartialEq for WslTarget {
    fn eq(&self, other: &Self) -> bool {
        self.registration == other.registration && self.user == other.user
    }
}

impl Eq for WslTarget {}

impl Hash for WslTarget {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.registration.hash(state);
        self.user.hash(state);
    }
}

impl Target {
    pub fn wsl(registration: &str, distro: &str, user: &str) -> Self {
        Self::Wsl(WslTarget { registration: registration.into(), user: user.into(), distro: distro.into() })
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

    pub fn accepts(&self, bound: Option<&TargetFacts>, reported: &TargetFacts) -> Result<(), TargetMismatch> {
        if let Self::Wsl(wsl) = self {
            if reported.registration.as_deref() != Some(&*wsl.registration) {
                return Err(TargetMismatch::Registration);
            }
            if reported.os != "linux" {
                return Err(TargetMismatch::System);
            }
            if reported.user != *wsl.user || reported.uid.is_none() {
                return Err(TargetMismatch::User);
            }
        }
        match bound {
            Some(bound) if bound.os != reported.os => Err(TargetMismatch::System),
            Some(bound) if bound.uid != reported.uid || bound.user != reported.user => Err(TargetMismatch::User),
            Some(bound) if bound.home != reported.home => Err(TargetMismatch::Home),
            _ => Ok(()),
        }
    }
}

impl fmt::Display for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Local => f.write_str("local"),
            Self::Wsl(wsl) => write!(f, "wsl:{}:{}", wsl.distro, wsl.user),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TargetMismatch {
    Registration,
    System,
    User,
    Home,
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
    pub registration: Option<String>,
    pub distro: Option<String>,
    pub user: String,
    pub uid: Option<u32>,
    pub home: String,
    pub helper_version: String,
}

#[cfg(test)]
mod tests;
