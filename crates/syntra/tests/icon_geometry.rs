#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;
use stage::*;
use syntra_gfx::a11y::Role;
use syntra_gfx::input::Event;
use std::io::Write;

fn record(s: &mut Stage, name: &str) {
    s.settle();
    s.shot(name);
    if let Some(dir) = std::env::var_os("SYNTRA_SHOTS") {
        let path = std::path::PathBuf::from(dir).join(format!("{name}.tsv"));
        let mut file = std::fs::File::create(path).unwrap();
        for n in s.tree().nodes {
            let b = n.bounds;
            if matches!(n.role, Role::Button | Role::Tab | Role::TreeItem | Role::Pane | Role::Edit) {
                writeln!(file, "{:?}\t{}\t{}\t{}\t{}\t{}", n.role, n.name.replace(['\t', '\n', '\r'], " "), b.x, b.y, b.w, b.h).unwrap();
            }
        }
    }
}

#[test]
#[ignore = "native four-scale geometry reference"]
fn icon_guides() {
    for (ru, lang) in [(false, "en"), (true, "ru")] {
        let shop = Workshop::new();
        let mut s = shop.start(ru, 1920, 1080, 1.);
        s.event(Event::ReducedMotion(true));
        s.say(0, "text project alignment · Текст чата");
        s.wait_text("project alignment");
        for dpi in [100, 125, 150, 200] {
            let scale = dpi as f32 / 100.;
            s.resize(840 * dpi / 100, 700 * dpi / 100, scale);
            let pr = s.node(Role::TreeItem, "Orchard");
            s.move_to(center(pr.bounds));
            record(&mut s, &format!("narrow-{lang}-{dpi}"));
            s.hit(pr.bounds);
            record(&mut s, &format!("collapsed-{lang}-{dpi}"));
            s.hit(pr.bounds);
        }
        s.resize(1920, 1080, 1.);
        s.ctrl('d');
        s.ctrl('d');
        s.say(1, "text Проверка длинной строки вкладки в узкой панели · a long title");
        s.say(2, "text final pane");
        s.wait_text("final pane");
        for dpi in [100, 125, 150, 200] {
            s.resize(1920, 1080, dpi as f32 / 100.);
            let pr = s.node(Role::TreeItem, "Orchard");
            s.move_to(center(pr.bounds));
            record(&mut s, &format!("three-{lang}-{dpi}"));
            let close = s.node(Role::Button, if ru { "Закрыть вкладку" } else { "Close tab" });
            s.move_to(center(close.bounds));
            record(&mut s, &format!("hover-{lang}-{dpi}"));
        }
        s.close();
    }
}
