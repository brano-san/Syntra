use super::*;
use super::super::navigator::Command;
use syntra_core::transcript::{BlockKind, Patch};

fn prompt(i: u32, text: &str) -> Arc<Block> {
    block(i, Body::User { key: NativeId::unique(), text: text.into(), attachments: vec![], steering: false, delivery: Delivery::Accepted })
}

fn press(t: &mut Test, key: Key, alt: bool) {
    let mods = Mods { alt, ..Mods::NONE };
    assert!(t.event(Event::Key { key, mods, pressed: true, repeat: false }).handled);
}

fn hover(t: &mut Test, x: f32, y: f32) {
    t.event(Event::MouseMove { x, y, mods: Mods::NONE });
    t.gfx.begin(DARK.background);
    let mut ui = Ui { gfx: &mut t.gfx, palette: DARK, scale: 1., text_scale: 1., now: Instant::now(), now_ms: 0, pointer: Some((x, y)), russian: t.ru, animate: false, next_frame: None };
    let ctx = DocContext { root: &t.root, status: &t.status, budget: &t.budget, find: &t.find, images: &[], leaves: &[] };
    t.view.frame(&mut ui, t.area, &mut t.doc, &ctx, &mut t.out);
    assert!(ui.next_frame.is_none());
}

fn hit(t: &Test, command: Command) -> Rect {
    t.view.interact.hits.iter().rev().find(|h| h.action == Action::Navigate(command)).unwrap().rect
}

#[test]
fn hover_crosses_card_and_bookmark_never_scrolls() {
    let mut t = Test::new(vec![prompt(0, "First **question**"), block(1, Body::Work(group(1))), prose(2, "A [link](https://example.com) in *prose*"), prompt(3, "More"), prose(4, &"later ".repeat(600))]);
    t.area = Rect::new(0., 0., 226., 280.);
    t.frame();
    let before = t.view.state().scroll;
    let tick = hit(&t, Command::Jump(BlockId(0)));
    hover(&mut t, 16., tick.y + 5.);
    let card = hit(&t, Command::Jump(BlockId(0)));
    assert!(card.right() <= t.area.right() && card.y >= 0. && card.bottom() <= t.area.bottom());
    assert!(t.view.interact.nodes.iter().any(|n| n.name == "First question. A link in prose"));
    hover(&mut t, tick.right() + 2., tick.y + 5.);
    let b = hit(&t, Command::Bookmark(BlockId(0)));
    hover(&mut t, b.x + 6., b.y + 6.);
    t.click(b.x + 6., b.y + 6., 1);
    assert_eq!(before, t.view.state().scroll);
    assert!(t.view.state().bookmarks.contains(&(None, BlockId(0))));
    t.click(card.x + 26., card.y + 40., 1);
    t.frame();
    assert_eq!(t.view.scroll.top, 0.);
    assert!(!t.view.following());
    assert!(t.view.navigate_history(true));
    t.frame();
    assert_eq!(before, t.view.state().scroll);
    assert!(t.view.navigate_history(false));
    t.frame();
    assert_eq!(t.view.scroll.top, 0.);
}

#[test]
fn restored_window_reaches_unloaded_turn_and_keeps_anchor() {
    let mut t = Test::new(vec![]);
    let metas = (0..20000).map(|i| BlockMeta { kind: if i % 2 == 0 { BlockKind::User } else { BlockKind::Assistant }, bytes: 100, lines: 1 }).collect();
    t.doc = Document::new(metas);
    t.area.w = 240.;
    t.frame();
    assert_eq!(t.doc.prompts().len(), 10000);
    assert!(t.view.interact.hits.len() <= 40);
    assert!(t.view.interact.hits.iter().any(|h| h.action == Action::Navigate(Command::Page(false))));
    t.out.clear();
    press(&mut t, Key::Up, true);
    press(&mut t, Key::Home, false);
    press(&mut t, Key::Down, false);
    t.frame();
    assert_eq!(t.out.len(), 2);
    assert!(t.out.iter().any(|e| matches!(e,Effect::LoadBlocks{blocks,..} if blocks==&(2..3))));
    press(&mut t, Key::Space, false);
    press(&mut t, Key::Enter, false);
    assert_eq!(t.frame().visible.start, 2);
    assert!(t.view.state().bookmarks.contains(&(None, BlockId(2))));
    let blocks = [prompt(0, "old"), prose(1, &"late ".repeat(2000)), prompt(2, "wanted"), prose(3, "loaded")];
    t.doc.supply(blocks);
    t.view.loaded(0..4);
    for width in [340., 195., 560.] {
        t.area.w = width;
        assert_eq!(t.frame().visible.start, 2);
        let wanted = t.view.interact.nodes.iter().find(|n| n.name == "wanted").unwrap();
        assert!(wanted.bounds.y >= 0. && wanted.bounds.y < 30.);
    }
    press(&mut t, Key::Down, true);
    press(&mut t, Key::End, false);
    t.frame();
    assert!(t.view.has_preview());
    press(&mut t, Key::Escape, false);
    t.frame();
    assert!(!t.view.has_preview());
    assert!(t.view.navigate_history(true));
    t.frame();
    assert!(t.view.following());
}

