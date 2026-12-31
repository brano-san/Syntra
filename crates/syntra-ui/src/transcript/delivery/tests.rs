use super::*;
#[test]
fn translation_samples_the_timing_curve_and_ends_on_destination() {
    let f = Flight::new("msg".into(), 1, Rect::default(), false);
    for i in 0..=100 {
        let t = i as f32 / 100.;
        let s = 1. - t;
        let x = 3. * 0.22 * t * s * s + 3. * 0.36 * t * t * s + t * t * t;
        assert!((ease(x) - (1. - s.powi(3))).abs() < 0.00002);
    }
    assert_eq!(f.progress(f.start, true), 0.);
    assert!(f.progress(f.start + Duration::from_millis(240), true) < 1.);
    assert_eq!(f.progress(f.start + Duration::from_millis(300), true), 1.);
    assert_eq!(f.progress(f.start + Duration::from_millis(80), false), 1.);
}

#[test]
fn different_font_sizes_never_draw_over_each_other_during_delivery() {
    for frame in 0..=300 {
        let t = ease(frame as f32 / 300.);
        let (source, target) = text_opacity(t, true);
        assert!(matches!((source, target), (1., 0.) | (0., 1.)));
        assert_eq!(text_opacity(t, false), (0., t));
    }
    assert_eq!(text_opacity(0., true), (1., 0.));
    assert_eq!(text_opacity(1., true), (0., 1.));
}
