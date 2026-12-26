use serde::{Deserialize, Serialize};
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

ids!(ProjectId, WorkspaceId, SessionId, TabId, PaneId, WindowId);

const SEQUENCE_BITS: u32 = 20;
static LAST: AtomicU64 = AtomicU64::new(0);

fn next_id() -> u64 {
    let millis = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
    let floor = millis << SEQUENCE_BITS;
    let step = |last: u64| Some(floor.max(last + 1));
    match LAST.fetch_update(Ordering::Relaxed, Ordering::Relaxed, step) {
        Ok(last) | Err(last) => floor.max(last + 1),
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct NativeId(pub Arc<str>);

impl NativeId {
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
