use melro_core::target::Target;
use std::path::Path;

#[cfg(windows)]
pub fn discover(folder: &Path, mut targets: Vec<Target>, found: impl FnOnce(Vec<Target>)) {
    use melro_core::target::WslTarget;
    use std::collections::HashMap;

    const SYSTEM_DISTROS: [&str; 2] = ["docker-desktop", "podman-machine"];
    let cache = folder.join("wsl-users.json");
    let mut users: HashMap<String, String> = std::fs::read(&cache).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default();
    let before = (targets.clone(), users.len());
    let Ok(distros) = melro_host::wsl::list() else { return };
    for distro in distros {
        if distro.version != 2 || SYSTEM_DISTROS.iter().any(|name| distro.name.starts_with(name)) {
            continue;
        }
        let known = |target: &Target| matches!(target, Target::Wsl(wsl) if wsl.registration.eq_ignore_ascii_case(&distro.registration));
        if targets.iter().any(known) {
            continue;
        }
        let user = match users.get(&distro.registration) {
            Some(user) => user.clone(),
            None => {
                let Ok(user) = melro_host::wsl::default_user(&distro.name) else { continue };
                users.insert(distro.registration.clone(), user.clone());
                user
            }
        };
        targets.push(Target::Wsl(WslTarget { registration: distro.registration.into(), user: user.into(), distro: distro.name.into() }));
    }
    if users.len() != before.1 {
        if let Ok(bytes) = serde_json::to_vec(&users) {
            let _ = std::fs::write(cache, bytes);
        }
    }
    if targets != before.0 {
        found(targets);
    }
}

#[cfg(not(windows))]
pub fn discover(_folder: &Path, _targets: Vec<Target>, _found: impl FnOnce(Vec<Target>)) {}
