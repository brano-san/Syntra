use serde_json::Value;

const HIDDEN: &str = syntra_core::phrase!("[Sensitive field omitted]", "[Конфиденциальное поле скрыто]");

fn quoted_end(s: &str, quote: u8) -> usize {
    let mut escaped = false;
    for (i, &b) in s.as_bytes().iter().enumerate() {
        if b == quote && !escaped {
            return i;
        }
        escaped = !escaped && b == b'\\';
    }
    line_end(s)
}

fn line_end(s: &str) -> usize {
    s.find(['\r', '\n']).unwrap_or(s.len())
}

fn private_key_end(s: &str) -> Option<usize> {
    let header = "-----begin";
    let line = s.strip_prefix(header)?.lines().next()?;
    let end = line.find(" private key-----")? + " private key-----".len();
    let tag = format!("-----end{}", &line[..end]);
    Some(s.find(&tag).map_or(s.len(), |i| i + tag.len()))
}

fn bracket_end(value: &str) -> usize {
    let mut field = serde_json::Deserializer::from_str(value).into_iter::<serde::de::IgnoredAny>();
    if matches!(field.next(), Some(Ok(_))) {
        return field.byte_offset();
    }
    let mut stack = Vec::new();
    let mut quote = None;
    let mut escaped = false;
    for (i, b) in value.bytes().enumerate() {
        if let Some(q) = quote {
            if b == q && !escaped {
                quote = None;
            }
            escaped = !escaped && b == b'\\';
        } else {
            match b {
                b'\'' | b'"' | b'\x60' => quote = Some(b),
                b'{' => stack.push(b'}'),
                b'[' => stack.push(b']'),
                b'}' | b']' => {
                    if stack.pop() != Some(b) {
                        break;
                    }
                    if stack.is_empty() {
                        return i + 1;
                    }
                }
                _ => {}
            }
        }
    }
    line_end(value)
}

fn sensitive_field(field: &str, original: &str) -> bool {
    let name = field.trim_start_matches('-');
    matches!(name, "cookie" | "set-cookie" | "authorization" | "proxy-authorization" | "bearer")
        || ["password", "passwd", "access_token", "accesstoken", "refresh_token", "refreshtoken", "client_secret", "clientsecret", "api_key", "api-key", "apikey", "id_token", "jwt", "auth_token", "secret_key", "token"]
            .iter()
            .any(|key| name == *key || name.strip_suffix(key).is_some_and(|p| p.ends_with(['_', '-']) || original.trim_start_matches('-').as_bytes().get(p.len()).is_some_and(u8::is_ascii_uppercase)))
}

fn secret(s: &str, original: &str, xml: bool) -> Option<(usize, usize)> {
    let field = &s[..original.len()];
    let rest = &s[field.len()..];
    if let Some(authority) = rest.strip_prefix("://") {
        let start = field.len() + 3;
        let end = authority.find(|c: char| c.is_whitespace() || "/?#".contains(c)).unwrap_or(authority.len());
        return authority[..end].rfind('@').filter(|i| *i > 0).map(|i| (start, start + i));
    }
    if let Some(end) = private_key_end(s) {
        return Some((0, end));
    }
    let token = field.starts_with("sk-") && field.len() >= 11 || field.starts_with("ghp_") || field.starts_with("github_pat_");
    if token {
        return Some((0, s.find(|c: char| !c.is_ascii_alphanumeric() && !"_-.=".contains(c)).unwrap_or(s.len())));
    }
    let name = field.trim_start_matches('-');
    let header = matches!(name, "cookie" | "set-cookie" | "authorization" | "proxy-authorization");
    let bearer = name == "bearer";
    if !sensitive_field(field, original) {
        return None;
    }
    if xml && (rest.starts_with('>') || rest.starts_with(char::is_whitespace)) {
        let start = field.len() + rest.find('>')? + 1;
        let end = s[start..].find(&format!("</{field}>")).map_or(s.len(), |i| start + i);
        return (start < end).then_some((start, end));
    }
    let value = rest.trim_start_matches(['\'', '"', '\x60', '\\', ' ', '\t']);
    let value = if let Some(after) = value.strip_prefix(['=', ':']) {
        after.trim_start()
    } else if (bearer || field.starts_with("--")) && rest.starts_with(char::is_whitespace) {
        rest.trim_start()
    } else {
        return None;
    };
    let start = s.len() - value.len();
    let first = *value.as_bytes().first()?;
    let (a, b) = if let Some(end) = private_key_end(value) {
        (start, start + end)
    } else if matches!(first, b'|' | b'>') && value.lines().next()?.trim_end_matches(['-', '+']).len() == 1 {
        let mut end = 0;
        for (i, line) in value.split_inclusive('\n').enumerate() {
            if i > 0 && !line.starts_with(char::is_whitespace) {
                break;
            }
            end += line.len();
        }
        (start, start + value[..end].trim_end().len())
    } else if matches!(first, b'\'' | b'"' | b'\x60') {
        let content = &value[1..];
        (start + 1, start + 1 + quoted_end(content, first).max(private_key_end(content).unwrap_or_default()))
    } else if value.starts_with(['[', '{']) {
        (start, start + bracket_end(value))
    } else if header || value.starts_with("\\\"") {
        (start, start + line_end(value))
    } else {
        (start, start + value.find(|c: char| c.is_whitespace() || "'\"\x60".contains(c)).unwrap_or(value.len()))
    };
    (a < b).then_some((a, b))
}

