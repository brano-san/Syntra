#![allow(clippy::unwrap_used, clippy::panic)]
use super::*;
use syntra_core::target::Target;

const ID: &str = "12345678-1000-4000-8000-000000000001";

#[test]
fn every_provider_decides_how_history_is_handled() {
    for provider in ProviderKind::ALL {
        let Capability::Local { format, resume: Resume::NewThread } = capability(provider) else {
            assert!(matches!(capability(provider), Capability::Unsupported { reason } if !reason.trim().is_empty()));
            continue;
        };
        let (file, data) = match format {
            Format::Claude => (format!("projects/-sandbox-project/{ID}.jsonl"), include_str!("../../fixtures/claude/history.jsonl")),
            Format::Codex => (format!("sessions/2026/01/01/rollout-2026-01-01T10-00-00-{ID}.jsonl"), include_str!("../../fixtures/codex/history.jsonl")),
        };
        assert!(format.discover(&file, false));
        assert!(!format.discover("projects/../auth.json", false));
        assert_eq!(format.page(8), 8..16);
        let mut parser = format.preview(TargetPath { target: Target::Local, path: file.into() }, 1, data.len() as u64);
        for line in data.lines() {
            parser.line(line.as_bytes()).unwrap();
        }
        parser.line(b"{bad").unwrap();
        let archive = parser.import().unwrap();
        assert_eq!(archive.preview.provider, provider);
        assert_eq!(archive.preview.title, "**Hello**");
        assert_eq!(archive.preview.count, Some(2));
        assert_eq!(archive.preview.at_ms, 1767261600123);
        assert_eq!(archive.warnings, 1);
        assert!(matches!(archive.records.as_slice(), [(_,Record::User{..}),(_,Record::Tool{..}),(_,Record::Result{..}),(_,Record::Assistant{text,..})] if text == "_Answer_"));
    }
}

#[test]
fn offset_time_and_damaged_history_have_no_fabricated_date() {
    assert_eq!(timestamp("2026-01-01T13:00:00.123+03:00"), Some(1767261600123));
    assert_eq!(timestamp("2026-02-29T13:00:00Z"), None);
    assert_eq!(timestamp(""), None);
}

#[test]
fn local_media_attaches_to_adjacent_codex_message_without_replaying_it() {
    let file = format!("sessions/2026/01/01/rollout-2026-01-01T10-00-00-{ID}.jsonl");
    let data = include_str!("../../fixtures/codex/history.jsonl");
    let mut lines = data.lines();
    let header = lines.next().unwrap();
    let event = r#"{"type":"event_msg","payload":{"type":"user_message","message":"**Hello**","local_images":["/sandbox/missing.png"],"local_audio":["/sandbox/voice.wav"]}}"#;
    let message = lines.nth(1).unwrap();
    for records in [[header, event, message], [header, message, event]] {
        let mut parser = Format::Codex.preview(TargetPath { target: Target::Local, path: file.as_str().into() }, 1, 0);
        for line in records {
            parser.line(line.as_bytes()).unwrap();
        }
        let archive = parser.import().unwrap();
        assert_eq!(archive.preview.count, Some(1));
        assert!(matches!(archive.records.as_slice(), [(_,Record::User{attachments,..})] if attachments.len()==2 && attachments[0].image && attachments[1].source.path.as_ref()=="/sandbox/voice.wav"));
    }
}
