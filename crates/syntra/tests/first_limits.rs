#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use syntra_gfx::a11y::Role;
use stage::*;

#[test]
fn both_limits_and_models_arrive_before_the_first_message() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1366, 768, 1.);
    s.wait("both limits", |t| {
        t.nodes.iter().any(|n| {
            n.role == Role::Button
                && n.name == "Usage limits"
                && n.help.as_deref().is_some_and(|help| ["Claude", "Codex"].iter().all(|provider| help.lines().zip(help.lines().skip(1)).any(|(usage, source)| usage.contains('%') && source.contains(&format!("Source {provider}")))))
        })
    });
    s.shot("limits-first");
    s.close();
}
