#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Key, Mods};
use stage::*;

fn copied(s: &mut Stage) -> String {
    s.desk.clipboard = None;
    s.ctrl('c');
    let deadline = std::time::Instant::now() + PATIENCE;
    while s.desk.clipboard.is_none() {
        assert!(std::time::Instant::now() < deadline, "clipboard remains empty");
        s.step(std::time::Duration::from_millis(15));
    }
    s.desk.clipboard.clone().unwrap()
}

fn selectors(s: &mut Stage) -> Vec<String> {
    let bottom = s.size.1 as f32 - 40.;
    nodes(&s.tree(), Role::Button).iter().filter(|n| n.bounds.y > bottom && !n.name.ends_with("Default model") && !n.name.ends_with("gpt-6-luna")).map(|n| n.name.clone()).collect()
}

#[test]
fn model_details_selection_and_draft_return_together() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1280, 720, 1.);
    s.select(0, "Codex");
    s.say(0, "mixed");
    s.wait("answer", |t| nodes(t, Role::Button).iter().any(|n| n.name == "Copy") && count(t, Role::Button, "Stop") == 0);
    let effort = s.in_pane(0, Role::Button, "Model ·");
    s.hit(effort.bounds);
    s.click(Role::ToggleButton, "Effort · Low");
    s.key(Key::Escape, Mods::NONE);
    s.settle();
    s.node(Role::ToggleButton, "Ran git --version");
    s.click(Role::ToggleButton, "Edited 1 file");
    s.wait("the expanded action has settled", |tree| nodes(tree, Role::ToggleButton).iter().any(|node| node.name == "sample.txt" && node.focusable && node.bounds.h >= 28.));
    s.text("draft that waits");
    let from = s.node(Role::Text, "Checking the project").bounds;
    let to = s.node(Role::Heading, "Проверка").bounds;
    s.drag((from.x + 1., center(from).1), (to.x + 60., center(to).1));
    let text = copied(&mut s);
    assert!(text.contains("Checking the project") && text.contains("Пр"), "{text:?}");
    let before = describe(&s.tree());
    s.shot("view-before");
    let mut labels = selectors(&mut s);
    let context = labels.iter().position(|label| label.starts_with("Context tokens · ")).unwrap();
    labels[context] = "Context tokens · No data yet".into();
    assert!(labels.iter().any(|l| l.contains("Low")), "{labels:?}");
    s.shot("view-before");
    let mut s = s.restart(false, 1.);
    s.wait("the chat returns", |t| nodes(t, Role::Button).iter().any(|n| n.name == "Copy"));
    s.settle();
    let expected_model = labels.iter().find(|label| label.starts_with("Model ·")).unwrap();
    s.wait("restored model verified by the provider", |tree| count(tree, Role::Button, expected_model) == 1);
    s.shot("view-after");
    assert_eq!(selectors(&mut s), labels);
    assert_eq!(s.in_pane(0, Role::Edit, "").value.as_deref(), Some("draft that waits"));
    assert_eq!(copied(&mut s), text);
    let after = describe(&s.tree());
    let details = |tree: &str| tree.lines().filter(|l| l.contains("git") || l.contains("sample")).map(str::to_owned).collect::<Vec<_>>();
    assert!(!details(&before).is_empty(), "{before}");
    assert_eq!(details(&after), details(&before));
    s.key(Key::Escape, Mods::NONE);
    s.close();
}
