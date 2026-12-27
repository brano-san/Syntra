#![allow(clippy::unwrap_used)]
use syntra_host::{frame::*, proto::*};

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
    let future = [MAGIC.as_slice(), &(NEWEST_VERSION + 1).to_le_bytes(), &u16::MAX.to_le_bytes()].concat();
    assert!(matches!(handshake_server(&future[..], &mut response), Err(FrameError::Version)));
    assert_eq!(response, b"SYNT\0\0");
    let mut hello = Vec::new();
    assert!(matches!(handshake_client(&response[..], &mut hello), Err(FrameError::Version)));
    assert_eq!(hello, [MAGIC.as_slice(), &OLDEST_VERSION.to_le_bytes(), &NEWEST_VERSION.to_le_bytes()].concat());
    assert_eq!(handshake_server(&b"SYNT\x01\0\x02\0"[..], Vec::new()).unwrap(), 2);
    assert_eq!(handshake_server(&b"SYNT\x01\0\x03\0"[..], Vec::new()).unwrap(), 3);
    assert_eq!(handshake_server(&b"SYNT\x04\0\x04\0"[..], Vec::new()).unwrap(), 4);
    assert_eq!(handshake_server(&hello[..], Vec::new()).unwrap(), NEWEST_VERSION);
    assert_eq!(handshake_client(&b"SYNT\x04\0"[..], Vec::new()).unwrap(), 4);
    assert_eq!(handshake_client(&b"SYNT\x01\0"[..], Vec::new()).unwrap(), 1);
}

#[test]
fn seeded_multiplexed_output_and_eof_at_every_offset() {
    let rounds = std::env::var("SYNTRA_TEST_ROUNDS").map_or(8, |n| n.parse::<u32>().unwrap());
    let mut seed = 0x857a_619du32;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    for _ in 0..rounds {
        let mut bytes = Vec::new();
        let mut frames = Vec::new();
        let mut boundaries = vec![0];
        for i in 0..8 {
            let process = ProcessId(1 + next() % 3);
            let pipe = if next() & 1 == 0 { Pipe::Stderr } else { Pipe::Stdout };
            let msg = FromHost::Output { process, pipe, bytes: Payload(vec![i; (1 + next() % 32) as usize]) };
            write_frame(&mut bytes, &msg, &mut Vec::new()).unwrap();
            frames.push(msg);
            boundaries.push(bytes.len());
        }
        for end in 0..=bytes.len() {
            let mut decoder = Decoder::default();
            let mut actual = Vec::<FromHost>::new();
            let mut pos = 0;
            while pos < end {
                let to = end.min(pos + (next() as usize % 41) + 1);
                decoder.feed(&bytes[pos..to], |v| actual.push(v)).unwrap();
                pos = to;
            }
            let complete = boundaries.partition_point(|&offset| offset <= end) - 1;
            assert_eq!(actual, frames[..complete]);
            if end == boundaries[complete] {
                decoder.finish().unwrap();
            } else {
                assert!(matches!(decoder.finish(), Err(FrameError::Truncated)));
            }
        }
    }
}

