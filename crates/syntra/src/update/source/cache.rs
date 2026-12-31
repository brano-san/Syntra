use super::*;
use crate::update::install::{files, io, lock_error};
use serde::Serialize;
use std::io::{Seek, SeekFrom};
use std::path::PathBuf;
use syntra_core::update::Step;
use syntra_gfx::diagnostics::event;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Job {
    version: String,
    archive: String,
    size: u64,
    digest: String,
    commit: String,
    envelope: String,
    step: Step,
    failure: Option<Failure>,
    scheduled: bool,
}

impl Job {
    fn new(offer: &Offer) -> Self {
        Self { version: offer.release.version.clone(), archive: offer.archive.clone(), size: offer.size, digest: offer.digest.clone(), commit: offer.commit.clone(), envelope: offer.envelope.clone(), step: Step::Download, failure: None, scheduled: false }
    }

    fn authenticate(&self, current: &str, key: &str) -> Result<Option<Offer>, Failure> {
        let offer = Offer { release: Release { version: self.version.clone(), notes: String::new() }, archive: self.archive.clone(), size: self.size, digest: self.digest.clone(), commit: self.commit.clone(), envelope: String::new() };
        if !cfg!(target_arch = "x86_64") || self.archive != format!("syntra-{}-x86_64-{PLATFORM}", self.version) {
            return Err(Failure::Unsupported);
        }
        let signed = manifest::authenticate(offer, self.envelope.as_bytes(), key)?;
        Ok((version(&self.version)? > version(current)?).then_some(signed))
    }
}

pub(in crate::update) struct Cache {
    root: PathBuf,
    _writer: fs::File,
}

impl Cache {
    pub(in crate::update) fn open(folder: &Path) -> Result<Self, Failure> {
        let root = folder.join(format!("updates-stable-x86_64-{}", std::env::consts::OS));
        fs::create_dir_all(&root).map_err(io)?;
        if !root.symlink_metadata().map_err(io)?.is_dir() {
            return Err(Failure::Invalid);
        }
        let writer = files::lock_file(&root.join("writer.lock"))?;
        writer.try_lock().map_err(lock_error)?;
        Ok(Self { root, _writer: writer })
    }

    fn load(&self) -> Result<Option<Job>, Failure> {
        let path = self.root.join("job.json");
        if !files::exists(&path)? {
            return Ok(None);
        }
        let file = files::regular(&path)?;
        if file.metadata().map_err(io)?.len() > 2 * MAX_METADATA + 4096 {
            return Err(Failure::Invalid);
        }
        serde_json::from_reader(file.take(2 * MAX_METADATA + 4097)).map(Some).map_err(|_| Failure::Invalid)
    }

    fn save(&self, job: &Job) -> Result<(), Failure> {
        let temp = self.root.join(format!("{:032x}.tmp", files::nonce()?));
        write_new(&temp, &serde_json::to_vec(job).map_err(|_| Failure::Io)?, false)?;
        if let Err(error) = fs::rename(&temp, self.root.join("job.json")) {
            let _ = fs::remove_file(temp);
            return Err(io(error));
        }
        files::sync_dir(&self.root)
    }

    pub(in crate::update) fn recover(&self) -> Result<Option<(Offer, bool)>, Failure> {
        let Some(job) = self.load()? else { return Ok(None) };
        let Some(offer) = job.authenticate(env!("CARGO_PKG_VERSION"), manifest::KEY)? else {
            for suffix in ["package", "part"] {
                let _ = fs::remove_file(self.root.join(format!("{}.{suffix}", job.digest)));
            }
            fs::remove_file(self.root.join("job.json")).map_err(io)?;
            return Ok(None);
        };
        Ok(Some((offer, job.scheduled)))
    }

    pub(in crate::update) fn schedule(&self, enabled: bool) -> Result<(), Failure> {
        let mut job = self.load()?.ok_or(Failure::Invalid)?;
        if job.step != Step::Ready {
            return Err(Failure::Invalid);
        }
        job.scheduled = enabled;
        self.save(&job)
    }

