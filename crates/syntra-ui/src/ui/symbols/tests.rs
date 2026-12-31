use super::*;

fn bounds(dl: &DrawList) -> [f32; 4] {
    dl.instances.iter().fold([f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY], |[a, b, c, d], item| {
        let [x, y, w, h] = item.rect;
        [a.min(x), b.min(y), c.max(x + w), d.max(y + h)]
    })
}

#[test]
fn shared_symbols_have_a_single_center_at_all_scales() {
    for k in [1., 1.25, 1.5, 2.] {
        let color = Color::rgb(0xffffff);
        let mut dl = DrawList::default();
        for symbol in [Symbol::Plus, Symbol::Close, Symbol::More] {
            dl.instances.clear();
            symbol.draw(&mut dl, Rect::new(0., 0., 20. * k, 20. * k), 16. * k, color);
            let [l, t, r, b] = bounds(&dl);
            assert!((l + r - 20. * k).abs() < 0.01 && (t + b - 20. * k).abs() < 0.01);
            if symbol == Symbol::More {
                assert_eq!(dl.instances.len(), 3);
                assert!(dl.instances.windows(2).all(|p| (p[1].rect[0] - p[0].rect[0] - 4. * k).abs() < 0.01 && p[0].rect[1] == p[1].rect[1]));
            } else {
                assert!((r - l - b + t).abs() < 0.01);
            }
        }
        for angle in [0., 90.] {
            dl.instances.clear();
            disclosure(&mut dl, 10. * k, 10. * k, k, angle, color);
            let [l, t, r, b] = bounds(&dl);
            assert!((l + r - 20. * k).abs() < 0.01 && (t + b - 20. * k).abs() < 0.01);
        }
        dl.instances.clear();
        stroke(&mut dl, 8., 9.2, k, false, color);
        let horizontal = bounds(&dl);
        let len = dl.instances.len();
        dl.instances.clear();
        stroke(&mut dl, 8., 9.2, k, true, color);
        assert!(dl.instances.len() > len);
        dl.instances.truncate(len);
        assert_eq!(bounds(&dl), horizontal);
    }
}

#[test]
fn signed_pairs_preserve_spoken_digits_and_summary_text() {
    for (a, b) in [("+0", "−0"), ("+7", "−1"), ("+1247", "−324"), ("+1\u{202f}247", "−324")] {
        assert_eq!(parts(&format!("Files · {a}  {b} (total)")), Some(("Files · ", a, b, " (total)")));
        assert_eq!(parts(&format!("{a} {b}")), Some(("", a, b, "")));
    }
    assert!(parts("price +1 · −2").is_none());
}
