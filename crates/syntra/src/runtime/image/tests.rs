#![allow(clippy::unwrap_used)]
use super::*;

#[test]
fn area_weights_fractional_edges_and_transparency() {
    let image = finish(vec![255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 0], (3, 1), (3, 1), 2).unwrap();
    assert_eq!(image.rgba, [170, 85, 0, 255, 0, 255, 0, 85]);
    let image = finish(vec![255, 0, 0, 0, 0, 0, 255, 0], (1, 2), (1, 2), 1).unwrap();
    assert_eq!(image.rgba, [0; 4]);
}

fn complete_only(bytes: &[u8]) {
    decode(bytes, 32).unwrap();
    for cut in 0..bytes.len() {
        assert!(decode(&bytes[..cut], 32).is_err(), "accepted prefix {cut}/{}", bytes.len());
    }
}

fn png_bytes(size: Size, color: png::ColorType, depth: png::BitDepth, pixels: &[u8]) -> Vec<u8> {
    let mut bytes = vec![];
    let mut encoder = png::Encoder::new(&mut bytes, size.0, size.1);
    encoder.set_color(color);
    encoder.set_depth(depth);
    encoder.set_compression(png::Compression::Fastest);
    if color == png::ColorType::Indexed {
        encoder.set_palette([1, 2, 3, 4, 5, 6].as_slice());
        encoder.set_trns([0, 123].as_slice());
    }
    encoder.write_header().unwrap().write_image_data(pixels).unwrap();
    bytes
}

#[test]
fn png_colors_depth_and_transparency() {
    use png::BitDepth::*;
    use png::ColorType::*;
    for (color, depth, data, expected) in [
        (Grayscale, One, &[128][..], [255; 4]),
        (Grayscale, Sixteen, &[0x92, 0x11], [146, 146, 146, 255]),
        (GrayscaleAlpha, Eight, &[31, 73], [31, 31, 31, 73]),
        (Rgb, Eight, &[3, 5, 8], [3, 5, 8, 255]),
        (Rgba, Sixteen, &[1, 2, 3, 4, 5, 6, 7, 8], [1, 3, 5, 7]),
        (Indexed, One, &[128], [4, 5, 6, 123]),
    ] {
        let bytes = png_bytes((1, 1), color, depth, data);
        assert_eq!(decode(&bytes, 8).unwrap().rgba, expected);
        complete_only(&bytes);
    }
    let mut bytes = vec![];
    let mut encoder = png::Encoder::new(&mut bytes, 2, 1);
    encoder.set_color(Rgb);
    encoder.set_trns([0, 10, 0, 20, 0, 30].as_slice());
    encoder.write_header().unwrap().write_image_data(&[10, 20, 30, 10, 20, 31]).unwrap();
    assert_eq!(decode(&bytes, 2).unwrap().rgba, [10, 20, 30, 0, 10, 20, 31, 255]);
}

fn patch_header(bytes: &mut [u8], size: Size, interlaced: bool) {
    bytes[16..20].copy_from_slice(&size.0.to_be_bytes());
    bytes[20..24].copy_from_slice(&size.1.to_be_bytes());
    bytes[28] = u8::from(interlaced);
    let mut crc = !0u32;
    for &byte in &bytes[12..29] {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb88320 & 0u32.wrapping_sub(crc & 1));
        }
    }
    bytes[29..33].copy_from_slice(&(!crc).to_be_bytes());
}

#[test]
fn adam7_and_animation_with_separate_cover() {
    let mut bytes = png_bytes((1, 2), png::ColorType::Rgba, png::BitDepth::Eight, &[1, 2, 3, 4, 5, 6, 7, 8]);
    patch_header(&mut bytes, (2, 1), true);
    assert_eq!(decode(&bytes, 8).unwrap().rgba, [1, 2, 3, 4, 5, 6, 7, 8]);
    for cover in [true, false] {
        let mut bytes = vec![];
        let mut encoder = png::Encoder::new(&mut bytes, 2, 1);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_animated(2, 0).unwrap();
        encoder.set_sep_def_img(cover).unwrap();
        let mut writer = encoder.write_header().unwrap();
        if cover {
            writer.write_image_data(&[255; 8]).unwrap();
            writer.set_frame_dimension(1, 1).unwrap();
            writer.set_frame_position(1, 0).unwrap();
            writer.write_image_data(&[1, 2, 3, 4]).unwrap();
            writer.write_image_data(&[9; 4]).unwrap();
        } else {
            writer.write_image_data(&[0, 0, 0, 0, 1, 2, 3, 4]).unwrap();
            writer.write_image_data(&[9; 8]).unwrap();
        }
        writer.finish().unwrap();
        assert_eq!(decode(&bytes, 2).unwrap().rgba, [0, 0, 0, 0, 1, 2, 3, 4]);
        complete_only(&bytes);
    }
}

