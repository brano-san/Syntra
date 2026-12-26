#![allow(clippy::unwrap_used)]
use syntra::runtime::{decode_image, ports::Error};

#[test]
fn icon_directory_and_embedded_size_must_agree() {
    let mut png = Vec::new();
    png::Encoder::new(&mut png, 1, 1).write_header().unwrap().write_image_data(&[42]).unwrap();
    let mut icon = vec![0, 0, 1, 0, 1, 0, 2, 1, 0, 0, 1, 0, 32, 0];
    icon.extend((png.len() as u32).to_le_bytes());
    icon.extend(22u32.to_le_bytes());
    icon.extend(png);
    assert!(decode_image(&icon, 16).is_err());
    icon[6] = 1;
    assert_eq!(decode_image(&icon, 16).unwrap().original, (1, 1));
    for n in 0..icon.len() {
        assert!(decode_image(&icon[..n], 16).is_err());
    }
}

#[test]
fn large_directory_stops_at_total_pixel_budget() {
    let count = 4096u16;
    let offset = 6 + u32::from(count) * 16;
    let mut icon = vec![0, 0, 1, 0];
    icon.extend(count.to_le_bytes());
    for _ in 0..count {
        icon.extend([0, 0, 0, 0, 1, 0, 32, 0]);
        icon.extend(1u32.to_le_bytes());
        icon.extend(offset.to_le_bytes());
    }
    assert!(decode_image(&icon[..icon.len() - 1], 32).is_err());
    icon.push(0);
    assert!(matches!(decode_image(&icon, 32), Err(Error::TooLarge)));
}

#[test]
fn animated_image_uses_first_frame_and_checks_canvas_before_scaling() {
    let mut data = Vec::new();
    let mut encoder = gif::Encoder::new(&mut data, 1, 1, &[10, 20, 30, 40, 50, 60]).unwrap();
    for i in 0..128 {
        encoder.write_frame(&gif::Frame::from_indexed_pixels(1, 1, vec![i % 2], None)).unwrap();
    }
    encoder.into_inner().unwrap();
    assert_eq!(decode_image(&data, 1).unwrap().rgba, [10, 20, 30, 255]);
    for end in 0..32 {
        assert!(decode_image(&data[..end], 1).is_err());
    }
    for (width, height) in [(4097u16, 4096u16), (65535, 65535)] {
        data[6..8].copy_from_slice(&width.to_le_bytes());
        data[8..10].copy_from_slice(&height.to_le_bytes());
        assert!(matches!(decode_image(&data, 1), Err(Error::TooLarge)));
    }
}

#[test]
fn seeded_animation_sizes_keep_the_advertised_canvas_and_first_frame() {
    let rounds = std::env::var("SYNTRA_TEST_ROUNDS").map_or(16, |n| n.parse::<u32>().unwrap());
    let mut seed = 0x75af_13b9u32;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    for _ in 0..rounds {
        let w = (next() % 32 + 1) as u16;
        let h = (next() % 32 + 1) as u16;
        let side = next() % 32 + 1;
        let mut bytes = Vec::new();
        let mut encoder = gif::Encoder::new(&mut bytes, w, h, &[11, 22, 33, 99, 88, 77]).unwrap();
        for index in 0..2 {
            encoder.write_frame(&gif::Frame::from_indexed_pixels(w, h, vec![index; usize::from(w * h)], None)).unwrap();
        }
        encoder.into_inner().unwrap();
        let image = decode_image(&bytes, side).unwrap();
        assert_eq!(image.original, (u32::from(w), u32::from(h)));
        assert_eq!(image.width.max(image.height), side.min(u32::from(w.max(h))));
        assert_eq!(image.rgba.len(), (image.width * image.height * 4) as usize);
        assert!(image.rgba.as_chunks::<4>().0.iter().all(|p| *p == [11, 22, 33, 255]));
    }
}
