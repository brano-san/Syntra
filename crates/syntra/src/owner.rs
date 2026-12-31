use std::io;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use crossbeam_channel::{Receiver, Sender, bounded};
use std::thread;
use syntra_gfx::shell::Waker;
use sha2::{Sha256, Digest};

#[cfg_attr(windows, path = "owner/windows.rs")]
#[cfg_attr(target_os = "linux", path = "owner/linux.rs")]
mod endpoint;

pub struct Owner {
    channel: Arc<endpoint::Channel>,
    requests: Sender<String>,
    activation: Receiver<String>,
    stopping: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
}

impl Owner {
    pub fn claim() -> io::Result<Option<Self>> {
        let folder = crate::data_folder().ok_or(io::ErrorKind::NotFound)?;
        crate::prepare_data_folder(&folder)?;
        Self::open(&folder.canonicalize()?)
    }

    pub(crate) fn open(folder: &Path) -> io::Result<Option<Self>> {
        let key = format!("Syntra.1.{:x}", Sha256::digest(folder.as_os_str().as_encoded_bytes()));
        let Some(channel) = endpoint::Channel::open(&key)? else { return Ok(None) };
        let (requests, activation) = bounded(1);
        Ok(Some(Self { channel: Arc::new(channel), requests, activation, stopping: Arc::default(), worker: None }))
    }

    pub(crate) fn listen(&mut self, waker: Arc<dyn Waker>) -> io::Result<()> {
        let channel = self.channel.clone();
        let requests = self.requests.clone();
        let stopping = self.stopping.clone();
        self.worker = Some(thread::Builder::new().name("syntra-activation".into()).spawn(move || loop {
            let received = channel.wait();
            if stopping.load(Ordering::Acquire) {
                break;
            }
            match received {
                Ok(None) => continue,
                Ok(Some(token)) => {
                    syntra_gfx::diagnostics::event("window.ipc_received", 0);
                    let _ = requests.try_send(token);
                    waker.wake();
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => {
                    syntra_gfx::diagnostics::warn("owner_listener_failed");
                    waker.wake();
                    break;
                }
            }
        })?);
        syntra_gfx::diagnostics::event("window.owner_ready", std::process::id().into());
        Ok(())
    }

    pub(crate) fn activated(&self) -> Option<String> {
        self.activation.try_recv().ok()
    }

    pub(crate) fn ready(&self) -> bool {
        self.worker.as_ref().is_some_and(|job| !job.is_finished())
    }
}

impl Drop for Owner {
    fn drop(&mut self) {
        if let Some(worker) = self.worker.take() {
            self.stopping.store(true, Ordering::Release);
            if self.channel.signal().is_ok() {
                let _ = worker.join();
            }
        }
    }
}

#[cfg(test)]
mod tests;
