#[path = "../src/uri.rs"]
mod uri;

#[test]
fn local_uri_roundtrip_preserves_arbitrary_bytes() {
    let path = b"/tmp/#folder/100% new \xff.txt";
    let encoded = "file:///tmp/%23folder/100%25%20new%20%FF.txt";
    assert_eq!(uri::encode(path).as_deref(), Some(encoded));
    assert_eq!(uri::decode(encoded).as_deref(), Some(path.as_slice()));
    assert_eq!(uri::decode("file://localhost/a+b").as_deref(), Some(b"/a+b".as_slice()));
    assert_eq!(uri::decode("file:/tmp/data").as_deref(), Some(b"/tmp/data".as_slice()));
    assert!(uri::encode(b"relative").is_none());
    assert!(uri::encode(b"/null\0").is_none());
}
#[test]
fn remote_or_malformed_drops_are_rejected() {
    for uri in ["file://other/secret", "file://localhost.invalid/x", "file:relative", "http://host/file", "file:///tmp/%00", "file:///x%", "file:///bad%xx", "file:///tmp/\n", "file:///tmp/a?foo", "file:///tmp/a#ref"] {
        assert_eq!(uri::decode(uri), None, "{uri:?}");
    }
}
#[test]
fn browser_scheme_must_be_http_or_https() {
    for uri in ["https://example.com/a?foo#bar", "HTTP://example.com", "http://[::1]:8000", "https://example.com/%20"] {
        assert!(uri::web_url(uri));
    }
    for uri in ["file:///etc/hosts", "data:,hello", "javascript:alert(1)", "https://", "https:///path", "https://#x", "http://x\n", "https://foo bar", "http:\\host"] {
        assert!(!uri::web_url(uri));
    }
}
#[cfg(target_os = "linux")]
#[test]
fn unix_paths_round_trip() {
    use std::os::unix::ffi::OsStrExt;
    let path = std::path::Path::new(std::ffi::OsStr::from_bytes(b"/tmp/Foo\xfa"));
    assert_eq!(uri::file_uri(path).as_deref().and_then(uri::local_path).as_deref(), Some(path));
}