fn animated_gif() -> Vec<u8> {
    let mut bytes = vec![];
    let mut encoder = gif::Encoder::new(&mut bytes, 3, 2, &[255, 0, 0, 0, 0, 255]).unwrap();
    let mut frame = gif::Frame::from_indexed_pixels(2, 1, vec![0, 1], Some(1));
    frame.left = 1;
    frame.top = 1;
    encoder.write_frame(&frame).unwrap();
    encoder.write_frame(&gif::Frame::from_indexed_pixels(3, 2, vec![1; 6], None)).unwrap();
    encoder.into_inner().unwrap();
    bytes
}

#[test]
fn gif_composes_first_frame() {
    let bytes = animated_gif();
    let mut expected = [0; 24];
    expected[16..20].copy_from_slice(&[255, 0, 0, 255]);
    assert_eq!(decode(&bytes, 3).unwrap().rgba, expected);
    complete_only(&bytes);
}

fn webp_pixel(rgba: [u8; 4]) -> Vec<u8> {
    let mut bytes = vec![];
    image_webp::WebPEncoder::new(&mut bytes).encode(&rgba, 1, 1, image_webp::ColorType::Rgba8).unwrap();
    bytes
}

fn riff_chunk(id: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut bytes = id.to_vec();
    bytes.extend((data.len() as u32).to_le_bytes());
    bytes.extend(data);
    bytes.resize(bytes.len().next_multiple_of(2), 0);
    bytes
}

#[test]
fn webp_still_and_animation() {
    let pixel = [80, 31, 64, 123];
    let still = webp_pixel(pixel);
    assert_eq!(decode(&still, 1).unwrap().rgba, pixel);
    complete_only(&still);
    let mut data = b"WEBP".to_vec();
    data.extend(riff_chunk(b"VP8X", &[18, 0, 0, 0, 0, 0, 0, 0, 0, 0]));
    data.extend(riff_chunk(b"ANIM", &[0; 6]));
    for frame in [still, webp_pixel([0, 255, 0, 255])] {
        let mut body = vec![0; 16];
        body[15] = 2;
        body.extend(&frame[12..]);
        data.extend(riff_chunk(b"ANMF", &body));
    }
    let bytes = riff_chunk(b"RIFF", &data);
    assert_eq!(decode(&bytes, 1).unwrap().rgba, pixel);
    complete_only(&bytes);
}

fn segment(bytes: &mut Vec<u8>, marker: u8, data: &[u8]) {
    bytes.extend([255, marker]);
    bytes.extend((data.len() as u16 + 2).to_be_bytes());
    bytes.extend(data);
}

fn entropy(bytes: &mut Vec<u8>, mut bits: String) {
    while !bits.len().is_multiple_of(8) {
        bits.push('1');
    }
    for chunk in bits.as_bytes().as_chunks::<8>().0 {
        let v = u8::from_str_radix(std::str::from_utf8(chunk).unwrap(), 2).unwrap();
        bytes.push(v);
        if v == 255 {
            bytes.push(0);
        }
    }
}

