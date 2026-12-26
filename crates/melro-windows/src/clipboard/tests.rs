use super::*;
#[test]
fn png_to_dib_and_back_preserves_alpha_and_orientation() {
    let pixels = [1, 2, 3, 4, 50, 60, 70, 80, 10, 40, 90, 255, 255, 100, 10, 0];
    let mut png = Vec::new();
    let mut encoder = png::Encoder::new(&mut png, 2, 2);
    encoder.set_color(png::ColorType::Rgba);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(&pixels).unwrap();
    writer.finish().unwrap();
    let bytes = dib(&png).unwrap();
    assert_eq!(&bytes[124..128], &[90, 40, 10, 255]);
    assert_eq!(from_dib(&bytes).unwrap().rgba, pixels);
    for n in 0..bytes.len() {
        assert!(from_dib(&bytes[..n]).is_none());
    }
}

#[test]
fn padded_top_down_24bit() {
    let mut b = vec![0; 40];
    b[0] = 40;
    b[4] = 1;
    b[8..12].copy_from_slice(&(-2i32).to_le_bytes());
    b[14] = 24;
    b.extend([1, 2, 3, 0, 4, 5, 6, 0]);
    assert_eq!(from_dib(&b).unwrap().rgba, [3, 2, 1, 255, 6, 5, 4, 255]);
}
