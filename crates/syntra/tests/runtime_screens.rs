#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::Event;

#[test]
#[ignore = "native renderer, isolated profiles, SYNTRA_SHOTS"]
fn settings_and_composer() {
    for ru in [false, true] {
        let shop = Workshop::new();
        let mut s = shop.start(ru, 1440, 960, 1.);
        let lang = if ru { "ru" } else { "en" };
        s.event(Event::ReducedMotion(true));
        s.say(0, "text Ready");
        s.answer("Ready");
        let edit = s.node(Role::Edit, "").bounds;
        s.hit(edit);
        s.text("Review these changes\nПроверить переносы\n");
        s.shot(&format!("{lang}-composer"));
        s.click(Role::Button, if ru { "Настройки" } else { "Settings" });
        for (en, russian, name) in [("Providers", "Провайдеры", "providers"), ("Import", "Импорт", "import"), ("About Syntra", "О Syntra", "about")] {
            s.click(Role::Tab, if ru { russian } else { en });
            s.shot(&format!("{lang}-{name}"));
        }
        for (w, h, dpi) in [(1800, 1200, 1.25), (2160, 1440, 1.5), (910, 990, 1.)] {
            s.resize(w, h, dpi);
            s.shot(&format!("{lang}-about-{w}"));
        }
        s.close();
    }
}
