#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Key, Mods};

#[test]
fn claude_inline_window_before_first_prompt_and_after_resumable_chat() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1280, 720, 1.);
    s.text("/autocompact");
    s.key(Key::Enter, Mods::NONE);
    s.node(Role::Edit, "Token count");
    s.shot("claude-window-editor");
    s.text("400k");
    s.key(Key::Enter, Mods::NONE);
    s.node(Role::Text, "No Claude session");
    s.click(Role::Button, "Cancel");
    s.ctrl('a');
    s.key(Key::Backspace, Mods::NONE);
    s.say(0, "text ready");
    s.answer("ready");
    s.say(0, "/autocompact 400000");
    s.node(Role::Button, "Apply to this chat on resume");
    s.shot("claude-window-resume");
    s.click(Role::Button, "Apply to this chat on resume");
    s.wait("persisted override", |t| nodes(t, Role::Edit).iter().all(|n| n.value.as_deref().is_none_or(str::is_empty)));
    s.close();
}
