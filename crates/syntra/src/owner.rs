use std::io;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use syntra_gfx::shell::Waker;
use sha2::{Sha256, Digest};

#[cfg_attr(windows, path = "owner/windows.rs")]
#[cfg_attr(target_os = "linux", path = "owner/linux.rs")]
mod endpoint;

pub struct Owner {
    channel: Arc<endpoint::Channel>,
    activation: Arc<AtomicBool>,
    stopping: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
}

impl Owner {
    pub fn claim() -> io::Result<Option<Self>> {
        let folder = crate::data_folder().ok_or(io::ErrorKind::NotFound)?;
        std::fs::create_dir_all(&folder)?;
        Self::open(&folder.canonicalize()?)
    }

    fn open(folder: &Path) -> io::Result<Option<Self>> {
        let key = format!("Syntra.1.{:x}", Sha256::digest(folder.as_os_str().as_encoded_bytes()));
        let Some(channel) = endpoint::Channel::open(&key)? else { return Ok(None) };
        Ok(Some(Self { channel: Arc::new(channel), activation: Arc::default(), stopping: Arc::default(), worker: None }))
    }

    pub(crate) fn listen(&mut self, waker: Arc<dyn Waker>) -> io::Result<()> {
        let channel = self.channel.clone();
        let activation = self.activation.clone();
        let stopping = self.stopping.clone();
        self.worker = Some(thread::Builder::new().name("syntra-activation".into()).spawn(move || loop {
            let received = channel.wait();
            if stopping.load(Ordering::Acquire) {
                break;
            }
            match received {
                Ok(false) => continue,
                Ok(true) => {
                    syntra_gfx::diagnostics::event("window.ipc_received", 0);
                    activation.store(true, Ordering::Release);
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

    pub(crate) fn activated(&self) -> bool {
        self.activation.swap(false, Ordering::AcqRel)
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
