#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use syntra_gfx::shell::WindowOptions;
use syntra::locale;
use syntra::shell::Shell;
use std::process::ExitCode;

fn main() -> ExitCode {
    #[cfg(target_os = "linux")]
    if let Some(code) = syntra_host::program::run_if_asked() {
        return code;
    }
    #[cfg(windows)]
    if syntra::activate_running() {
        return ExitCode::SUCCESS;
    }
    let options = WindowOptions { title: "Syntra".into(), width: 1280.0, height: 800.0, min_width: 640.0, min_height: 480.0, placement: None, visible: true };
    let shell = Shell::new(locale::russian_system()).preload();
    #[cfg(windows)]
    let outcome = syntra_windows::run_when_ready(shell, options, Shell::ready_to_show);
    #[cfg(target_os = "linux")]
    let outcome = syntra_linux::run(shell, options);
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("syntra: {error}");
            ExitCode::FAILURE
        }
    }
}
