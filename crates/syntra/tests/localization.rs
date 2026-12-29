#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use syntra_gfx::a11y::Role;
use stage::*;

#[test]
fn errors_use_only_the_active_language() {
    for (russian, error, expected) in [(false, "request failed", "Claude Code request failed. Check the last action before retrying."), (true, "завершился ошибкой", "Запрос к Claude Code завершился ошибкой. Проверьте последнее действие перед повторной попыткой.")]
    {
        let shop = Workshop::new();
        let mut s = shop.start(russian, 1280, 720, 1.);
        s.say(0, "fail");
        s.wait("failed turn", |t| has(t, Role::Text, error));
        assert_eq!(s.node(Role::Text, error).name, expected);
        s.close();
    }
}
