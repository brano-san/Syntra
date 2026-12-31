#![allow(clippy::unwrap_used)]
mod stage;
use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Key, Mods, Event};

#[test]
fn feedback_09_15_16_20_21_28_32_installation_and_retained_work() {
    let shop = Workshop::new();
    #[cfg(windows)]
    {
        let directory = shop.0.join("Проверка WinGet/Microsoft/WinGet/Packages/OpenAI.Codex_Microsoft.Winget.Source_8wekyb3d8bbwe");
        std::fs::create_dir_all(&directory).unwrap();
        let bin = shop.0.join(".local/bin");
        let target = directory.join(if cfg!(target_arch = "aarch64") { "codex-aarch64-pc-windows-msvc.exe" } else { "codex-x86_64-pc-windows-msvc.exe" });
        std::fs::rename(bin.join("codex.exe"), target).unwrap();
        std::fs::write(directory.join("codex.cmd"), "@exit /b 92").unwrap();
        let path = std::env::join_paths([bin, directory]).unwrap();
        // SAFETY: This integration binary runs one test before the shell starts any threads.
        unsafe {
            std::env::set_var("PATH", path);
        }
    }
    let mut s = shop.start(false, 1440, 950, 1.);
    s.event(Event::ThemeChanged { dark: true });
    s.event(Event::ReducedMotion(true));
    s.click(Role::Button, "Settings");
    s.click(Role::Tab, "Execution environments");
    s.shot("check-0");
    s.click(Role::MenuItem, "Check installation");
    s.shot("check-1");
    s.wait("both providers initialized", |t| t.nodes.iter().any(|n| n.name == "Local computer" && n.help.as_deref().is_some_and(|h| h.contains("Codex · Ready") && h.contains("Claude"))));
    s.click(Role::MenuItem, "Local computer");
    s.shot("check-2");
    #[cfg(windows)]
    assert!(s.tree().nodes.iter().any(|n| n.name == "Codex" && n.help.as_deref().is_some_and(|t| t.contains("OpenAI.Codex_") && t.ends_with(".exe"))));
    s.key(Key::Escape, Mods::NONE);
    s.pair();
    s.say(0, "tasks 1");
    s.answer("started");
    s.wait("foreground completion acknowledged", |t| !has(t, Role::Button, "Working section options"));
    s.say(0, "slow 1");
    s.wait_text("streaming");
    s.say(1, "text checked");
    s.answer("checked");
    s.wait("background completion retained", |t| has(t, Role::Button, "Working  0") && has(t, Role::Button, "tasks 1 · Finished"));
    assert!(!has(&s.tree(), Role::Button, "Done · 1"));
    s.shot("completed");
    s.click(Role::Button, "Working section options");
    s.shot("work-overflow");
    s.click(Role::MenuItem, "Agents and tasks");
    s.shot("work-overview");
    s.key(Key::Escape, Mods::NONE);
    s.click(Role::Button, "Working section options");
    s.click(Role::MenuItem, "Clear finished");
    s.wait("dismissed completion", |t| !has(t, Role::Button, "Working section options"));
    s.shot("cleared-cards");
    if std::env::var_os("SYNTRA_SHOTS").is_some() {
        s.say(0, "slow 60");
        s.wait_text("streaming");
        s.say(1, "slow 60");
        s.wait("two live turns", |t| count(t, Role::Button, "Stop") == 2);
        s.say(1, "text Check the remaining edits");
        s.wait("queued message", |t| has(t, Role::Button, "Edit queued message"));
        s.shot("active-queue");
        s.click(Role::Button, "Working section options");
        s.click(Role::MenuItem, "Agents and tasks");
        s.shot("active-overview");
        s.key(Key::Escape, Mods::NONE);
        let composer = s.in_pane(1, Role::Edit, "");
        s.hit(composer.bounds);
        s.text(&"Check the final Markdown report and the examples.\n".repeat(26));
        s.shot("draft-1-long");
        s.click(Role::Button, "Expand composer");
        s.shot("draft-2-expanded");
        s.key(Key::Home, Mods::CTRL);
        s.shot("draft-3-home");
        s.key(Key::End, Mods::CTRL);
        s.resize(1560, 1020, 1.25);
        s.shot("draft-4-resized");
        s.click(Role::Button, "Collapse composer");
        s.shot("draft-5-collapsed");
    }
}
