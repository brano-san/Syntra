use super::*;

#[test]
fn review_writer_can_open_between_background_read_steps() {
    use std::{sync::mpsc::sync_channel, time::Duration};
    use windows::Win32::UI::WindowsAndMessaging::*;
    let (ready, wait) = sync_channel(0);
    let reader = std::thread::spawn(move || {
        // SAFETY: The worker opens and closes the clipboard without reading or changing its contents.
        unsafe {
            let hwnd = CreateWindowExW(Default::default(), w!("STATIC"), None, WS_CHILD, 0, 0, 0, 0, Some(HWND_MESSAGE), None, None, None).unwrap();
            let guard = Open::read(hwnd).unwrap();
            ready.send(()).unwrap();
            std::thread::sleep(Duration::from_millis(2));
            drop(guard);
            DestroyWindow(hwnd).unwrap();
        }
    });
    wait.recv().unwrap();
    let opened = Open::write(HWND::default()).is_some();
    reader.join().unwrap();
    assert!(opened);
    let active = Claim::acquire(false).unwrap();
    let start = Instant::now();
    assert!(Claim::acquire(true).is_none());
    assert!(start.elapsed() < Duration::from_secs(1));
    drop(active);
    let writer = Claim::acquire(true).unwrap();
    assert!(Claim::acquire(false).is_none());
    drop(writer);
    assert!(Claim::acquire(false).is_some());
}

#[test]
fn review_unreadable_advertised_data_is_not_an_empty_clipboard() {
    assert!(!Snapshot::default().convert().failed);
    assert!(Snapshot { offered: true, ..Default::default() }.convert().failed);
    assert!(Snapshot { offered: true, image: vec![0; 20], ..Default::default() }.convert().failed);
    assert!(!Snapshot { offered: true, text: utf16("ok\0"), ..Default::default() }.convert().failed);
}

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

fn utf16(value: &str) -> Vec<u8> {
    value.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

#[test]
fn temporary_contention_is_retried_and_continuous_contention_expires() {
    use std::time::{Duration, Instant};
    let start = Instant::now();
    let mut attempts = 0;
    let result = retry_open(|| {
        attempts += 1;
        (start.elapsed() >= Duration::from_millis(50)).then_some(42)
    });
    assert_eq!(result, Some(42));
    assert!(attempts > 1);
    let start = Instant::now();
    assert_eq!(retry_open(|| None::<()>), None);
    assert!(start.elapsed() >= Duration::from_millis(150));
}

#[test]
fn snapshot_decodes_all_formats_and_checks_limits() {
    let text = utf16("Привет 🙂\0ignored");
    let len = "Привет 🙂".len();
    assert!(decode_text(&text, len - 1).is_none());
    assert_eq!(decode_text(&text, len).as_deref(), Some("Привет 🙂"));
    let mut files = vec![0; 20];
    files[0] = 20;
    files[16] = 1;
    files.extend(utf16("C:\\一.txt\0D:\\🙂.png\0\0"));
    let mut image = vec![0; 44];
    image[0] = 40;
    image[4] = 1;
    image[8] = 1;
    image[14] = 24;
    image[40] = 200;
    let content = Snapshot { text, files, image, ..Default::default() }.convert();
    assert_eq!(content.files, [PathBuf::from("C:\\一.txt"), PathBuf::from("D:\\🙂.png")]);
    let mut png = content.png.unwrap();
    assert_eq!(from_dib(&dib(&png).unwrap()).unwrap().rgba, [0, 0, 200, 255]);
    png[16..20].copy_from_slice(&8192u32.to_be_bytes());
    png[20..24].copy_from_slice(&8192u32.to_be_bytes());
    assert_eq!(png_dimensions(&png), Some((8192, 8192)));
    png[23] = 1;
    assert!(png_dimensions(&png).is_none());
}

#[test]
fn malformed_file_list_is_rejected() {
    let mut bytes = vec![0; 20];
    bytes[0] = 20;
    bytes.extend(b"abc");
    assert!(paths(&bytes).is_none());
    bytes.extend([0, 0]);
    assert_eq!(paths(&bytes).unwrap(), [PathBuf::from("abc")]);
    bytes[0] = 255;
    assert!(paths(&bytes).is_none());
}

#[test]
fn raw_handle_copy_is_chunked_and_checked_before_allocation() {
    let source = vec![42u8; 16 * CHUNK];
    let mut bytes = Vec::new();
    let mut peak = std::time::Duration::ZERO;
    // SAFETY: The owned global handle remains valid throughout the copy.
    unsafe {
        let h = global(&source).unwrap();
        assert_eq!(copy_chunk(*h, &mut bytes, CHUNK), None);
        assert_eq!(bytes.capacity(), 0);
        let len = GlobalSize(*h);
        for i in 0..len.div_ceil(CHUNK) {
            let start = std::time::Instant::now();
            let done = copy_chunk(*h, &mut bytes, len).unwrap();
            peak = peak.max(start.elapsed());
            assert_eq!(bytes.len(), len.min(CHUNK * (i + 1)));
            assert_eq!(done, bytes.len() == len);
        }
    }
    assert_eq!(&bytes[..source.len()], source);
    eprintln!("Slowest 1 MiB clipboard copy {peak:?}");
}