#[test]
fn append_revise_and_remove_a_prompt_without_duplicating_ticks() {
    let mut t = Test::new(vec![prompt(0, "first")]);
    t.frame();
    assert!(!t.view.interact.hits.iter().any(|h| matches!(h.action, Action::Navigate(_))));
    for (revision, b) in [prompt(1, ""), prompt(1, "edited"), prose(1, "replacement")].into_iter().enumerate() {
        let block = Arc::new(Block { revision: revision as u32 + 1, ..(*b).clone() });
        let applied = t.doc.apply(Patch::Put { meta: BlockMeta::of(&block), block });
        t.view.sync(applied, &t.doc);
        t.frame();
        if revision == 2 {
            assert_eq!(t.doc.prompts(), &[BlockId(0)]);
        } else {
            assert_eq!(t.doc.prompts(), &[BlockId(0), BlockId(1)]);
            let tick = hit(&t, Command::Jump(BlockId(1)));
            hover(&mut t, 16., tick.y + 5.);
            let title = if revision == 0 { "Attachment" } else { "edited" };
            assert!(t.view.interact.nodes.iter().any(|n| n.name == format!("{title}. Waiting for a reply…")));
        }
    }
}

#[test]
fn scrolling_ticks_and_previewing_an_error_preserves_the_reader() {
    let mut t = Test::new((0..100).flat_map(|i| [prompt(2 * i, "Question"), block(2 * i + 1, Body::Notice { severity: Severity::Error, text: "**Rejected**".into(), detail: Some("private detail".into()) })]).collect());
    t.frame();
    let before = t.view.state().scroll;
    let last = hit(&t, Command::Jump(BlockId(198)));
    let (x, y) = (last.x + 6., last.y + 4.);
    hover(&mut t, x, y);
    assert!(t.view.interact.nodes.iter().any(|n| n.name == "Question. Error · Rejected"));
    assert!(t.event(Event::Wheel { x, y, dx: 0., dy: 1., mods: Mods::NONE, precise: false }).handled);
    hover(&mut t, x, y);
    assert!(t.view.interact.hits.iter().any(|h| h.action == Action::Navigate(Command::Page(true))));
    assert!(!t.view.interact.hits.iter().any(|h| h.action == Action::Navigate(Command::Jump(BlockId(198)))));
    assert_eq!(t.view.state().scroll, before);
    assert_eq!(t.view.scroll.motion, 0.);
}

#[test]
fn streamed_answer_refreshes_excerpt_and_stays_on_requested_turn() {
    let mut t = Test::new(vec![prompt(0, "One"), prose(1, "a"), prompt(2, "Two"), prose(3, "b")]);
    t.frame();
    let tick = hit(&t, Command::Jump(BlockId(2)));
    hover(&mut t, 16., tick.y + 5.);
    assert!(t.view.interact.nodes.iter().any(|n| n.name == "Two. b"));
    let applied = t.doc.apply(Patch::AppendText { block: BlockId(3), revision: 2, at: 1, text: "eta".into(), lines: 0 });
    t.view.sync(applied, &t.doc);
    hover(&mut t, 16., tick.y + 5.);
    assert!(t.view.interact.nodes.iter().any(|n| n.name == "Two. beta"));
    t.click(16., tick.y + 5., 1);
    assert_eq!(t.frame().visible.start, 2);
    let applied = t.doc.apply(Patch::AppendText { block: BlockId(3), revision: 3, at: 4, text: " more".repeat(900).into(), lines: 0 });
    t.view.sync(applied, &t.doc);
    assert_eq!(t.frame().visible.start, 2);
    assert!(!t.view.following());
    press(&mut t, Key::End, false);
    t.frame();
    assert!(t.view.following());
}

#[test]
#[ignore = "measure layout cost with TestText, without GPU presentation"]
fn prompt_navigation_frames() {
    let mut t = Test::new((0..10000).flat_map(|i| [prompt(i * 2, "Question"), prose(i * 2 + 1, "Answer with **formatting** and a [link](https://example.com)")]).collect());
    t.frame();
    let mut samples = Vec::new();
    for i in 0..800 {
        let now = Instant::now();
        if i % 20 == 0 {
            t.view.navigate(Command::Jump(BlockId((i * 824) % 20000)), &t.doc);
        }
        let y = 40. + (i % 31) as f32 * 10.;
        hover(&mut t, 16., y);
        samples.push(now.elapsed());
    }
    samples.sort();
    println!("800 frames, 10000 turns. p50 {:?} p95 {:?} p99 {:?} maximum {:?} over 16.67 ms {}", samples[400], samples[760], samples[792], samples[799], samples.iter().filter(|t| t.as_micros() > 16667).count());
}
