use serde_json::Value;

pub(crate) const HIDDEN: &str = syntra_core::phrase!("[Sensitive field omitted]", "[Конфиденциальное поле скрыто]");

fn quoted_end(s: &str, quote: u8) -> usize {
    let mut escaped = false;
    for (i, &b) in s.as_bytes().iter().enumerate() {
        if b == quote && !escaped {
            return i;
        }
        escaped = !escaped && b == b'\\';
    }
    s.len()
}

fn line_end(s: &str) -> usize {
    s.find(['\r', '\n']).unwrap_or(s.len())
}

fn continued_line_end(value: &str, header: bool) -> usize {
    let end = line_end(value);
    let first = &value[..end];
    let rest = &value[end..];
    let next = rest.strip_prefix("\r\n").or_else(|| rest.strip_prefix(['\r', '\n'])).unwrap_or_default();
    let folded = header && matches!(first.trim_end(), "basic" | "bearer" | "digest" | "negotiate") && next.starts_with([' ', '\t']);
    let quote = |c: char| matches!(c, '\'' | '"' | '\x60');
    let closed = (first.matches(quote).count() % 2 == 1) != first.starts_with(quote);
    if first.ends_with('\\') && !closed || folded {
        value.len() - next.len() + line_end(next)
    } else {
        end
    }
}

fn private_key_tag(s: &str) -> Option<String> {
    let header = "-----begin";
    let line = s.strip_prefix(header)?.lines().next()?;
    let end = line.find(" private key-----")? + " private key-----".len();
    Some(format!("-----end{}", &line[..end]))
}

fn private_key_end(s: &str) -> Option<usize> {
    let tag = private_key_tag(s)?;
    Some(s.find(&tag).map_or(s.len(), |i| i + tag.len()))
}

fn value_end(value: &str, end: usize) -> usize {
    end + value[end..].find(|c: char| c.is_whitespace() || ";'\"\x60".contains(c)).unwrap_or(value.len() - end)
}

fn bracket_end(value: &str) -> usize {
    let mut field = serde_json::Deserializer::from_str(value).into_iter::<serde::de::IgnoredAny>();
    if matches!(field.next(), Some(Ok(_))) {
        return value_end(value, field.byte_offset());
    }
    let mut stack = Vec::new();
    let mut quote = None;
    let mut escaped = false;
    let mut bytes = value.bytes().enumerate().peekable();
    while let Some((i, b)) = bytes.next() {
        if let Some(q) = quote {
            if b == q && !escaped {
                quote = None;
            }
            escaped = !escaped && b == b'\\';
        } else {
            match b {
                b'/' if bytes.peek().is_some_and(|(_, next)| *next == b'/') => {
                    bytes.by_ref().find(|(_, ch)| *ch == b'\n');
                }
                b'/' if bytes.peek().is_some_and(|(_, next)| *next == b'*') => {
                    bytes.next();
                    while let Some((_, ch)) = bytes.next() {
                        if ch == b'*' && bytes.next_if(|(_, next)| *next == b'/').is_some() {
                            break;
                        }
                    }
                }
                b'\'' if i > 0 && value.as_bytes()[i - 1].is_ascii_alphanumeric() => {}
                b'\'' | b'"' | b'\x60' => quote = Some(b),
                b'{' => stack.push(b'}'),
                b'[' => stack.push(b']'),
                b'}' if stack.len() == 1 && bytes.next_if(|(_, next)| *next == b'}').is_some() => {}
                b'}' | b']' => {
                    if stack.pop() != Some(b) {
                        break;
                    }
                    if stack.is_empty() {
                        return value_end(value, i + 1);
                    }
                }
                _ => {}
            }
        }
    }
    value.len()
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
    let token = field.starts_with("sk-") && field.len() > 3 || field.starts_with("ghp_") || field.starts_with("github_pat_");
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
    let assignment = value.strip_prefix(['=', ':']);
    let value = if let Some(after) = assignment {
        after
    } else if (bearer || field.starts_with('-')) && rest.starts_with(char::is_whitespace) {
        rest
    } else {
        return None;
    };
    let short_flag = field.starts_with('-') && !field.starts_with("--") && assignment.is_none();
    let value = if short_flag { value.trim_start_matches([' ', '\t']) } else { value.trim_start() };
    let start = s.len() - value.len();
    let first = *value.as_bytes().first()?;
    let (a, b) = if short_flag {
        (start, start + continued_line_end(value, false))
    } else if let Some(end) = private_key_end(value) {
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
    } else if header {
        (start, start + continued_line_end(value, rest.starts_with(':')))
    } else if value.starts_with("\\\"") {
        (start, start + line_end(value))
    } else {
        let end = value.find(|c: char| c.is_whitespace() || "'\"\x60".contains(c)).unwrap_or(value.len());
        let continued = value[..end].ends_with('\\') && value[end..].starts_with(['\r', '\n']);
        (start, start + if continued { continued_line_end(value, false) } else { end })
    };
    (a < b).then_some((a, b))
}

