#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use stage::*;
use syntra_gfx::a11y::Role;

fn mode(s: &mut Stage, name: &str) {
    s.click(Role::Button, " ⌄");
    s.click(Role::MenuItem, name);
    if name == "Full access" {
        s.click(Role::Button, "Enable for this chat");
    }
}

#[test]
fn live_mode_only_changes_this_claude_run_and_never_answers_the_open_request() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1740, 960, 1.);
    s.pair();
    s.say(0, "approve-live");
    s.wait("first permission", |t| has(t, Role::Button, "Permissions · Ask ⌄") && has(t, Role::Button, "Allow once"));
    s.shot("live-ask");
    mode(&mut s, "Accept edits");
    s.wait("accept edits", |t| has(t, Role::Button, "Permissions · Accept edits ⌄") && has(t, Role::Button, "Allow once"));
    mode(&mut s, "Ask");
    s.wait("ask again", |t| has(t, Role::Button, "Permissions · Ask ⌄") && has(t, Role::Button, "Allow once"));
    mode(&mut s, "Full access");
    s.wait("full", |t| has(t, Role::Button, "Permissions · Full access ⌄") && has(t, Role::Button, "Allow once"));
    s.in_pane(1, Role::Button, "Permissions · Ask");
    s.shot("live-full");
    s.click(Role::Button, "Allow once");
    s.answer("second tool in bypassPermissions");
    s.say(1, "approve");
    s.wait("codex permission", |t| has(t, Role::Button, "Permissions · Ask ⌄"));
    s.click(Role::Button, "Permissions · Ask ⌄");
    s.shot("codex-mode");
    s.click(Role::MenuItem, "Full access");
    s.click(Role::Button, "Enable for this chat");
    s.wait("pending keeps original reviewer", |t| has(t, Role::Button, "Permissions · Ask ⌄") && has(t, Role::Button, "Allow once"));
    s.in_pane(1, Role::Button, "Permissions · Full access");
    s.click(Role::Button, "Deny");
    s.answer("denied");
    s.say(0, "approve");
    s.wait("another permission", |t| has(t, Role::Button, "Permissions · Full access ⌄"));
    let deny = shop.0.join(".local/bin/.syntra-lab-deny-mode");
    std::fs::write(&deny, "test restriction").unwrap();
    mode(&mut s, "Ask");
    s.wait("rejected mode", |t| has(t, Role::Button, "Permissions · Full access ⌄") && t.nodes.iter().any(|n| shows(n, "did not confirm the permission change")));
    std::fs::remove_file(deny).unwrap();
    s.click(Role::Button, "Deny");
    s.wait("second denial", |t| count(t, Role::Text, "denied") == 2);
    s.close();
}
