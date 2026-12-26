#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use melro_gfx::shell::WindowOptions;
use melro::locale;
use melro::shell::Shell;
use std::process::ExitCode;

fn main() -> ExitCode {
    #[cfg(target_os = "linux")]
    if let Some(code) = melro_host::program::run_if_asked() {
        return code;
    }
    #[cfg(windows)]
    if melro::activate_running() {
        return ExitCode::SUCCESS;
    }
    let options = WindowOptions { title: "Melro".into(), width: 1280.0, height: 800.0, min_width: 640.0, min_height: 480.0, placement: None, visible: true };
    let shell = Shell::new(locale::russian_system());
    #[cfg(windows)]
    let outcome = melro_windows::run_when_ready(shell, options, Shell::ready_to_show);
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
