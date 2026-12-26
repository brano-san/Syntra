#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use syntra_gfx::a11y::Role;
use stage::*;

#[test]
fn both_limits_and_models_arrive_before_the_first_message() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1366, 768, 1.);
    let known = |t: &syntra_gfx::a11y::Tree, provider: &str| t.nodes.iter().any(|n| n.role == Role::Button && n.name.starts_with(provider) && n.help.as_deref().is_some_and(|help| help.contains('%')));
    s.wait("both limits", |t| known(t, "Claude") && known(t, "Codex"));
    s.shot("limits-first");
    s.close();
}