#[test]
fn bad_prefix_or_suffix_stops_at_the_first_invalid_frame() {
    let mut frame = Vec::new();
    write_frame(&mut frame, &ToHost::Ping { nonce: 3 }, &mut Vec::new()).unwrap();
    let garbage = [255; 4];
    for (bytes, count) in [([&garbage[..], &frame].concat(), 0), ([&frame[..], &garbage].concat(), 1)] {
        let mut decoder = Decoder::default();
        let mut seen = 0;
        assert!(matches!(decoder.feed::<ToHost>(&bytes, |_| seen += 1), Err(FrameError::Length(_))));
        assert_eq!(seen, count);
        assert!(matches!(decoder.finish(), Err(FrameError::Poisoned)));
    }
    for end in 0..8 {
        assert!(matches!(handshake_server(&b"SYNT\x01\0\x01\0"[..end], Vec::new()), Err(FrameError::Io(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof));
    }
    assert!(matches!(handshake_server(&b"nope\x01\0\x01\0"[..], Vec::new()), Err(FrameError::Magic)));
}

#[test]
fn server_reports_interrupted_input_before_and_during_goodbye() {
    let mut bytes = b"SYNT\x01\0\x01\0".to_vec();
    write_frame(&mut bytes, &ToHost::Ping { nonce: 42 }, &mut Vec::new()).unwrap();
    write_frame(&mut bytes, &ToHost::Goodbye { grace_ms: 0 }, &mut Vec::new()).unwrap();
    for end in 0..bytes.len() {
        let input = std::io::Cursor::new(bytes[..end].to_vec());
        assert!(matches!(syntra_host::server::serve(input, std::io::sink()), Err(FrameError::Io(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof));
    }
    syntra_host::server::serve(std::io::Cursor::new(bytes), std::io::sink()).unwrap();
}

#[test]
fn slow_consumer_drains_all_pending_control_frames_in_order() {
    let (to_host, input) = crossbeam_channel::bounded(257);
    let (output, from_host) = crossbeam_channel::bounded(0);
    let server = std::thread::spawn(move || syntra_host::server::serve_channels(input, output));
    let next = || from_host.recv_timeout(std::time::Duration::from_secs(2)).unwrap();
    assert!(matches!(next(), FromHost::Welcome { .. }));
    for nonce in 0..256 {
        to_host.send(ToHost::Ping { nonce }).unwrap();
    }
    std::thread::sleep(std::time::Duration::from_millis(1250));
    to_host.send(ToHost::Goodbye { grace_ms: 0 }).unwrap();
    for nonce in 0..256 {
        assert_eq!(next(), FromHost::Pong { nonce });
    }
    assert_eq!(next(), FromHost::Drained { cleanup: Cleanup::Complete });
    server.join().unwrap().unwrap();
}

#[test]
fn shutdown_deadline_covers_a_full_control_queue_and_blocked_welcome() {
    let (to_host, input) = crossbeam_channel::bounded(257);
    let (output, from_host) = crossbeam_channel::bounded(0);
    let (finished, result) = crossbeam_channel::bounded(1);
    std::thread::spawn(move || {
        let _ = finished.send(syntra_host::server::serve_channels(input, output));
    });
    for nonce in 0..256 {
        to_host.send(ToHost::Ping { nonce }).unwrap();
    }
    to_host.send(ToHost::Goodbye { grace_ms: 0 }).unwrap();
    assert!(matches!(result.recv_timeout(std::time::Duration::from_secs(2)).unwrap(), Err(FrameError::Io(e)) if e.kind() == std::io::ErrorKind::TimedOut));
    assert_eq!(from_host.recv_timeout(std::time::Duration::from_secs(1)), Err(crossbeam_channel::RecvTimeoutError::Disconnected));
}

#[test]
fn unread_control_backlog_handles_eof_and_has_a_hard_limit() {
    for count in [256, 512] {
        let (to_host, input) = crossbeam_channel::bounded(count);
        let (output, from_host) = crossbeam_channel::bounded(0);
        let (finished, result) = crossbeam_channel::bounded(1);
        for nonce in 0..count {
            to_host.send(ToHost::Ping { nonce: nonce as u64 }).unwrap();
        }
        drop(to_host);
        std::thread::spawn(move || {
            let _ = finished.send(syntra_host::server::serve_channels(input, output));
        });
        let outcome = result.recv_timeout(std::time::Duration::from_secs(2)).unwrap();
        if count == 256 {
            outcome.unwrap();
        } else {
            assert!(matches!(outcome, Err(FrameError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock));
        }
        assert_eq!(from_host.recv_timeout(std::time::Duration::from_secs(1)), Err(crossbeam_channel::RecvTimeoutError::Disconnected));
    }
}
