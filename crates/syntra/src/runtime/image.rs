use super::ports::{Error, Result};
use syntra_core::phrase;
use syntra_ui::effect::DecodedImage;

mod ico;
mod jpeg;
mod raster;
#[cfg(test)]
mod tests;

const LIMIT: usize = 64 << 20;
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";
type Size = (u32, u32);

pub(super) const ICON_LIMIT: usize = syntra_store::PAGE_LIMIT;

pub(crate) fn icon(bytes: &[u8]) -> Result<DecodedImage> {
    if bytes.len() > ICON_LIMIT {
        return Err(Error::Service(phrase!("The project icon file exceeds 4 MiB. Compress it or select a smaller file.", "Файл значка проекта больше 4 МиБ. Сожмите его или выберите файл поменьше.").into()));
    }
    if bytes.is_empty() {
        return Err(Error::Service(phrase!("The project icon file is empty. Choose another image.", "Файл значка проекта пуст. Выберите другое изображение.").into()));
    }
    decode(bytes, 128).map_err(|error| match error {
        Error::Unsupported => Error::Service(phrase!("This file cannot be used as a project icon. Choose a PNG, JPEG, GIF, WebP or ICO file up to 4 MiB.", "Файл не подходит для значка проекта. Выберите PNG, JPEG, GIF, WebP или ICO размером до 4 МиБ.").into()),
        Error::TooLarge => {
            Error::Service(phrase!("Decoding the project icon would exceed 64 MiB. Reduce the image dimensions or export a smaller PNG.", "Для распаковки значка проекта требуется больше 64 МиБ. Уменьшите разрешение или сохраните значок в PNG меньшего размера.").into())
        }
        other => other.context(phrase!("Could not load the project icon.", "Не удалось загрузить значок проекта.")),
    })
}

pub(super) fn for_display(bytes: &[u8], side: u32) -> Result<DecodedImage> {
    if bytes.is_empty() {
        return Err(Error::Service(phrase!("The image file is empty. Choose another file.", "Файл изображения пуст. Выберите другой файл.").into()));
    }
    decode(bytes, side).map_err(|error| match error {
        Error::Unsupported => Error::Service(phrase!("Unknown image format. Use PNG, JPEG, GIF, WebP or ICO.", "Формат изображения не распознан. Выберите PNG, JPEG, GIF, WebP или ICO.").into()),
        Error::TooLarge if bytes.len() > LIMIT => Error::Service(phrase!("The image file exceeds 64 MiB. Compress it or select a smaller file.", "Файл изображения больше 64 МиБ. Сожмите его или выберите файл поменьше.").into()),
        Error::TooLarge => Error::Service(phrase!("The image exceeds the 64 MiB decoding limit. Reduce its resolution.", "При распаковке изображение превышает лимит в 64 МиБ. Уменьшите разрешение.").into()),
        other => other,
    })
}

pub fn decode(bytes: &[u8], side: u32) -> Result<DecodedImage> {
    let _decode = syntra_gfx::diagnostics::span("image_decode");
    if bytes.len() > LIMIT {
        return Err(Error::TooLarge);
    }
    if side == 0 {
        return Err(Error::InvalidData);
    }
    let (format, result) = if bytes.starts_with(PNG) {
        ("PNG", raster::png(bytes, side))
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        ("JPEG", jpeg::decode(bytes, side))
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        ("GIF", raster::gif(bytes, side))
    } else if bytes.starts_with(b"\0\0\x01\0") {
        ("ICO", ico::decode(bytes, side))
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        ("WebP", raster::webp(bytes, side))
    } else {
        return Err(Error::Unsupported);
    };
    result.map_err(|error| match error {
        Error::InvalidData => Error::Service(format!("{format} — {}", phrase!("The image is damaged or incomplete. Download it again or export a new copy.", "Изображение повреждено или загружено не полностью. Скачайте его заново или сохраните новую копию."))),
        other => other,
    })
}

pub(super) fn dimensions((w, h): (u32, u32), side: u32) -> Result<(u32, u32)> {
    if w == 0 || h == 0 {
        return Err(Error::InvalidData);
    }
    if u64::from(w) * u64::from(h) > (LIMIT / 4) as u64 {
        return Err(Error::TooLarge);
    }
    let longest = w.max(h);
    let scale = |v: u32| ((u64::from(v) * u64::from(side.min(longest)) + u64::from(longest / 2)) / u64::from(longest)).max(1) as u32;
    Ok((scale(w), scale(h)))
}

fn invalid<T>(_: T) -> Error {
    Error::InvalidData
}

fn finish(mut rgba: Vec<u8>, source: Size, original: Size, side: u32) -> Result<DecodedImage> {
    let (width, height) = dimensions(original, side)?;
    let (w, h) = source;
    if w < width || h < height || rgba.len() != w as usize * h as usize * 4 {
        return Err(Error::InvalidData);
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
    Ok(DecodedImage { width, height, original, rgba })
}

fn overlaps(index: u32, from: u32, to: u32) -> impl Iterator<Item = (usize, u64)> {
    let unit = u64::from(to);
    let start = u64::from(index) * u64::from(from);
    let end = start + u64::from(from);
    (start / unit..end.div_ceil(unit)).map(move |i| (i as usize, end.min((i + 1) * unit) - start.max(i * unit)))
}
