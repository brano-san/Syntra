#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Request {
    Check,
    Download,
    Install,
    Cancel,
    Restart,
    WhenSafe,
    CancelPlan,
    StopAndUpdate,
    ConfirmStop,
    KeepRunning,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Step {
    Download,
    Verify,
    Prepare,
    Ready,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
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
    Preparing,
    Retry(Step, Failure),
    RolledBack,
    Scheduled,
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
