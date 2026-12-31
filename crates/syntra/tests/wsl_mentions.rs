#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![cfg(windows)]
mod stage;
#[path = "stage/history_samples.rs"]
mod history_samples;
use syntra_core::event::AcpAgent;
#[path = "stage/wsl.rs"]
mod wsl;

use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Key, Mods, MouseButton};
use stage::*;

#[test]
#[ignore = "needs SYNTRA_WSL, SYNTRA_WSL_FAKES, and a private build with SYNTRA_HOSTD pointing to stage/wsl-host.sh"]
fn mentions_and_links_belong_to_the_linux_folder() {
    let samples = history_samples::SAMPLES;
    let files = samples.map(|(agent, path, text)| {
        let home = match agent {
            AcpAgent::Qwen => ".qwen",
            AcpAgent::Kimi => ".kimi-code",
            AcpAgent::Vibe => ".vibe",
            _ => unreachable!(),
        };
        (format!("{home}/{path}"), text)
    });
    let remote = wsl::Project::new(
        "Orchard",
        &format!(
            r#"
from pathlib import Path
assert Path.home() == Path.cwd().parent
for relative, text in {:?}:
    sample = Path.home() / relative
    sample.parent.mkdir(parents=True, exist_ok=True)
    sample.write_text(text)
logs = Path.home() / ".codex/sessions/2026/01/01"
logs.mkdir(parents=True)
(logs / "rollout-2026-01-01T10-00-00-12345678-1000-4000-8000-000000000001.jsonl").write_text({:?})
Path(".gitignore").write_text("*.tmp\n")
for file in ("src/Case/one.rs", "src/case/one.rs", "src/Мой файл.rs", "src/skip.tmp", "target/built.rs"):
    Path(file).parent.mkdir(parents=True, exist_ok=True)
    Path(file).touch()
Path("src/main.rs").write_text("fn linux() {{}}\n")
"#,
            files,
            include_str!("../../syntra-providers/fixtures/codex/history.jsonl")
        ),
    );
    let shop = Workshop::new();
    shop.use_provider_defaults();
    let db = shop.0.join("data/syntra.db");
    {
        let store = syntra_store::Store::open(&db).unwrap();
        let mut settings = store.snapshot().unwrap().wait().unwrap().settings;
        settings.acp.extend(samples.map(|(agent, _, _)| agent));
        store.save_settings(settings).unwrap().wait().unwrap();
    }
    let mut s = shop.start(false, 1366, 950, 1.0);
    s.click(Role::Button, "Add project");
    s.pick(vec![remote.path.clone()]);
    s.wait("the WSL project", |t| t.nodes.iter().filter(|n| n.role == Role::TreeItem && n.name.starts_with("Orchard · ")).count() == 2);
    let project = s.in_pane(0, Role::Button, "Project");
    s.hit(project.bounds);
    let entry = nodes(&s.tree(), Role::MenuItem).into_iter().find(|n| n.name.starts_with("Orchard") && n.name.contains(&remote.distro)).unwrap().bounds;
    s.hit(entry);
    s.text("@one.rs");
    s.wait("both cases", |t| has(t, Role::ListItem, "src/Case/one.rs") && has(t, Role::ListItem, "src/case/one.rs"));
    s.shot("wsl-mentions");
    s.ctrl('a');
    s.text("@s");
    s.wait("all files", |t| has(t, Role::ListItem, "main.rs"));
    assert!(!has(&s.tree(), Role::ListItem, "skip.tmp") && !has(&s.tree(), Role::ListItem, "built.rs"));
    s.ctrl('a');
    s.text("@Мой");
    s.wait("a name with a space", |t| has(t, Role::ListItem, "Мой файл.rs"));
    s.key(Key::Tab, Mods::NONE);
    assert_eq!(s.node(Role::Edit, "Write").value.as_deref(), Some("@\"src/Мой файл.rs\" "));
    s.ctrl('a');
    s.key(Key::Backspace, Mods::NONE);
    s.say(0, "text [source](src/main.rs:1)");
    s.wait("the link", |t| has(t, Role::Link, "source") && !has(t, Role::Button, "Stop"));
    s.click(Role::Link, "source");
    s.wait_text("Copy path");
    s.click(Role::MenuItem, "Open at line 1");
    s.wait_text("fn linux() {}");
    s.shot("wsl-preview");
    s.key(Key::Escape, Mods::NONE);
    let point = center(nodes(&s.tree(), Role::TreeItem).into_iter().find(|n| n.name.starts_with("Orchard") && n.name.contains(&remote.distro)).unwrap().bounds);
    s.press(point, MouseButton::Right);
    s.release(point, MouseButton::Right);
    s.click(Role::MenuItem, "Import conversations");
    s.click(Role::Button, "Local ·");
    s.click(Role::MenuItem, &remote.distro);
    s.import_provider("Codex");
    s.wait_text("**Hello**");
    s.click(Role::Button, "Select all matching");
    s.shot("wsl-import");
    s.click(Role::Button, "Import selected");
    s.wait_text("1 imported");
    for (agent, _, _) in samples {
        s.import_provider(agent.label());
        s.wait("one saved chat in WSL", |tree| nodes(tree, Role::ToggleButton).iter().any(|n| n.name.ends_with(" example")));
        s.click(Role::Button, "Select all matching");
        s.click(Role::Button, "Import selected");
        s.wait_text("1 imported");
        if agent == AcpAgent::Kimi {
            s.shot("feedback35-wsl-kimi");
        }
    }
    s.key(Key::Escape, Mods::NONE);
    let processes = remote.processes(false);
    s.close();
    remote.check_exit(&processes);
    let store = syntra_store::Store::open(db).unwrap();
    let snapshot = store.snapshot().unwrap().wait().unwrap();
    for (agent, _, _) in samples {
        assert!(snapshot.sessions.iter().any(|s| s.meta.provider == syntra_core::event::ProviderKind::Acp(agent) && !s.meta.root.target.is_local() && s.meta.history.source.is_some() && s.blocks == 3));
    }
}
