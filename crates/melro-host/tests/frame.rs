#![allow(clippy::unwrap_used)]
use melro_host::{frame::*, proto::*};

#[test]
fn fragmented_and_coalesced() {
    let mut bytes = Vec::new();
    let mut scratch = Vec::new();
    let expected = [ToHost::Ping { nonce: u64::MAX }, ToHost::Stdin { process: ProcessId(1), bytes: Payload(vec![17; 317]) }, ToHost::Goodbye { grace_ms: 3 }];
    for msg in &expected {
        write_frame(&mut bytes, msg, &mut scratch).unwrap()
    }
    for n in 1..=bytes.len() {
        let mut decoder = Decoder::default();
        let mut actual = Vec::<ToHost>::new();
        for part in bytes.chunks(n) {
            decoder.feed(part, |msg| actual.push(msg)).unwrap()
        }
        decoder.finish().unwrap();
        assert_eq!(actual, expected);
    }
}

#[test]
fn bad_frames_are_fatal() {
    let mut tiny = Vec::new();
    let mut sent = Vec::new();
    let excessive = "x".repeat(MAX_FRAME + 100);
    assert!(matches!(write_frame(&mut sent, &excessive, &mut tiny), Err(FrameError::Length(_))));
    assert!(sent.is_empty());
    assert!(tiny.len() <= MAX_FRAME + 4);
    for size in [0, MAX_FRAME as u32 + 1, u32::MAX] {
        let prefix = size.to_le_bytes();
        let mut decoder = Decoder::default();
        assert!(matches!(decoder.feed::<ToHost>(&prefix, |_| {}), Err(FrameError::Length(_))));
        assert!(matches!(decoder.feed::<ToHost>(&[1], |_| {}), Err(FrameError::Poisoned)));
        let mut buf = Vec::new();
        assert!(matches!(read_frame::<ToHost>(&prefix[..], &mut buf), Err(FrameError::Length(_))));
        assert_eq!(buf.capacity(), 0);
    }
    let mut decoder = Decoder::default();
    decoder.feed::<u8>(&[2, 0, 0, 0, 1], |_| {}).unwrap();
    assert!(matches!(decoder.finish(), Err(FrameError::Truncated)));
    assert!(matches!(read_frame::<u8>(&[2, 0, 0, 0, 1, 1][..], &mut Vec::new()), Err(FrameError::Trailing)));
}

#[test]
fn mismatch_refused_before_codec() {
    let mut response = Vec::new();
    assert!(matches!(handshake_server(&b"MLRO\x02\0\x06\0"[..], &mut response), Err(FrameError::Version)));
    assert_eq!(response, b"MLRO\0\0");
    let mut hello = Vec::new();
    assert!(matches!(handshake_client(&response[..], &mut hello), Err(FrameError::Version)));
    assert_eq!(hello, b"MLRO\x01\0\x01\0");
}