fn jpeg_blocks(channels: u8, progressive: bool, adobe: Option<u8>, orientation: u8) -> Vec<u8> {
    let mut bytes = vec![255, 216];
    if orientation != 0 {
        let mut exif = b"Exif\0\0".to_vec();
        if orientation % 2 == 1 {
            exif.extend(b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0");
            exif.extend([orientation, 0]);
        } else {
            exif.extend(b"MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01");
            exif.extend([0, orientation]);
        }
        exif.extend([0; 6]);
        segment(&mut bytes, 225, &exif);
    }
    if let Some(transform) = adobe {
        let mut app = b"Adobe\0\x64\0\0\0\0".to_vec();
        app.push(transform);
        segment(&mut bytes, 238, &app);
    }
    let mut quant = vec![8; 65];
    quant[0] = 0;
    segment(&mut bytes, 219, &quant);
    let mut frame = vec![8, 0, 16, 0, 24, channels];
    let mut scan = vec![channels];
    for component in 1..=channels {
        frame.extend([component, 17, 0]);
        scan.extend([component, 0]);
    }
    segment(&mut bytes, if progressive { 194 } else { 192 }, &frame);
    let mut tables = vec![0; 17];
    tables[4] = 9;
    tables.extend(0..=8);
    tables.extend([16, 1]);
    tables.extend([0; 16]);
    segment(&mut bytes, 196, &tables);
    scan.extend([0, if progressive { 0 } else { 63 }, 0]);
    segment(&mut bytes, 218, &scan);
    let mut bits = String::new();
    let mut previous = 128i32;
    for value in [32, 64, 96, 128, 160, 192] {
        let delta = value - previous;
        previous = value;
        let n = delta.unsigned_abs().ilog2() as usize + 1;
        let magnitude = if delta < 0 { delta + (1 << n) - 1 } else { delta };
        bits.push_str(&format!("{n:04b}{magnitude:0n$b}"));
        if !progressive {
            bits.push('0');
        }
        for _ in 1..channels {
            bits.push_str(if progressive { "0000" } else { "00000" });
        }
    }
    entropy(&mut bytes, bits);
    if progressive {
        for component in 1..=channels {
            segment(&mut bytes, 218, &[1, component, 0, 1, 63, 0]);
            entropy(&mut bytes, "000000".to_owned());
        }
    }
    bytes.extend([255, 217]);
    bytes
}

#[test]
fn jpeg_modes_and_incomplete_scan() {
    for (channels, progressive, adobe, expected) in [(1, false, None, 32), (3, false, None, 32), (3, true, None, 32), (4, false, Some(0), 16), (4, false, Some(2), 112)] {
        let bytes = jpeg_blocks(channels, progressive, adobe, 0);
        let image = decode(&bytes, 32).unwrap();
        let delta = image.rgba[0].abs_diff(expected);
        assert!(delta <= 1, "{channels} {adobe:?} {:?}", &image.rgba[..4]);
        assert_eq!(image.rgba[3], 255);
        let reduced = decode(&bytes, 3).unwrap();
        assert_eq!((reduced.width, reduced.height, reduced.original), (3, 2, (24, 16)));
        assert!(reduced.rgba[0].abs_diff(expected) <= 1);
        complete_only(&bytes);
        let mut partial = bytes;
        partial.remove(partial.len() - 3);
        assert!(decode(&partial, 32).is_err(), "{channels} {progressive}");
        assert!(decode(&partial, 3).is_err());
    }
}

#[test]
fn bytes_after_the_first_complete_image_do_not_damage_it() {
    for image in [jpeg_blocks(1, false, None, 0), jpeg_blocks(3, true, None, 6), animated_gif()] {
        let expected = decode(&image, 32).unwrap();
        for tail in [b"\0".as_slice(), b"SEFH maker data \xff\xd9", b";", &image] {
            let actual = decode(&[&image, tail].concat(), 32).unwrap();
            assert_eq!((actual.width, actual.height, actual.original), (expected.width, expected.height, expected.original));
            assert_eq!(actual.rgba, expected.rgba);
        }
        assert!(decode(&[&image[..image.len() - 2], b"\0maker data".as_slice()].concat(), 32).is_err());
    }
}

#[test]
fn exif_rotates_and_mirrors_both_endian_orders() {
    let orders = [[1, 2, 3, 4, 5, 6], [3, 2, 1, 6, 5, 4], [6, 5, 4, 3, 2, 1], [4, 5, 6, 1, 2, 3], [1, 4, 2, 5, 3, 6], [4, 1, 5, 2, 6, 3], [6, 3, 5, 2, 4, 1], [3, 6, 2, 5, 1, 4]];
    for (index, order) in orders.into_iter().enumerate() {
        let image = decode(&jpeg_blocks(1, false, None, index as u8 + 1), 3).unwrap();
        assert_eq!(image.original, if index < 4 { (24, 16) } else { (16, 24) });
        assert_eq!((image.width, image.height), if index < 4 { (3, 2) } else { (2, 3) });
        for (&pixel, block) in image.rgba.as_chunks::<4>().0.iter().zip(order) {
            assert_eq!(pixel, [block * 32, block * 32, block * 32, 255]);
        }
    }
}

#[test]
#[ignore]
fn release_png_16mp_to_1024() {
    let mut data = vec![0; LIMIT];
    for (index, pixel) in data.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        *pixel = [index as u8, (index >> 12) as u8, (index >> 7) as u8, 193];
    }
    let bytes = png_bytes((4096, 4096), png::ColorType::Rgba, png::BitDepth::Eight, &data);
    drop(data);
    let start = std::time::Instant::now();
    let image = decode(&bytes, 1024).unwrap();
    let elapsed = start.elapsed();
    println!("PNG 4096x4096 ({} bytes) -> 1024x1024 in {elapsed:?}", bytes.len());
    assert_eq!((image.width, image.height), (1024, 1024));
    assert_eq!(&image.rgba[..4], &[2, 2, 48, 193]);
    assert!(elapsed < std::time::Duration::from_secs(1));
}

