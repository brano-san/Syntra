#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use stage::*;
use syntra_gfx::a11y::Role;

#[test]
fn codex_two_live_questions_choices_and_custom_answers() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1740, 960, 1.);
    s.select(0, "Codex");
    s.ctrl('\\');
    s.select(1, "Codex");
    s.say(0, "question uac");
    s.wait_text("Запросить повышение прав?");
    s.say(1, "question free");
    s.wait_text("Any additional details?");
    let choice = "Нет, оставь защищённые файлы";
    let button = s.in_pane(0, Role::ToggleButton, choice);
    s.hit(button.bounds);
    s.wait("option highlighted", |t| nodes(t, Role::ToggleButton).iter().any(|n| n.name.contains(choice) && n.selected == Some(true)));
    let field = s.in_pane(1, Role::Edit, "Your answer");
    s.hit(field.bounds);
    s.text("Only documentation");
    s.shot("codex-live-questions");
    let submit = s.in_pane(0, Role::Button, "Send");
    s.hit(submit.bounds);
    s.wait("answer on its own request", |t| nodes(t, Role::Text).iter().any(|n| n.name.starts_with("Answered:") && shows(n, choice) && shows(n, "access")));
    assert!(!has(&s.tree(), Role::ToggleButton, choice));
    let submit = s.in_pane(1, Role::Button, "Send");
    s.hit(submit.bounds);
    s.wait("free response delivered", |t| nodes(t, Role::Text).iter().any(|n| n.name.starts_with("Answered:") && shows(n, "Only documentation") && shows(n, "comment")) && !has(t, Role::Button, "Stop"));
    s.shot("codex-answers");
    let mut s = s.restart(false, 1.);
    s.wait_text("Only documentation");
    assert!(!has(&s.tree(), Role::ToggleButton, choice));
    assert!(!has(&s.tree(), Role::Edit, "Your answer"));
    s.say(0, "question");
    s.wait_text("Which language?");
    s.click(Role::Button, "Skip");
    s.wait("skipped without an answer", |t| has(t, Role::Text, "Answered: {}") && !has(t, Role::Button, "Stop"));
    s.close();
}
