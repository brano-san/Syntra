use super::*;
use sha2::{Digest, Sha256};
use std::io::{Read, Write, ErrorKind};
use std::fs::OpenOptions;

const MAX_BINARY: u64 = 512 << 20;
const MAX_JOURNAL: u64 = 2048;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Identity(u64, u64);

#[cfg(windows)]
fn info(file: &File) -> Result<windows::Win32::Storage::FileSystem::BY_HANDLE_FILE_INFORMATION, Failure> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::{Foundation::HANDLE, Storage::FileSystem::GetFileInformationByHandle};
    let mut info = Default::default();
    // SAFETY: The file owns the handle throughout the call and info is writable.
    unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) }.map_err(|_| Failure::Io)?;
    Ok(info)
}

pub(super) fn identity(file: &File) -> Result<Identity, Failure> {
    #[cfg(windows)]
    {
        let data = info(file)?;
        Ok(Identity(data.dwVolumeSerialNumber.into(), ((data.nFileIndexHigh as u64) << 32) | data.nFileIndexLow as u64))
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let meta = file.metadata().map_err(io)?;
        Ok(Identity(meta.dev(), meta.ino()))
    }
}

pub(in crate::update) fn nonce() -> Result<u128, Failure> {
    let mut bytes = [0u8; 16];
    #[cfg(windows)]
    {
        use windows::Win32::Security::Cryptography::{BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG};
        // SAFETY: The system RNG requires no provider handle and bytes is a writable buffer.
        if unsafe { BCryptGenRandom(None, &mut bytes, BCRYPT_USE_SYSTEM_PREFERRED_RNG) }.is_err() {
            return Err(Failure::Io);
        }
    }
    #[cfg(unix)]
    File::open("/dev/urandom").and_then(|mut rng| rng.read_exact(&mut bytes)).map_err(io)?;
    Ok(u128::from_le_bytes(bytes))
}

#[cfg(unix)]
fn user_owned(meta: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    // SAFETY: geteuid reads process metadata and takes no pointers.
    let uid = unsafe { libc::geteuid() };
    meta.uid() == uid && meta.mode() & 0o6022 == 0
}

#[cfg(unix)]
pub(super) fn unmanaged(exe: &Path) -> bool {
    let Some(bin) = exe.parent() else {
        return false;
    };
    let Some(root) = bin.parent() else {
        return false;
    };
    if !exe.ends_with("bin/syntra") || ["/bin", "/usr", "/lib", "/sbin", "/opt", "/snap", "/nix", "/var", "/app", "/run", "/etc"].iter().any(|prefix| exe.starts_with(prefix)) {
        return false;
    }
    let local = std::env::var_os("HOME").map(PathBuf::from).is_some_and(|home| home.join(".local") == root);
    let portable = root.join("scripts/install-linux.sh").is_file() && root.join("assets/syntra.desktop").is_file();
    (local || portable) && bin.symlink_metadata().is_ok_and(|m| m.is_dir() && user_owned(&m)) && exe.symlink_metadata().is_ok_and(|m| m.is_file() && user_owned(&m))
}

#[cfg(windows)]
pub(super) fn unmanaged(exe: &Path) -> bool {
    use std::path::{Component, Prefix};
    let mut parts = exe.components();
    let Some(Component::Prefix(prefix)) = parts.next() else { return false };
    if !matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)) || !exe.file_name().is_some_and(|s| s.eq_ignore_ascii_case("syntra.exe")) {
        return false;
    }
    if parts.any(|part| matches!(part.as_os_str().to_string_lossy().to_ascii_lowercase().as_str(), "program files" | "program files (x86)" | "programdata" | "windows" | "windowsapps" | "scoop" | "chocolatey" | "winget" | "msys64" | ".cargo" | "squirreltemp")) {
        return false;
    }
    !["SystemRoot", "ProgramFiles", "ProgramFiles(x86)", "ProgramData", "SCOOP", "SCOOP_GLOBAL", "ChocolateyInstall", "CARGO_HOME"].iter().filter_map(std::env::var_os).map(PathBuf::from).filter_map(|dir| dir.canonicalize().ok()).any(|dir| exe.starts_with(dir))
}

