#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![cfg(windows)]
mod stage;

use syntra_core::records::Settings;
use syntra_gfx::a11y::{Role, Tree};
use syntra_gfx::input::{Key, Mods};
use syntra_store::Store;
use stage::*;
use std::path::PathBuf;
use std::time::{Duration, Instant};

fn wait(s: &mut Stage, what: &str, ready: impl Fn(&Tree) -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    loop {
        s.step(Duration::from_millis(25));
        if ready(&s.tree()) {
            return;
        }
        assert!(Instant::now() < end, "timed out waiting for {what}");
    }
}

fn click(s: &mut Stage, role: Role, name: &str) {
    let node = s.find(role, name).expect("missing control");
    s.hit(node.bounds);
}

#[test]
#[ignore = "checks WSL Codex login and sends one read-only prompt only with SYNTRA_WSL_FOLDER"]
fn codex_login_in_the_selected_distribution() {
    let distro = std::env::var("SYNTRA_WSL").unwrap();
    let shop = Workshop::new();
    let data = shop.0.join("data");
    std::fs::create_dir(&data).unwrap();
    let store = Store::open(data.join("syntra.db")).unwrap();
    store.save_settings(Settings { claude: false, prompt_suggestions: false, auto_updates: false, ..Default::default() }).unwrap().wait().unwrap();
    drop(store);
    let mut s = Stage::open(false, 1600, 1080, 1.);
    wait(&mut s, "initial tab", |tree| has(tree, Role::Edit, ""));
    click(&mut s, Role::Button, "Settings");
    click(&mut s, Role::Tab, "Execution environments");
    let target = format!("@{distro}");
    wait(&mut s, "WSL environment", |tree| tree.nodes.iter().any(|n| n.role == Role::MenuItem && n.name.ends_with(&target)));
    let details = s.tree().nodes.into_iter().find(|n| n.role == Role::MenuItem && n.name.ends_with(&target)).unwrap();
    if details.value.as_deref() != Some("Hide details") {
        s.hit(details.bounds);
    }
    let check = s.tree().nodes.into_iter().find(|n| n.name == "Check installation" && n.value.as_deref() == Some(&details.name)).unwrap();
    s.hit(check.bounds);
    wait(&mut s, "native Codex in WSL", |tree| {
        tree.nodes.iter().any(|n| n.name == "Codex" && n.value.as_deref().is_some_and(|v| v == "Ready" || v.starts_with("Ready · ")) && n.help.as_deref().is_some_and(|path| path.starts_with('/') && !path.starts_with("/mnt/") && path.ends_with("/codex")))
    });
    let Some(folder) = std::env::var_os("SYNTRA_WSL_FOLDER") else {
        s.close();
        return;
    };
    let folder = folder.to_str().unwrap();
    let suffix = folder.strip_prefix("/tmp/syntra-codex-").unwrap();
    assert!(!suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_alphanumeric()));
    s.key(Key::Escape, Mods::NONE);
    click(&mut s, Role::Button, "Add project");
    s.pick(vec![PathBuf::from(format!(r"\\wsl.localhost\{distro}{}", folder.replace('/', "\\")))]);
    wait(&mut s, "WSL project", |t| has(t, Role::Button, &format!("syntra-codex-{suffix}")) && has(t, Role::Button, "Model · Codex"));
    click(&mut s, Role::Button, "Permissions");
    click(&mut s, Role::MenuItem, "Read only");
    wait(&mut s, "read-only WSL Codex", |t| has(t, Role::Button, "Read only") && has(t, Role::Button, &distro) && has(t, Role::Button, "Model · Codex"));
    click(&mut s, Role::Edit, "Write");
    s.text("Reply with just the word pong, in lowercase. Do not call tools.");
    s.key(Key::Enter, Mods::NONE);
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
    s.close();
}
