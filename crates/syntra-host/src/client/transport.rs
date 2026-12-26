use super::*;
use crate::frame::{self, FrameError};
use std::process::{Child, Command, Stdio};
use std::io;
use std::sync::atomic::AtomicU16;

pub(crate) struct Transport {
    pub tx: Sender<ToHost>,
    pub rx: Receiver<FromHost>,
    pub errors: Receiver<HostError>,
    pub version: Arc<AtomicU16>,
    child: Option<Child>,
}

impl Transport {
    #[cfg(any(windows, test))]
    pub fn channels(tx: Sender<ToHost>, rx: Receiver<FromHost>) -> Self {
        Self { tx, rx, errors: crossbeam_channel::never(), version: Arc::new(AtomicU16::new(NEWEST_VERSION)), child: None }
    }

    pub fn spawn(mut command: Command) -> Result<Self, HostError> {
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(windows::Win32::System::Threading::CREATE_NO_WINDOW.0);
        }
        let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
        let missing = || io::Error::other("missing helper pipe");
        let mut stdout = child.stdout.take().ok_or_else(missing)?;
        let mut stdin = child.stdin.take().ok_or_else(missing)?;
        let (tx, output) = bounded(16);
        let (input, rx) = bounded(32);
        let (failed, errors) = bounded(1);
        let fail = failed.clone();
        let negotiated = Arc::new(AtomicU16::new(0));
        let transport = Self { tx, rx, errors, version: negotiated.clone(), child: Some(child) };
        thread::Builder::new().name("host-transport".into()).spawn(move || {
            let version = match frame::handshake_client(&mut stdout, &mut stdin) {
                Ok(version) => version,
                Err(e) => {
                    let kind = if matches!(e, FrameError::Version | FrameError::Magic) { HostErrorKind::Unsupported } else { HostErrorKind::Io };
                    let _ = failed.try_send(HostError::new(kind, e.to_string()));
                    return;
                }
            };
            negotiated.store(version, Ordering::Release);
            let writer = thread::Builder::new().name("host-command".into()).spawn(move || {
                let mut buf = Vec::new();
                for msg in output {
                    if let Err(e) = frame::write_frame(&mut stdin, &msg, &mut buf) {
                        let _ = fail.try_send(HostError::new(HostErrorKind::Io, e.to_string()));
                        break;
                    }
                }
            });
            if let Err(e) = writer {
                let _ = failed.try_send(e.into());
                return;
            }
            let mut buf = Vec::new();
            loop {
                match frame::read_frame(&mut stdout, &mut buf) {
                    Ok(msg) => {
                        let end = matches!(msg, FromHost::Drained { .. });
                        if input.send(msg).is_err() || end {
                            break;
                        }
                    }
                    Err(e) => {
                        let _ = failed.try_send(HostError::new(HostErrorKind::Io, e.to_string()));
                        break;
                    }
                }
            }
        })?;
        Ok(transport)
    }
}

impl Drop for Transport {
    fn drop(&mut self) {
        self.tx = bounded(0).0;
        self.rx = bounded(0).1;
        if let Some(mut child) = self.child.take() {
            let limit = Instant::now() + Duration::from_secs(3);
            while Instant::now() < limit {
                if let Ok(Some(_)) = child.try_wait() {
                    return;
                }
                thread::park_timeout(Duration::from_millis(20));
            }
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}
