#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Key, Mods};
use std::time::Duration;

#[test]
fn appearance_font_search_live_alpha_and_restart() {
    let shop = Workshop::new();
    #[cfg(windows)]
    let families = syntra_windows::installed_families().unwrap();
    #[cfg(target_os = "linux")]
    let families = syntra_linux::installed_families();
    let choice = ["Ubuntu Mono", "JetBrains Mono", "Arial", "DejaVu Sans", "Liberation Sans", "Noto Sans"].into_iter().find(|f| families.iter().any(|name| name == f)).unwrap_or_else(|| families.first().unwrap().as_str());
    eprintln!("{} families, testing {choice}", families.len());
    let mut s = shop.start(false, 1280, 800, 1.);
    s.say(0, "text Пример · Latin 123 🎉");
    s.answer("Пример · Latin 123 🎉");
    s.click(Role::Button, "Settings");
    s.click(Role::Tab, "Appearance");
    let at = center(s.node(Role::MenuItem, "Text size").bounds);
    s.move_to(at);
    std::thread::sleep(Duration::from_millis(650));
    s.shot("text-size");
    s.click(Role::Tab, "Chat");
    s.click(Role::MenuItem, "Reading font");
    s.wait("font enumeration", |t| has(t, Role::Edit, "Search installed fonts") && !has(t, Role::Text, "Loading fonts"));
    if std::env::var_os("SYNTRA_SHOTS").is_some() {
        std::thread::sleep(Duration::from_millis(220));
        s.settle();
    }
    s.shot("font-options");
    s.text(&choice.to_lowercase());
    s.wait("filtered families", |t| has(t, Role::MenuItem, choice));
    s.shot("font-search");
    s.click(Role::MenuItem, choice);
    assert_eq!(s.node(Role::MenuItem, "Reading font").value.as_deref(), Some(choice));
    s.shot("font-preview");
    s.click(Role::Tab, "Appearance");
    s.click(Role::MenuItem, "Transparent backgrounds");
    s.key(Key::Escape, Mods::NONE);
    s.settle();
    let alpha = |s: &mut Stage| s.pixels().as_chunks::<4>().0.iter().filter(|pixel| pixel[3] < 255 && pixel[3] >= 160).count();
    assert!(alpha(&mut s) > 10000);
    s.shot("alpha-on");
    let mut s = s.restart(false, 1.);
    s.wait("restore preview", |t| has(t, Role::Text, "Пример"));
    assert!(alpha(&mut s) > 10000);
    s.click(Role::Button, "Settings");
    s.click(Role::Tab, "Chat");
    assert_eq!(s.node(Role::MenuItem, "Reading font").value.as_deref(), Some(choice));
    s.click(Role::MenuItem, "Reading font");
    s.click(Role::MenuItem, "System default");
    assert_eq!(s.node(Role::MenuItem, "Reading font").value.as_deref(), Some("System default"));
    s.click(Role::Tab, "Appearance");
    s.click(Role::MenuItem, "Transparent backgrounds");
    s.key(Key::Escape, Mods::NONE);
    s.settle();
    assert_eq!(alpha(&mut s), 0);
    s.shot("alpha-off");
    s.close();
}
