use super::{dimensions, finish, invalid, DecodedImage, Error, Result, Size, LIMIT};
use std::io::Cursor;
use std::num::NonZeroU64;

pub(super) fn png(bytes: &[u8], side: u32) -> Result<DecodedImage> {
    let mut options = png::DecodeOptions::default();
    options.set_ignore_text_chunk(true);
    options.set_ignore_iccp_chunk(true);
    options.set_ignore_adler32(false);
    options.set_skip_ancillary_crc_failures(false);
    let mut decoder = png::Decoder::new_with_options(Cursor::new(bytes), options);
    decoder.set_limits(png::Limits { bytes: LIMIT });
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16 | png::Transformations::ALPHA);
    let header = decoder.read_header_info().map_err(invalid)?;
    let size = header.size();
    dimensions(size, side)?;
    if header.raw_row_length() > LIMIT {
        return Err(Error::TooLarge);
    }
    let mut reader = decoder.read_info().map_err(invalid)?;
    if reader.info().animation_control.is_some() && reader.info().frame_control.is_none() {
        reader.next_frame_info().map_err(invalid)?;
    }
    let offset = reader.info().frame_control.map_or((0, 0), |fc| (fc.x_offset, fc.y_offset));
    let interlaced = reader.info().interlaced;
    let mut rgba = vec![0; (size.0 * size.1 * 4) as usize];
    let frame = reader.next_frame(&mut rgba).map_err(invalid)?;
    reader.finish().map_err(invalid)?;
    let frame_size = (frame.width, frame.height);
    if frame.color_type != png::ColorType::Rgba || frame_size != size {
        let stride = if interlaced { size.0 } else { frame.width };
        compose(&mut rgba, size, offset, frame_size, stride, |data, index| match frame.color_type {
            png::ColorType::GrayscaleAlpha => {
                let gray = data[index * 2];
                Ok([gray, gray, gray, data[index * 2 + 1]])
            }
            png::ColorType::Rgba => Ok(data.as_chunks::<4>().0[index]),
            _ => Err(Error::InvalidData),
        })?;
    }
    finish(rgba, size, size, side)
}

fn gif_end(bytes: &[u8]) -> Option<usize> {
    let table = |flags: u8| if flags & 0x80 == 0 { 0 } else { 6usize << (flags & 7) };
    let mut at = 13 + table(*bytes.get(10)?);
    loop {
        at += match bytes.get(at)? {
            b';' => return Some(at + 1),
            b'!' => 2,
            b',' => 11 + table(*bytes.get(at + 9)?),
            _ => return None,
        };
        while let size @ 1.. = *bytes.get(at)? {
            at += usize::from(size) + 1;
        }
        at += 1;
    }
}

pub(super) fn gif(bytes: &[u8], side: u32) -> Result<DecodedImage> {
    let bytes = gif_end(bytes).and_then(|end| bytes.get(..end)).unwrap_or(bytes);
    if !bytes.ends_with(b"\0;") {
        return Err(Error::InvalidData);
    }
    let mut options = gif::DecodeOptions::new();
    options.set_memory_limit(gif::MemoryLimit::Bytes(NonZeroU64::new(LIMIT as u64).ok_or(Error::TooLarge)?));
    options.check_frame_consistency(true);
    options.check_lzw_end_code(true);
    let mut reader = options.read_info(bytes).map_err(invalid)?;
    let size = (u32::from(reader.width()), u32::from(reader.height()));
    dimensions(size, side)?;
    let frame = reader.next_frame_info().map_err(invalid)?.ok_or(Error::InvalidData)?;
    let (w, h) = (u32::from(frame.width), u32::from(frame.height));
    let (left, top, transparent) = (u32::from(frame.left), u32::from(frame.top), frame.transparent);
    if w == 0 || h == 0 || left + w > size.0 || top + h > size.1 {
        return Err(Error::InvalidData);
    }
    let mut rgba = vec![0; (size.0 * size.1 * 4) as usize];
    reader.read_into_buffer(&mut rgba[..(w * h) as usize]).map_err(invalid)?;
    let colors = reader.palette().map_err(invalid)?.as_chunks::<3>().0;
    compose(&mut rgba, size, (left, top), (w, h), w, |data, index| {
        let color = data[index];
        if Some(color) == transparent {
            return Ok([0; 4]);
        }
        let &[r, g, b] = colors.get(color as usize).ok_or(Error::InvalidData)?;
        Ok([r, g, b, 255])
    })?;
    reader.next_frame_info().map_err(invalid)?;
    finish(rgba, size, size, side)
}

