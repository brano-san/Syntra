#![allow(clippy::unwrap_used, clippy::panic)]
use super::*;
use std::fs;

#[test]
fn panic_records_location_without_payload() {
    const CHILD: &str = "SYNTRA_TEST_PANIC_FOLDER";
    if let Some(folder) = std::env::var_os(CHILD) {
        install(folder.into());
        panic!("private-panic-payload");
    }
    let dir = std::env::temp_dir().join(format!("syntra-panic-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let result = std::process::Command::new(std::env::current_exe().unwrap()).args(["--exact", "crash::tests::panic_records_location_without_payload", "--nocapture"]).env(CHILD, &dir).output().unwrap();
    assert!(!result.status.success());
    let record = fs::read_to_string(dir.join("panic.log")).unwrap();
    assert!(record.trim().strip_prefix("panic tests.rs:").is_some_and(|s| s.parse::<u32>().is_ok()));
    assert!(!record.contains("private-panic-payload"));
    fs::remove_dir_all(dir).unwrap();
    assert_eq!(String::from_utf8_lossy(&result.stderr).contains("private-panic-payload"), cfg!(debug_assertions));
}
