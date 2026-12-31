use super::*;
use syntra_core::command::Attachment;

fn user(id: u32, text: &str) -> Arc<Block> {
    block(id, Body::User { answers: None, key: NativeId::unique(), text: text.into(), attachments: vec![], steering: false, delivery: Delivery::Accepted })
}

fn toggle(t: &mut Test) {
    let button = t.action(|a| matches!(a, Action::Expand(e) if e.block == BlockId(0)));
    t.event(Event::A11yInvoke(button));
}

#[test]
fn prompts_fold_only_after_ten_rendered_lines() {
    let ten = "1\n2\n3\n4\n5\n6\n7\n8\n9\n10";
    let eleven = format!("{ten}\n11");
    let mut t = Test::new(vec![user(0, ten), prose(1, &eleven)]);
    t.frame();
    assert!(!t.contains("Show more"));
    t = Test::new(vec![user(0, &eleven)]);
    t.frame();
    assert!(t.contains("Show more"));
    assert_eq!(t.view.interact.texts[0].laid.rich.text, "1\n2\n3\n4\n5\n6\n7");
    let height = t.view.heights.height(0);
    toggle(&mut t);
    t.frame();
    assert!(t.view.heights.height(0) > height);
    assert!(t.contains("Show less"));
    assert_eq!(t.view.interact.texts[0].laid.rich.text, eleven);
    toggle(&mut t);
    t.frame();
    assert_eq!(t.view.heights.height(0), height);
    assert_eq!(messages::original(&t.doc, BlockId(0), false, false), CopyResult::Ready(eleven));
}

#[test]
fn prompts_preserve_manual_expansion_and_anchor_across_reflow_and_restore() {
    let mut t = Test::new(vec![user(0, &"Проверка обтекания ".repeat(120)), user(1, &"a\n".repeat(30))]);
    t.ru = true;
    t.view.reveal(BlockId(0));
    t.frame();
    assert!(t.contains("Показать полностью"));
    let top = t.view.interact.nodes.iter().find(|n| n.role == Role::ListItem).unwrap().bounds.y;
    toggle(&mut t);
    t.frame();
    assert!(t.contains("Свернуть"));
    assert!(!t.view.following());
    assert_eq!(top, t.view.interact.nodes.iter().find(|n| n.role == Role::ListItem).unwrap().bounds.y);
    t.area.w = 310.;
    t.view.release_layout();
    t.frame();
    assert!(t.contains("Свернуть"));
    t.view = TranscriptView::new(SessionId(33), t.view.state());
    t.frame();
    assert!(t.contains("Свернуть"));
    t.view.reveal(BlockId(1));
    t.frame();
    assert!(t.contains("Показать полностью"));
    assert!(!t.view.state.expanded.contains(&Expanded::new(BlockId(1), None)));
}

#[test]
fn prompts_fold_preview_keeps_attachments_and_exact_copy() {
    let text = "Задание\n".repeat(90_000);
    let attachment = Attachment { source: TargetPath { target: Target::Local, path: "/work/source.txt".into() }, media_type: "text/plain".into(), image: false };
    let mut t = Test::new(vec![block(0, Body::User { answers: None, key: "key".into(), text: text.clone().into(), attachments: vec![attachment], steering: false, delivery: Delivery::Accepted })]);
    let stats = t.frame();
    assert!(stats.layout_bytes < 4096);
    assert!(t.contains("source.txt"));
    assert!(t.view.interact.hits.iter().any(|h| matches!(&h.action, Action::Link(path, _) if path == "/work/source.txt") && h.rect.h > 0.));
    assert_eq!(messages::original(&t.doc, BlockId(0), false, false), CopyResult::Ready(text));
    t.view.state.selection = Some((first(BlockId(0)), pos(BlockId(0), Leaf::Text, "Задание".len() as u64)));
    let CopyResult::Pending(id) = t.view.copy(&mut t.doc) else { panic!("expected asynchronous copy") };
    let Some(Effect::CopyRange { request, from, to, russian, root, activity, .. }) = t.view.queued.take() else { panic!("missing copy request") };
    assert_eq!(id, request);
    let mut copied = String::new();
    copy::copy_text(std::slice::from_ref(t.doc.block(BlockId(0)).unwrap()), from, to, &mut copied, russian, &root, activity.as_deref());
    assert_eq!(copied, "Задание");
}

