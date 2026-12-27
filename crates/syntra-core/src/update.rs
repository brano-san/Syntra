#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Request {
    Check,
    Download,
    Cancel,
    Restart,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Failure {
    Network,
    Invalid,
    Signature,
    Verifier,
    Unsupported,
    Io,
    Busy,
    Restart,
    Save,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Release {
    pub version: String,
    pub notes: String,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Phase {
    #[default]
    Idle,
    Checking,
    Current,
    Available,
    Downloading {
        received: u64,
        total: u64,
    },
    Verifying,
    Ready,
    Deferred,
    Failed(Failure),
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Status {
    pub checked: Option<u64>,
    pub phase: Phase,
    pub release: Option<Release>,
    pub managed: bool,
}
