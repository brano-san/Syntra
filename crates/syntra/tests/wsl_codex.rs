#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![cfg(windows)]
mod stage;

use syntra_core::records::Settings;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Key, Mods};
use syntra_store::Store;
use stage::*;
use std::path::PathBuf;
use std::time::{Duration, Instant};

#[test]
#[ignore = "checks WSL Codex login and sends one read-only prompt only with SYNTRA_WSL_FOLDER"]
fn codex_login_in_the_selected_distribution() {
    let distro = std::env::var("SYNTRA_WSL").unwrap();
    let shop = Workshop::new();
    let data = shop.0.join("data");
    std::fs::create_dir(&data).unwrap();
    let store = Store::open(data.join("syntra.db")).unwrap();
    store.save_settings(Settings { claude: false, ..Default::default() }).unwrap().wait().unwrap();
    drop(store);
    let mut s = Stage::open(false, 1600, 1080, 1.);
    s.wait("initial tab", |tree| has(tree, Role::Edit, ""));
    s.click(Role::Button, "Settings");
    s.click(Role::Tab, "Execution environments");
    let ready = s.wait("WSL installation", |tree| tree.nodes.iter().any(|n| n.name == "Check installation" && shows(n, &distro)));
    let check = ready.nodes.iter().find(|n| n.name == "Check installation" && shows(n, &distro)).unwrap();
    s.hit(check.bounds);
    s.wait("native Codex in WSL", |tree| {
        tree.nodes.iter().any(|n| {
            n.name == "Codex" && n.value.as_deref().and_then(|v| v.split_once(" · ")).is_some_and(|(version, path)| (version == "Ready" || version.contains(|c: char| c.is_ascii_digit())) && path.starts_with('/') && !path.starts_with("/mnt/") && path.ends_with("/codex"))
        })
    });
    s.shot("wsl-codex-settings");
    let Some(folder) = std::env::var_os("SYNTRA_WSL_FOLDER") else {
        s.close();
        return;
    };
    let folder = folder.to_str().unwrap();
    let suffix = folder.strip_prefix("/tmp/syntra-codex-").unwrap();
    assert!(!suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_alphanumeric()));
    s.key(Key::Escape, Mods::NONE);
    s.click(Role::Button, "Add project");
    s.pick(vec![PathBuf::from(format!(r"\\wsl.localhost\{distro}{}", folder.replace('/', "\\")))]);
    s.wait("WSL project", |t| has(t, Role::Button, &format!("syntra-codex-{suffix}")));
    s.settle();
    if s.find(Role::Button, "Model · Codex").is_none() {
        s.select(0, "Codex");
    }
    s.click(Role::Button, "Permissions");
    s.click(Role::MenuItem, "Read only");
    s.wait("read-only WSL Codex", |t| has(t, Role::Button, "Read only") && has(t, Role::Button, &distro) && has(t, Role::Button, "Model · Codex"));
    s.say(0, "Reply with just the word pong, in lowercase. Do not call tools.");
    let end = Instant::now() + Duration::from_secs(60);
    loop {
        s.step(Duration::from_millis(25));
        let tree = s.tree();
        if tree.nodes.iter().any(|n| n.role == Role::Text && n.name.trim() == "pong") && !has(&tree, Role::Button, "Stop") {
            break;
        }
        assert!(!has(&tree, Role::Button, "Allow once"));
        assert!(Instant::now() < end, "no completed Codex response");
    }
    s.shot("wsl-codex-answer");
    s.close();
}
