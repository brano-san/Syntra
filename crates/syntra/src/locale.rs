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
pub fn utc_offset_ms(at_ms: i64) -> i64 {
    offset_in(None, at_ms)
}

#[cfg(windows)]
fn offset_in(zone: Option<&windows::Win32::System::Time::TIME_ZONE_INFORMATION>, at_ms: i64) -> i64 {
    use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToFileTime, SystemTimeToTzSpecificLocalTime};
    const TICKS_PER_SECOND: i64 = 10_000_000;
    const UNIX_EPOCH_SECONDS: i64 = 11_644_473_600;
    let seconds = at_ms.div_euclid(1000);
    let ticks = seconds.saturating_add(UNIX_EPOCH_SECONDS).max(0).saturating_mul(TICKS_PER_SECOND);
    let instant = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
    let (mut utc, mut local, mut shifted) = (SYSTEMTIME::default(), SYSTEMTIME::default(), FILETIME::default());
    // SAFETY: Every pointer refers to a structure that lives through the calls.
    let converted = unsafe { FileTimeToSystemTime(&instant, &mut utc).and_then(|()| SystemTimeToTzSpecificLocalTime(zone.map(std::ptr::from_ref), &utc, &mut local)).and_then(|()| SystemTimeToFileTime(&local, &mut shifted)) };
    if converted.is_err() {
        return 0;
    }
    let shifted = (i64::from(shifted.dwHighDateTime) << 32) | i64::from(shifted.dwLowDateTime);
    (shifted - ticks) / TICKS_PER_SECOND * 1000
}

#[cfg(not(windows))]
pub fn utc_offset_ms(at_ms: i64) -> i64 {
    let at = at_ms.div_euclid(1000) as libc::time_t;
    let mut local = std::mem::MaybeUninit::<libc::tm>::zeroed();
    // SAFETY: Both pointers are valid for the call and a zeroed tm is a valid value.
    unsafe {
        libc::localtime_r(&at, local.as_mut_ptr());
        local.assume_init().tm_gmtoff * 1000
    }
}

#[cfg(test)]
mod tests;
