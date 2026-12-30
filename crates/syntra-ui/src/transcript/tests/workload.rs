use super::*;

const SENTENCE: &str = "Сборка завершена, the remaining checks compare `every width` with **the recorded layout**. ";

#[test]
fn a_new_width_lays_out_only_the_blocks_around_the_viewport() {
    let mut test = Test::new((0..2000).map(|i| prose(i, &SENTENCE.repeat(6))).collect());
    let steady = |test: &mut Test| {
        let mut misses = 0;
        for _ in 0..8 {
            misses = test.frame().layout_misses;
            if misses == 0 {
                return;
            }
        }
        panic!("{misses} layouts are still rebuilt at an unchanged width");
    };
    steady(&mut test);
    for step in 0..40 {
        test.area.w = 596. - step as f32 * 4.;
        let stats = test.frame();
        assert!((1..=6).contains(&stats.layout_misses), "{} layouts rebuilt for one new width", stats.layout_misses);
        assert!(stats.layout_bytes <= 6 * 6 * SENTENCE.len(), "{} bytes laid out for one new width", stats.layout_bytes);
        steady(&mut test);
    }
}

#[test]
fn streamed_markdown_rebuilds_only_its_last_block() {
    for provider in [ProviderKind::Claude, ProviderKind::Codex] {
        let mut text = format!("# Report\n\n{}\n\n| Step | Result |\n| --- | --- |\n| build | ok |\n\n```rust\nfn main() {{}}\n```\n\n", SENTENCE.repeat(40));
        let answer = |text: &str| block(0, Body::Assistant { key: NativeId::from("m"), text: text.into(), complete: false, summary: None, duration_ms: None });
        let mut test = Test::new(vec![answer(&text)]);
        test.view.set_provider(provider);
        test.frame();
        let tail = format!("## Next\n\n- first item\n- second item\n\n{SENTENCE}\n\n```rust\nlet total = 1;\nprintln!(\"{{total}}\");\n```\n\nDone.");
        for (index, chunk) in tail.chars().collect::<Vec<_>>().chunks(4).enumerate() {
            let stats = append(&mut test, &mut text, index as u32 + 2, &chunk.iter().collect::<String>());
            assert!(stats.layout_misses <= 4, "{provider:?}: {} layouts rebuilt for one delta", stats.layout_misses);
            assert!(stats.layout_bytes <= 2 * SENTENCE.len(), "{provider:?}: {} bytes laid out for one delta", stats.layout_bytes);
        }
        let mut restored = Test::new(vec![answer(&text)]);
        restored.view.set_provider(provider);
        restored.frame();
        let laid = |test: &Test| test.view.interact.texts.iter().map(|text| (text.laid.rich.clone(), text.laid.layout.lines().iter().map(|line| (line.range.clone(), line.width, line.runs.len())).collect::<Vec<_>>())).collect::<Vec<_>>();
        assert!(laid(&test) == laid(&restored), "{provider:?}: the streamed answer differs from the restored one");
    }
}
