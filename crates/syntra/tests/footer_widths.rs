#![cfg(windows)]
#![allow(clippy::unwrap_used)]

mod stage;

use std::{env, fs::File, path::Path, sync::Arc};
use syntra_core::{
    command::{PermissionMode, ProviderSettings},
    event::*,
    ids::*,
    layout::{Destination, Layout, Side},
    records::*,
    session::SessionState,
    target::{Target, TargetPath},
};
use syntra_gfx::{
    a11y::{Role, Tree},
    input::{Event, HitArea, Mods, MouseButton},
    shell::{Application, FrameInfo, FrameOutcome, Waker, WindowCx},
    text::{Gfx, TextBackend},
};
use syntra_ui::{
    App,
    effect::{Snapshot, StoredSession, Update},
    model::ProviderSetup,
};
use syntra_windows::Offscreen;

struct Scene(App, f32);

impl Application for Scene {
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
    fn frame<B: TextBackend>(&mut self, gfx: &mut Gfx<B>, info: FrameInfo) -> FrameOutcome {
        self.0.frame(gfx, FrameInfo { width: (self.1 * info.scale).round(), ..info })
    }
}

fn fixture(language: Language, theme: ThemeChoice, split: bool) -> Scene {
    let mut layout = Layout::new();
    let mut tab = layout.open_tab(layout.focused(), 0).unwrap();
    if split {
        for _ in 0..2 {
            tab = layout.open_at(Destination::Edge { pane: layout.focused(), side: Side::Right }).unwrap();
        }
    }
    let session = SessionId::fresh();
    layout.set_session(tab, Some(session)).unwrap();
    let settings = Settings { sidebar_open: false, language, theme, ..Default::default() };
    let target = Target::wsl("guid", "Ubuntu-24.04", "dev");
    let root = TargetPath { target: target.clone(), path: "/home/dev/Syntra".into() };
    let project = ProjectId::fresh();
    let workspace = WorkspaceId::fresh();
    let provider = ProviderKind::Codex;
    let mut snapshot = Snapshot { settings, layout: Some(layout), targets: vec![target.clone()], ..Default::default() };
    snapshot.projects.push(Project { id: project, name: "Syntra".into(), workspaces: vec![Workspace { id: workspace, root: root.clone() }], icon_revision: 0, has_icon: false, collapsed: false, archived: false, order: 0 });
    let meta = SessionMeta {
        history: Default::default(),
        id: session,
        project,
        workspace,
        root,
        facts: None,
        provider,
        external_id: Some("example".into()),
        title: "Syntra".into(),
        titled_by_user: true,
        settings: ProviderSettings { model: Some("astra".into()), effort: Some("xhigh".into()), fast: true, permissions: PermissionMode::Full, ..Default::default() },
        pinned: false,
        archived: false,
        created_ms: 0,
        active_ms: 0,
    };
    let connection = ConnectionId::fresh();
    let mut state = SessionState::new(session, Default::default());
    state.connecting(connection);
    let mut emit = |event| assert!(state.apply(SessionEvent { session, connection, at_ms: 1000, scope: Scope::Foreground, event }));
    emit(AgentEvent::Ready(SessionReady { external_id: "example".into(), cwd: meta.root.path.to_string(), settings: meta.settings.clone(), executable: None, provider_version: None, capabilities: Capabilities::default() }));
    emit(AgentEvent::UserMessage { key: "request".into(), text: "Syntra".into(), steering: false });
    emit(AgentEvent::TurnStarted { turn: "turn".into(), origin: TurnOrigin::User { message: "request".into() } });
    emit(AgentEvent::Context(ContextUsage { used_tokens: 12345, window_tokens: Some(100000) }));
    for i in 0..12 {
        emit(AgentEvent::WorkerUpserted(Worker {
            id: NativeId::unique(),
            run: 1,
            kind: WorkerKind::Agent,
            parent: None,
            operation: None,
            title: format!("Agent {i}"),
            role: None,
            status: WorkerStatus::Running,
            started_ms: None,
            ended_ms: None,
            summary: None,
            output_path: None,
            can_stop: false,
            can_message: false,
        }));
    }
    snapshot.sessions.push(StoredSession { meta, revision: 0, blocks: 0, workers: Default::default(), draft: Default::default(), view: Default::default() });
    let model =
        ModelInfo { aliases: vec![], unavailable: false, id: "astra".into(), label: "GPT-6.3 Astra".into(), description: String::new(), efforts: ["high", "xhigh"].map(String::from).to_vec(), default_effort: Some("high".into()), supports_fast: true, is_default: true };
    let mut scene = Scene(App::new(false), 800.);
    scene.0.update(Update::Loaded(Box::new(snapshot)));
    scene.0.update(Update::Setup { login: None, provider, target, setup: ProviderSetup::Ready { executable: "demo".into(), version: None, models: vec![model], capabilities: Capabilities::default() } });
    scene.0.update(Update::Session(state.take_batch().unwrap()));
    scene
}

