use crate::Error;
use rusqlite::ffi;
use std::io;
use syntra_core::phrase::pick;

fn assert_localized(error: &Error, english: &str, russian: &str) {
    let encoded = error.to_string();
    for (ru, expected) in [(false, english), (true, russian)] {
        let message = pick(&encoded, ru);
        assert!(message.contains(expected), "{message}");
        assert!(!message.contains("private-token"));
        assert!(!message.chars().any(char::is_control));
    }
}

#[test]
fn database_failures_keep_the_reason_without_exposing_sql_or_paths() {
    for (code, en, ru) in [
        (ffi::SQLITE_FULL, "Free space", "Освободите место"),
        (ffi::SQLITE_READONLY, "read-only", "только для чтения"),
        (ffi::SQLITE_BUSY, "locked", "заблокирована"),
        (ffi::SQLITE_CANTOPEN, "open", "открыть"),
        (ffi::SQLITE_NOTADB, "backup", "копию"),
        (ffi::SQLITE_ERROR, "SQLite", "SQLite"),
    ] {
        let error = rusqlite::Error::SqliteFailure(ffi::Error::new(code), Some("private-token".into()));
        assert_localized(&error.into(), en, ru);
    }
    assert_localized(&Error::Damaged("private-token".into()), "backup", "копии");
    assert_localized(&io::Error::new(io::ErrorKind::PermissionDenied, "private-token").into(), "permissions", "права");
    assert_localized(&Error::NewerSchema(42), "42", "42");
}
