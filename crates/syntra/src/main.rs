#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(windows)]
mod crash;

use syntra_gfx::shell::WindowOptions;
use syntra::locale;
use syntra::shell::Shell;
use std::process::ExitCode;

#[cfg(target_os = "linux")]
fn report(error: &syntra_linux::LinuxError) {
    use std::io::IsTerminal;
    syntra_gfx::diagnostics::warn(error.code());
    if !std::io::stderr().is_terminal() {
        let [title, body] = syntra::startup::failure(error, locale::russian_system());
        syntra_linux::notify(&title, &body);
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
    let mut owner = match syntra::owner::Owner::claim() {
        Ok(Some(owner)) => Some(owner),
        Ok(None) => return ExitCode::SUCCESS,
        Err(_) => None,
    };
    #[cfg(windows)]
    if syntra::activate_running() {
        return ExitCode::SUCCESS;
    }
    let options = WindowOptions { title: "Syntra".into(), width: 1280.0, height: 800.0, min_width: 640.0, min_height: 480.0, placement: None, visible: true };
    use syntra_gfx::diagnostics::{self, Recorder};
    let logs = syntra::data_folder().and_then(|p| {
        syntra::prepare_data_folder(&p).ok()?;
        Some(p.join("logs"))
    });
    #[cfg(windows)]
    if let Some(folder) = &logs {
        crash::install(folder.clone());
    }
    let recorder = logs.and_then(|folder| Recorder::start(folder).ok());
    let startup = diagnostics::span("startup");
    let trace = std::env::var_os("SYNTRA_TRACE").is_some_and(|s| s == "capture");
    if trace {
        diagnostics::command(diagnostics::Command::Start);
    }
    let (shell, updater) = match syntra::update::Updater::start(|| drop(owner.take())) {
        Ok((updater, port)) => (Shell::new(locale::russian_system()).with_updates(port), Some(updater)),
        Err(syntra_core::update::Failure::Restart) => return ExitCode::SUCCESS,
        Err(syntra_core::update::Failure::Busy) => {
            diagnostics::warn("update_busy");
            #[cfg(windows)]
            crash::notify("An update is in progress. Start Syntra again when it finishes.", "Идёт обновление. Запустите Syntra снова, когда оно завершится.");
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
    let shell = shell.with_owner(owner).with_notifications().preload();
    drop(startup);
    #[cfg(windows)]
    let outcome = syntra_windows::run_when_ready(shell, options, Shell::ready_to_show);
    #[cfg(target_os = "linux")]
    let outcome = syntra_linux::run(shell, options);
    #[cfg(windows)]
    if let Err(error) = &outcome {
        diagnostics::window_failed(error.code().0);
    }
    #[cfg(not(windows))]
    if outcome.is_err() {
        diagnostics::warn("window_failed");
    }
    let update = updater.map_or(Ok(()), |updater| updater.finish(outcome.is_ok()));
    if update.is_err() {
        diagnostics::warn("update_failed");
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
    if let Err(error) = update {
        eprintln!("Syntra: update failed ({error:?})");
        #[cfg(windows)]
        crash::notify("Syntra could not finish the update. Restart Syntra and check for updates.", "Syntra не смогла завершить обновление. Перезапустите Syntra и проверьте обновления.");
        if outcome.is_ok() {
            return ExitCode::FAILURE;
        }
    }
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            #[cfg(windows)]
            {
                let code = error.code().0 as u32;
                crash::notify(
                    &format!("Syntra could not display its window (0x{code:08X}). Restart Syntra. If this happens again, include this code in your report."),
                    &format!("Не удалось отобразить окно Syntra (0x{code:08X}). Перезапустите Syntra. Если сбой повторится, сообщите этот код."),
                );
            }
            eprintln!("syntra: {error}");
            ExitCode::FAILURE
        }
    }
}
