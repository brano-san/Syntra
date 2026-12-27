use super::*;
use syntra_core::transcript::Patch;

fn line_y(t: &Test, at: TextPosition) -> f32 {
    let byte = at.byte as usize;
    let hit = t.view.interact.texts.iter().find(|h| h.block == at.block && h.laid.rich.origin().is_some_and(|start| start <= byte) && h.laid.rich.source(h.laid.rich.text.len(), true) > byte).unwrap();
    hit.rect.y - t.area.y + hit.laid.layout.caret(hit.laid.rich.visible(byte), at.after).y
}

#[test]
fn reading_drift_during_late_image_and_streaming_tools() {
    let text = format!("![plot](local.png)\n\n## Analysis\n\n{}\n\n~~~rust\nlet value = 42;\n~~~\n\n$$\nx^2 + y^2\n$$\n\n{}", "Reading this line. ".repeat(35), "Tail ".repeat(100));
    let mut drift = [0f32; 100];
    let mut frames = 0;
    let mut reflows = 0;
    for (i, sample) in drift.iter_mut().enumerate() {
        let work = group(1);
        let output = &work.operations[0].output;
        let output_patch = Patch::Output { block: BlockId(1), index: 0, operation: "0".into(), generation: output.generation, at: output.end(), text: "more output\n".repeat(2048).into() };
        let mut t = Test::new(vec![prose(0, &text), block(1, Body::Work(work)), prose(2, "Running")]);
        let width = 420. + (i % 20) as f32 * 15.;
        t.area.w = width;
        t.view.reveal(BlockId(0));
        t.frame();
        replay_scroll(&mut t, -4.25, true);
        t.frame();
        let anchor = t.view.state.scroll;
        let Scroll::Reading { at, .. } = anchor else { panic!() };
        assert_eq!(at.block, BlockId(0));
        let initial = line_y(&t, at);
        let initial_height = t.view.heights.top(1);
        let start = text.find("Reading").unwrap() as u64;
        let selection = Some((pos(at.block, Leaf::Text, start), pos(at.block, Leaf::Text, start + 7)));
        t.view.state.selection = selection;
        let key = t.out.iter().find_map(|e| if let Effect::DecodeImage { key, .. } = e { Some(*key) } else { None }).unwrap();
        let images = [ImageInfo { key, width: 900, height: 100 + i as u32 * 9, error: None }];
        let applied = t.doc.apply(output_patch);
        assert!(matches!(applied, Applied::Output { .. }));
        t.view.sync(applied, &t.doc);
        let applied = t.doc.apply(Patch::AppendText { block: BlockId(2), revision: 2, at: 7, text: "\n\n~~~rust\nlet n = 8;\n~~~\n\n$$\nn^2\n$$".into(), lines: 8 });
        assert!(matches!(applied, Applied::Grown { .. }));
        t.view.sync(applied, &t.doc);
        for (step, scale) in [1., 1., 1.25, 1.5, 1.].into_iter().enumerate() {
            t.area.w = if scale == 1. { width } else { 350. * scale };
            t.area.h = 400. * scale;
            let info = if step == 0 && i % 2 == 0 { &[][..] } else { &images };
            t.render_at(scale, false, 16 * step as i64, false, info);
            frames += 1;
            assert_eq!(t.view.state.scroll, anchor);
            assert_eq!(t.view.state.selection, selection);
            assert!(!t.view.following());
            let y = line_y(&t, at);
            if step == 1 && (t.view.heights.top(1) - initial_height).abs() > 1. {
                reflows += 1;
            }
            if step == 1 || step == 4 {
                *sample = sample.max((y - initial).abs());
            }
        }
    }
    drift.sort_by(f32::total_cmp);
    eprintln!("runs={} frames={frames} reflows={reflows} drift_p95_px={} max_px={}", drift.len(), drift[94], drift[99]);
    assert!(reflows > 0);
    assert!(drift[94] <= 2.);
}
