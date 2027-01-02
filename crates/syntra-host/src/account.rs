use crate::proto::*;
use crate::resolve;
use std::path::Path;
#[cfg(not(target_env = "musl"))]
use std::path::PathBuf;

#[cfg(not(target_env = "musl"))]
mod bridge;
#[cfg(not(target_env = "musl"))]
mod exchange;
#[cfg(not(target_env = "musl"))]
mod install;
#[cfg(not(target_env = "musl"))]
mod store;
#[cfg(all(test, not(target_env = "musl")))]
mod tests;

#[cfg(not(target_env = "musl"))]
pub(crate) use bridge::{Bridge, Filter};

const FOLDER: &str = ".syntra/zcode";

fn unsupported() -> HostError {
    HostError::new(HostErrorKind::Unsupported, "zcode account unavailable")
}

#[cfg(not(target_env = "musl"))]
fn variable<'a>(launch: &'a Launch, name: &str) -> Option<&'a str> {
    launch.env.iter().rev().find(|(key, _)| key == name).and_then(|(_, value)| value.as_deref())
}

#[cfg(not(target_env = "musl"))]
fn folder(launch: &Launch, home: &Path) -> PathBuf {
    let profiles = home.join(".syntra/profiles");
    variable(launch, "ZCODE_DATA_BASE_DIR").map(PathBuf::from).filter(|dir| dir.parent() == Some(profiles.as_path())).map_or_else(|| home.join(FOLDER), |dir| dir.join("account"))
}

pub(crate) fn is_login(launch: &Launch) -> bool {
    launch.zcode() && launch.args.iter().rev().take(3).rev().eq(["login", "zai", "--no-browser"])
}

#[cfg(not(target_env = "musl"))]
pub(crate) fn prepare_login(launch: &mut Launch) -> Result<(), HostError> {
    let install = install::Install::of(launch).ok_or_else(unsupported)?;
    let store = store::Store::new(folder(launch, Path::new(&resolve::facts().home)));
    store.create()?;
    launch.env.extend(store.login_env(&install)?);
    Ok(())
}

#[cfg(target_env = "musl")]
pub(crate) fn prepare_login(_: &mut Launch) -> Result<(), HostError> {
    Err(unsupported())
}

pub(crate) fn sign_out() -> Result<(), HostError> {
    let dir = Path::new(&resolve::facts().home).join(FOLDER);
    for name in ["credentials.json", "secret"] {
        match std::fs::remove_file(dir.join(name)) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error.into()),
            _ => {}
        }
    }
    Ok(())
}
