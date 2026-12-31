#![allow(clippy::unwrap_used)]
use super::*;
use crate::theme::Palette;
use syntra_core::records::UnreadResult;
use syntra_core::session::{PendingApproval, Turn};
use syntra_gfx::testing::TestText;

fn test_ui(gfx: &mut Gfx<TestText>, palette: Palette) -> Ui<'_, TestText> {
    Ui { reading_width: 760., activity_detail: Default::default(), gfx, palette, scale: 1., text_scale: 1., now: Instant::now(), now_ms: 0, pointer: None, russian: false, animate: false, next_frame: None }
}

fn with_status(label: L) -> App {
    let mut app = App::new(false);
    let id = app.current().unwrap();
    let chat = app.chats.get_mut(&id).unwrap();
    match label {
        L::NeedsReply | L::NeedsPermission => {
            let subject = if label == L::NeedsReply { ApprovalSubject::Questions(Vec::new()) } else { ApprovalSubject::Command { command: "test".into(), cwd: None, kind: CommandRequest::Run, extra: Vec::new() } };
            let request = ApprovalRequest { id: ApprovalId { connection: ConnectionId(1), serial: 1 }, operation: None, blocking: true, subject, reason: None, options: Vec::new() };
            chat.status.approvals.push(PendingApproval { request, block: BlockId(1), worker: None, answered: false, failures: 0 });
        }
        L::Running => chat.status.turn = Some(Turn { id: "run".into(), origin: TurnOrigin::Unknown, started_ms: 10, interrupting: false }),
        L::ChatFailed => chat.notice = attention::Notice::restore(Some(UnreadResult::Failed)),
        L::ChatFinished => chat.notice = attention::Notice::restore(Some(UnreadResult::Completed)),
        _ => unreachable!(),
    }
    assert_eq!(chat_label(chat), Some(label));
    app
}

#[test]
fn rendered_tabs_have_distinct_status_shapes_without_color() {
    let mut shapes = Vec::new();
    for label in [L::NeedsReply, L::NeedsPermission, L::ChatFailed, L::Running, L::ChatFinished] {
        let mut app = with_status(label);
        let mut gfx = Gfx::new(TestText, 512);
        let palette = Palette { amber: DARK.green, red: DARK.green, blue: DARK.green, ..DARK };
        let mut ui = test_ui(&mut gfx, palette);
        app.tabs(&mut ui, app.layout.focused(), Rect::new(0., 0., 640., 400.));
        let shape: Vec<_> = gfx.dl.instances.into_iter().filter(|i| i.color == DARK.green.0).collect();
        assert!(!shape.is_empty() && !shapes.contains(&shape), "{label:?}");
        shapes.push(shape);
    }
}

#[test]
fn tab_status_shapes_differ_without_color() {
    let mut gfx = Gfx::new(TestText, 512);
    let mut ui = test_ui(&mut gfx, DARK);
    let mut shapes = Vec::new();
    for label in [L::NeedsReply, L::NeedsPermission, L::ChatFailed, L::Running, L::ChatFinished] {
        ui.gfx.dl.instances.clear();
        tab_mark(&mut ui, Some(label), DARK.text, 10., 10.);
        let shape = &ui.gfx.dl.instances;
        assert!(!shape.is_empty() && !shapes.contains(shape), "{label:?}");
        shapes.push(shape.clone());
    }
}

fn contrast(background: Color, text: Color) -> f32 {
    let luminance = |c: Color| {
        let [r, g, b, _] = c.to_f32().map(|x| if x <= 0.04045 { x / 12.92 } else { ((x + 0.055) / 1.055).powf(2.4) });
        0.05 + 0.2126 * r + 0.7152 * g + 0.0722 * b
    };
    luminance(background) / luminance(text)
}

#[test]
fn working_operation_text_meets_aa_on_light_card_backgrounds() {
    for label in [L::NeedsReply, L::NeedsPermission, L::ChatFailed] {
        let app = with_status(label);
        let mut gfx = Gfx::new(TestText, 512);
        let mut ui = test_ui(&mut gfx, LIGHT);
        ui.russian = true;
        let now = ui.now;
        navigation::Card::default().draw(&mut ui, &app.chats[&app.current().unwrap()], Rect::new(0., 0., 250., 20.), now);
        let glyphs: Vec<_> = gfx.dl.instances.iter().filter(|i| i.kind == syntra_gfx::render::kind::GLYPH).collect();
        assert!(!glyphs.is_empty());
        for background in [LIGHT.sidebar, LIGHT.hover, LIGHT.selected, LIGHT.pressed] {
            for glyph in &glyphs {
                let ratio = contrast(background, Color(glyph.color));
                assert!(ratio >= 4.5, "{label:?} on {background:?} = {ratio}");
            }
        }
    }
}

#[test]
fn light_status_and_warning_text_meets_aa() {
    let p = LIGHT;
    for background in [p.sidebar, p.selected, p.pressed, p.window, p.hover] {
        for color in [p.secondary, p.amber, p.green, p.blue, p.red, p.accent] {
            for alpha in [0., 32., 58.] {
                if alpha == 58. && color != p.amber && color != p.red {
                    continue;
                }
                let fill = navigation::mix(background, color, alpha / 255.);
                let ratio = contrast(fill, tinted_text(p, color));
                assert!(ratio >= 4.5, "{color:?} on {fill:?} = {ratio}");
            }
        }
    }
}
