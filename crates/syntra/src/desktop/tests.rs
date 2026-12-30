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
    for extension in ["exe", "EXE", "msc", "cpl", "desktop", "cmd", "js", "lnk", "py", ""] {
        let other = path.with_extension(extension);
        std::fs::rename(&path, &other).unwrap();
        assert!(!open_document(&other));
        std::fs::rename(other, &path).unwrap();
    }
    std::fs::remove_file(path).unwrap();
}

#[test]
fn a_document_that_could_run_is_revealed_with_an_explanation() {
    let path = std::env::temp_dir().join(upload_name("attributes.rs").unwrap());
    std::fs::write(&path, "#![allow(dead_code)]\n").unwrap();
    let revealed = std::cell::Cell::new(0);
    let show = |_: &Path| {
        revealed.set(revealed.get() + 1);
        true
    };
    let message = open_or_reveal(&path, |_| panic!("opened directly"), show).unwrap_err().to_string();
    assert!(message.contains("shown in its folder"), "{message}");
    assert_eq!(revealed.get(), 1);
    let failed = open_or_reveal(&path, |_| panic!("opened directly"), |_| false).unwrap_err().to_string();
    assert!(!failed.contains("shown in its folder"), "{failed}");
    std::fs::write(&path, "fn main() {}\n").unwrap();
    assert!(open_or_reveal(&path, |_| true, |_| panic!("revealed a document")).is_ok());
    std::fs::remove_file(path).unwrap();
}
