use std::iter::Peekable;
use std::str::Chars;

const SHELLS: [&str; 8] = ["powershell", "pwsh", "cmd", "sh", "bash", "zsh", "fish", "dash"];
const FLAGS: [&str; 5] = ["-command", "-c", "-lc", "-cl", "/c"];

pub(super) struct Script {
    pub shell: String,
    pub text: String,
}

pub(super) fn script(command: &str) -> Option<Script> {
    from_words(words(command)?)
}

pub(super) fn from_words(words: Vec<String>) -> Option<Script> {
    let [program, flag, text] = <[String; 3]>::try_from(words).ok()?;
    let name = program.rsplit(['/', '\\']).next().unwrap_or(&program);
    let known = SHELLS.contains(&name.to_ascii_lowercase().trim_end_matches(".exe")) && FLAGS.contains(&flag.to_ascii_lowercase().as_str());
    (known && !text.trim().is_empty()).then(|| Script { shell: format!("{program} {flag}"), text })
}

pub(super) fn joined(words: &[String]) -> String {
    let plain = |word: &String| !word.is_empty() && !word.contains([' ', '\t', '\n', '"', '\'']);
    let quoted: Vec<String> = words.iter().map(|word| if plain(word) { word.clone() } else { format!("{word:?}") }).collect();
    quoted.join(" ")
}

fn words(command: &str) -> Option<Vec<String>> {
    let mut rest = command.trim().chars().peekable();
    let mut words = Vec::new();
    while rest.peek().is_some() {
        words.push(word(&mut rest)?);
        while rest.next_if(|c| c.is_whitespace()).is_some() {}
    }
    Some(words)
}

fn word(rest: &mut Peekable<Chars>) -> Option<String> {
    let mut word = String::new();
    while let Some(c) = rest.next_if(|c| !c.is_whitespace()) {
        match c {
            '\'' => loop {
                match rest.next()? {
                    '\'' => break,
                    c => word.push(c),
                }
            },
            '"' => loop {
                match rest.next()? {
                    '"' => break,
                    '\\' => match rest.next()? {
                        c @ ('"' | '\\' | '$' | '`') => word.push(c),
                        c => word.extend(['\\', c]),
                    },
                    c => word.push(c),
                }
            },
            '\\' => word.push(rest.next()?),
            c => word.push(c),
        }
    }
    Some(word)
}
