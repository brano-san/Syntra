use super::*;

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
