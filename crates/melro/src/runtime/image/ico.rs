use super::{dimensions, finish, invalid, raster, DecodedImage, Error, Result, Size, LIMIT, PNG};
use std::cmp::Reverse;

fn field<const N: usize>(bytes: &[u8], offset: usize) -> Result<[u8; N]> {
    bytes.get(offset..offset + N).ok_or(Error::InvalidData)?.try_into().map_err(invalid)
}

fn word(bytes: &[u8], offset: usize) -> Result<u16> {
    Ok(u16::from_le_bytes(field(bytes, offset)?))
}

fn dword(bytes: &[u8], offset: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(field(bytes, offset)?))
}

pub(super) fn decode(bytes: &[u8], side: u32) -> Result<DecodedImage> {
    let count = usize::from(word(bytes, 4)?);
    let end = 6 + 16 * count;
    let directory = bytes.get(6..end).ok_or(Error::InvalidData)?;
    let mut entries = Vec::with_capacity(count);
    let extent = |v: u8| if v == 0 { 256 } else { u32::from(v) };
    for entry in directory.as_chunks::<16>().0 {
        let size = (extent(entry[0]), extent(entry[1]));
        let depth = word(entry, 6)?;
        let len = dword(entry, 8)? as usize;
        let offset = dword(entry, 12)? as usize;
        if offset < end || offset > bytes.len() || len > bytes.len() - offset {
            continue;
        }
        let length = size.0.max(size.1);
        let key = (length < side, length.abs_diff(side), Reverse(depth));
        entries.push((key, size, offset, len));
    }
    entries.sort_unstable_by_key(|&(key, _, offset, _)| (key, offset));
    let mut remaining_bytes = LIMIT;
    let mut remaining_pixels = LIMIT / 4;
    for (_, size, offset, len) in entries {
        let data = &bytes[offset..offset + len];
        remaining_bytes = remaining_bytes.checked_sub(len).ok_or(Error::TooLarge)?;
        remaining_pixels = remaining_pixels.checked_sub((size.0 * size.1) as usize).ok_or(Error::TooLarge)?;
        if data.starts_with(PNG) {
            if data.get(16..20) != Some(&size.0.to_be_bytes()) || data.get(20..24) != Some(&size.1.to_be_bytes()) {
                continue;
            }
            if let Ok(image) = raster::png(data, side) {
                return Ok(image);
            }
        } else if let Ok(image) = bitmap(data, size, side) {
            return Ok(image);
        }
    }
    Err(Error::InvalidData)
}

fn bitmap(data: &[u8], size: Size, side: u32) -> Result<DecodedImage> {
    let header = dword(data, 0)? as usize;
    let (width, height, planes, depth, used, entry_len) = match header {
        12 => (u32::from(word(data, 4)?), u32::from(word(data, 6)?), word(data, 8)?, word(data, 10)?, 0, 3),
        40 | 52 | 56 | 108 | 124 if dword(data, 16)? == 0 => (dword(data, 4)?, dword(data, 8)?, word(data, 12)?, word(data, 14)?, dword(data, 32)? as usize, 4),
        _ => return Err(Error::InvalidData),
    };
    if (width, height) != (size.0, size.1 * 2) || planes != 1 || !matches!(depth, 1 | 4 | 8 | 24 | 32) {
        return Err(Error::InvalidData);
    }
    dimensions(size, side)?;
    let (w, h) = (size.0 as usize, size.1 as usize);
    let bits = usize::from(depth);
    let colors = if bits <= 8 && used == 0 { 1 << bits } else { used };
    if colors > 256 || (bits <= 8 && colors > 1 << bits) {
        return Err(Error::InvalidData);
    }
    let start = header + colors * entry_len;
    let palette = data.get(header..start).ok_or(Error::InvalidData)?;
    let stride = (w * bits).div_ceil(32) * 4;
    let mask_stride = w.div_ceil(32) * 4;
    let mask_start = start + stride * h;
    let rows = data.get(start..mask_start).ok_or(Error::InvalidData)?;
    let has_alpha = bits == 32 && rows.as_chunks::<4>().0.iter().any(|p| p[3] != 0);
    let mask = data.get(mask_start..mask_start + mask_stride * h);
    if mask.is_none() && !(has_alpha && data.len() == mask_start) {
        return Err(Error::InvalidData);
    }
    let mut rgba = Vec::with_capacity(w * h * 4);
    for y in (0..h).rev() {
        let row = &rows[y * stride..][..stride];
        for x in 0..w {
            let bgr = if bits <= 8 {
                let shift = 8 - bits - x * bits % 8;
                let index = (usize::from(row[x * bits / 8]) >> shift) & ((1 << bits) - 1);
                palette.get(index * entry_len..index * entry_len + 3).ok_or(Error::InvalidData)?
            } else {
                &row[x * (bits / 8)..]
            };
            let transparent = mask.is_some_and(|mask| mask[y * mask_stride + x / 8] & (0x80 >> (x % 8)) != 0);
            let alpha = if transparent {
                0
            } else if has_alpha {
                bgr[3]
            } else {
                255
            };
            rgba.extend_from_slice(&[bgr[2], bgr[1], bgr[0], alpha]);
        }
    }
    finish(rgba, size, size, side)
}
