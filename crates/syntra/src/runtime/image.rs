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

const ICON_SIDE: u32 = 256;

pub(crate) fn encode_png(image: &DecodedImage) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, image.width, image.height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    let failed = |_| Error::Service(phrase!("Could not convert the image to PNG. Reopen the original image and try again.", "Не удалось преобразовать изображение в PNG. Откройте исходное изображение заново и повторите попытку.").into());
    let mut writer = encoder.write_header().map_err(failed)?;
    writer.write_image_data(&image.rgba).map_err(failed)?;
    writer.finish().map_err(failed)?;
    Ok(bytes)
}

pub(crate) fn icon(bytes: &[u8]) -> Result<DecodedImage> {
    if bytes.is_empty() {
        return Err(Error::Service(phrase!("The project icon file is empty. Choose another image.", "Файл значка проекта пуст. Выберите другое изображение.").into()));
    }
    decode(bytes, ICON_SIDE).map_err(|error| match error {
        Error::Unsupported => Error::Service(phrase!("Unrecognized project icon format. Choose PNG, SVG, JPEG, GIF, WebP, ICO or Android XML.", "Формат значка проекта не распознан. Выберите PNG, SVG, JPEG, GIF, WebP, ICO или Android XML.").into()),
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
    let _decode = syntra_gfx::diagnostics::workload("image_decode", bytes.len());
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

pub(super) fn finish(rgba: Vec<u8>, source: Size, original: Size, side: u32) -> Result<DecodedImage> {
    let (width, height) = dimensions(original, side)?;
    let rgba = syntra_ui::resize_rgba(rgba, source, (width, height)).ok_or(Error::InvalidData)?;
    Ok(DecodedImage { width, height, original, rgba })
}
