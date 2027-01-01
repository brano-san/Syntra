use super::*;
use std::path::Component;
use syntra_core::event::ProviderKind;
use syntra_core::quota::QuotaScope;
use syntra_core::target::Target;

#[cfg(test)]
mod tests;

fn denied() -> HostError {
    HostError::new(HostErrorKind::PermissionDenied, "image outside authorized sources")
}

fn safe(path: &Path) -> bool {
    path.components().all(|component| match component {
        Component::Normal(name) => {
            let name = name.to_string_lossy().to_ascii_lowercase();
            !name.contains([':', '\\'])
                && !name.ends_with(['.', ' '])
                && !name.contains("credential")
                && !name.starts_with(".env")
                && !matches!(name.as_str(), ".git" | ".ssh" | ".aws" | ".gnupg" | ".netrc" | ".npmrc" | ".pypirc" | ".codex" | ".claude" | ".zcode" | ".gemini" | "auth.json")
                && !name.starts_with("id_rsa")
                && !name.starts_with("id_ed25519")
        }
        Component::Prefix(prefix) => matches!(prefix.kind(), std::path::Prefix::Disk(_)),
        Component::ParentDir => false,
        _ => true,
    })
}

fn managed(path: &Path, provider: ProviderKind, session: &str, login: Option<u64>) -> bool {
    if session.is_empty() || !session.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')) {
        return false;
    }
    let (var, folder, images) = match provider {
        ProviderKind::ZCode | ProviderKind::Antigravity | ProviderKind::Acp(_) => return false,
        ProviderKind::Codex => ("CODEX_HOME", ".codex", "generated_images"),
        ProviderKind::Claude => ("CLAUDE_CONFIG_DIR", ".claude", "image-cache"),
    };
    let home = || PathBuf::from(resolve::facts().home);
    let base = match login {
        Some(_) => match (QuotaScope { login, provider, target: Target::Local }).config_dir() {
            Some(dir) => home().join(dir),
            None => return false,
        },
        None => std::env::var_os(var).map(PathBuf::from).unwrap_or_else(|| home().join(folder)),
    };
    base.is_absolute() && path.strip_prefix(base.join(images).join(session)).is_ok_and(safe)
}

fn inside(base: &Path, path: &Path) -> Option<PathBuf> {
    if !cfg!(windows) {
        return path.strip_prefix(base).ok().map(Path::to_path_buf);
    }
    let mut rest = path.components();
    base.components().all(|part| rest.next().is_some_and(|other| part.as_os_str().to_string_lossy().to_lowercase() == other.as_os_str().to_string_lossy().to_lowercase())).then(|| rest.as_path().to_path_buf())
}

fn profiled(path: &Path) -> bool {
    let home = PathBuf::from(resolve::facts().home);
    let real = path.canonicalize().ok();
    let profiles = [("CODEX_HOME", ".codex"), ("CLAUDE_CONFIG_DIR", ".claude")].into_iter().flat_map(|(var, folder)| [std::env::var_os(var).map(PathBuf::from), Some(home.join(folder))]);
    profiles
        .flatten()
        .chain([home.join(".syntra/profiles"), home.join(".zcode"), home.join(".gemini")])
        .chain(std::env::var_os("ZCODE_DATA_BASE_DIR").map(|dir| PathBuf::from(dir).join(".zcode")))
        .filter(|profile| profile.is_absolute())
        .any(|profile| inside(&profile, path).is_some() || profile.canonicalize().is_ok_and(|profile| real.as_ref().is_some_and(|path| inside(&profile, path).is_some())))
}

fn authorized(root: &str, path: &str, live: Option<(ProviderKind, Option<String>)>, login: Option<u64>) -> Result<PathBuf, HostError> {
    let invalid = |s: &str| s.is_empty() || s.len() > 32768 || s.chars().any(char::is_control) || s.replace('\\', "/").starts_with("//");
    let base = Path::new(root);
    let name = Path::new(path);
    if invalid(path) || invalid(root) || !base.is_absolute() || name.components().any(|c| matches!(c, Component::ParentDir)) || (!name.is_absolute() && name.has_root()) {
        return Err(denied());
    }
    let full = base.join(name);
    let relative = inside(base, &full).filter(|relative| !relative.as_os_str().is_empty());
    let full = relative.as_ref().map_or(full, |relative| base.join(relative));
    let extension = full.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    let selected_vector = live.is_none() && base == name && matches!(extension.as_str(), "xml" | "svg");
    if !selected_vector && !matches!(extension.as_str(), "png" | "jpg" | "jpeg" | "gif" | "ico" | "webp") {
        return Err(denied());
    }
    let plain = base.components().all(|part| match part {
        Component::Prefix(prefix) => matches!(prefix.kind(), std::path::Prefix::Disk(_)),
        part => part != Component::ParentDir,
    });
    let project = plain && relative.is_some_and(|relative| safe(&relative)) && !profiled(&full);
    let allowed = project || safe(&full) && (full == base && !profiled(&full) || live.is_some() && full.starts_with(std::env::temp_dir()));
    let artifact = matches!(live, Some((provider, Some(ref session))) if managed(&full, provider, session, login));
    if !allowed && !artifact {
        return Err(denied());
    }
    Ok(full)
}

fn stamp(file: &File) -> Result<ImageStamp, HostError> {
    let meta = file.metadata()?;
    if !meta.is_file() || files::linked(&meta) {
        return Err(denied());
    }
    if meta.len() > 64 << 20 {
        return Err(HostError::new(HostErrorKind::TooLarge, "image exceeds 64 MiB"));
    }
    let modified_ns = meta.modified()?.duration_since(UNIX_EPOCH).ok().and_then(|d| d.as_nanos().try_into().ok()).ok_or_else(denied)?;
    Ok(ImageStamp { id: regular::identity(file).map_err(|_| denied())?, size: meta.len(), modified_ns })
}

pub(super) fn read(root: &str, path: &str, live: Option<(ProviderKind, Option<String>)>, login: Option<u64>, at_ms: i64, offset: u64, expected: Option<ImageStamp>) -> Result<Reply, HostError> {
    let path = authorized(root, path, live, login)?;
    let (_parents, mut file) = regular::open(&path, false)?;
    let before = stamp(&file)?;
    if path.extension().is_some_and(|s| s.eq_ignore_ascii_case("xml") || s.eq_ignore_ascii_case("svg")) && before.size > 512 << 10 {
        return Err(HostError::new(HostErrorKind::TooLarge, "icon XML exceeds 512 KiB"));
    }
    let changed = || HostError::new(HostErrorKind::OutcomeUnknown, "image changed after viewing");
    if at_ms <= 0 || before.modified_ns / 1_000_000 > at_ms as u64 || expected.is_some_and(|s| s != before) || offset > before.size {
        return Err(changed());
    }
    file.seek(SeekFrom::Start(offset))?;
    let mut bytes = vec![0; (before.size - offset).min(512 << 10) as usize];
    file.read_exact(&mut bytes)?;
    if stamp(&file)? != before {
        return Err(changed());
    }
    Ok(Reply::ImageBytes { bytes: Payload(bytes), stamp: before })
}
