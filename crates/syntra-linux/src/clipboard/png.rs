pub const MAX_BYTES: usize = 64 << 20;

pub fn valid_png(bytes: &[u8]) -> bool {
    let Some(header) = bytes.get(..24) else {
        return false;
    };
    if bytes.len() > MAX_BYTES || !header.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR") {
        return false;
    }
    let dimensions = header[16..].as_chunks::<4>().0;
    let pixels = u64::from(u32::from_be_bytes(dimensions[0])) * u64::from(u32::from_be_bytes(dimensions[1]));
    (1..=64 << 20).contains(&pixels)
}
