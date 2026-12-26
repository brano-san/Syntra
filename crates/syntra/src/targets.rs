use syntra_core::target::Target;
use std::path::Path;

#[cfg(windows)]
pub fn discover(folder: &Path, mut targets: Vec<Target>) -> Vec<Target> {
    use syntra_core::target::WslTarget;
    use std::collections::{HashMap, HashSet};
    use std::io::Read;

    if std::env::var_os("SYNTRA_DISABLE_WSL_DISCOVERY").is_some_and(|v| v == "1") {
        return targets;
    }
    const SYSTEM_DISTROS: [&str; 2] = ["docker-desktop", "podman-machine"];
    const CACHE_LIMIT: usize = 1 << 20;
    let cache = folder.join("wsl-users.json");
    let Ok(distros) = syntra_host::wsl::list() else { return targets };
    let mut users: HashMap<String, String> = std::fs::File::open(&cache)
        .ok()
        .and_then(|file| {
            let mut bytes = Vec::new();
            file.take(CACHE_LIMIT as u64 + 1).read_to_end(&mut bytes).ok()?;
            if bytes.len() > CACHE_LIMIT {
                return None;
            }
            serde_json::from_slice(&bytes).ok()
        })
        .unwrap_or_default();
    let before = users.len();
    let registered: HashSet<_> = distros.iter().map(|d| d.registration.as_str()).collect();
    users.retain(|guid, user| registered.contains(guid.as_str()) && !user.is_empty() && user.len() <= 1024 && !user.chars().any(char::is_control));
    let mut changed = users.len() != before;
    for distro in distros {
        if distro.version != 2 || SYSTEM_DISTROS.iter().any(|name| distro.name.starts_with(name)) {
            continue;
        }
        let known = |target: &Target| matches!(target, Target::Wsl(wsl) if wsl.registration.eq_ignore_ascii_case(&distro.registration));
        let mut existing = false;
        for target in targets.iter_mut().filter(|target| known(target)) {
            if let Target::Wsl(wsl) = target {
                wsl.distro = distro.name.as_str().into();
                existing = true;
            }
        }
        if existing {
            continue;
        }
        let user = match users.get(&distro.registration) {
            Some(user) => user.clone(),
            None => {
                let Ok(user) = syntra_host::wsl::default_user(&distro.name) else { continue };
                if user.len() <= 1024 {
                    users.insert(distro.registration.clone(), user.clone());
                    changed = true;
                }
                user
            }
        };
        targets.push(Target::Wsl(WslTarget { registration: distro.registration.into(), user: user.into(), distro: distro.name.into() }));
    }
    if changed {
        if let Some(bytes) = serde_json::to_vec(&users).ok().filter(|bytes| bytes.len() <= CACHE_LIMIT) {
            let _ = std::fs::write(cache, bytes);
        }
    }
    targets
}

#[cfg(not(windows))]
pub fn discover(_folder: &Path, targets: Vec<Target>) -> Vec<Target> {
    targets
}
