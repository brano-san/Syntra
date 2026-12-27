use super::*;

pub(super) struct Guard {
    file: File,
    _parents: Vec<File>,
    path: PathBuf,
    id: [u64; 2],
}

#[cfg(windows)]
fn open(path: &Path, write: bool) -> io::Result<(Vec<File>, File)> {
    use std::os::windows::fs::OpenOptionsExt;
    use ::windows::Win32::Storage::FileSystem::{FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE};
    let mut parents = Vec::new();
    for dir in path.ancestors().skip(1).collect::<Vec<_>>().into_iter().rev() {
        let handle = OpenOptions::new().access_mode(FILE_READ_ATTRIBUTES.0).share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE).0).custom_flags((FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS).0).open(dir)?;
        let meta = handle.metadata()?;
        if !meta.is_dir() || files::linked(&meta) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        parents.push(handle);
    }
    let file = OpenOptions::new().read(true).write(write).share_mode(0).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0).open(path)?;
    Ok((parents, file))
}

#[cfg(windows)]
fn identity(file: &File) -> io::Result<[u64; 2]> {
    use std::os::windows::io::AsRawHandle;
    use ::windows::Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle},
    };
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: The file owns the live handle and info is writable for the entire call.
    unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) }?;
    if info.nNumberOfLinks != 1 {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok([u64::from(info.dwVolumeSerialNumber), u64::from(info.nFileIndexHigh) << 32 | u64::from(info.nFileIndexLow)])
}

#[cfg(unix)]
fn open(path: &Path, write: bool) -> io::Result<(Vec<File>, File)> {
    use std::os::unix::fs::OpenOptionsExt;
    use std::os::fd::AsRawFd;
    let mut dir = File::open("/")?;
    let child = |dir: &File, name: &std::ffi::OsStr| PathBuf::from(format!("/proc/self/fd/{}", dir.as_raw_fd())).join(name);
    let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    for part in parent.components().skip(1) {
        dir = OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY).open(child(&dir, part.as_os_str()))?;
    }
    let name = path.file_name().ok_or(io::ErrorKind::InvalidInput)?;
    let file = OpenOptions::new().read(true).write(write).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY).open(child(&dir, name))?;
    if write {
        const F_SETSIG: libc::c_int = 10;
        let fd = file.as_raw_fd();
        // SAFETY: The descriptor is live. Both fcntl requests take an integer and the lease ends on close.
        if unsafe { libc::fcntl(fd, F_SETSIG, libc::SIGURG) < 0 || libc::fcntl(fd, libc::F_SETLEASE, libc::F_WRLCK) < 0 } {
            return Err(io::Error::last_os_error());
        }
    }
    Ok((vec![dir], file))
}

#[cfg(unix)]
fn identity(file: &File) -> io::Result<[u64; 2]> {
    use std::os::unix::fs::MetadataExt;
    let meta = file.metadata()?;
    if meta.nlink() != 1 || meta.mode() & 0o7000 != 0 {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok([meta.dev(), meta.ino()])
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