fn compose(rgba: &mut [u8], (width, height): Size, (left, top): Size, (w, h): Size, stride: u32, pixel: impl Fn(&[u8], usize) -> Result<[u8; 4]>) -> Result<()> {
    if w > width || h > height || left > width - w || top > height - h {
        return Err(Error::InvalidData);
    }
    for y in (0..h).rev() {
        let row = ((top + y) * width) as usize;
        let start = row + left as usize;
        for x in (0..w).rev() {
            let color = pixel(rgba, (y * stride + x) as usize)?;
            rgba.as_chunks_mut::<4>().0[start + x as usize] = color;
        }
        rgba[row * 4..start * 4].fill(0);
        rgba[(start + w as usize) * 4..(row + width as usize) * 4].fill(0);
    }
    rgba[..(top * width * 4) as usize].fill(0);
    rgba[((top + h) * width * 4) as usize..].fill(0);
    Ok(())
}

pub(super) fn webp(bytes: &[u8], side: u32) -> Result<DecodedImage> {
    if little(bytes, 4)? as usize != bytes.len() - 8 {
        return Err(Error::InvalidData);
    }
    let mut decoder = image_webp::WebPDecoder::new(Cursor::new(bytes)).map_err(invalid)?;
    decoder.set_memory_limit(LIMIT);
    let size = decoder.dimensions();
    dimensions(size, side)?;
    check_chunks(&bytes[12..], size, decoder.is_animated())?;
    let mut rgba = vec![0; (size.0 * size.1 * 4) as usize];
    let len = decoder.output_buffer_size().ok_or(Error::TooLarge)?;
    decoder.read_image(rgba.get_mut(..len).ok_or(Error::InvalidData)?).map_err(invalid)?;
    if !decoder.has_alpha() {
        expand_rgb(&mut rgba);
    }
    finish(rgba, size, size, side)
}

pub(super) fn expand_rgb(rgba: &mut [u8]) {
    for i in (0..rgba.len() / 4).rev() {
        rgba.copy_within(i * 3..i * 3 + 3, i * 4);
        rgba[i * 4 + 3] = 255;
    }
}

fn little(bytes: &[u8], offset: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(bytes.get(offset..offset + 4).ok_or(Error::InvalidData)?.try_into().map_err(invalid)?))
}

fn check_chunks(mut bytes: &[u8], size: Size, animated: bool) -> Result<()> {
    while !bytes.is_empty() {
        let len = little(bytes, 4)? as usize;
        let data = bytes.get(8..8 + len).ok_or(Error::InvalidData)?;
        match &bytes[..4] {
            b"ANMF" if animated => {
                let w = (little(data, 6)? & 0xffffff) + 1;
                let h = (little(data, 9)? & 0xffffff) + 1;
                if w > size.0 || h > size.1 {
                    return Err(Error::InvalidData);
                }
                check_chunks(data.get(16..).ok_or(Error::InvalidData)?, (w, h), false)?;
            }
            b"ANMF" => return Err(Error::InvalidData),
            b"VP8 " => {
                let header = little(data, 6)?;
                if (header & 0x3fff, (header >> 16) & 0x3fff) != size {
                    return Err(Error::InvalidData);
                }
            }
            b"VP8L" => {
                let header = little(data, 1)?;
                if ((header & 0x3fff) + 1, ((header >> 14) & 0x3fff) + 1) != size {
                    return Err(Error::InvalidData);
                }
            }
            _ => {}
        }
        bytes = bytes.get(8 + len.next_multiple_of(2)..).ok_or(Error::InvalidData)?;
    }
    Ok(())
}