#[derive(Default)]
struct Shell {
    at: usize,
    escape: u8,
    quote: Option<u8>,
    escaped: bool,
}

impl Shell {
    fn advance(&mut self, text: &str, to: usize) -> Option<u8> {
        for &b in text.as_bytes().get(self.at..to).unwrap_or_default() {
            if self.escaped {
                self.escaped = false;
            } else if b == self.escape && self.quote != Some(b'\'') {
                self.escaped = true;
            } else if self.quote == Some(b) {
                self.quote = None;
            } else if self.quote.is_none() && matches!(b, b'\'' | b'"') {
                self.quote = Some(b);
            }
        }
        self.at = self.at.max(to);
        self.quote
    }

    fn end(&mut self, text: &str, from: usize, to: usize) -> usize {
        let value = &text[from..to];
        let opener = from.checked_sub(1).map(|i| text.as_bytes()[i]).filter(|b| matches!(b, b'\'' | b'"'));
        let outer = self.advance(text, from - usize::from(opener.is_some()));
        let escaped = if value.starts_with("\\\"") { 2 } else { 0 };
        let stop = |separators: &str| {
            let rest = &value[escaped..];
            let end = rest.find(|c: char| separators.contains(c)).unwrap_or(rest.len());
            escaped + rest.find("$(").map_or(end, |i| i.min(end))
        };
        match opener {
            Some(quote) if outer == Some(quote) => from,
            Some(b'\'') if outer.is_none() => to,
            Some(_) if outer.is_none() => from + stop("\x60"),
            Some(_) => from + stop("'\"\x60\r\n|&;<>"),
            None => from + shell_words(&value[..stop("'\"\x60\r\n|&<>()")]),
        }
    }
}

fn shell_words(value: &str) -> usize {
    let mut end = 0;
    let mut at = 0;
    let mut continues = true;
    let mut pair = false;
    for token in value.split_inclusive(|c: char| c.is_whitespace() || c == ';') {
        let word = token.trim_end_matches(|c: char| c.is_whitespace() || c == ';');
        let start = at;
        at += token.len();
        if word.is_empty() {
            continue;
        }
        if !continues && !(pair && word.contains('=')) {
            break;
        }
        end = start + word.len();
        continues = matches!(word.to_ascii_lowercase().as_str(), "basic" | "bearer" | "digest" | "negotiate" | "token");
        pair = token.ends_with(';');
    }
    end
}

fn spoken(s: &str, original: &str) -> Option<(usize, usize)> {
    let start = original.len() + " is ".len();
    let value = s[original.len()..].strip_prefix(" is ").filter(|_| sensitive_field(&s[..original.len()], original))?;
    Some((start, start + value.find(char::is_whitespace).unwrap_or(value.len())))
}

pub(crate) fn command(input: &str, powershell: bool) -> String {
    masked(input, &mut 0, Some(Shell { escape: if powershell { b'\x60' } else { b'\\' }, ..Shell::default() }))
}

pub(crate) fn visible(input: &str, warnings: &mut u32) -> String {
    masked(input, warnings, None)
}

fn masked(input: &str, warnings: &mut u32, mut shell: Option<Shell>) -> String {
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
            secret(&lower[start..], word, start > 0 && lower.as_bytes()[start - 1] == b'<').or_else(|| shell.as_ref().and_then(|_| spoken(&lower[start..], word)))
        };
        let span = match &mut shell {
            Some(shell) => span.map(|(a, b)| (a, shell.end(&input, start + a, start + b) - start)).filter(|(a, b)| a < b),
            None => span,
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

fn sensitive_key(key: &str) -> bool {
    let word = key.trim_end_matches(['\'', '"', '\x60', '\\', ' ', '\t', '>']).rsplit(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '_' | '-')).next().unwrap_or_default();
    let lower = word.to_ascii_lowercase();
    sensitive_field(&lower, word) || lower.strip_suffix('s').is_some_and(|singular| sensitive_field(singular, &word[..singular.len()]))
}

fn unclosed_key(lower: &str) -> Option<String> {
    lower.match_indices("-----begin").find_map(|(at, _)| {
        let tag = private_key_tag(&lower[at..])?;
        (!lower[at..].contains(&tag)).then_some(tag)
    })
}

