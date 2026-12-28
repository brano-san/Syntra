use crate::effect::{DecodedImage, IconState};

pub(crate) const SIDES: [u32; 10] = [16, 18, 20, 24, 28, 32, 36, 40, 48, 64];

pub fn prepare_icon(image: DecodedImage) -> IconState {
    let DecodedImage { width, height, original, rgba } = image;
    let longest = width.max(height);
    let Some(mut pixels) = resize_rgba(rgba, (width, height), (width, height)) else { return IconState::Missing };
    let mut images = Vec::with_capacity(SIDES.len());
    let mut from = (width, height);
    for side in SIDES.into_iter().rev().filter(|side| *side < longest) {
        let scale = |v: u32| ((u64::from(v) * u64::from(side) + u64::from(longest / 2)) / u64::from(longest)).max(1) as u32;
        let size = (scale(width), scale(height));
        if from.0.max(from.1) > SIDES[SIDES.len() - 1] {
            let Some(reduced) = resize_rgba(pixels, from, size) else { return IconState::Missing };
            pixels = reduced;
            from = size;
        } else {
            let Some(rgba) = resize_rgba(pixels.clone(), from, size) else { return IconState::Missing };
            images.push(DecodedImage { width: size.0, height: size.1, original, rgba });
        }
    }
    images.push(DecodedImage { width: from.0, height: from.1, original, rgba: pixels });
    IconState::Scaled(images)
}

pub fn resize_rgba(mut rgba: Vec<u8>, source: (u32, u32), (width, height): (u32, u32)) -> Option<Vec<u8>> {
    let (w, h) = source;
    let n = u64::from(w) * u64::from(h);
    if width == 0 || height == 0 || w < width || h < height || n > u64::from(u32::MAX) / 4 || rgba.len() != n as usize * 4 {
        return None;
    }
    if source != (width, height) {
        let pixels = rgba.as_chunks_mut::<4>().0;
        for y in 0..height {
            for x in 0..width {
                let mut color = [0u64; 3];
                let mut alpha = 0u64;
                for (row, dy) in overlaps(y, h, height) {
                    for (column, dx) in overlaps(x, w, width) {
                        let pixel = pixels[row * w as usize + column];
                        let weight = u64::from(pixel[3]) * dx * dy;
                        for c in 0..3 {
                            color[c] += u64::from(pixel[c]) * weight;
                        }
                        alpha += weight;
                    }
                }
                let rgb = color.map(|v| ((v + alpha / 2) / alpha.max(1)) as u8);
                let area = u64::from(w) * u64::from(h);
                pixels[(y * width + x) as usize] = [rgb[0], rgb[1], rgb[2], ((alpha + area / 2) / area) as u8];
            }
        }
        rgba.truncate((width * height * 4) as usize);
        rgba.shrink_to_fit();
    }
    Some(rgba)
}

fn overlaps(index: u32, from: u32, to: u32) -> impl Iterator<Item = (usize, u64)> {
    let unit = u64::from(to);
    let start = u64::from(index) * u64::from(from);
    let end = start + u64::from(from);
    (start / unit..end.div_ceil(unit)).map(move |i| (i as usize, end.min((i + 1) * unit) - start.max(i * unit)))
}
