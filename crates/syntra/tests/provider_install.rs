#![cfg(windows)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::Event;

#[test]
fn missing_cli_is_installed_only_after_confirmation_and_then_rechecked_using_isolated_winget() {
    let shop = Workshop::new();
    // SAFETY: This integration binary runs one test and has not started the shell or any worker yet.
    unsafe { std::env::remove_var("SYNTRA_PATH_ONLY") };
    for var in ["LOCALAPPDATA", "APPDATA", "USERPROFILE"] {
        assert_eq!(std::env::var_os(var).as_deref(), Some(shop.0.as_os_str()));
    }
    let alias = shop.0.join("Microsoft/WindowsApps");
    std::fs::create_dir_all(&alias).unwrap();
    std::fs::rename(shop.0.join(".local/bin/claude.exe"), alias.join("winget.exe")).unwrap();
    let installed = shop.0.join("Microsoft/WinGet/Links/claude.exe");
    let mut s = shop.start(false, 1440, 1200, 1.);
    s.event(Event::ReducedMotion(true));
    s.click(Role::Button, "Settings");
    s.click(Role::Tab, "Providers");
    s.click(Role::MenuItem, "Claude Code");
    s.wait("install option", |t| has(t, Role::MenuItem, "Install Claude Code"));
    s.shot("missing-cli");
    s.click(Role::MenuItem, "Install Claude Code");
    s.shot("install-methods");
    let selected = s.node(Role::MenuItem, "Official installer");
    assert_eq!(selected.selected, Some(true));
    s.click(Role::MenuItem, "WinGet");
    s.shot("confirm-install");
    assert!(s.tree().nodes.iter().any(|n| n.help.as_deref().is_some_and(|h| h.contains("winget.exe") && h.contains("'install' '--id' 'Anthropic.ClaudeCode'"))));
    let preview = s.node(Role::MenuItem, "Windows · PowerShell");
    let script = preview.help.as_deref().unwrap();
    s.hit(preview.bounds);
    assert_eq!(s.desk.clipboard.as_deref(), Some(script));
    s.desk.clipboard = None;
    let x = preview.bounds.x - 180.;
    let y = preview.bounds.y + 16.;
    s.drag((x, y), (x + 80., y));
    s.ctrl('a');
    s.ctrl('c');
    assert_eq!(s.desk.clipboard.as_deref(), Some(script));
    s.click(Role::MenuItem, "Desktop app · Official website");
    assert!(s.desk.urls.is_empty());
    assert!(!installed.exists());
    s.click(Role::MenuItem, "Open official website");
    assert_eq!(s.desk.urls, ["https://claude.com/download"]);
    s.event(Event::Focus(false));
    s.event(Event::Focus(true));
    s.wait("one recheck on return", |t| has(t, Role::MenuItem, "WinGet") && t.nodes.iter().any(|n| n.role == Role::MenuItem && n.value.as_deref() == Some("Check again")));
    s.click(Role::MenuItem, "WinGet");
    let hold = shop.0.join("wait-for-download-status");
    std::fs::write(&hold, b"").unwrap();
    let started = std::time::Instant::now();
    s.click(Role::MenuItem, "Install and verify");
    eprintln!("stage: submitted {} ms", started.elapsed().as_millis());
    s.wait("installer reported download", |t| t.nodes.iter().any(|n| n.name.starts_with("Installing…") && n.help.as_deref() == Some("Downloading package")));
    eprintln!("stage: process running, downloading {} ms", started.elapsed().as_millis());
    s.shot("installer-started");
    std::fs::remove_file(hold).unwrap();
    s.wait("installed CLI on disk", |_| installed.exists());
    eprintln!("stage: executable written {} ms", started.elapsed().as_millis());
    s.wait("verified CLI", |t| t.nodes.iter().any(|n| n.help.as_deref().is_some_and(|h| h.contains("2.1.347") && h.contains("Exit code 0"))));
    eprintln!("stage: version and exit verified {} ms", started.elapsed().as_millis());
    assert!(installed.exists());
    assert!(!has(&s.tree(), Role::MenuItem, "Install Claude Code"));
    s.wait("rechecked provider", |t| t.nodes.iter().any(|n| n.name == "Claude Code" && n.help.as_deref().is_some_and(|h| h.contains("Ready"))));
    eprintln!("stage: adapter ready {} ms", started.elapsed().as_millis());
    s.shot("installed-cli");
    let status = s.tree().nodes.iter().find(|n| n.value.as_deref() == Some("Show log")).unwrap().bounds;
    s.hit(status);
    s.wait("installer events", |t| t.nodes.iter().any(|n| n.help.as_deref().is_some_and(|h| h.contains("Installer started") && h.contains("Downloading package") && h.contains("Installer reports completion") && h.contains("Exit code 0") && h.contains("Verifying"))));
    assert!(s.tree().nodes.iter().all(|n| !n.help.as_deref().is_some_and(|h| h.contains("fixture-private-value"))));
    s.shot("installer-log");
    s.close();
}