fn icon(entries: &[(u8, u8, u16, Vec<u8>)]) -> Vec<u8> {
    let mut bytes = vec![0, 0, 1, 0];
    bytes.extend((entries.len() as u16).to_le_bytes());
    let mut offset = 6 + entries.len() * 16;
    for (width, height, depth, data) in entries {
        bytes.extend([*width, *height, 0, 0, 1, 0]);
        bytes.extend(depth.to_le_bytes());
        bytes.extend((data.len() as u32).to_le_bytes());
        bytes.extend((offset as u32).to_le_bytes());
        offset += data.len();
    }
    for (_, _, _, data) in entries {
        bytes.extend(data);
    }
    bytes
}

fn bitmap(bits: u16) -> Vec<u8> {
    let mut data = vec![0; 40];
    data[0] = 40;
    data[4] = 3;
    data[8] = 4;
    data[12] = 1;
    data[14] = bits as u8;
    if bits <= 8 {
        data[32] = 2;
        data.extend([0, 0, 255, 0, 0, 255, 0, 0]);
    }
    for row in [[0, 1, 0], [1, 0, 1]] {
        if bits <= 8 {
            let mut packed = [0; 4];
            for (x, index) in row.into_iter().enumerate() {
                let b = x * bits as usize;
                packed[b / 8] |= index << (8 - bits as usize - b % 8);
            }
            data.extend(packed);
        } else {
            for index in row {
                data.extend(if index == 0 { [0, 0, 255] } else { [0, 255, 0] });
                if bits == 32 {
                    data.push(77);
                }
            }
            data.resize(data.len().next_multiple_of(4), 0);
        }
    }
    data.extend([128, 0, 0, 0, 64, 0, 0, 0]);
    data
}

#[test]
fn ico_bit_depths_rows_and_mask() {
    for bits in [1, 4, 8, 24, 32] {
        let bytes = icon(&[(3, 2, bits, bitmap(bits))]);
        let alpha = if bits == 32 { 77 } else { 255 };
        let image = decode(&bytes, 32).unwrap();
        assert_eq!(image.original, (3, 2));
        assert_eq!(image.rgba, [0, 255, 0, alpha, 255, 0, 0, 0, 0, 255, 0, alpha, 255, 0, 0, 0, 0, 255, 0, alpha, 255, 0, 0, alpha]);
        complete_only(&bytes);
    }
    let mut data = bitmap(32);
    for alpha in data[43..64].iter_mut().step_by(4) {
        *alpha = 0;
    }
    assert_eq!(decode(&icon(&[(3, 2, 32, data)]), 32).unwrap().rgba[3], 255);
}

#[test]
fn ico_prefers_nearest_sufficient_then_depth_and_skips_broken_entries() {
    let png = |side: u32| png_bytes((side, side), png::ColorType::Rgba, png::BitDepth::Eight, &vec![35; (side * side * 4) as usize]);
    let bytes = icon(&[(8, 8, 32, png(8)), (3, 2, 8, bitmap(8)), (3, 2, 32, bitmap(32)), (2, 2, 32, png(2))]);
    assert_eq!(decode(&bytes, 1).unwrap().original, (2, 2));
    assert_eq!(decode(&bytes, 3).unwrap().rgba[3], 77);
    assert_eq!(decode(&bytes, 4).unwrap().original, (8, 8));
    assert_eq!(decode(&bytes, 64).unwrap().original, (8, 8));
    complete_only(&icon(&[(8, 8, 32, png(8))]));
    let mut png_corrupt = png(3);
    png_corrupt.truncate(36);
    let mut bytes = icon(&[(3, 3, 32, png_corrupt), (3, 2, 24, bitmap(24))]);
    assert_eq!(decode(&bytes, 3).unwrap().original, (3, 2));
    bytes[18..22].fill(255);
    assert_eq!(decode(&bytes, 3).unwrap().original, (3, 2));
    for header in [0, 1, 16, 39, 41, 108, u32::MAX] {
        let mut bad = bitmap(32);
        bad[..4].copy_from_slice(&header.to_le_bytes());
        assert!(decode(&icon(&[(3, 2, 32, bad.clone())]), 3).is_err());
        let fallback = icon(&[(3, 2, 32, bad), (2, 2, 32, png(2))]);
        assert_eq!(decode(&fallback, 3).unwrap().original, (2, 2));
    }
}

