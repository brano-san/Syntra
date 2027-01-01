#![allow(clippy::unwrap_used)]
use super::*;
use serde_json::json;
use syntra_core::target::Target;

const SESSION: &str = "12345678-1000-4000-8000-000000000001";
const USER: &str = "12345678-1000-4000-8000-000000000002";
const NEXT: &str = "12345678-1000-4000-8000-000000000003";

fn parser() -> Parser {
    let target = Target::wsl("isolated", "Example", "dev");
    Format::Qwen.preview(TargetPath { target, path: format!("projects/-work/chats/{SESSION}.jsonl").into() }, 1, 0)
}

#[test]
fn qwen_file_links_follow_target_style_and_reject_nonlocal_or_ambiguous_paths() {
    for uri in ["file://E:/work/Тест файл.md", "file:///E:/work/%D0%A2%D0%B5%D1%81%D1%82%20файл.md"] {
        assert_eq!(resource_path(uri, PathStyle::Windows, None).as_deref(), Some(r"E:\work\Тест файл.md"));
        assert_eq!(resource_path(uri, PathStyle::Posix, None), None);
    }
    assert_eq!(resource_path("file:///work/cat%20photo.png", PathStyle::Posix, Some("cat photo.png")).as_deref(), Some("/work/cat photo.png"));
    for uri in ["https://example.test/a", "file://host/a", "file:////host/a", "file://relative", "file:///work/../x", "file:///work/%2E%2E/x", "file:///work/%2Fetc", "file:///work/%00a", "file:///work/file?query", "file:///work/name%"] {
        for style in [PathStyle::Windows, PathStyle::Posix] {
            assert!(resource_path(uri, style, None).is_none());
        }
    }
}

#[test]
fn qwen_project_links_preserve_literal_percent_sequences() {
    assert_eq!(resource_path("file://E:/work/a%20b.txt", PathStyle::Windows, Some("a%20b.txt")).as_deref(), Some(r"E:\work\a%20b.txt"));
    assert_eq!(resource_path("file://E:/work/100%.txt", PathStyle::Windows, None).as_deref(), Some(r"E:\work\100%.txt"));
    assert_eq!(resource_path("file:///work/a%20b.txt", PathStyle::Posix, Some("a%20b.txt")).as_deref(), Some("/work/a%20b.txt"));
}

#[test]
fn qwen_http_link_chunks_merge_by_source_and_keep_attachment_only_users() {
    let mut replay = Replay::new(&parser().preview);
    let chunk = |source, content| json!({"sessionUpdate":"user_message_chunk","_meta":{"qwenTranscript":{"sourceRecordIds":[source]}},"content":content});
    replay.update(&chunk(USER, json!({"type":"text","text":"Read this"}))).unwrap();
    for _ in 0..2 {
        replay.update(&chunk(USER, json!({"type":"resource_link","name":"read.md","uri":"file:///work/read.md","mimeType":"text/markdown"}))).unwrap();
    }
    replay.update(&chunk(NEXT, json!({"type":"resource_link","name":"a.png","uri":"file:///work/a.png","mimeType":"image/png"}))).unwrap();
    let records = &replay.parser.records;
    assert_eq!(records.len(), 2);
    assert!(matches!(&records[0].1,Record::User{text,attachments,..} if text.as_ref()=="Read this" && attachments.len()==1 && attachments[0].media_type=="text/markdown"));
    assert!(matches!(&records[1].1,Record::User{text,attachments,..} if text.is_empty() && attachments.len()==1 && attachments[0].image));
    assert_eq!(replay.parser.warnings, 0);
}

#[test]
fn qwen_jsonl_links_preserve_local_references_without_promoting_remote_uris_or_attachment_ids() {
    let mut parser = parser();
    let row = json!({"sessionId":SESSION,"type":"user","uuid":USER,"cwd":"/work","message":{"role":"user","parts":[{"text":"Read this"}]},"systemPayload":{"resourceLinks":[
        {"type":"resource_link","name":"one","uri":"file:///work/a.txt","mimeType":"text/plain"},
        {"type":"resource_link","name":"two","uri":"https://example.test/b.txt"},
        {"type":"resource_link","name":"three","attachmentId":"opaque"}
    ]}});
    parser.line(&serde_json::to_vec(&row).unwrap()).unwrap();
    let archive = parser.import().unwrap();
    assert_eq!(archive.warnings, 2);
    assert_eq!(archive.records.len(), 1);
    assert!(
        matches!(&archive.records[0].1,Record::User{text,attachments,..} if text.starts_with("Read this") && !text.contains("example.test") && attachments.len()==1 && attachments[0].source.path.as_ref()=="/work/a.txt" && attachments[0].source.target==archive.preview.file.target)
    );
}

#[test]
fn qwen_links_decode_encoded_folders_and_keep_hashes_in_literal_paths() {
    for (uri, style, name, expected) in [
        ("file:///home/dev/My%20Project/notes.md", PathStyle::Posix, "notes.md", Some("/home/dev/My Project/notes.md")),
        ("file:///home/%D0%A2%D0%B5%D1%81%D1%82/notes.md", PathStyle::Posix, "notes.md", Some("/home/Тест/notes.md")),
        ("file:///home/dev/100%/notes.md", PathStyle::Posix, "notes.md", Some("/home/dev/100%/notes.md")),
        ("file:///home/My Project/a%20b/notes.md", PathStyle::Posix, "notes.md", Some("/home/My Project/a%20b/notes.md")),
        ("file:///home/dev/C#/What?/App.cs", PathStyle::Posix, "App.cs", Some("/home/dev/C#/What?/App.cs")),
        ("file:///home/dev/notes.md#L10", PathStyle::Posix, "notes.md", None),
        ("file://E:/C#/App.cs", PathStyle::Windows, "App.cs", Some(r"E:\C#\App.cs")),
        ("file://E:/work/notes.md#L10", PathStyle::Windows, "notes.md", None),
        ("file://E:/work/what?/a.md", PathStyle::Windows, "a.md", None),
        ("file:///E:/C#/App.cs", PathStyle::Windows, "App.cs", None),
    ] {
        assert_eq!(resource_path(uri, style, Some(name)).as_deref(), expected, "{uri}");
    }
}
