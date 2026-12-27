#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::*;

#[test]
fn project_model_applies_to_the_next_tab_and_can_be_removed() {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1080, 740, 1.);
    s.click(Role::Button, "Model ·");
    s.click(Role::Button, "Choose model");
    s.wait("Claude catalogue", |t| has(t, Role::MenuItem, "Haiku"));
    s.click(Role::MenuItem, "Haiku");
    s.click(Role::ToggleButton, "Effort · Low");
    s.click(Role::Button, "Choose model");
    s.shot("project-model-save");
    s.click(Role::MenuItem, "Use for new project chats");
    s.ctrl('t');
    s.wait("inherited model", |t| has(t, Role::Button, "Haiku") && has(t, Role::Button, "· Low"));
    s.click(Role::Button, "Model ·");
    s.click(Role::Button, "Choose model");
    s.shot("project-model-clear");
    s.click(Role::MenuItem, "Remove project default");
    s.node(Role::Button, "· Low");
    s.ctrl('t');
    s.wait("global default", |t| !has(t, Role::Button, "· Low"));
    s.close();
}
