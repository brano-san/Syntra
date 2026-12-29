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
    let mut text = format!("# Report\n\n{}\n\n| Step | Result |\n| --- | --- |\n| build | ok |\n\n```rust\nfn main() {{}}\n```\n\n", SENTENCE.repeat(40));
    let mut test = Test::new(vec![prose(0, &text)]);
    test.frame();
    let tail = format!("## Next\n\n- first item\n- second item\n\n{SENTENCE}\n\n```rust\nlet total = 1;\nprintln!(\"{{total}}\");\n```\n\nDone.");
    for (index, chunk) in tail.chars().collect::<Vec<_>>().chunks(4).enumerate() {
        let stats = append(&mut test, &mut text, index as u32 + 2, &chunk.iter().collect::<String>());
        assert!(stats.layout_misses <= 4, "{} layouts rebuilt for one delta", stats.layout_misses);
        assert!(stats.layout_bytes <= 2 * SENTENCE.len(), "{} bytes laid out for one delta", stats.layout_bytes);
    }
    assert_same_layout(&test, &text);
}
