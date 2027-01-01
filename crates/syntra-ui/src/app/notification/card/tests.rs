#![allow(clippy::unwrap_used)]

use super::*;
use syntra_gfx::{render::kind, testing::TestText};

fn test_ui(gfx: &mut Gfx<TestText>, scale: f32) -> Ui<'_, TestText> {
    Ui { reading_width: 760., activity_detail: Default::default(), gfx, palette: DARK, scale, text_scale: 1., now: Instant::now(), now_ms: 0, pointer: None, russian: true, animate: false, next_frame: None }
}

fn example() -> Card {
    let source = Source::Sample("Product".into());
    let mut card = Card::message(source, Level::Info, "Доступно обновление инструментов разработки".into(), Instant::now());
    card.category = Category::Update;
    card.icon = Icon::Update;
    card.metadata = Some(Metadata { current: Some("0.177.4".into()), latest: Some("0.180.0-rc.123".into()), environment: Some("Ubuntu-Testing-Environment".into()) });
    card.actions = vec![
        Button::new("Что нового", Action::CloseNotification(Id::Message(1)), Tone::Link),
        Button::new("Позже", Action::CloseNotification(Id::Message(2)), Tone::Quiet),
        Button::new("Обновить и перезапустить", Action::CloseNotification(Id::Message(3)), Tone::Primary),
    ];
    card
}

#[test]
fn scaled_actions_and_metadata_wrap_without_lost_glyphs_or_overlapping_targets() {
    let theme = NotificationTheme::default();
    let card = example();
    for scale in [1., 1.25, 1.5, 2.] {
        for width in [226., 276., 340., 420.] {
            let mut gfx = Gfx::new(TestText, 1024);
            let mut ui = test_ui(&mut gfx, scale);
            let mut sf = Surface::default();
            let layout = measure(&mut ui, &card, width * scale, &theme);
            let r = Rect::new(0., 0., width * scale, layout.height);
            let state = State { group: 42, focused: None, pressed: None, interactive: true };
            draw(&mut ui, &mut sf, &card, r, &theme, state, &layout);
            let controls = sf.tree.nodes.iter().filter(|n| n.role == Role::Button).collect::<Vec<_>>();
            assert_eq!(controls.len(), 4);
            for (index, node) in controls.iter().enumerate() {
                let b = node.bounds;
                assert!(b.x >= 0. && b.y >= 0. && b.right() <= r.right() && b.bottom() <= r.bottom());
                assert!(controls[..index].iter().all(|other| {
                    let common = overlap(b, other.bounds);
                    common.w == 0. || common.h == 0.
                }));
            }
            assert_eq!(layout.badges.len(), 3);
            let labels = sf.tree.nodes.iter().filter(|n| matches!(n.role, Role::Alert | Role::Text)).map(|n| n.name.as_str()).chain(card.actions.iter().map(|b| b.label.as_str()));
            let expected = labels.flat_map(str::chars).filter(|c| !c.is_whitespace()).count();
            let rendered = ui.gfx.dl.instances.iter().filter(|i| i.kind == kind::GLYPH).count();
            assert_eq!(rendered, expected, "{width} @ {scale}");
        }
    }
}

#[test]
fn pressed_focus_and_disabled_controls_share_the_same_geometry() {
    let theme = NotificationTheme::default();
    let mut card = example();
    let mut gfx = Gfx::new(TestText, 512);
    let mut ui = test_ui(&mut gfx, 1.);
    let layout = measure(&mut ui, &card, theme.width, &theme);
    let r = Rect::new(0., 0., theme.width, layout.height);
    let primary = layout.controls.last().unwrap().area;
    let pointer = (primary.x + primary.w / 2., primary.y + primary.h / 2.);
    ui.pointer = Some(pointer);
    for enabled in [true, false] {
        let button = card.actions.last_mut().unwrap();
        button.enabled = enabled;
        let action = button.action.clone();
        let state = State { group: 42, focused: Some(&action), pressed: Some(&action), interactive: true };
        let mut sf = Surface::default();
        ui.gfx.dl.instances.clear();
        draw(&mut ui, &mut sf, &card, r, &theme, state, &layout);
        let hit = sf.at(pointer.0, pointer.1).unwrap();
        assert_eq!(hit.1, primary);
        assert_eq!(hit.0, if enabled { action } else { Action::Disabled });
        for color in [DARK.notification().pressed, DARK.focus] {
            assert_eq!(ui.gfx.dl.instances.iter().any(|i| i.color == color.0), enabled);
        }
    }
}

#[test]
fn live_text_changes_only_for_stages_and_never_repeats_clipboard_feedback() {
    let theme = NotificationTheme::default();
    let mut gfx = Gfx::new(TestText, 512);
    let mut ui = test_ui(&mut gfx, 1.);
    let mut card = example();
    let mut announce = |card: &Card| {
        let mut sf = Surface::default();
        let layout = measure(&mut ui, card, theme.width, &theme);
        let state = State { group: 42, focused: None, pressed: None, interactive: true };
        draw(&mut ui, &mut sf, card, Rect::new(0., 0., theme.width, layout.height), &theme, state, &layout);
        sf.tree.nodes.into_iter().find(|n| n.role == Role::Alert).map(|n| (n.name, n.value))
    };
    for tick in [0.2, 0.6] {
        card.progress = Some(Progress::Fraction(tick));
        card.body = Some(format!("{}%", tick * 100.));
        assert_eq!(announce(&card), Some((card.title.clone(), None)));
    }
    card.progress = Some(Progress::Indeterminate);
    card.body = Some("Verifying…".into());
    assert_eq!(announce(&card), Some((card.title.clone(), card.body.clone())));
    card.dismiss = Dismiss::Locked;
    assert_eq!(announce(&card), Some((card.title.clone(), None)));
    card.id = Id::Copy(1);
    assert!(announce(&card).is_none());
}

#[test]
fn reduced_motion_keeps_indeterminate_progress_still() {
    let mut gfx = Gfx::new(TestText, 512);
    let mut ui = test_ui(&mut gfx, 1.);
    let theme = NotificationTheme::default();
    let track = Rect::new(0., 0., 300., theme.progress_height);
    for animate in [false, true] {
        ui.animate = animate;
        let mut fill = |time| {
            ui.now_ms = time;
            ui.gfx.dl.instances.clear();
            progress_bar(&mut ui, &theme, track, &Progress::Indeterminate);
            ui.gfx.dl.instances.last().unwrap().rect
        };
        let start = fill(0);
        let later = fill(500);
        assert_eq!(start != later, animate);
        assert_eq!(ui.next_frame.is_some(), animate);
    }
}
