use super::*;

#[test]
fn preview_distinguishes_empty_binary_and_interrupted_reads() {
    assert!(matches!(file_preview(&[], false), FilePreview::Empty));
    assert!(matches!(file_preview(&[], true), FilePreview::Failed(_)));
    assert!(matches!(file_preview(b"start\0end", false), FilePreview::Binary));
    assert!(matches!(file_preview("ок\nнет".as_bytes(), true), FilePreview::Text { text, truncated: true } if &*text=="ок\n"));
}

#[test]
fn io_errors_keep_context_and_do_not_display_raw_diagnostics() {
    use std::io::ErrorKind;
    let action = phrase!("Could not save a copy.", "Не удалось сохранить копию.");
    for (kind, en, ru) in [
        (ErrorKind::NotFound, "not found", "не найдены"),
        (ErrorKind::PermissionDenied, "Access denied", "Нет доступа"),
        (ErrorKind::StorageFull, "free space", "Недостаточно места"),
        (ErrorKind::AlreadyExists, "different name", "другое имя"),
        (ErrorKind::InvalidFilename, "shorter name", "короткое имя"),
    ] {
        let diagnostic = std::io::Error::new(kind, "secret=test-only-private-data");
        let text = Error::from(diagnostic).context(action).to_string();
        assert!(!text.contains("secret"));
        for (russian, expected) in [(true, ru), (false, en)] {
            let message = syntra_core::phrase::pick(&text, russian);
            assert!(message.starts_with(syntra_core::phrase::pick(action, russian).as_ref()));
            assert!(message.contains(expected), "{message}");
            assert!(!message.contains(['\u{1e}', '\u{1f}']));
        }
    }
    assert!(matches!(Error::Cancelled.context(action), Error::Cancelled));
}

#[test]
fn links_keep_spaces_and_reject_network_devices_and_alternate_streams() {
    let wsl = Target::wsl("guid", "Ubuntu", "user");
    for path in [r"\\server\share\a.txt", "//server/share", r"\\?\C:\a", r"\/server/share", r"c:\file.txt:ads", "file:///tmp/x", "a\0b"] {
        assert!(!valid_path(&Target::Local, path));
        assert!(!valid_path(&wsl, path));
    }
    assert!(valid_path(&wsl, "../file with spaces.md"));
    let (path, column) = suffix("docs/a file.rs:7:2");
    assert_eq!(column, Some(2));
    assert_eq!(suffix(path), ("docs/a file.rs", Some(7)));
    assert!(url("https://example.org/a%20b"));
    assert!(!url("file:///C:/something.exe"));
    assert!(!url("https://?bad"));
}

#[cfg(windows)]
#[test]
fn windows_device_components_are_not_documents() {
    for name in ["NUL", "folder/con.txt", "aux.dat", "COM1.png", "LPT2", "CONOUT$"] {
        assert!(!valid_path(&Target::Local, name), "{name}");
    }
}