#[test]
#[ignore = "Windows D3D11 context in the rightmost pane"]
fn context_panel() {
    for dpi in [100, 125, 150, 200] {
        let scale = dpi as f32 / 100.;
        let (width, height) = (1440 * dpi / 100, 760 * dpi / 100);
        let mut screen = Offscreen::new(width, height, scale, false).unwrap();
        for (language, theme, lang) in [(Language::Russian, ThemeChoice::Dark, "ru"), (Language::English, ThemeChoice::Light, "en")] {
            let mut scene = fixture(language, theme, true);
            scene.1 = 1440.;
            screen.shot(&mut scene).unwrap();
            let tree = scene.accessibility().unwrap();
            let anchor = tree.nodes.iter().find(|n| n.role == Role::Button && (n.name.contains("87,7%") || n.name.contains("87.7%"))).unwrap().bounds;
            let (x, y) = stage::center(anchor);
            let mut desk = stage::Desk::default();
            scene.event(Event::MouseDown { x, y, button: MouseButton::Left, clicks: 1, mods: Mods::NONE }, &mut desk);
            scene.event(Event::MouseUp { x, y, button: MouseButton::Left, mods: Mods::NONE }, &mut desk);
            let image = screen.shot(&mut scene).unwrap();
            if let Some(dir) = env::var_os("SYNTRA_SHOTS") {
                let path = Path::new(&dir).join(format!("context-{lang}-{dpi}.png"));
                stage::png(File::create(path).unwrap(), width, height, &image.rgba);
            }
            let tree = scene.accessibility().unwrap();
            let panel = tree.nodes.iter().find(|n| n.role == Role::Menu).unwrap().bounds;
            assert!(panel.x >= 960. * scale && panel.w <= 320. * scale);
            assert!((anchor.y - panel.bottom() - 6. * scale).abs() <= 1.);
        }
    }
}

#[test]
#[ignore = "Windows D3D11 composer at eight widths and five scales"]
fn footer_widths() {
    let widths = [800., 600., 450., 400., 350., 300., 250., 225., 225.];
    for dpi in [100, 125, 150, 175, 200] {
        let scale = dpi as f32 / 100.;
        let stride = 800 * dpi / 100;
        let height = 480 * dpi / 100;
        let strip = 100 * dpi / 100;
        let mut screen = Offscreen::new(stride, height, scale, false).unwrap();
        for (language, theme, lang) in [(Language::Russian, ThemeChoice::Dark, "ru"), (Language::English, ThemeChoice::Light, "en")] {
            let mut scene = fixture(language, theme, false);
            let mut pixels = vec![];
            let mut previous = None;
            let mut baseline = None;
            for width in widths {
                scene.1 = width;
                let image = screen.shot(&mut scene).unwrap();
                let tree = scene.accessibility().unwrap();
                let field = tree.nodes.iter().find(|n| n.role == Role::Edit).unwrap().bounds;
                let controls = tree.nodes.iter().filter(|n| n.role == Role::Button && n.bounds.y >= field.bottom()).collect::<Vec<_>>();
                assert!(controls.iter().any(|n| n.name.contains("GPT-6.3 Astra") && n.name.contains("Fast")), "{width} {dpi} {lang} {field:?}");
                assert!(controls.iter().any(|n| n.name.starts_with("12 ")));
                assert!(controls.iter().any(|n| n.name.contains("Full access") || n.name.contains("Полный доступ")));
                let mut x = field.x;
                let mut zones = vec![];
                for n in controls {
                    let r = n.bounds;
                    assert!(r.x >= x - 0.01 && r.right() <= field.right() + 0.01 && r.w >= 24. * scale && r.bottom() <= height as f32, "{width} {dpi} {field:?} {r:?}");
                    assert_eq!((r.y, r.h), *baseline.get_or_insert((r.y, r.h)));
                    x = r.right();
                    zones.push(r);
                }
                if let Some(prior) = previous.take() {
                    assert_eq!(zones, prior);
                    continue;
                }
                if width == 225. {
                    previous = Some(zones);
                }
                if env::var_os("SYNTRA_SHOTS").is_some() {
                    let start = (field.y as u32).min(height - strip);
                    pixels.extend_from_slice(&image.rgba[(start * stride * 4) as usize..((start + strip) * stride * 4) as usize]);
                }
            }
            if let Some(dir) = env::var_os("SYNTRA_SHOTS") {
                let path = Path::new(&dir).join(format!("footer-{lang}-{dpi}.png"));
                stage::png(File::create(path).unwrap(), stride, strip * (widths.len() - 1) as u32, &pixels);
            }
        }
    }
}
