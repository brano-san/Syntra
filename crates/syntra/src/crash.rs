use std::io::Write;
use std::path::{Path, PathBuf};
use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
use windows::core::{HSTRING, w};

pub(super) fn install(folder: PathBuf) {
    #[cfg(debug_assertions)]
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        use std::os::windows::fs::OpenOptionsExt;
        use windows::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
        let _ = std::fs::create_dir_all(&folder);
        let mut options = std::fs::File::options();
        options.create(true).write(true).truncate(true).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0);
        if let Ok(mut log) = options.open(folder.join("panic.log")) {
            if let Some(location) = info.location() {
                let file = Path::new(location.file()).file_name().and_then(|v| v.to_str()).unwrap_or("unknown");
                let _ = writeln!(log, "panic {file}:{}", location.line());
            } else {
                let _ = writeln!(log, "panic unknown");
            }
            let _ = log.sync_data();
        }
        #[cfg(debug_assertions)]
        previous(info);
    }));
}

pub(super) fn notify(english: &str, russian: &str) {
    let message = HSTRING::from(if syntra::locale::russian_system() { russian } else { english });
    // SAFETY: Both strings are NUL-terminated and remain alive for the modal call.
    unsafe {
        let _ = MessageBoxW(None, &message, w!("Syntra"), MB_OK | MB_ICONERROR);
    }
}

#[cfg(test)]
mod tests;
