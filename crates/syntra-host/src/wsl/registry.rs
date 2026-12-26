use super::Distro;
use ::windows::core::{PCWSTR, PWSTR};
use ::windows::Win32::Foundation::{ERROR_NO_MORE_ITEMS, ERROR_FILE_NOT_FOUND};
use ::windows::Win32::System::Registry::*;
use std::io;

struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: Each successful open creates exactly one owned registry key.
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn open(root: HKEY, path: &str) -> io::Result<Option<Key>> {
    let mut key = HKEY::default();
    let path = wide(path);
    // SAFETY: The path is null terminated and the output key lives through the call.
    let result = unsafe { RegOpenKeyExW(root, PCWSTR(path.as_ptr()), None, KEY_READ, &mut key) };
    if result == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    result.ok()?;
    Ok(Some(Key(key)))
}

impl Key {
    fn number(&self, name: &str) -> io::Result<u32> {
        let mut value = 0u32;
        let mut size = 4;
        let name = wide(name);
        // SAFETY: The DWORD output fits the stated buffer size.
        unsafe {
            RegGetValueW(self.0, PCWSTR::null(), PCWSTR(name.as_ptr()), RRF_RT_REG_DWORD, None, Some(std::ptr::from_mut(&mut value).cast()), Some(&mut size)).ok()?;
        }
        Ok(value)
    }

    fn name(&self) -> io::Result<String> {
        let mut value = [0u16; 512];
        let mut size = size_of_val(&value) as u32;
        let name = wide("DistributionName");
        // SAFETY: The string buffer size is supplied in bytes, including room for the terminator.
        unsafe {
            RegGetValueW(self.0, PCWSTR::null(), PCWSTR(name.as_ptr()), RRF_RT_REG_SZ, None, Some(value.as_mut_ptr().cast()), Some(&mut size)).ok()?;
        }
        Ok(String::from_utf16_lossy(&value[..(size as usize / 2).saturating_sub(1)]))
    }
}

pub(super) fn distributions() -> io::Result<Vec<Distro>> {
    let Some(root) = open(HKEY_CURRENT_USER, r"Software\Microsoft\Windows\CurrentVersion\Lxss")? else { return Ok(Vec::new()) };
    let mut entries = Vec::new();
    for index in 0..4096 {
        let mut name = [0u16; 256];
        let mut size = name.len() as u32;
        // SAFETY: The enumeration buffer is writable for the supplied character count.
        let result = unsafe { RegEnumKeyExW(root.0, index, Some(PWSTR(name.as_mut_ptr())), &mut size, None, None, None, None) };
        if result == ERROR_NO_MORE_ITEMS {
            break;
        }
        result.ok()?;
        let registration = String::from_utf16_lossy(&name[..size as usize]);
        if !registration.starts_with('{') || !registration.ends_with('}') {
            continue;
        }
        let Some(key) = open(root.0, &registration)? else { continue };
        let name = key.name()?;
        let default_uid = match key.number("DefaultUid") {
            Err(e) if e.kind() == io::ErrorKind::NotFound => 0,
            other => other?,
        };
        entries.push(Distro { registration, name, default_uid, version: key.number("Version")?, state: String::new(), default: false });
    }
    Ok(entries)
}