#[test]
fn prompts_find_hidden_matches_without_expanding_visible_matches() {
    let mut text = "Start\n".to_owned();
    text.push_str(&"Одна строка.\n".repeat(5_000));
    let offset = text.len();
    text.push_str("НАЙДЕНО в конце");
    let mut t = Test::new(vec![user(0, &text)]);
    let id = BlockId(0);
    t.view.reveal(id);
    t.view.find_prompt(id, "start".into());
    t.frame();
    assert!(t.contains("Show more"));
    t.view.reveal(id);
    t.view.find_prompt(id, "найдено".into());
    for _ in 0..15 {
        if !t.frame().pending && !t.view.state.expanded.is_empty() {
            break;
        }
    }
    assert!(t.view.state.expanded.contains(&Expanded::new(id, None)));
    assert!(t.view.interact.texts.iter().any(|h| h.block == id && h.laid.rich.text.contains("НАЙДЕНО")));
    assert!(t.gfx.dl.instances.iter().any(|i| i.color == DARK.amber.alpha(90).0));
    assert_eq!(t.view.interact.prompt_search.as_ref().and_then(|s| s.highlight(id)).unwrap().start, offset);
    toggle(&mut t);
    t.frame();
    assert!(t.contains("Show more"));
    assert_eq!(messages::original(&t.doc, id, false, false), CopyResult::Ready(text));
}

#[test]
fn prompts_animate_height_and_honor_reduced_motion() {
    let mut t = Test::new(vec![user(0, &"test\n".repeat(14))]);
    t.frame();
    let closed = t.view.heights.height(0);
    toggle(&mut t);
    let now = Instant::now();
    let (_, wake) = t.render_time(1., true, 0, true, &[], now + Duration::from_millis(40));
    let partial = t.view.heights.height(0);
    assert_eq!(wake, Some(Duration::ZERO));
    t.render_time(1., true, 0, true, &[], now + Duration::from_millis(200));
    assert!(closed < partial && partial < t.view.heights.height(0));
    toggle(&mut t);
    t.frame();
    assert_eq!(t.view.heights.height(0), closed);
}

#[test]
fn prompts_search_wraps_and_highlights_across_page_and_scan_boundaries() {
    let mut text = "mark ".to_owned();
    text.push_str(&"x".repeat(65534 - text.len()));
    text.push_str("mark");
    text.push_str(&"y".repeat(300));
    let mut t = Test::new(vec![user(0, &text)]);
    let id = BlockId(0);
    t.view.reveal(id);
    t.view.find_prompt(id, "mark".into());
    let current = |t: &mut Test| {
        for _ in 0..10 {
            t.frame();
            if let Some(range) = t.view.interact.prompt_search.as_ref().and_then(|s| s.highlight(id)) {
                return range;
            }
        }
        panic!("no highlighted match")
    };
    assert_eq!(current(&mut t), 0..4);
    assert!(t.contains("Show more"));
    assert!(t.view.next_prompt_match(true));
    assert_eq!(current(&mut t), 65534..65538);
    assert!(t.gfx.dl.instances.iter().filter(|i| i.color == DARK.amber.alpha(90).0).count() >= 2);
    assert!(t.view.next_prompt_match(false));
    assert_eq!(current(&mut t), 0..4);
    t.view.reveal(id);
    t.view.find_prompt(id, "mark".into());
    assert_eq!(current(&mut t), 65534..65538);
}

#[test]
fn prompts_index_prefixes_reveal_separate_words() {
    let source = "Начало\n".repeat(220) + "Ошибка при выполнении сборки";
    let mut t = Test::new(vec![user(0, &source)]);
    let id = BlockId(0);
    t.view.reveal(id);
    t.view.find_prompt(id, "ошиб   сбор".into());
    t.frame();
    t.frame();
    assert!(t.contains("Show less"));
    let range = t.view.interact.prompt_search.as_ref().and_then(|s| s.highlight(id)).unwrap();
    assert_eq!(&source[range], "Ошиб");
    assert!(t.view.next_prompt_match(false));
    t.frame();
    let range = t.view.interact.prompt_search.as_ref().and_then(|s| s.highlight(id)).unwrap();
    assert_eq!(&source[range], "сбор");
}
