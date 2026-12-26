use std::fmt::Write;

#[cfg(target_os = "linux")]
pub fn file_uri(path: &std::path::Path) -> Option<String> {
    let path = std::path::absolute(path).ok()?;
    use std::os::unix::ffi::OsStrExt;
    encode(path.as_os_str().as_bytes())
}
pub fn encode(path: &[u8]) -> Option<String> {
    if !path.starts_with(b"/") {
        return None;
    }
    let mut uri = String::from("file://");
    for &byte in path {
        match byte {
            0 => return None,
            b'/' | b'-' | b'_' | b'.' | b'~' => uri.push(byte as char),
            c if c.is_ascii_alphanumeric() => uri.push(c as char),
            _ => write!(&mut uri, "%{byte:02X}").ok()?,
        }
    }
    Some(uri)
}
#[cfg(target_os = "linux")]
pub fn local_path(uri: &str) -> Option<std::path::PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    Some(std::ffi::OsString::from_vec(decode(uri)?).into())
}
pub fn decode(uri: &str) -> Option<Vec<u8>> {
    let tail = uri.strip_prefix("file:")?;
    let path = if let Some(rest) = tail.strip_prefix("//") { rest.strip_prefix("localhost").unwrap_or(rest) } else { tail };
    if !path.starts_with('/') || path.chars().any(char::is_control) || path.contains(['?', '#']) {
        return None;
    }
    let mut raw = Vec::with_capacity(path.len());
    let mut bytes = path.bytes();
    while let Some(c) = bytes.next() {
        let byte = if c == b'%' {
            let mut hex = || (bytes.next()? as char).to_digit(16);
            (hex()? * 16 + hex()?) as u8
        } else {
            c
        };
        if byte == 0 {
            return None;
        }
        raw.push(byte);
    }
    Some(raw)
}
pub fn web_url(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once("://") else {
        return false;
    };
    (scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http")) && !rest.starts_with(['/', '?', '#']) && !rest.is_empty() && !url.chars().any(|c| c.is_control() || c.is_whitespace() || c == '\\')
}
