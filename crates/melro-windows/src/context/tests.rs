use super::*;
#[test]
fn url_filter() {
    for s in ["https://example.com", "HTTP://localhost:80/", "https://example.com/путь"] {
        assert!(valid_url(s));
    }
    for s in ["file:///tmp", "javascript:alert(1)", "https:", "https:///x", "https://foo\0bar", "https://a\nb", "http://?"] {
        assert!(!valid_url(s));
    }
}
