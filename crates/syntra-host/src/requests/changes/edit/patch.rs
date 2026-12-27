use super::*;
use syntra_core::git::{MAX_PATCH_BYTES, MAX_PATCHES};

const MAX_LINES: usize = 1024;

fn hunk_range(field: &str, prefix: char) -> Option<(usize, usize)> {
    let (start, count) = diff::range(field, prefix)?;
    Some((start.checked_sub(u32::from(count > 0))? as usize, count as usize))
}

fn apply(source: &str, patch: &str, path: &str, lines: &mut Vec<String>) -> Option<String> {
    let mut body = patch.lines().peekable();
    if body.peek()?.starts_with("--- ") && (body.next()? != format!("--- a/{path}") || body.next()? != format!("+++ b/{path}")) {
        return None;
    }
    let mut input = source.split_terminator('\n');
    let mut result = String::new();
    let (mut old, mut new) = (0usize, 0usize);
    while let Some(header) = body.next() {
        let mut fields = header.strip_prefix("@@ ")?.split_ascii_whitespace();
        let (before, mut deleted) = hunk_range(fields.next()?, '-')?;
        let (after, mut inserted) = hunk_range(fields.next()?, '+')?;
        if fields.next()? != "@@" || before < old || before - old != after.checked_sub(new)? || lines.len() >= MAX_LINES {
            return None;
        }
        lines.push(header.into());
        for _ in old..before {
            result.push_str(input.next()?);
            result.push('\n');
        }
        old = before;
        new = after;
        let mut changed = false;
        while deleted != 0 || inserted != 0 {
            let line = body.next()?;
            let mark = line.as_bytes().first()?;
            if !matches!(mark, b' ' | b'+' | b'-') || lines.len() >= MAX_LINES {
                return None;
            }
            if *mark != b'+' {
                deleted = deleted.checked_sub(1)?;
                if input.next()? != &line[1..] {
                    return None;
                }
                old += 1;
            }
            if *mark != b'-' {
                inserted = inserted.checked_sub(1)?;
                new += 1;
                result.push_str(&line[1..]);
                result.push('\n');
            }
            changed |= *mark != b' ';
            lines.push(line.into());
        }
        if !changed {
            return None;
        }
    }
    for line in input {
        result.push_str(line);
        result.push('\n');
    }
    (result != source && result.len() <= MAX_FILE).then_some(result)
}

pub(super) fn replay(base: &str, edit: &AgentEdit) -> Option<(String, Vec<String>)> {
    if base.len() > MAX_FILE || !base.is_empty() && !base.ends_with('\n') || base.contains('\0') || edit.patches.is_empty() || edit.patches.len() > MAX_PATCHES || edit.patches.iter().map(|p| p.len()).sum::<usize>() > MAX_PATCH_BYTES {
        return None;
    }
    let crlf = base.contains('\r');
    let mut text = if crlf { base.replace("\r\n", "\n") } else { base.to_owned() };
    if text.contains('\r') || crlf && text.replace('\n', "\r\n") != base {
        return None;
    }
    let mut lines = Vec::new();
    for patch in &edit.patches {
        if patch.lines().any(|l| !displayable(l)) {
            return None;
        }
        text = apply(&text, patch, &edit.path, &mut lines)?;
    }
    if crlf {
        text = text.replace('\n', "\r\n");
    }
    (text != base && text.len() <= MAX_FILE).then_some((text, lines))
}
