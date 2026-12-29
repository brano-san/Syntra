#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use syntra_gfx::shell::WindowOptions;
use syntra::locale;
use syntra::shell::Shell;
use std::process::ExitCode;

#[cfg(target_os = "linux")]
fn report(error: &syntra_linux::LinuxError) {
    use std::io::IsTerminal;
    syntra_gfx::diagnostics::warn(error.code());
    if !std::io::stderr().is_terminal() {
        let title = syntra_core::phrase!("Syntra could not open its window", "Не удалось открыть окно Syntra");
        syntra_linux::notify(&syntra_core::phrase::pick(title, locale::russian_system()), &error.to_string());
    }
}

fn main() -> ExitCode {
    if std::env::args_os().nth(1).is_some_and(|arg| arg == "--version") {
        println!("Syntra {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    #[cfg(target_os = "linux")]
    if let Some(code) = syntra_host::program::run_if_asked() {
        return code;
    }
    #[cfg(any(windows, target_os = "linux"))]
    if syntra::activate_running() {
        return ExitCode::SUCCESS;
    }
    let options = WindowOptions { title: "Syntra".into(), width: 1280.0, height: 800.0, min_width: 640.0, min_height: 480.0, placement: None, visible: true };
    use syntra_gfx::diagnostics::{self, Recorder};
    let recorder = syntra::data_folder().and_then(|p| Recorder::start(p.join("logs")).ok());
    let startup = diagnostics::span("startup");
    let trace = std::env::var_os("SYNTRA_TRACE").is_some_and(|s| s == "capture");
    if trace {
        diagnostics::command(diagnostics::Command::Start);
    }
    let (shell, updater) = match syntra::update::Updater::start() {
        Ok((updater, port)) => (Shell::new(locale::russian_system()).with_updates(port), Some(updater)),
        Err(syntra_core::update::Failure::Restart) => return ExitCode::SUCCESS,
        Err(syntra_core::update::Failure::Busy) => {
            eprintln!("Syntra: update in progress");
            return ExitCode::FAILURE;
        }
        Err(error) => {
            diagnostics::warn("updater_unavailable");
            (Shell::new(locale::russian_system()).without_updates(error), None)
        }
    };
    #[cfg(windows)]
    syntra::notification_identity();
    let shell = shell.with_notifications().preload();
    drop(startup);
    #[cfg(windows)]
    let outcome = syntra_windows::run_when_ready(shell, options, Shell::ready_to_show);
    #[cfg(target_os = "linux")]
    let outcome = syntra_linux::run(shell, options);
    if outcome.is_err() {
        diagnostics::warn("window_failed")
    }
    #[cfg(target_os = "linux")]
    if let Err(error) = &outcome {
        report(error);
    }
    if trace {
        diagnostics::command(diagnostics::Command::Export);
    }
    if let Some(recorder) = recorder {
        recorder.finish()
    }
    if let Some(updater) = updater {
        if let Err(error) = updater.finish(outcome.is_ok()) {
            eprintln!("Syntra: update failed ({error:?})");
            return ExitCode::FAILURE;
        }
    }
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("syntra: {error}");
            ExitCode::FAILURE
        }
    }
}
