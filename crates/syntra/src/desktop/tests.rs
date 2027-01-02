#![allow(clippy::unwrap_used, clippy::panic)]
use super::*;

#[test]
fn same_basename_keeps_extension_and_never_reuses_destination() {
    let a = upload_name("my photo.png").unwrap();
    assert!(a.ends_with("-my photo.png"));
    assert_ne!(a, upload_name("my photo.png").unwrap());
    assert!(upload_name("../image.png").is_err());
    assert!(upload_name("nested\\image.png").is_err());
}

#[test]
fn only_documents_open_directly() {
    let path = std::env::temp_dir().join(upload_name("source file.txt").unwrap());
    for bytes in [&b"MZ00"[..], b"#!/bin/sh", b"\x7fELF"] {
        std::fs::write(&path, bytes).unwrap();
        assert!(!open_document(&path));
    }
    std::fs::write(&path, b"plain text").unwrap();
    assert!(open_document(&path));
    let video = path.with_extension("mp4");
    for (bytes, opens) in [(&b"\0\0\0\x20ftypisom"[..], true), (b"MZ00", false), (b"#!/bin/sh", false)] {
        std::fs::write(&video, bytes).unwrap();
        assert_eq!(open_document(&video), opens);
    }
    std::fs::remove_file(video).unwrap();
    for extension in ["exe", "EXE", "msc", "cpl", "desktop", "cmd", "js", "lnk", "py", ""] {
        let other = path.with_extension(extension);
        std::fs::rename(&path, &other).unwrap();
        assert!(!open_document(&other));
        std::fs::rename(other, &path).unwrap();
    }
    std::fs::remove_file(path).unwrap();
}

#[cfg(unix)]
#[test]
fn the_executable_bit_blocks_only_texts_that_can_be_scripts() {
    use std::os::unix::fs::PermissionsExt;
    let path = std::env::temp_dir().join(upload_name("report.pdf").unwrap());
    let write = |path: &Path, bytes: &[u8]| {
        std::fs::write(path, bytes).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o777)).unwrap();
    };
    write(&path, b"%PDF-1.7");
    assert!(open_document(&path) && !executable_text(&path));
    for bytes in [&b"\x7fELF"[..], b"#!/bin/sh"] {
        write(&path, bytes);
        assert!(!open_document(&path));
    }
    std::fs::remove_file(&path).unwrap();
    let text = path.with_extension("txt");
    write(&text, b"plain text");
    assert!(!open_document(&text) && executable_text(&text));
    std::fs::remove_file(text).unwrap();
}

#[test]
fn a_file_manager_failure_is_not_reported_as_shown() {
    let shown = syntra_core::phrase::pick(EXECUTABLE_SHOWN, false).into_owned();
    let failed = syntra_core::phrase::pick(EXECUTABLE_HIDDEN, false).into_owned();
    assert!(shown.contains("shows it in the file manager"));
    assert!(!failed.contains("shows it") && failed.contains("could not show it"));
}

#[test]
fn a_document_that_could_run_is_revealed_with_an_explanation() {
    let path = std::env::temp_dir().join(upload_name("attributes.rs").unwrap());
    std::fs::write(&path, "#![allow(dead_code)]\n").unwrap();
    let revealed = std::cell::Cell::new(0);
    let show = |_: &Path, _: &'static str| {
        revealed.set(revealed.get() + 1);
        true
    };
    let message = open_or_reveal(&path, |_, _| panic!("opened directly"), show).unwrap_err().to_string();
    assert!(message.contains("shown in its folder"), "{message}");
    assert_eq!(revealed.get(), 1);
    let failed = open_or_reveal(&path, |_, _| panic!("opened directly"), |_, _| false).unwrap_err().to_string();
    assert!(!failed.contains("shown in its folder"), "{failed}");
    std::fs::write(&path, "fn main() {}\n").unwrap();
    assert!(open_or_reveal(&path, |_, _| true, |_, _| panic!("revealed a document")).is_ok());
    std::fs::remove_file(path).unwrap();
}
