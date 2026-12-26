use serde::{Deserialize, Serialize};
use std::hash::{BuildHasher, Hasher, RandomState};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

macro_rules! ids {
    ($($name:ident),+ $(,)?) => {$(
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub u64);

        impl $name {
            pub fn fresh() -> Self {
                Self(next_id())
            }
        }
    )+};
}

ids!(ProjectId, WorkspaceId, SessionId, TabId, PaneId, WindowId, ConnectionId);

const SEQUENCE_BITS: u32 = 20;
static LAST: AtomicU64 = AtomicU64::new(0);

fn next_id() -> u64 {
    let millis = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
    LAST.fetch_max((millis << SEQUENCE_BITS).saturating_sub(1), Ordering::Relaxed);
    LAST.fetch_add(1, Ordering::Relaxed) + 1
}

pub fn allocate_above(highest_stored: u64) {
    LAST.fetch_max(highest_stored, Ordering::Relaxed);
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct NativeId(pub Arc<str>);

impl NativeId {
    pub fn unique() -> Self {
        let random = || RandomState::new().build_hasher().finish();
        let (high, low) = (random(), random());
        format!("{:08x}-{:04x}-4{:03x}-{:04x}-{:012x}", high >> 32, (high >> 16) & 0xffff, high & 0xfff, (low >> 48) & 0x3fff | 0x8000, low & 0xffff_ffff_ffff).into()
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&str> for NativeId {
    fn from(value: &str) -> Self {
        Self(value.into())
    }
}

impl From<String> for NativeId {
    fn from(value: String) -> Self {
        Self(value.into())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ApprovalId {
    pub connection: ConnectionId,
    pub serial: u32,
}

#[cfg(test)]
mod tests;