fn options(lock: bool) -> OpenOptions {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows::Win32::Storage::FileSystem::{FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_SHARE_DELETE};
        let share = if lock { FILE_SHARE_READ | FILE_SHARE_WRITE } else { FILE_SHARE_READ | FILE_SHARE_DELETE };
        options.share_mode(share.0).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).mode(if lock { 0o600 } else { 0o700 });
    }
    options
}

fn verify(file: &File, single: bool) -> Result<(), Failure> {
    let meta = file.metadata().map_err(io)?;
    if !meta.is_file() {
        return Err(Failure::Invalid);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 || single && info(file)?.nNumberOfLinks != 1 {
            return Err(Failure::Invalid);
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if !user_owned(&meta) || single && meta.nlink() != 1 {
            return Err(Failure::Invalid);
        }
    }
    Ok(())
}

pub(in crate::update) fn lock_file(path: &Path) -> Result<File, Failure> {
    let file = options(true).write(true).create(true).truncate(false).open(path).map_err(io)?;
    verify(&file, true)?;
    Ok(file)
}

pub(in crate::update) fn regular(path: &Path) -> Result<File, Failure> {
    let file = options(false).open(path).map_err(io)?;
    verify(&file, false)?;
    Ok(file)
}

pub(super) fn stage(path: &Path, expected: Hash) -> Result<Identity, Failure> {
    let file = options(false).write(cfg!(unix)).open(path).map_err(io)?;
    verify(&file, true)?;
    if digest(&file)? != expected {
        return Err(Failure::Invalid);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(fs::Permissions::from_mode(0o700)).map_err(io)?;
        file.sync_all().map_err(io)?;
    }
    identity(&file)
}

pub(super) fn digest(file: &File) -> Result<Hash, Failure> {
    let n = file.metadata().map_err(io)?.len();
    if !(1..=MAX_BINARY).contains(&n) {
        return Err(Failure::Invalid);
    }
    let mut sha = Sha256::new();
    let mut reader = file.take(n + 1);
    let mut buffer = [0; 65536];
    loop {
        let got = reader.read(&mut buffer).map_err(io)?;
        if got == 0 {
            break;
        }
        sha.update(&buffer[..got]);
    }
    if reader.limit() != 1 {
        return Err(Failure::Invalid);
    }
    Ok(sha.finalize().into())
}

pub(super) fn matches_file(path: &Path, expected: Hash) -> Result<File, Failure> {
    let file = regular(path)?;
    if digest(&file)? != expected {
        return Err(Failure::Invalid);
    }
    Ok(file)
}

pub(in crate::update) fn exists(path: &Path) -> Result<bool, Failure> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(io(e)),
    }
}

pub(in crate::update) fn sync_dir(_root: &Path) -> Result<(), Failure> {
    #[cfg(unix)]
    File::open(_root).and_then(|dir| dir.sync_all()).map_err(io)?;
    Ok(())
}

pub(super) fn record(path: &Path) -> Result<Option<Record>, Failure> {
    if !exists(path)? {
        return Ok(None);
    }
    let file = regular(path)?;
    if file.metadata().map_err(io)?.len() > MAX_JOURNAL {
        return Err(Failure::Invalid);
    }
    let journal: Record = serde_json::from_reader(file.take(MAX_JOURNAL + 1)).map_err(|_| Failure::Invalid)?;
    if journal.schema != 1 || journal.from == journal.to {
        return Err(Failure::Invalid);
    }
    Ok(Some(journal))
}

pub(super) fn publish(root: &Path, record: &Record) -> Result<(), Failure> {
    let path = root.join(format!(".syntra-{:032x}.record", record.id));
    let bytes = serde_json::to_vec(record).map_err(|_| Failure::Io)?;
    let mut file = options(true).write(true).create_new(true).open(&path).map_err(io)?;
    let result = file.write_all(&bytes).and_then(|_| file.sync_all()).map_err(io);
    drop(file);
    let result = result.and_then(|_| fs::hard_link(&path, root.join(PENDING)).map_err(io));
    let _ = fs::remove_file(path);
    result?;
    sync_dir(root)
}