    fn payload<R: Read>(&self, offer: &Offer, cancel: &AtomicBool, progress: &mut dyn FnMut(Phase), transfer: impl FnOnce(u64) -> Result<(bool, R), Failure>, job: &mut Job) -> Result<Vec<u8>, Failure> {
        let package = self.root.join(format!("{}.package", offer.digest));
        let part = package.with_extension("part");
        cancelled(cancel)?;
        if files::exists(&package)? {
            job.step = Step::Verify;
            progress(Phase::Verifying);
            let archive = files::regular(&package)?;
            if archive.metadata().map_err(io)?.len() == offer.size {
                let bytes = bounded(archive, offer.size, cancel, Failure::Io, &mut |_| {})?;
                if check_archive(offer, &bytes).is_ok() {
                    event("update.cache_hit", 0);
                    return Ok(bytes);
                }
            }
            fs::remove_file(&package).map_err(io)?;
            job.step = Step::Download;
        }
        let mut file = files::lock_file(&part)?;
        let mut received = file.metadata().map_err(io)?.len();
        if received > offer.size {
            file.set_len(0).map_err(io)?;
            received = 0;
        }
        if received < offer.size {
            progress(Phase::Downloading { received, total: offer.size });
            let (resume, reader) = transfer(received)?;
            if !resume {
                file.set_len(0).map_err(io)?;
                received = 0;
            }
            file.seek(SeekFrom::Start(received)).map_err(io)?;
            transfer_into(reader, &mut file, received, offer.size, cancel, progress)?;
            event("update.download_complete", 0);
        }
        file.sync_all().map_err(io)?;
        drop(file);
        event("update.file_closed", 0);
        job.step = Step::Verify;
        self.save(job)?;
        progress(Phase::Verifying);
        let bytes = bounded(files::regular(&part)?, MAX_ARCHIVE, cancel, Failure::Io, &mut |_| {})?;
        if let Err(err) = check_archive(offer, &bytes) {
            fs::remove_file(&part).map_err(io)?;
            job.step = Step::Download;
            return Err(err);
        }
        fs::rename(&part, &package).map_err(io)?;
        files::sync_dir(&self.root)?;
        event("update.verified", 0);
        Ok(bytes)
    }

    pub(in crate::update) fn stage(&self, install: &crate::update::Installation, offer: &Offer, recovery: bool, cancel: &AtomicBool, progress: &mut dyn FnMut(Phase)) -> Result<crate::update::Candidate, (Step, Failure)> {
        let mut job = Job::new(offer);
        let result = (|| {
            job.authenticate(env!("CARGO_PKG_VERSION"), manifest::KEY)?.ok_or(Failure::Invalid)?;
            if recovery {
                job.scheduled = self.load()?.is_some_and(|prior| prior.digest == job.digest && prior.scheduled);
            }
            self.save(&job)?;
            let transfer = |offset| if recovery { Err(Failure::Network) } else { network::transfer(offer, offset, cancel) };
            let bytes = self.payload(offer, cancel, progress, transfer, &mut job)?;
            job.step = Step::Prepare;
            self.save(&job)?;
            progress(Phase::Preparing);
            event("update.extract", 0);
            let binary = extract(offer, &bytes, cancel)?;
            drop(bytes);
            let path = install.candidate()?;
            event("update.version_probe", 0);
            let hash = stage_binary(&binary, &path, &offer.release.version, cancel)?;
            let file = crate::update::Candidate(path);
            event("update.seal", 0);
            install.seal(&file.0, hash)?;
            job.step = Step::Ready;
            self.save(&job)?;
            event("update.ready", 0);
            Ok(file)
        })();
        result.map_err(|error| {
            job.failure = Some(error);
            let code = match error {
                Failure::Network => "update.network_error",
                Failure::Invalid => "update.invalid",
                Failure::Signature => "update.signature_error",
                Failure::Verifier => "update.no_verifier",
                Failure::Unsupported => "update.unsupported",
                Failure::Io => "update.io_error",
                Failure::Busy => "update.busy",
                Failure::Restart => "update.restart_failed",
                Failure::Save => "update.save_failed",
                Failure::Processes => "update.processes_left",
                Failure::Output => "update.output_lost",
            };
            event(code, 0);
            if self.save(&job).is_err() {
                syntra_gfx::diagnostics::warn("update_job_write");
            }
            (job.step, error)
        })
    }
}

fn transfer_into(mut reader: impl Read, mut file: impl Write, mut received: u64, total: u64, cancel: &AtomicBool, progress: &mut dyn FnMut(Phase)) -> Result<(), Failure> {
    let mut buf = [0; 65536];
    loop {
        cancelled(cancel)?;
        let n = reader.read(&mut buf).map_err(|_| Failure::Network)?;
        if n == 0 {
            break;
        }
        received += n as u64;
        if received > total {
            return Err(Failure::Invalid);
        }
        file.write_all(&buf[..n]).map_err(io)?;
        progress(Phase::Downloading { received, total });
    }
    if received != total {
        return Err(Failure::Network);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
