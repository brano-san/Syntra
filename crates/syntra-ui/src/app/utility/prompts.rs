use super::L;

fn arguments(raw: &str) -> Result<Vec<String>, L> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut quote = None;
    let mut active = false;
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' && quote != Some('\'') && chars.peek().is_some_and(|v| matches!(v, '\'' | '"' | '\\' | ' ')) {
            current.push(chars.next().ok_or(L::PromptQuotes)?);
        } else if quote == Some(c) {
            quote = None;
        } else if quote.is_none() && matches!(c, '\'' | '"') {
            quote = Some(c);
        } else if quote.is_none() && c.is_whitespace() {
            if active {
                args.push(std::mem::take(&mut current));
                active = false
            }
            continue;
        } else {
            current.push(c)
        }
        active = true;
    }
    if active {
        args.push(current)
    }
    if quote.is_some() {
        Err(L::PromptQuotes)
    } else if args.len() > 128 {
        Err(L::PromptArgs)
    } else {
        Ok(args)
    }
}

pub(super) fn expand(body: &str, raw: &str) -> Result<String, L> {
    let body = body.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let mut input = if let Some(stripped) = body.strip_prefix("---\n") { stripped.split_once("\n---\n").ok_or(L::PromptHeader)?.1 } else { &body };
    let args = arguments(raw)?;
    let mut output = String::new();
    while let Some((before, rest)) = input.split_once('$') {
        output.push_str(before);
        input = rest;
        let n = rest.bytes().take_while(|c| c.is_ascii_alphanumeric() || *c == b'_').count();
        let key = &rest[..n];
        if let Some(after) = rest.strip_prefix('$') {
            output.push('$');
            input = after;
        } else if key == "ARGUMENTS" {
            output.push_str(raw);
            input = &rest[n..];
        } else if key.len() == 1 && key.as_bytes()[0].is_ascii_digit() && key != "0" {
            output.push_str(args.get(usize::from(key.as_bytes()[0] - b'1')).ok_or(L::PromptMissing)?);
            input = &rest[n..];
        } else if !key.is_empty() && key.bytes().all(|c| c.is_ascii_uppercase() || c == b'_' || c.is_ascii_digit()) {
            output.push_str(args.iter().filter_map(|s| s.split_once('=')).find_map(|(name, value)| (name == key).then_some(value)).ok_or(L::PromptMissing)?);
            input = &rest[n..];
        } else {
            output.push('$')
        }
        if output.len() > 65536 {
            return Err(L::PromptLarge);
        }
    }
    output.push_str(input);
    if output.len() > 65536 {
        Err(L::PromptLarge)
    } else if output.contains(['\0', '\u{1e}', '\u{1f}']) {
        Err(L::SlashCharacters)
    } else if output.trim().is_empty() {
        Err(L::PromptEmpty)
    } else {
        Ok(output)
    }
}
