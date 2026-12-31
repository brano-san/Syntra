use crate::client::{self, HostHandle, Sink};
use crate::proto::HostError;

#[cfg(unix)]
const PROGRAM_VARIABLE: &str = "SYNTRA_HOST";

#[cfg(windows)]
pub fn start(sink: Sink) -> Result<HostHandle, HostError> {
    let (tx, input) = crossbeam_channel::bounded(32);
    let (output, rx) = crossbeam_channel::bounded(32);
    std::thread::Builder::new().name("host-local".into()).spawn(move || {
        let _ = crate::server::serve_channels(input, output);
    })?;
    client::connect(client::Transport::channels(tx, rx), sink, |_| Ok(()))
}

#[cfg(unix)]
pub fn start(sink: Sink) -> Result<HostHandle, HostError> {
    let program = std::env::var_os(PROGRAM_VARIABLE).unwrap_or_else(|| "/proc/self/exe".into());
    client::spawned(program, sink)
}
