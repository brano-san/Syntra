use super::syntax::{Syntax, Tone, highlight};
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};

type Token = (u32, u32, Tone);
#[derive(Default)]
pub(crate) struct Tokens {
    rows: HashMap<u64, Row>,
    bytes: usize,
}
struct Row {
    text: Box<str>,
    tokens: Box<[Token]>,
    state: Option<u8>,
}
impl Tokens {
    pub(crate) fn weight(&self) -> usize {
        self.bytes + self.rows.capacity() * (size_of::<Row>() + 24)
    }
    pub(crate) fn line(&mut self, syntax: &Syntax, text: &str, state: &mut Option<u8>, out: &mut Vec<Token>) {
        let mut h = DefaultHasher::new();
        (syntax.name, *state, text).hash(&mut h);
        let key = h.finish();
        if let Some(row) = self.rows.get(&key).filter(|r| &*r.text == text) {
            *state = row.state;
            out.extend_from_slice(&row.tokens);
            return;
        }
        let _cost = syntra_gfx::diagnostics::span("syntax");
        highlight(syntax, text, state, out);
        let cost = text.len() + std::mem::size_of_val(out.as_slice());
        if cost > 65536 {
            return;
        }
        if self.rows.len() >= 1024 || self.bytes + cost > 384 * 1024 {
            self.rows.clear();
            self.bytes = 0;
        }
        self.bytes += cost;
        self.rows.insert(key, Row { text: text.into(), tokens: out.as_slice().into(), state: *state });
    }
}