fn redact_string(text: &str, warnings: &mut u32, key_end: &mut Option<String>) -> String {
    if key_end.is_none() && !text.contains("-----") {
        return visible(text, warnings);
    }
    let mut lower = text.to_ascii_lowercase();
    let mut text = text;
    let mut prefix = "";
    if let Some(tag) = key_end.as_ref() {
        let Some(end) = lower.find(tag) else { return HIDDEN.into() };
        let after = end + tag.len();
        *key_end = None;
        text = &text[after..];
        lower = lower.split_off(after);
        prefix = HIDDEN;
    }
    *key_end = unclosed_key(&lower);
    let mut result = visible(text, warnings);
    if !prefix.is_empty() {
        result.insert_str(0, prefix);
    }
    result
}

fn split_header_value(head: &str, tail: &str) -> bool {
    let Some((name, value)) = head.split_once(':') else { return false };
    let part = tail.trim();
    if part.is_empty() || part.contains(char::is_whitespace) || part.contains(':') {
        return false;
    }
    match name.trim().to_ascii_lowercase().as_str() {
        "authorization" | "proxy-authorization" => matches!(value.trim().to_ascii_lowercase().as_str(), "basic" | "bearer" | "digest" | "negotiate"),
        "cookie" | "set-cookie" => value.trim_end().ends_with(';') && part.contains('='),
        _ => false,
    }
}

fn unfold_header_values(headers: &mut Value) {
    let Value::String(text) = headers else { return };
    let mut lines = text.split_inclusive('\n').peekable();
    let mut unfolded = String::with_capacity(text.len());
    while let Some(line) = lines.next() {
        if let Some(next) = lines.next_if(|next| split_header_value(line, next)) {
            unfolded.push_str(line.trim_end_matches(['\r', '\n']));
            unfolded.push(' ');
            unfolded.push_str(next);
        } else {
            unfolded.push_str(line);
        }
    }
    *text = unfolded;
}

fn redact(value: &mut Value, warnings: &mut u32, key_end: &mut Option<String>) {
    match value {
        Value::String(s) => *s = redact_string(s, warnings, key_end),
        Value::Array(values) => {
            let mut hide_next = false;
            for v in values {
                if hide_next {
                    redact(v, &mut 0, key_end);
                    *v = Value::String(HIDDEN.into());
                    *warnings = warnings.saturating_add(1);
                    hide_next = false;
                } else {
                    hide_next = v.as_str().is_some_and(|s| s.starts_with('-') && sensitive_key(s));
                    redact(v, warnings, key_end);
                }
            }
        }
        Value::Object(fields) => {
            let named_secret = fields.get("name").and_then(Value::as_str).is_some_and(sensitive_key);
            let mut input = std::mem::take(fields);
            let header = input.iter().find_map(|(name, value)| {
                let text = value.as_str().filter(|s| s.contains("-----"))?;
                unclosed_key(&text.to_ascii_lowercase()).map(|_| name.clone())
            });
            let first = header.and_then(|name| input.remove_entry(&name));
            for (key, mut v) in first.into_iter().chain(input) {
                let hide = sensitive_key(&key) || named_secret && key.eq_ignore_ascii_case("value");
                if key.eq_ignore_ascii_case("headers") {
                    unfold_header_values(&mut v);
                }
                let key = if key_end.is_none() { redact_string(&key, warnings, key_end) } else { visible(&key, warnings) };
                if hide {
                    redact(&mut v, &mut 0, key_end);
                    v = Value::String(HIDDEN.into());
                    *warnings = warnings.saturating_add(1);
                } else {
                    redact(&mut v, warnings, key_end);
                }
                fields.insert(key, v);
            }
        }
        _ => {}
    }
}

pub(crate) fn input(mut value: Value, warnings: &mut u32) -> String {
    redact(&mut value, warnings, &mut None);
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
    let mut line = input.trim();
    while let Some(markup) = line.strip_prefix('<') {
        let (tag, _) = markup.split_once('>')?;
        let name = tag.split_whitespace().next()?;
        if !name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ':')) {
            return None;
        }
        let (_, tail) = line.split_once(&format!("</{name}>"))?;
        line = tail.trim_start();
    }
    let line = line.lines().next()?.trim();
    if line.is_empty() || matches!(line.to_ascii_lowercase().as_str(), "none" | "<none>" | "null" | "untitled conversation") {
        return None;
    }
    let safe = line.replace(HIDDEN, "…").replace(syntra_core::phrase!("[Attachment unavailable]", "[Вложение недоступно]"), "…");
    let safe = super::short(&safe, 512);
    (!safe.is_empty()).then_some(safe)
}
