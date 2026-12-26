use super::{dimensions, finish, invalid, raster, DecodedImage, Error, Result, LIMIT};
use zune_jpeg::zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions};
use zune_jpeg::{JpegDecoder, JpegScale};

pub(super) fn decode(bytes: &[u8], side: u32) -> Result<DecodedImage> {
    if !bytes.ends_with(&[0xff, 0xd9]) {
        return Err(Error::InvalidData);
    }
    let options = DecoderOptions::default().set_strict_mode(true).set_use_unsafe(false).set_max_width(65535).set_max_height(65535).jpeg_set_max_scans(100);
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(bytes), options);
    decoder.decode_headers().map_err(invalid)?;
    let (w, h) = decoder.dimensions().ok_or(Error::InvalidData)?;
    let original = (w as u32, h as u32);
    let target = dimensions(original, side)?;
    let components = decoder.raw_output().component_ids().ok_or(Error::InvalidData)?;
    check_scans(&bytes[2..], &components)?;
    let planes = decoder.raw_output().layout().ok_or(Error::InvalidData)?;
    if planes.iter().any(|plane| plane.byte_size > LIMIT / 2) {
        return Err(Error::TooLarge);
    }

    let orientation = decoder.exif().and_then(|data| orientation(data)).unwrap_or(1);
    let scale = [JpegScale::Eighth, JpegScale::Quarter, JpegScale::Half].into_iter().find(|&scale| decoder.scaled_dimensions(scale).is_some_and(|(x, y)| x >= target.0 as usize && y >= target.1 as usize));
    let rgb = decoder.input_colorspace() == Some(ColorSpace::RGB);
    let color = if rgb { ColorSpace::RGB } else { ColorSpace::RGBA };
    decoder.set_options(options.jpeg_set_scale(scale).jpeg_set_out_colorspace(color));
    let (width, height) = decoder.output_dimensions().ok_or(Error::InvalidData)?;
    let expected = width * height * color.num_components();
    if decoder.output_buffer_size() != Some(expected) || width > w || height > h {
        return Err(Error::InvalidData);
    }
    let mut rgba = vec![0; width * height * 4];
    decoder.decode_into(&mut rgba[..expected]).map_err(invalid)?;
    if decoder.decoded_output_bytes() != Some(expected) {
        return Err(Error::InvalidData);
    }
    drop(decoder);
    if rgb {
        raster::expand_rgb(&mut rgba);
    }
    let mut image = finish(rgba, (width as u32, height as u32), original, side)?;
    orient(&mut image, orientation);
    Ok(image)
}

fn check_scans(mut bytes: &[u8], components: &[u8]) -> Result<()> {
    let mut bands = [0u64; 4];
    if !(1..=4).contains(&components.len()) {
        return Err(Error::InvalidData);
    }
    loop {
        let Some((&0xff, rest)) = bytes.split_first() else {
            return Err(Error::InvalidData);
        };
        let (&marker, rest) = rest.split_first().ok_or(Error::InvalidData)?;
        if marker == 0xff {
            bytes = &bytes[1..];
            continue;
        }
        if marker == 0xd9 {
            return if rest.is_empty() && bands[..components.len()].iter().all(|&b| b == u64::MAX) { Ok(()) } else { Err(Error::InvalidData) };
        }
        let len = u16::from_be_bytes(rest.first_chunk().copied().ok_or(Error::InvalidData)?) as usize;
        let data = rest.get(2..len).ok_or(Error::InvalidData)?;
        bytes = &rest[len..];
        if marker != 0xda {
            continue;
        }
        let [count, selectors @ .., start, end, precision] = data else {
            return Err(Error::InvalidData);
        };
        if selectors.len() != usize::from(*count) * 2 || start > end || *end >= 64 {
            return Err(Error::InvalidData);
        }
        for pair in selectors.as_chunks::<2>().0 {
            let component = components.iter().position(|&id| id == pair[0]).ok_or(Error::InvalidData)?;
            if precision & 15 == 0 {
                bands[component] |= (u64::MAX << start) & (u64::MAX >> (63 - end));
            }
        }
        let scan_len = bytes.windows(2).position(|pair| pair[0] == 0xff && !matches!(pair[1], 0 | 0xd0..=0xd7)).ok_or(Error::InvalidData)?;
        if scan_len == 0 {
            return Err(Error::InvalidData);
        }
        bytes = &bytes[scan_len..];
    }
}

fn orientation(tiff: &[u8]) -> Option<u16> {
    let (short, long) = match tiff.get(..4)? {
        b"II*\0" => (u16::from_le_bytes as fn([u8; 2]) -> u16, u32::from_le_bytes as fn([u8; 4]) -> u32),
        b"MM\0*" => (u16::from_be_bytes as fn([u8; 2]) -> u16, u32::from_be_bytes as fn([u8; 4]) -> u32),
        _ => return None,
    };
    let offset = long(tiff.get(4..8)?.try_into().ok()?) as usize;
    let directory = tiff.get(offset..)?;
    let count = short(directory.get(..2)?.try_into().ok()?);
    for entry in directory[2..].as_chunks::<12>().0.iter().take(count as usize) {
        if short(entry[..2].try_into().ok()?) == 0x112 && short(entry[2..4].try_into().ok()?) == 3 && long(entry[4..8].try_into().ok()?) == 1 {
            let value = short(entry[8..10].try_into().ok()?);
            return (1..=8).contains(&value).then_some(value);
        }
    }
    None
}

fn orient(image: &mut DecodedImage, orientation: u16) {
    let (w, h) = (image.width as usize, image.height as usize);
    let pixels = image.rgba.as_chunks_mut::<4>().0;
    if matches!(orientation, 2 | 3 | 7 | 8) {
        for row in pixels.chunks_exact_mut(w) {
            row.reverse();
        }
    }
    if matches!(orientation, 3 | 4 | 6 | 7) {
        for y in 0..h / 2 {
            let (top, bottom) = pixels.split_at_mut((h - 1 - y) * w);
            top[y * w..(y + 1) * w].swap_with_slice(&mut bottom[..w]);
        }
    }
    if orientation >= 5 {
        let mut transposed = Vec::with_capacity(w * h * 4);
        for x in 0..w {
            for y in 0..h {
                transposed.extend_from_slice(&pixels[y * w + x]);
            }
        }
        image.rgba = transposed;
        std::mem::swap(&mut image.width, &mut image.height);
        image.original = (image.original.1, image.original.0);
    }
}
