#![allow(clippy::unwrap_used, clippy::panic)]
mod stage;
use syntra_ui::{
    App,
    effect::{Effect, PhoneRequest, PhoneStatus, Snapshot, Update},
};
use syntra_gfx::{
    a11y::Tree,
    input::{Event, HitArea, Key, Mods},
    shell::{Application, FrameInfo, FrameOutcome, Waker, WindowCx},
    text::{Gfx, TextBackend},
};
use std::{
    sync::Arc,
    time::{Instant, Duration},
    net::Ipv4Addr,
};
#[cfg(windows)]
use syntra_windows::Offscreen;
#[cfg(target_os = "linux")]
use syntra_linux::Offscreen;

struct Window(App, Instant);
impl Application for Window {
    fn start(&mut self, _: Arc<dyn Waker>, _: &mut dyn WindowCx) {}
    fn stop(&mut self) {}
    fn event(&mut self, event: Event, cx: &mut dyn WindowCx) {
        self.0.event(event, cx)
    }
    fn hit_area(&self, x: f32, y: f32) -> HitArea {
        self.0.hit_area(x, y)
    }
    fn accessibility(&mut self) -> Option<Tree> {
        self.0.accessibility()
    }
    fn frame<B: TextBackend>(&mut self, g: &mut Gfx<B>, info: FrameInfo) -> FrameOutcome {
        self.1 += Duration::from_millis(300);
        self.0.frame(g, FrameInfo { now: self.1, ..info })
    }
}

fn press(screen: &mut Offscreen, app: &mut Window, label: &str) {
    screen.prepare(app);
    let tree = app.accessibility().unwrap();
    let node = tree.nodes.iter().find(|n| n.name.starts_with(label)).unwrap_or_else(|| panic!("{}\n{}", label, stage::describe(&tree)));
    app.event(Event::A11yInvoke(node.id), &mut stage::Desk::default());
    screen.prepare(app);
}

#[test]
fn phone_requires_explicit_actions_and_invalidates_old_confirmation() {
    for (width, height, ru) in [(820, 620, false), (440, 450, true)] {
        #[cfg(windows)]
        let mut screen = Offscreen::new(width, height, 1., false).unwrap();
        #[cfg(target_os = "linux")]
        let mut screen = Offscreen::new(width, height, 1.).unwrap();
        let mut app = Window(App::new(ru), Instant::now());
        let mut snapshot = Snapshot::default();
        snapshot.settings.language = if ru { syntra_ui::model::Language::Russian } else { syntra_ui::model::Language::English };
        app.0.update(Update::Loaded(Box::new(snapshot)));
        screen.prepare(&mut app);
        app.event(Event::Key { key: Key::Char('k'), mods: Mods::CTRL, pressed: true, repeat: false }, &mut stage::Desk::default());
        let settings = if ru { "Настройки" } else { "Settings" };
        app.event(Event::Text(settings.into()), &mut stage::Desk::default());
        screen.prepare(&mut app);
        app.event(Event::Key { key: Key::Enter, mods: Mods::NONE, pressed: true, repeat: false }, &mut stage::Desk::default());
        screen.prepare(&mut app);
        app.event(Event::Text(if ru { "Сводка".into() } else { "Phone".into() }), &mut stage::Desk::default());
        press(&mut screen, &mut app, if ru { "Сводка на телефоне" } else { "Phone summary" });
        assert!(!app.0.take_effects().iter().any(|e| matches!(e, Effect::Phone(_))));
        press(&mut screen, &mut app, if ru { "Выбрать локальную сеть" } else { "Choose a private network" });
        assert!(app.0.take_effects().contains(&Effect::Phone(PhoneRequest::Networks)));
        let ip = Ipv4Addr::new(192, 168, 4, 42);
        app.0.update(Update::Phone(PhoneStatus::Networks(vec![ip])));
        press(&mut screen, &mut app, if ru { "Начать сопряжение" } else { "Start pairing" });
        assert!(app.0.take_effects().contains(&Effect::Phone(PhoneRequest::Listen(ip))));
        let payload = format!("syntra://pair/{ip}:49152/{}", "a1bcDEfg-9".repeat(50));
        let code = qrcode::QrCode::new(payload).unwrap();
        app.0.update(Update::Phone(PhoneStatus::Pairing { address: std::net::SocketAddrV4::new(ip, 49152), width: code.width(), modules: code.into_colors().into_iter().map(|c| c == qrcode::Color::Dark).collect::<Vec<_>>().into() }));
        screen.prepare(&mut app);
        if let Some(dir) = std::env::var_os("SYNTRA_SHOTS") {
            let dir = std::path::Path::new(&dir);
            std::fs::create_dir_all(dir).unwrap();
            let shot = screen.shot(&mut app).unwrap();
            #[cfg(windows)]
            let pixels = shot.rgba;
            #[cfg(target_os = "linux")]
            let pixels = shot.pixels;
            stage::png(std::fs::File::create(dir.join(format!("phone-{width}.png"))).unwrap(), width, height, &pixels);
        }
        let title = if ru { "Разрешить просмотр" } else { "Allow status only" };
        app.0.update(Update::Phone(PhoneStatus::Verify { peer: ip, code: 12345678, request: 4 }));
        screen.prepare(&mut app);
        let id = app.accessibility().unwrap().nodes.iter().find(|n| n.name.starts_with(title)).unwrap().id;
        app.0.update(Update::Phone(PhoneStatus::Verify { peer: ip, code: 77777777, request: 8 }));
        screen.prepare(&mut app);
        app.event(Event::A11yInvoke(id), &mut stage::Desk::default());
        assert!(!app.0.take_effects().iter().any(|e| matches!(e, Effect::Phone(_))));
        press(&mut screen, &mut app, title);
        assert!(app.0.take_effects().contains(&Effect::Phone(PhoneRequest::Confirm(8))));
        app.0.update(Update::Phone(PhoneStatus::Linked(ip)));
        press(&mut screen, &mut app, if ru { "Отозвать доступ" } else { "Revoke access" });
        assert!(app.0.take_effects().contains(&Effect::Phone(PhoneRequest::Revoke)));
    }
}
