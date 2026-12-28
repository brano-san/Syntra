use super::*;

#[cfg(windows)]
fn directory(path: &Path) -> io::Result<Vec<File>> {
    use std::os::windows::fs::OpenOptionsExt;
    use ::windows::Win32::Storage::FileSystem::{FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE};
    let mut parents = Vec::new();
    for dir in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
        let handle = OpenOptions::new().access_mode(FILE_READ_ATTRIBUTES.0).share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE).0).custom_flags((FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS).0).open(dir)?;
        let meta = handle.metadata()?;
        if !meta.is_dir() || files::linked(&meta) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        parents.push(handle);
    }
    Ok(parents)
}

#[cfg(windows)]
pub(super) fn open(path: &Path, write: bool) -> io::Result<(Vec<File>, File)> {
    use std::os::windows::fs::OpenOptionsExt;
    use ::windows::Win32::Storage::FileSystem::{FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ};
    let parents = directory(path.parent().ok_or(io::ErrorKind::InvalidInput)?)?;
    let sharing = if write { 0 } else { FILE_SHARE_READ.0 };
    let file = OpenOptions::new().read(true).write(write).share_mode(sharing).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0).open(path)?;
    Ok((parents, file))
}

#[cfg(windows)]
pub(super) fn identity(file: &File) -> io::Result<[u64; 2]> {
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
fn directory(parent: &Path) -> io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    use std::os::fd::AsRawFd;
    let mut dir = File::open("/")?;
    let child = |dir: &File, name: &std::ffi::OsStr| PathBuf::from(format!("/proc/self/fd/{}", dir.as_raw_fd())).join(name);
    for part in parent.components().skip(1) {
        dir = OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY).open(child(&dir, part.as_os_str()))?;
    }
    Ok(dir)
}

#[cfg(unix)]
pub(super) fn open(path: &Path, write: bool) -> io::Result<(Vec<File>, File)> {
    use std::os::unix::fs::OpenOptionsExt;
    use std::os::fd::AsRawFd;
    let dir = directory(path.parent().ok_or(io::ErrorKind::InvalidInput)?)?;
    let name = path.file_name().ok_or(io::ErrorKind::InvalidInput)?;
    let file = OpenOptions::new().read(true).write(write).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY).open(PathBuf::from(format!("/proc/self/fd/{}", dir.as_raw_fd())).join(name))?;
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
pub(super) fn identity(file: &File) -> io::Result<[u64; 2]> {
    use std::os::unix::fs::MetadataExt;
    let meta = file.metadata()?;
    if meta.nlink() != 1 || meta.mode() & 0o7000 != 0 {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok([meta.dev(), meta.ino()])
}

pub fn icon_file(path: &Path) -> io::Result<File> {
    let (_parents, file) = open(path, false)?;
    let meta = file.metadata()?;
    if !meta.is_file() || files::linked(&meta) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    identity(&file)?;
    Ok(file)
}

pub fn icon_entries(path: &Path) -> io::Result<Vec<std::ffi::OsString>> {
    let _dir = directory(path)?;
    #[cfg(unix)]
    let path = {
        use std::os::fd::AsRawFd;
        PathBuf::from(format!("/proc/self/fd/{}", _dir.as_raw_fd()))
    };
    let mut names = Vec::new();
    for (i, entry) in fs::read_dir(path)?.enumerate() {
        if i >= 512 {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let entry = entry?;
        if !entry.file_type()?.is_symlink() {
            names.push(entry.file_name());
        }
    }
    names.sort_unstable();
    Ok(names)
}
