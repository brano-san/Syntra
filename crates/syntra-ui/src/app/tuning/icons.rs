use super::*;
use tiny_skia::{LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform};

fn pixels(bolt: bool, side: u32, color: Color) -> Option<Vec<u8>> {
    let mut path = PathBuilder::new();
    if bolt {
        path.move_to(18., 7.5);
        path.line_to(9.5, 17.);
        path.line_to(15., 17.);
        path.line_to(13.5, 24.5);
        path.line_to(22.5, 14.5);
        path.line_to(17., 14.5);
        path.close();
    } else {
        path.move_to(9.5, 13.);
        path.cubic_to(12.5, 6., 23., 8., 23., 16.);
        path.cubic_to(23., 24., 12., 26., 9.5, 18.5);
        path.move_to(9.5, 7.5);
        path.line_to(9.5, 13.);
        path.line_to(15., 13.);
    }
    let mut map = Pixmap::new(side, side)?;
    let scale = side as f32 / 32.;
    let stroke = Stroke { width: 1.65, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Stroke::default() };
    map.stroke_path(&path.finish()?, &Paint::default(), &stroke, Transform::from_scale(scale, scale), None);
    let mut rgba = map.take();
    let [red, green, blue, _] = color.0.to_le_bytes();
    for px in rgba.as_chunks_mut::<4>().0 {
        px[..3].copy_from_slice(&[red, green, blue]);
    }
    Some(rgba)
}

pub(super) fn draw<B: TextBackend>(ui: &mut Ui<'_, B>, bounds: Rect, bolt: bool, color: Color, opacity: f32) {
    let side = bounds.w.round().clamp(8., 256.) as u32;
    let key = 0xa82e_7200_0000_0000 | (u64::from(side) << 32) | (u64::from(bolt) << 24) | u64::from(color.0 & 0x00ff_ffff);
    let rect = Rect::new(bounds.x.round(), bounds.y.round(), side as f32, side as f32);
    let alpha = (255. * opacity).round() as u8;
    if ui.gfx.image_alpha(key, rect, alpha) {
        return;
    }
    if let Some(bitmap) = pixels(bolt, side, color) {
        if ui.gfx.textures.insert(key, side, side, bitmap).is_ok() {
            ui.gfx.image_alpha(key, rect, alpha);
            return;
        }
    }
    paint::center(ui, bounds, if bolt { "ϟ" } else { "↺" }, Style::Strong, color.alpha(alpha));
}
