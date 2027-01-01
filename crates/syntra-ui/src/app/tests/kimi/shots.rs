use super::*;
use syntra_gfx::shell::{Application, Waker};
use syntra_windows::Offscreen;

struct Scene(App);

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
        gfx.supports_transparency = true;
        self.0.frame(gfx, info)
    }
}

fn shot(name: &str, size: (u32, u32), scale: f32, build: impl Fn() -> App) {
    let Some(dir) = std::env::var_os("SYNTRA_SHOTS").map(std::path::PathBuf::from) else { return };
    std::fs::create_dir_all(&dir).unwrap();
    for (suffix, theme) in [("dark", ThemeChoice::Dark), ("light", ThemeChoice::Light)] {
        let (w, h) = ((size.0 as f32 * scale) as u32, (size.1 as f32 * scale) as u32);
        let mut screen = Offscreen::new(w, h, scale, false).unwrap();
        let mut scene = Scene(build());
        scene.0.settings.theme = theme;
        scene.0.settings.sidebar_open = size.0 > 900;
        let frame = screen.shot(&mut scene).unwrap();
        let mut encoder = png::Encoder::new(std::fs::File::create(dir.join(format!("{name}-{suffix}.png"))).unwrap(), w, h);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.write_header().unwrap().write_image_data(&frame.rgba).unwrap();
    }
}

fn reading(app: &mut App, id: SessionId) {
    talk(app, id, |_| {
        vec![
            AgentEvent::UserMessage { key: "one".into(), text: "Check what is left before the release.".into(), steering: false },
            AgentEvent::TurnStarted { turn: "turn-1".into(), origin: TurnOrigin::Unknown },
            AgentEvent::TextFinished { key: "first".into(), text: "The build and the tests pass. The changelog still needs an entry.".into() },
            AgentEvent::TurnEnded { turn: "turn-1".into(), outcome: TurnOutcome::Completed },
        ]
    });
}

fn account(a: &mut App) {
    setup(a, ready_setup());
    a.take_effects();
    a.update(Update::ProviderAccess { provider: KIMI, target: Target::Local, access: Some(ProviderAccess { subscription: true, others: vec!["example".into()], overrides: vec!["KIMI_BASE_URL".into()] }) });
    apply_all(a);
}

fn menu(a: &mut App, id: SessionId, selector: Selector, width: f32) {
    let panel = Panel::Select(id, selector);
    frame(a, width);
    let anchor = a.surface.hits.iter().find(|hit| a.surface.actions[hit.action].1 == Action::Open(panel.clone())).map_or(Rect::new(300., 680., 120., 26.), |hit| hit.area);
    a.show(panel, anchor);
}

