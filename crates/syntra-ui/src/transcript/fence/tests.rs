use super::*;

fn settle(t: &mut Test, scale: f32) {
    for _ in 0..100 {
        let (stats, _) = t.render_at(scale, true, 0, false, &[]);
        if !stats.pending {
            assert!(stats.code_lines < 100);
            return;
        }
    }
    panic!("code index did not converge");
}

#[test]
fn replay_fence_anchor_survives_tab_restore_and_fractional_dpi() {
    for n in [500, 7000] {
        let source = format!("## Results\n\n~~~rust\n{}{}~~~", "x();\n".repeat(n), "let result = process(value);\n".repeat(n));
        let mut t = Test::new(vec![prose(0, &source)]);
        settle(&mut t, 1.);
        let bar = transcript_bar(&t);
        t.click(bar.thumb.x + 1., bar.area.y + bar.area.h * 0.5, 1);
        settle(&mut t, 1.);
        let saved = t.view.state();
        let Scroll::Reading { at, offset } = saved.scroll else { panic!() };
        assert!(at.byte > 0);
        let verify = |t: &Test, scale: f32| {
            let hit = t.view.interact.texts.iter().find(|h| h.laid.rich.origin() == Some(at.byte as usize));
            let hit = hit.unwrap_or_else(|| panic!("missing visible source byte {} at scale {scale} in {} lines", at.byte, n * 2));
            let y = (hit.rect.y - t.area.y) as f64;
            let expected = -offset * scale as f64;
            assert!((y - expected).abs() <= 0.55, "source byte {} at {y}, expected {expected}", at.byte);
        };
        verify(&t, 1.);
        t.view = TranscriptView::new(t.view.session, saved);
        for scale in [1., 1.25, 1.5, 1.75, 2., 1.] {
            t.area = Rect::new(0., 0., 600. * scale, 400. * scale);
            settle(&mut t, scale);
            verify(&t, scale);
        }
    }
}

#[test]
fn replay_fence_anchor_works_from_both_ends_of_a_cold_index() {
    let prefix = "~~~rust\n";
    let short = "x();\n";
    let long = "let result = process(value);\n";
    let lines = 60_000;
    let source = format!("{prefix}{}{}~~~", long.repeat(lines), short.repeat(lines));
    let mut t = Test::new(vec![prose(0, &source)]);
    for row in [100, 54_000, 65_000, 110_000] {
        let byte = prefix.len() + row.min(lines) * long.len() + row.saturating_sub(lines) * short.len();
        let at = pos(BlockId(0), Leaf::Text, byte as u64);
        let saved = ViewState { scroll: Scroll::Reading { at, offset: 3. }, ..ViewState::default() };
        t.view = TranscriptView::new(t.view.session, saved);
        settle(&mut t, 1.);
        let first = t.view.interact.texts.first().unwrap();
        assert_eq!(first.laid.rich.origin(), Some(byte));
        assert_eq!(first.rect.y, -3.);
        replay_scroll(&mut t, -0.5, true);
        settle(&mut t, 1.);
        let step = if row < lines { long.len() } else { short.len() };
        assert_eq!(t.view.interact.texts.first().unwrap().laid.rich.origin(), Some(byte + step));
    }
}