pub(super) fn visible(input: &str, warnings: &mut u32) -> String {
    let input = input.replace(['\u{1e}', '\u{1f}'], "");
    let lower = input.to_ascii_lowercase();
    let mut out = String::new();
    let mut copied = 0;
    let mut i = 0;
    let mut mysql = false;
    while i < lower.len() {
        let start = i;
        while lower.as_bytes().get(i).is_some_and(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')) {
            i += 1;
        }
        if i == start {
            if matches!(lower.as_bytes()[i], b'\n' | b'\r' | b'|' | b';' | b'&') {
                mysql = false;
            }
            i += 1;
            continue;
        }
        let word = &input[start..i];
        mysql |= matches!(&lower[start..i], "mysql" | "mysqldump" | "mariadb");
        let span = if mysql && word.starts_with("-p") && start > 0 && lower.as_bytes()[start - 1].is_ascii_whitespace() {
            let tail = &input[start + 2..];
            match tail.as_bytes().first() {
                Some(q @ (b'\'' | b'"')) => Some((3, 3 + quoted_end(&tail[1..], *q))),
                Some(b) if !b.is_ascii_whitespace() => Some((2, 2 + tail.find(char::is_whitespace).unwrap_or(tail.len()))),
                _ => None,
            }
        } else {
            secret(&lower[start..], word, start > 0 && lower.as_bytes()[start - 1] == b'<')
        };
        if let Some((a, b)) = span {
            *warnings = warnings.saturating_add(1);
            out.push_str(&input[copied..start + a]);
            out.push_str(HIDDEN);
            copied = start + b;
            i = copied;
        }
    }
    if copied == 0 {
        return input;
    }
    out.push_str(&input[copied..]);
    out
}

fn redact(value: &mut Value, warnings: &mut u32) {
    match value {
        Value::String(s) => *s = visible(s, warnings),
        Value::Array(values) => {
            let mut hide_next = false;
            for v in values {
                if hide_next {
                    *v = Value::String(HIDDEN.into());
                    *warnings = warnings.saturating_add(1);
                    hide_next = false;
                } else {
                    hide_next = v.as_str().is_some_and(|s| s.starts_with("--") && sensitive_field(&s.to_ascii_lowercase(), s));
                    redact(v, warnings);
                }
            }
        }
        Value::Object(fields) => {
            for (key, mut v) in std::mem::take(fields) {
                let key = visible(&key, warnings);
                if sensitive_field(&key.to_ascii_lowercase(), &key) {
                    v = Value::String(HIDDEN.into());
                    *warnings = warnings.saturating_add(1);
                } else {
                    redact(&mut v, warnings);
                }
                fields.insert(key, v);
            }
        }
        _ => {}
    }
}

pub(super) fn input(mut value: Value, warnings: &mut u32) -> String {
    redact(&mut value, warnings);
    let escaped = Value::String(HIDDEN.into()).to_string();
    value.to_string().replace(escaped.trim_matches('"'), HIDDEN)
}

pub(super) fn arguments(s: &str, warnings: &mut u32) -> String {
    match serde_json::from_str(s) {
        Ok(v @ (Value::Object(_) | Value::Array(_))) => input(v, warnings),
        _ => visible(s, warnings),
    }
}

pub(super) fn title(input: &str) -> Option<String> {
    let line = input.trim().lines().next()?.trim();
    if line.is_empty() || matches!(line.to_ascii_lowercase().as_str(), "none" | "<none>" | "null" | "untitled conversation") {
        return None;
    }
    let safe = line.replace(HIDDEN, "…").replace(syntra_core::phrase!("[Attachment unavailable]", "[Вложение недоступно]"), "…");
    let safe = super::short(&safe, 100);
    (!safe.is_empty()).then_some(safe)
}
