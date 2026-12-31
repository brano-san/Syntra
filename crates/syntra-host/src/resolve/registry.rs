use super::*;
use ::windows::core::{PCWSTR, PWSTR};
use ::windows::Win32::Storage::Packaging::Appx::{GetPackagePathByFullName, GetPackagesByPackageFamily};
use ::windows::Win32::System::Registry::*;

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain([0]).collect()
}

fn value(root: HKEY, path: &str, name: &str) -> Option<String> {
    let path = wide(path);
    let name = wide(name);
    let mut buffer = vec![0u16; 32768];
    let mut length = (buffer.len() * 2) as u32;
    // SAFETY: Null-terminated key and value names and a writable buffer with its capacity in bytes remain live throughout the call.
    unsafe { RegGetValueW(root, PCWSTR(path.as_ptr()), PCWSTR(name.as_ptr()), RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ, None, Some(buffer.as_mut_ptr().cast()), Some(&mut length)) }.ok().ok()?;
    String::from_utf16(buffer.get(..(length as usize / 2).checked_sub(1)?)?).ok().filter(|s| !s.contains('\0'))
}

pub(super) fn locations(name: &str, dirs: &mut Vec<PathBuf>, files: &mut Vec<PathBuf>) {
    for (root, key) in [(HKEY_CURRENT_USER, "Environment"), (HKEY_LOCAL_MACHINE, r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment")] {
        if let Some(path) = value(root, key, "Path") {
            dirs.extend(env::split_paths(&path).take(128));
        }
        let key = format!(r"Software\Microsoft\Windows\CurrentVersion\App Paths\{name}.exe");
        if let Some(exe) = value(root, &key, "") {
            files.push(PathBuf::from(exe.trim_matches('"')));
        }
    }
}

pub(super) fn package(family: &str) -> Option<PathBuf> {
    let family = wide(family);
    let mut names = [PWSTR::null(); 16];
    let mut count = names.len() as u32;
    let mut data = [0u16; 4096];
    let mut length = data.len() as u32;
    // SAFETY: The two output buffer capacities are supplied in elements and the family name is null-terminated.
    unsafe { GetPackagesByPackageFamily(PCWSTR(family.as_ptr()), &mut count, Some(names.as_mut_ptr()), &mut length, Some(PWSTR(data.as_mut_ptr()))) }.ok().ok()?;
    if count != 1 || names[0].is_null() {
        return None;
    }
    let mut path = vec![0u16; 32768];
    let mut length = path.len() as u32;
    // SAFETY: The successful query returned one terminated package name in the still live data buffer. The output capacity is in UTF-16 units.
    unsafe { GetPackagePathByFullName(PCWSTR(names[0].0), &mut length, Some(PWSTR(path.as_mut_ptr()))) }.ok().ok()?;
    Some(PathBuf::from(String::from_utf16(path.get(..(length as usize).checked_sub(1)?)?).ok()?))
}