#[test]
fn limits_precede_pixel_allocation() {
    let mut png = png_bytes((1, 1), png::ColorType::Grayscale, png::BitDepth::Eight, &[0]);
    patch_header(&mut png, (4097, 4096), false);
    let message = super::icon(&png).err().unwrap().to_string();
    assert!(syntra_core::phrase::pick(&message, true).contains("64 МиБ"));
    assert!(syntra_core::phrase::pick(&message, false).contains("Reduce the image dimensions"));
    let mut gif = animated_gif();
    gif[6..10].fill(255);
    let mut jpeg = jpeg_blocks(3, false, None, 0);
    let sof = jpeg.windows(2).position(|w| w == [255, 192]).unwrap();
    jpeg[sof + 5..sof + 9].fill(255);
    let mut webp = webp_pixel([0; 4]);
    webp[21..25].copy_from_slice(&0x0fff_ffffu32.to_le_bytes());
    let ico = icon(&[(1, 1, 32, png.clone())]);
    for bytes in [png, gif, jpeg, webp] {
        assert!(matches!(decode(&bytes, 1), Err(Error::TooLarge)), "{:?}", &bytes[..4]);
    }
    assert!(decode(&ico, 1).is_err());
    assert!(matches!(decode(&vec![0; LIMIT + 1], 1), Err(Error::TooLarge)));
    assert!(matches!(decode(b"unknown", 1), Err(Error::Unsupported)));
    assert!(matches!(decode(PNG, 0), Err(Error::InvalidData)));
}

#[test]
fn corrupt_image_diagnostic_is_localized() {
    let text = decode(PNG, 64).err().unwrap().to_string();
    assert!(syntra_core::phrase::pick(&text, false).contains("damaged"));
    assert!(syntra_core::phrase::pick(&text, true).contains("повреждено"));
}

#[test]
fn damaged_headers_and_payloads_do_not_panic() {
    let png = png_bytes((1, 1), png::ColorType::Indexed, png::BitDepth::One, &[0]);
    let mut invalid_crc = png.clone();
    let trns = png.windows(4).position(|v| v == b"tRNS").unwrap();
    invalid_crc[trns + 4] ^= 1;
    assert!(decode(&invalid_crc, 8).is_err());
    let mut progressive = jpeg_blocks(3, true, None, 0);
    let last = progressive.windows(2).rposition(|v| v == [255, 218]).unwrap();
    progressive.truncate(last);
    progressive.extend([255, 217]);
    assert!(decode(&progressive, 8).is_err());
    for mut bytes in [png, animated_gif(), webp_pixel([88; 4]), icon(&[(3, 2, 4, bitmap(4))]), jpeg_blocks(3, true, None, 4), jpeg_blocks(4, false, Some(2), 7)] {
        for index in 0..bytes.len() {
            for bit in 0..8 {
                bytes[index] ^= 1 << bit;
                if let Ok(image) = decode(&bytes, 8) {
                    assert!(image.width <= 8 && image.height <= 8);
                    assert_eq!(image.rgba.len(), (image.width * image.height * 4) as usize);
                }
                bytes[index] ^= 1 << bit;
            }
        }
    }
}

#[test]
fn ico_zero_means_256_and_core_header_uses_rgb_triples() {
    let mut core = vec![12, 0, 0, 0, 3, 0, 4, 0, 1, 0, 1, 0, 0, 0, 255, 0, 255, 0];
    core.extend(&bitmap(1)[48..]);
    let image = decode(&icon(&[(3, 2, 1, core)]), 3).unwrap();
    assert_eq!(image.rgba, decode(&icon(&[(3, 2, 1, bitmap(1))]), 3).unwrap().rgba);
    let png = png_bytes((256, 256), png::ColorType::Grayscale, png::BitDepth::One, &[255; 8192]);
    let image = decode(&icon(&[(0, 0, 1, png)]), 100).unwrap();
    assert_eq!(image.original, (256, 256));
    assert_eq!(image.rgba, vec![255; 40000]);
}
