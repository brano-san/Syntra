use super::*;

const BROWSER: &str = r#"::browser-complete{title="Обнаружил недоступность браузерного подключения"}"#;
const TITLE: &str = "Обнаружил недоступность браузерного подключения";

fn live(text: &str) -> Arc<Block> {
    block(0, Body::Assistant { key: NativeId::from("m"), text: text.into(), complete: false, summary: None, duration_ms: None })
}

fn codex(block: Arc<Block>) -> Test {
    let mut t = Test::new(vec![block]);
    t.view.set_provider(ProviderKind::Codex);
    t
}

#[test]
fn live_directive_never_exposes_prefix_and_matches_restored_activity() {
    let mut t = codex(live(""));
    let mut text = String::new();
    t.frame();
    for (i, c) in BROWSER.chars().enumerate() {
        append(&mut t, &mut text, i as u32 + 2, &c.to_string());
        assert!(!t.view.nodes().iter().any(|node| node.name.starts_with(':')));
        if text != BROWSER {
            assert!(t.view.interact.texts.is_empty());
        }
    }
    let mut restored = codex(prose(0, BROWSER));
    restored.frame();
    for view in [&t.view, &restored.view] {
        assert_eq!(view.interact.texts.len(), 1);
        assert_eq!(view.interact.texts[0].laid.rich.text, TITLE);
        assert!(view.nodes().iter().any(|n| n.name == TITLE && n.role == Role::Text));
        assert!(!view.interact.hits.iter().any(|h| matches!(h.action, Action::Expand(_) | Action::Link(..))));
    }
    assert_eq!(t.view.interact.texts[0].rect.x, restored.view.interact.texts[0].rect.x);
}

#[test]
fn interrupted_candidate_is_flushed_and_claude_is_never_projected() {
    let truncated = &BROWSER[..BROWSER.len() - 1];
    let mut t = codex(live(truncated));
    t.frame();
    assert!(t.view.interact.texts.is_empty());
    let done = prose(0, truncated);
    let change = t.doc.apply(syntra_core::transcript::Patch::Put { meta: BlockMeta::of(&done), block: done });
    t.view.sync(change, &t.doc);
    t.frame();
    assert_eq!(t.view.interact.texts[0].laid.rich.text, truncated);
    let mut claude = Test::new(vec![prose(0, BROWSER)]);
    claude.view.set_provider(ProviderKind::Claude);
    claude.frame();
    assert_eq!(claude.view.interact.texts[0].laid.rich.text, BROWSER);
}

#[test]
fn copy_and_accessibility_use_plain_titles_with_source_preserved() {
    let text = format!("**Before**\n{BROWSER}\n{BROWSER}\nAfter");
    let mut t = codex(prose(0, &text));
    t.area.w = 280.;
    t.ru = true;
    t.frame();
    assert_eq!(t.view.nodes().iter().filter(|n| n.name == TITLE).count(), 2);
    t.event(key(Key::Char('A')));
    let copied = t.event(key(Key::Char('C'))).clipboard.unwrap();
    assert_eq!(copied, format!("Before\n{TITLE}\n{TITLE}\nAfter"));
    assert_eq!(messages::original(&t.doc, BlockId(0), true, false), CopyResult::Ready(format!("**Before**\n{TITLE}\n{TITLE}\nAfter")));
    assert_eq!(messages::original(&t.doc, BlockId(0), false, false), CopyResult::Ready(text));
}

