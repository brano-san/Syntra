use super::*;
use crate::claude::tools::proposed;
use crate::history::redaction;

const LIMIT: usize = 128 << 10;
const MASK: &str = "•••";

#[derive(Default)]
pub(super) struct Shown {
    masked: bool,
    cut: bool,
}

impl Shown {
    pub fn notices(&self) -> impl Iterator<Item = &'static str> {
        let masked = phrase!("Values that look like credentials are hidden and marked •••.", "Значения, похожие на секретные данные, скрыты и отмечены •••.");
        let cut = phrase!("The content is too long and is shown only in part.", "Содержимое слишком длинное и показано не полностью.");
        self.masked.then_some(masked).into_iter().chain(self.cut.then_some(cut))
    }

    fn cut<'a>(&mut self, text: &'a str) -> &'a str {
        self.cut |= text.len() > LIMIT;
        &text[..text.floor_char_boundary(LIMIT.min(text.len()))]
    }

    pub fn content(&mut self, text: &str) -> String {
        let text = self.cut(text);
        if !credential_marker(text) {
            return text.to_owned();
        }
        self.masked = true;
        let text = redaction::visible(text, &mut 0).replace(redaction::HIDDEN, MASK);
        let hide = |line: &str| !line.contains(MASK) && credential_marker(line);
        text.split_inclusive('\n')
            .map(|line| {
                if !hide(line) {
                    line
                } else if line.ends_with('\n') {
                    concat!("•••", "\n")
                } else {
                    MASK
                }
            })
            .collect()
    }

    pub fn command(&mut self, text: &str, powershell: bool) -> Option<String> {
        let text = self.cut(text);
        if !credential_marker(text) {
            return Some(text.to_owned());
        }
        let lower = text.to_ascii_lowercase();
        if lower.contains("-----begin") && lower.contains("private key") {
            return None;
        }
        let shown = redaction::command(text, powershell).replace(redaction::HIDDEN, MASK);
        self.masked |= shown != text;
        Some(shown)
    }

    fn leaves(&mut self, value: &mut Value) {
        match value {
            Value::String(text) => *text = self.content(text),
            Value::Array(values) => values.iter_mut().for_each(|value| self.leaves(value)),
            Value::Object(fields) => fields.values_mut().for_each(|value| self.leaves(value)),
            _ => {}
        }
    }

    pub fn json(&mut self, value: &Value) -> String {
        let mut value = value.clone();
        let sensitive = credential_marker(&value.to_string());
        self.leaves(&mut value);
        let text = if sensitive {
            self.masked = true;
            redaction::input(value, &mut 0).replace(redaction::HIDDEN, MASK)
        } else {
            value.to_string()
        };
        self.cut(&text).to_owned()
    }

    pub fn field(&mut self, name: &str, value: &Value) -> String {
        let mut single = serde_json::Map::new();
        single.insert(name.to_owned(), value.clone());
        let text = self.json(&Value::Object(single));
        let value = text.strip_prefix(&format!("{{{}:", Value::from(name))).and_then(|rest| rest.strip_suffix('}'));
        value.map_or_else(|| text.clone(), |value| format!("{name} = {value}"))
    }

    pub fn prose(&mut self, text: &str) -> String {
        if text.contains("-----") {
            return self.content(text);
        }
        let mut shown = String::with_capacity(text.len());
        for word in text.split_inclusive(char::is_whitespace) {
            let key = word.trim_matches(|c: char| !c.is_ascii_alphanumeric());
            if key.len() >= 20 && ["sk-", "ghp_", "github_pat_"].iter().any(|prefix| key.starts_with(prefix)) {
                self.masked = true;
                shown.push_str(&word.replacen(key, MASK, 1));
            } else {
                shown.push_str(word);
            }
        }
        shown
    }

    pub fn edit(&mut self, tool: &str, input: &Value) -> Option<FileChange> {
        let fields: &[&str] = if tool == "Write" { &["file_path", "content"] } else { &["file_path", "old_string", "new_string", "replace_all"] };
        let text = |key: &str| input[key].as_str();
        let path = text("file_path").filter(|path| !path.trim().is_empty() && path.len() <= 4096 && !path.contains(char::is_control))?;
        let (old, new, kind) = match tool {
            "Write" => ("", text("content")?, ChangeKind::Add),
            "Edit" => (text("old_string")?, text("new_string")?, ChangeKind::Modify),
            _ => return None,
        };
        if input.as_object()?.keys().any(|key| !fields.contains(&key.as_str())) {
            return None;
        }
        let lines = |text: &str| u32::try_from(text.lines().count()).unwrap_or(u32::MAX);
        let path = self.content(path);
        let change = proposed(&path, &self.content(old), &self.content(new), kind);
        Some(FileChange { added: lines(new), removed: lines(old), ..change })
    }
}
