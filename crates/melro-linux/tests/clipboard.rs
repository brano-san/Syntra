#[path = "../src/clipboard/png.rs"]
mod png;
use png::valid_png;

#[test]
fn clipboard_rejects_truncated_headers_and_excessive_dimensions() {
    let mut image = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    image.extend(8192u32.to_be_bytes());
    image.extend(8192u32.to_be_bytes());
    assert!(valid_png(&image));
    assert!(!valid_png(&image[..23]));
    for (width, height) in [(0u32, 1u32), (1, 0), (8193, 8192), (u32::MAX, u32::MAX)] {
        image[16..20].copy_from_slice(&width.to_be_bytes());
        image[20..24].copy_from_slice(&height.to_be_bytes());
        assert!(!valid_png(&image));
    }
}
