#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::Event;

#[test]
fn permissions_use_exact_offered_scope() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1370, 1000, 1.25);
    s.pair();
    s.event(Event::ReducedMotion(true));
    let choices = [("Allow once", "accepted once"), ("Always allow in this project", "accepted localSettings"), ("Deny", "rejected once"), ("Deny and stop", "rejected with interrupt")];
    for (index, (action, verdict)) in choices.iter().enumerate() {
        s.say(0, "approve-powershell");
        let tree = s.wait("four compact permission actions", |t| choices.iter().all(|(name, _)| count(t, Role::Button, name) == 1));
        let buttons = nodes(&tree, Role::Button);
        let height = s.node(Role::Button, "Allow once").bounds.h;
        assert!(height <= 68.);
        for (name, _) in choices {
            assert_eq!(buttons.iter().find(|node| node.name == name).unwrap().bounds.h, height);
        }
        if index == 0 {
            s.shot("approval-en-125");
            s.click(Role::Button, "Copy command");
            let copied = s.desk.clipboard.as_deref().unwrap();
            assert!(copied.starts_with("$files = Get-ChildItem"));
            assert!(copied.ends_with("Select-Object Name, Length"));
            assert_eq!(copied.lines().count(), 14);
        }
        let target = s.node(Role::Button, action);
        s.hit(target.bounds);
        if index == 1 {
            s.wait("scope", |t| has(t, Role::Button, "Confirm") && has(t, Role::Text, "PowerShell("));
            s.shot("approval-rule");
            s.click(Role::Button, "Copy scope");
            assert!(s.desk.clipboard.as_deref().unwrap().ends_with("always in this project"));
            s.click(Role::Button, "Back to choices");
            s.wait("back without granting", |t| has(t, Role::Button, action) && !has(t, Role::Button, "Confirm"));
            s.click(Role::Button, action);
            s.click(Role::Button, "Confirm");
        }
        s.answer(verdict);
    }
    s = s.restart(true, 1.5);
    s.resize(1800, 1270, 1.5);
    s.event(Event::ReducedMotion(true));
    s.wait("restored", |t| has(t, Role::Edit, "") && has(t, Role::Text, "rejected with interrupt"));
    s.say(0, "approve-powershell");
    s.wait("Russian prompt", |t| has(t, Role::Button, "Разрешить один раз") && has(t, Role::Button, "Всегда разрешать в проекте"));
    s.shot("approval-ru-150");
    s.click(Role::Button, "Отклонить и остановить");
    s.wait("Russian denial", |t| !has(t, Role::Button, "Отклонить и остановить") && !has(t, Role::Button, "Остановить"));
    s.close();
}
