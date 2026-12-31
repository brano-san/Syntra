use super::*;
use std::io::Write;
use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::TypedEventHandler;
use windows::UI::Notifications::{NotificationSetting, ToastNotification, ToastNotificationManager};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegSetKeyValueW};
use windows::Win32::UI::Shell::{QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_QUIET_TIME, QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState, SetCurrentProcessExplicitAppUserModelID, ShellExecuteW};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, IInspectable, PCWSTR, w};

const ID: &str = "io.github.brano-san.syntra";

pub fn identity() {
    // SAFETY: the UTF-16 application identifier lives through the call.
    if unsafe { SetCurrentProcessExplicitAppUserModelID(&HSTRING::from(ID)) }.is_err() {
        syntra_gfx::diagnostics::warn("notification_identity");
    }
}

fn property(name: PCWSTR, value: &HSTRING) -> windows::core::Result<()> {
    let key = HSTRING::from(format!(r"Software\Classes\AppUserModelId\{ID}"));
    // SAFETY: all strings are null terminated and the size includes the UTF-16 terminator.
    unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, &key, name, REG_SZ.0, Some(value.as_ptr().cast()), ((value.len() + 1) * 2) as u32).ok() }
}

fn register() -> windows::core::Result<()> {
    property(w!("DisplayName"), &HSTRING::from("Syntra"))?;
    if let Some(dir) = crate::data_folder() {
        let path = dir.join("notification-icon.png");
        let bytes = include_bytes!("../../../../assets/icon/hicolor/128x128/apps/syntra.png");
        if let Ok(mut file) = std::fs::File::create_new(&path) {
            let _ = file.write_all(bytes);
        }
        if path.metadata().is_ok_and(|m| m.len() == bytes.len() as u64) {
            property(w!("IconUri"), &HSTRING::from(path.as_os_str()))?;
            property(w!("IconBackgroundColor"), &HSTRING::from("transparent"))?;
        }
    }
    Ok(())
}

fn prepare(alert: &Alert) -> windows::core::Result<ToastNotification> {
    let doc = XmlDocument::new()?;
    let title = escape(&alert.title);
    let body = escape(&alert.body);
    let audio = if alert.sound { "" } else { r#"<audio silent="true"/>"# };
    doc.LoadXml(&HSTRING::from(format!(r#"<toast><visual><binding template="ToastGeneric"><text>{title}</text><text>{body}</text></binding></visual>{audio}</toast>"#)))?;
    let toast = ToastNotification::CreateToastNotification(&doc)?;
    if let Some(dest) = alert.destination {
        toast.SetGroup(&HSTRING::from(format!("{:016x}", dest.session.0)))?;
        toast.SetTag(&HSTRING::from(&syntra_core::ids::NativeId::unique().as_str()[..16]))?;
    }
    Ok(toast)
}

fn show(alert: Alert, sink: Sink) -> windows::core::Result<ToastNotification> {
    let toast = prepare(&alert)?;
    let failed = sink.clone();
    toast.Activated(&TypedEventHandler::<ToastNotification, IInspectable>::new(move |_, _| {
        syntra_gfx::diagnostics::event("window.toast_click", 0);
        sink.activate(alert.destination);
        Ok(())
    }))?;
    toast.Failed(&TypedEventHandler::new(move |_, _| {
        failed.access(Access::Unavailable);
        Ok(())
    }))?;
    syntra_gfx::diagnostics::event("window.toast_dispatch", 0);
    ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(ID))?.Show(&toast)?;
    Ok(toast)
}

fn access() -> windows::core::Result<Access> {
    let notifier = ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(ID))?;
    let status = match notifier.Setting() {
        Ok(NotificationSetting::Enabled) => Access::Available,
        Ok(_) => return Ok(Access::Denied),
        Err(e) if e.code() == windows::Win32::Foundation::ERROR_NOT_FOUND.to_hresult() => Access::Unknown,
        Err(e) => return Err(e),
    };
    // SAFETY: reads shell notification state without passing pointers.
    if matches!(unsafe { SHQueryUserNotificationState() }, Ok(QUNS_BUSY | QUNS_PRESENTATION_MODE | QUNS_QUIET_TIME | QUNS_RUNNING_D3D_FULL_SCREEN)) {
        return Ok(Access::Quiet);
    }
    Ok(status)
}

pub(super) fn run(rx: Receiver<Request>, sink: Sink) {
    let initialized = windows_core::init_mta().is_ok();
    let mut registered = false;
    let mut live = VecDeque::new();
    for request in rx {
        if matches!(request, Request::Settings) {
            // SAFETY: a constant system settings URI and no external parameters are supplied.
            let result = unsafe { ShellExecuteW(None, w!("open"), w!("ms-settings:notifications"), None, None, SW_SHOWNORMAL) };
            if result.0 as usize <= 32 {
                sink.access(Access::Unavailable);
            }
            continue;
        }
        if initialized && !registered && matches!(request, Request::Show(_)) {
            registered = register().is_ok();
        }
        let mut state = if initialized { access().unwrap_or(Access::Unavailable) } else { Access::Unavailable };
        if let Request::Show(alert) = request {
            if matches!(state, Access::Available | Access::Unknown) || (state == Access::Quiet && !alert.quiet) {
                match show(alert, sink.clone()) {
                    Ok(toast) => {
                        if state == Access::Unknown {
                            state = Access::Available;
                        }
                        if live.len() == 64 {
                            live.pop_front();
                        }
                        live.push_back(toast);
                    }
                    Err(_) => state = Access::Unavailable,
                }
            }
        }
        sink.access(state);
    }
}

#[cfg(test)]
#[path = "windows/tests.rs"]
mod tests;
