#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use melro_gfx::shell::WindowOptions;
use melro::shell::Shell;
use std::process::ExitCode;

#[cfg(windows)]
fn russian_system() -> bool {
    const RUSSIAN: u16 = 0x19;
    // SAFETY: The call takes no arguments and reads only the user locale.
    let language = unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() };
    language & 0x3FF == RUSSIAN
}

#[cfg(not(windows))]
fn russian_system() -> bool {
    ["LC_ALL", "LC_MESSAGES", "LANG"].iter().find_map(|name| std::env::var(name).ok().filter(|value| !value.is_empty())).is_some_and(|value| value.starts_with("ru"))
}

fn main() -> ExitCode {
    #[cfg(windows)]
    if melro::activate_running() {
        return ExitCode::SUCCESS;
    }
    let options = WindowOptions { title: "Melro".into(), width: 1280.0, height: 800.0, min_width: 640.0, min_height: 480.0, placement: None, visible: true };
    let shell = Shell::new(russian_system());
    #[cfg(windows)]
    let outcome = melro_windows::run(shell, options);
    #[cfg(target_os = "linux")]
    let outcome = melro_linux::run(shell, options);
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("melro: {error}");
            ExitCode::FAILURE
        }
    }
}
