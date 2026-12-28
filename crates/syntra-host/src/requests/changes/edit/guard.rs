use crate::requests::regular::{identity, open};
use super::*;

pub(super) struct Guard {
    file: File,
    _parents: Vec<File>,
    path: PathBuf,
    id: [u64; 2],
}

impl Guard {
    pub(super) fn acquire(path: PathBuf, write: bool) -> Option<Self> {
        let (parents, file) = open(&path, write).ok()?;
        let id = identity(&file).ok()?;
        Some(Self { file, _parents: parents, path, id })
    }

    pub(super) fn verify(&mut self, expected: &[u8]) -> Option<([u64; 2], u64)> {
        let meta = self.file.metadata().ok()?;
        if !meta.is_file() || meta.len() != expected.len() as u64 || files::linked(&meta) || identity(&self.file).ok()? != self.id {
            return None;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let name = self.path.symlink_metadata().ok()?;
            if [name.dev(), name.ino()] != self.id || self.path.canonicalize().ok()? != self.path {
                return None;
            }
        }
        #[cfg(windows)]
        if files::linked(&self.path.symlink_metadata().ok()?) {
            return None;
        }
        let modified = meta.modified().ok()?;
        self.file.rewind().ok()?;
        let mut current = Vec::with_capacity(expected.len());
        Read::by_ref(&mut self.file).take(MAX_FILE as u64 + 1).read_to_end(&mut current).ok()?;
        if current != expected || self.file.metadata().ok()?.modified().ok()? != modified {
            return None;
        }
        Some((self.id, u64::try_from(modified.duration_since(UNIX_EPOCH).ok()?.as_nanos()).ok()?))
    }

    fn replace(&mut self, text: &[u8]) -> io::Result<()> {
        self.file.rewind()?;
        self.file.write_all(text)?;
        self.file.set_len(text.len() as u64)?;
        self.file.sync_all()
    }

    pub(super) fn reject(&mut self, before: &[u8], after: &[u8]) -> EditResult {
        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;
            // SAFETY: The descriptor is live and F_GETLEASE has no additional argument.
            if unsafe { libc::fcntl(self.file.as_raw_fd(), libc::F_GETLEASE) } != libc::F_WRLCK {
                return EditResult::Conflict;
            }
        }
        if self.replace(before).is_err() {
            return if self.replace(after).is_ok() { EditResult::Unavailable } else { EditResult::Unknown };
        }
        if self.verify(before).is_none() {
            return EditResult::Unknown;
        }
        EditResult::Decided(EditDecision::Reject)
    }
}