#[test]
#[ignore = "Windows screenshots"]
fn kimi_gallery() {
    for (tag, language) in [("en", Language::English), ("ru", Language::Russian)] {
        let waiting = || {
            let mut a = app(0, language);
            setup(&mut a, signed_out());
            page(&mut a);
            let request = login(&mut a);
            a.update(Update::SignInCode { request, url: "https://example.com/device".into(), code: "ABCD-EFGH".into() });
            apply_all(&mut a);
            a
        };
        shot(&format!("sign-in-code-{tag}"), (1180, 820), 1., waiting);
        shot(&format!("sign-in-start-{tag}"), (1180, 820), 1., || {
            let mut a = app(0, language);
            setup(&mut a, signed_out());
            page(&mut a);
            a
        });
        shot(&format!("sign-in-code-narrow-{tag}"), (420, 760), 1.25, waiting);
        shot(&format!("settings-{tag}"), (1180, 980), 1., || {
            let mut a = app(0, language);
            account(&mut a);
            page(&mut a);
            a
        });
        shot(&format!("sign-out-{tag}"), (1180, 720), 1., || {
            let mut a = app(0, language);
            account(&mut a);
            page(&mut a);
            a.setting(Setting::Return);
            a.setting(Setting::Inspect(KIMI));
            let action = rows(&a).iter().find(|row| matches!(row.action, Action::SignOut(_, false, false))).unwrap().action.clone();
            a.run(action, Rect::default(), &mut Window::default());
            a
        });
        shot(&format!("install-{tag}"), (1180, 900), 1., || {
            let mut a = app(0, language);
            setup(&mut a, ProviderSetup::Missing { searched: "kimi".into(), tools: None });
            page(&mut a);
            installers(&mut a);
            a
        });
        for (name, selector) in [("model", Selector::Model), ("effort", Selector::Effort), ("mode", Selector::Permission)] {
            shot(&format!("menu-{name}-{tag}"), (1180, 820), 1., || {
                let (mut a, id) = chat(language);
                account(&mut a);
                reading(&mut a, id);
                menu(&mut a, id, selector, 1180.);
                a
            });
        }
        shot(&format!("limits-{tag}"), (1180, 820), 1., || {
            let (mut a, id) = chat(language);
            account(&mut a);
            reading(&mut a, id);
            a.show(Panel::Quota, Rect::new(900., 780., 120., 26.));
            a
        });
        let planned = |width: f32, popup: bool| {
            let (mut a, id) = chat(language);
            account(&mut a);
            talk(&mut a, id, |connection| {
                vec![AgentEvent::UserMessage { key: "one".into(), text: "Plan the release.".into(), steering: false }, AgentEvent::TurnStarted { turn: "turn-1".into(), origin: TurnOrigin::Unknown }, AgentEvent::ApprovalRequested(plan(connection))]
            });
            if popup {
                let request = a.chats[&id].status.approvals[0].request.id;
                frame(&mut a, width);
                a.show(Panel::Approval(id, request), Rect::new(300., 400., 100., 26.));
            }
            a
        };
        shot(&format!("plan-{tag}"), (1180, 900), 1., || planned(1180., false));
        shot(&format!("plan-popup-{tag}"), (1180, 900), 1., || planned(1180., true));
        shot(&format!("plan-narrow-{tag}"), (420, 900), 1.5, || planned(420., false));
        shot(&format!("command-{tag}"), (1180, 720), 1., || {
            let (mut a, id) = chat(language);
            account(&mut a);
            talk(&mut a, id, |connection| {
                let request = ApprovalRequest {
                    subject: ApprovalSubject::Command { command: "cargo test --workspace".into(), cwd: None, kind: CommandRequest::Run, extra: vec![] },
                    options: vec![option("approve", ApprovalChoice::AllowOnce, "Approve once"), option("approve_session", ApprovalChoice::AllowSession, "Approve for this session"), option("reject", ApprovalChoice::Deny, "Reject")],
                    ..plan(connection)
                };
                vec![AgentEvent::TurnStarted { turn: "turn-1".into(), origin: TurnOrigin::Unknown }, AgentEvent::ApprovalRequested(request)]
            });
            a
        });
        shot(&format!("questions-{tag}"), (1180, 900), 1., || {
            let (mut a, id) = chat(language);
            account(&mut a);
            talk(&mut a, id, |connection| {
                let choice = |label: &str, description: &str| QuestionChoice { label: label.into(), description: description.into() };
                let question = |id: &str, text: &str, multiple, free_text, optional| Question {
                    id: id.into(),
                    header: "Release".into(),
                    text: text.into(),
                    choices: vec![choice("Patch", "Fixes only"), choice("Minor", "New features")],
                    multiple,
                    free_text,
                    secret: false,
                    optional,
                };
                let request = ApprovalRequest {
                    subject: ApprovalSubject::Questions(vec![question("q1", "Which version is next?", false, true, false), question("q2", "Which notes should be included?", true, true, true)]),
                    options: vec![ApprovalOption { id: "answer".into(), kind: ApprovalChoice::Answer, detail: None }, ApprovalOption { id: "skip".into(), kind: ApprovalChoice::Deny, detail: None }],
                    ..plan(connection)
                };
                vec![AgentEvent::TurnStarted { turn: "turn-1".into(), origin: TurnOrigin::Unknown }, AgentEvent::ApprovalRequested(request)]
            });
            a
        });
        let foreign = || {
            let (mut a, id) = chat(language);
            a.chats.get_mut(&id).unwrap().meta.settings.model = Some("example/large".into());
            account(&mut a);
            reading(&mut a, id);
            a
        };
        shot(&format!("other-provider-{tag}"), (1180, 620), 1., foreign);
        shot(&format!("narrow-{tag}"), (420, 700), 2., foreign);
        shot(&format!("commands-{tag}"), (1180, 720), 1., || {
            let (mut a, id) = chat(language);
            account(&mut a);
            reading(&mut a, id);
            let connection = a.chats[&id].status.connection.unwrap();
            let help = vec![help("undo", "Remove the last turn", "[count]"), help("skill:release.notes", "Draft release notes from merged changes", ""), help("compact", "Shorten the context", "[focus]"), help("mcp", "List MCP servers", "")];
            a.update(Update::ProviderCommands { session: id, connection, revision: 1, names: help.iter().map(|h| h.name.clone()).collect(), help });
            apply_all(&mut a);
            a.focus_field(Field::Composer(id));
            a.event(Event::Text("/".into()), &mut Window::default());
            a
        });
        for (name, width) in [("imported", 1180), ("imported-narrow", 420)] {
            shot(&format!("{name}-{tag}"), (width, 620), 1., || {
                let (mut a, id) = imported(language);
                account(&mut a);
                a.chats.get_mut(&id).unwrap().meta.title = "Release notes".into();
                a
            });
        }
        shot(&format!("continue-original-{tag}"), (1180, 620), 1., || {
            let (mut a, id) = imported(language);
            account(&mut a);
            a.show(Panel::ContinueOriginal(id), Rect::default());
            a
        });
        shot(&format!("import-{tag}"), (1180, 720), 1., || {
            let mut a = app(0, language);
            history(&mut a);
            a
        });
    }
}
