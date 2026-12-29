use std::borrow::Cow;

const EDGE: char = '\u{1e}';
const MIDDLE: char = '\u{1f}';

#[macro_export]
macro_rules! phrase {
    ($english:literal, $russian:literal) => {
        concat!("\u{1e}", $english, "\u{1f}", $russian, "\u{1e}")
    };
}

pub fn prefix(text: &str, limit: usize) -> &str {
    let candidate = &text[..text.floor_char_boundary(limit.min(text.len()))];
    if candidate.len() < text.len() && candidate.matches(EDGE).count() % 2 == 1 {
        return candidate.rsplit_once(EDGE).map_or(candidate, |(complete, _)| complete);
    }
    candidate
}

pub fn pick(text: &str, russian: bool) -> Cow<'_, str> {
    if !text.contains(EDGE) {
        return Cow::Borrowed(text);
    }
    let mut chosen = String::with_capacity(text.len());
    for part in text.split(EDGE) {
        chosen.push_str(match part.split_once(MIDDLE) {
            Some((_, translated)) if russian && !translated.is_empty() => translated,
            Some((original, _)) => original,
            None => part,
        });
    }
    Cow::Owned(chosen)
}

#[cfg(test)]
mod tests;
