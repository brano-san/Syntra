use super::*;
use syntra_gfx::testing::TestText;

#[test]
fn tab_status_shapes_differ_without_color() {
    let mut gfx = Gfx::new(TestText, 512);
    let mut ui = Ui { reading_width: 760., activity_detail: Default::default(), gfx: &mut gfx, palette: DARK, scale: 1., text_scale: 1., now: Instant::now(), now_ms: 0, pointer: None, russian: false, animate: false, next_frame: None };
    let mut shapes = Vec::new();
    for label in [L::NeedsReply, L::NeedsPermission, L::ChatFailed, L::Running, L::ChatFinished] {
        ui.gfx.dl.instances.clear();
        tab_mark(&mut ui, Some(label), DARK.text, 10., 10.);
        let shape = &ui.gfx.dl.instances;
        assert!(!shape.is_empty() && !shapes.contains(shape), "{label:?}");
        shapes.push(shape.clone());
    }
}

#[test]
fn light_status_and_warning_text_meets_aa() {
    let p = LIGHT;
    let luminance = |c: Color| {
        let [r, g, b, _] = c.to_f32().map(|x| if x <= 0.04045 { x / 12.92 } else { ((x + 0.055) / 1.055).powf(2.4) });
        0.05 + 0.2126 * r + 0.7152 * g + 0.0722 * b
    };
    for background in [p.sidebar, p.selected, p.pressed, p.window, p.hover] {
        for color in [p.secondary, p.amber, p.green, p.blue, p.red, p.accent] {
            for alpha in [0., 32., 58.] {
                if alpha == 58. && color != p.amber && color != p.red {
                    continue;
                }
                let fill = navigation::mix(background, color, alpha / 255.);
                let ratio = luminance(fill) / luminance(tinted_text(p, color));
                assert!(ratio >= 4.5, "{color:?} on {fill:?} = {ratio}");
            }
        }
    }
}
