#![allow(clippy::unwrap_used)]
use super::*;

#[test]
fn qwen_command_credit_handles_split_utf8_and_multiple_commands() {
    let (send, commands) = bounded(2);
    let (cancel, stop) = bounded(0);
    let mut writer = Commands { line: Vec::new(), send, stop };
    let line = "{\"question\":\"ответ\"}";
    for byte in line.as_bytes() {
        writer.write_all(&[*byte]).unwrap();
    }
    assert!(commands.is_empty());
    writer.write_all(b"\n{}\n").unwrap();
    assert_eq!(commands.try_recv().unwrap(), line.as_bytes());
    assert_eq!(commands.try_recv().unwrap(), b"{}");
    drop(cancel);
    assert!(writer.write_all(b"{}\n").is_err());
    assert!(commands.is_empty());
}

#[test]
fn qwen_pending_writer_unblocks_on_cancellation_even_when_the_reader_is_full() {
    let (send, _commands) = bounded(0);
    let (cancel, stop) = bounded(0);
    let mut writer = Commands { line: Vec::new(), send, stop };
    let worker = thread::spawn(move || writer.write_all(b"{}\n"));
    drop(cancel);
    assert_eq!(worker.join().unwrap().unwrap_err().kind(), io::ErrorKind::BrokenPipe);
}
