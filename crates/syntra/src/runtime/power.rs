use super::Engine;

impl Engine {
    pub(super) fn keep_awake(&self) -> bool {
        self.settings.keep_awake && self.closing.is_none() && self.sessions.values().any(|session| session.state.status().turn.is_some())
    }
}

#[derive(Default)]
pub(super) struct Inhibitor {
    active: bool,
    request: Option<Request>,
}

impl Inhibitor {
    pub(super) fn update(&mut self, active: bool, russian: bool) {
        if self.active == active {
            return;
        }
        self.active = active;
        self.request = None;
        if active {
            let reason = if russian { "Агент Syntra выполняет ход" } else { "A Syntra agent is running a turn" };
            self.request = acquire(reason);
            if self.request.is_none() {
                syntra_gfx::diagnostics::warn("sleep_inhibitor_unavailable");
            }
        }
    }
}

#[cfg(windows)]
struct Request(windows_core::Owned<windows::Win32::Foundation::HANDLE>);

#[cfg(windows)]
fn acquire(reason: &str) -> Option<Request> {
    use windows::Win32::System::{Power::*, Threading::*};
    let mut reason: Vec<_> = reason.encode_utf16().chain([0]).collect();
    let context = REASON_CONTEXT { Version: 0, Flags: POWER_REQUEST_CONTEXT_SIMPLE_STRING, Reason: REASON_CONTEXT_0 { SimpleReasonString: windows_core::PWSTR(reason.as_mut_ptr()) } };
    // SAFETY: The UTF-16 reason lives through creation and the new handle is owned until release.
    unsafe {
        let handle = windows_core::Owned::new(PowerCreateRequest(&context).ok()?);
        PowerSetRequest(*handle, PowerRequestSystemRequired).ok()?;
        Some(Request(handle))
    }
}

#[cfg(windows)]
impl Drop for Request {
    fn drop(&mut self) {
        use windows::Win32::System::Power::*;
        // SAFETY: This handle has exactly one successful system request and remains open until drop returns.
        if unsafe { PowerClearRequest(*self.0, PowerRequestSystemRequired) }.is_err() {
            syntra_gfx::diagnostics::warn("sleep_inhibitor_release_failed");
        }
    }
}

#[cfg(all(test, windows))]
mod tests;

#[cfg(target_os = "linux")]
type Request = crossbeam_channel::Receiver<dbus::arg::OwnedFd>;

#[cfg(target_os = "linux")]
fn acquire(reason: &str) -> Option<Request> {
    let (tx, rx) = crossbeam_channel::bounded(1);
    let reason = reason.to_owned();
    std::thread::Builder::new()
        .name("syntra-inhibit".into())
        .spawn(move || {
            let result = dbus::blocking::Connection::new_system().and_then(|bus| {
                let proxy = bus.with_proxy("org.freedesktop.login1", "/org/freedesktop/login1", std::time::Duration::from_secs(2));
                proxy.method_call::<(dbus::arg::OwnedFd,), _, _, _>("org.freedesktop.login1.Manager", "Inhibit", ("sleep", "Syntra", reason, "block"))
            });
            match result {
                Ok((fd,)) => {
                    let _ = tx.try_send(fd);
                }
                Err(_) => syntra_gfx::diagnostics::warn("sleep_inhibitor_unavailable"),
            }
        })
        .ok()?;
    Some(rx)
}
