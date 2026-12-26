use syntra_host::proto::{HostError, HostErrorKind};
use windows::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};

include!(concat!(env!("OUT_DIR"), "/helper.rs"));

fn missing(message: &str) -> HostError {
    HostError { kind: HostErrorKind::Unsupported, message: message.into() }
}

pub fn bytes() -> Result<&'static [u8], HostError> {
    LINUX_HELPER.ok_or_else(|| missing(syntra_core::phrase!("This build has no Linux helper", "В этой сборке нет помощника для Linux")))
}

pub fn sha256() -> Result<String, HostError> {
    let mut digest = [0u8; 32];
    // SAFETY: The algorithm pseudo-handle needs no cleanup and both slices live through the call.
    let status = unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, bytes()?, &mut digest) };
    if status.is_err() {
        return Err(missing(syntra_core::phrase!("SHA-256 is unavailable", "SHA-256 недоступен")));
    }
    Ok(digest.iter().map(|byte| format!("{byte:02x}")).collect())
}
