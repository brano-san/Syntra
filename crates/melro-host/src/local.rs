use crate::client::{self, HostHandle, Sink};
use crate::proto::HostError;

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
    let exe = std::env::current_exe()?.with_file_name("melro-hostd");
    client::spawned(exe, sink)
}