#[test]
fn title_is_inert_even_with_markdown_images_or_links() {
    let block = prose(0, r#"::browser-complete{title="![secret](/tmp/file) [Link](https://example.test/)"}"#);
    let mut t = codex(block.clone());
    t.frame();
    assert!(!t.view.interact.hits.iter().any(|h| matches!(h.action, Action::Link(..) | Action::Picture(_))));
    assert_eq!(t.view.interact.texts[0].laid.rich.text, "![secret](/tmp/file) [Link](https://example.test/)");
    let mut count = 0;
    pictures::visit(&block, true, |_, _| count += 1);
    assert_eq!(count, 0);
}

#[test]
fn malformed_or_unknown_lines_are_inert_and_keep_surrounding_markup() {
    let bad = r#"::browser-complete{title="![bad](/tmp/test)" title="duplicate"}"#;
    let unknown = r#"::other{body="[x](https://example.test/)"}"#;
    let text = format!("**Start**\n{bad}\n{BROWSER}\n{unknown}\n**End**");
    let mut t = codex(prose(0, &text));
    t.frame();
    let hits = &t.view.interact.texts;
    assert!(hits[0].laid.rich.runs[0].style.strong);
    assert!(hits[4].laid.rich.runs[0].style.strong);
    assert_eq!(hits[1].laid.rich.text, bad);
    assert_eq!(hits[2].laid.rich.text, TITLE);
    assert_eq!(hits[3].laid.rich.text, unknown);
    assert!(!t.view.interact.hits.iter().any(|h| matches!(h.action, Action::Link(..) | Action::Picture(_))));
}

#[test]
fn growing_mixed_reply_keeps_one_row_per_complete_line() {
    let source = format!("**Start**\n{BROWSER}\nBefore\n{BROWSER}\n**End**");
    let mut t = codex(live(""));
    let mut text = String::new();
    t.frame();
    for (i, c) in source.chars().enumerate() {
        append(&mut t, &mut text, i as u32 + 2, &c.to_string());
        assert!(!t.view.nodes().iter().any(|node| node.name.contains("::")));
        assert_eq!(t.view.nodes().iter().filter(|n| n.name == TITLE).count(), text.matches(BROWSER).count());
    }
    let mut restored = codex(prose(0, &source));
    restored.frame();
    assert_eq!(t.view.interact.texts.len(), restored.view.interact.texts.len());
    for (actual, expected) in t.view.interact.texts.iter().zip(restored.view.interact.texts.iter()) {
        assert_eq!(actual.laid.rich, expected.laid.rich);
    }
}

#[test]
fn long_reply_crossing_virtual_page_boundary_has_one_activity() {
    let source = format!("{}\n{BROWSER}\nEnd", "x".repeat(34 * 2048 - 40));
    let mut t = codex(prose(0, &source));
    t.frame();
    assert_eq!(t.view.nodes().iter().filter(|n| n.name == TITLE).count(), 1);
    assert!(!t.view.nodes().iter().any(|n| n.name.contains("browser-complete")));
}

#[test]
fn directive_limits_never_activate_untrusted_images() {
    for text in [format!("::browser-complete{{title=\"![x](/tmp/test){}\"}}", "a".repeat(8192)), ":::future_name{body=\"![x](/tmp/test)\"}\n".repeat(270), format!("{}\n{BROWSER}", "::test{}\n".repeat(300))] {
        let mut count = 0;
        pictures::visit(&prose(0, &text), true, |_, _| count += 1);
        assert_eq!(count, 0);
    }
}
#[test]
fn references_across_browser_rows_remain_links() {
    let text = format!("See [guide][doc]\n\n{BROWSER}\n\n[doc]: docs/guide.md");
    let mut t = codex(prose(0, &text));
    t.frame();
    assert!(t.view.interact.hits.iter().any(|h| matches!(h.action, Action::Link(..))));
}

#[test]
#[ignore = "Measure Markdown with and without Codex presentation"]
fn measure_codex_projection() {
    use crate::markdown::Markdown;
    use std::{hint::black_box, time::Instant};
    let text = format!("{BROWSER}\n\n```rust\n{}\n```\n", "let value = 42;\n".repeat(40000));
    let mut samples = [Vec::new(), Vec::new(), Vec::new()];
    for i in 0..31 {
        for j in 0..3 {
            let mode = (i + j) % 3;
            let now = Instant::now();
            let doc = match mode {
                0 => Markdown::parse(&text),
                1 => Markdown::codex(&text, false),
                _ => {
                    let mut parsed = syntra_core::directives::Presentation::default();
                    let mut doc = Markdown::default();
                    for at in (0..text.len()).step_by(1024) {
                        let end = text.floor_char_boundary((at + 1024).min(text.len()));
                        parsed.append(&text[..end], end < text.len());
                        doc.append_activities(&text[..parsed.visible_end], &parsed);
                    }
                    assert_eq!(parsed.activities.len(), 1);
                    doc
                }
            };
            assert!(black_box(&doc).parts.len() >= 2);
            samples[mode].push(now.elapsed().as_micros());
        }
    }
    for (name, mut times) in ["plain", "projected", "stream_1KiB"].into_iter().zip(samples) {
        times.sort_unstable();
        eprintln!("projection={name} bytes={} samples=31 p50_us={} p95_us={}", text.len(), times[15], times[29]);
    }
}

#[test]
fn feedback02_automation_reference_is_localized_without_exposing_provider_ids() {
    let marker = "\u{e200}genui\u{e202}{\"name\":\"display_automation\",\"jawbone_id\":\"reference_42\"}\u{e201}";
    let mut t = codex(live(""));
    t.ru = true;
    let mut text = String::new();
    t.frame();
    for (i, c) in format!("Обзор {marker} {marker} завтра").chars().enumerate() {
        append(&mut t, &mut text, i as u32 + 2, &c.to_string());
        assert!(!t.view.interact.texts.iter().any(|t| t.laid.rich.text.contains(['\u{e200}', '\u{e202}', '\u{e201}'])));
    }
    let mut restored = codex(prose(0, &text));
    restored.ru = true;
    restored.frame();
    for view in [&mut t, &mut restored] {
        assert_eq!(view.view.interact.texts.iter().filter(|h| h.laid.rich.text.contains("Автоматизация")).count(), 1);
        view.event(key(Key::Char('A')));
        let copy = view.event(key(Key::Char('C'))).clipboard.unwrap();
        assert!(copy.contains("Обзор") && copy.contains("завтра") && copy.contains("Автоматизация"));
        assert!(!copy.contains("reference_42"));
    }
}
