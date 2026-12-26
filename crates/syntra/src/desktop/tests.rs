#![allow(clippy::unwrap_used)]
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
