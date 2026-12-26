#[cfg(windows)]
pub fn russian_system() -> bool {
    const RUSSIAN: u16 = 0x19;
    // SAFETY: The call takes no arguments and reads only the user locale.
    let language = unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() };
    language & 0x3FF == RUSSIAN
}

#[cfg(not(windows))]
pub fn russian_system() -> bool {
    ["LC_ALL", "LC_MESSAGES", "LANG"].iter().find_map(|name| std::env::var(name).ok().filter(|value| !value.is_empty())).is_some_and(|value| value.starts_with("ru"))
}

#[cfg(windows)]
pub fn utc_offset_seconds() -> i64 {
    use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows::Win32::System::SystemInformation::GetSystemTime;
    use windows::Win32::System::Time::{SystemTimeToFileTime, SystemTimeToTzSpecificLocalTime};
    let seconds = |time: &SYSTEMTIME| {
        let mut file = FILETIME::default();
        // SAFETY: Both structures live through the call.
        unsafe { SystemTimeToFileTime(time, &mut file) }.ok()?;
        Some(((i64::from(file.dwHighDateTime) << 32) | i64::from(file.dwLowDateTime)) / 10_000_000)
    };
    let mut local = SYSTEMTIME::default();
    // SAFETY: The call returns the time by value.
    let now = unsafe { GetSystemTime() };
    // SAFETY: Both structures live through the call and the current zone is used.
    if unsafe { SystemTimeToTzSpecificLocalTime(None, &now, &mut local) }.is_err() {
        return 0;
    }
    seconds(&local).zip(seconds(&now)).map_or(0, |(local, utc)| local - utc)
}

#[cfg(not(windows))]
pub fn utc_offset_seconds() -> i64 {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_secs() as libc::time_t);
    let mut local = std::mem::MaybeUninit::<libc::tm>::zeroed();
    // SAFETY: Both pointers are valid for the call and a zeroed tm is a valid value.
    unsafe {
        libc::localtime_r(&now, local.as_mut_ptr());
        local.assume_init().tm_gmtoff
    }
}
