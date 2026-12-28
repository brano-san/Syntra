use std::borrow::Cow;

pub struct CommandDisplay<'a> {
    pub command: Cow<'a, str>,
    pub shell: String,
}

pub fn describe(source: &str) -> CommandDisplay<'_> {
    let mut display = CommandDisplay { command: Cow::Borrowed(source), shell: String::new() };
    if source.len() > 65536 || source.contains('\0') {
        return display;
    }
    for _ in 0..6 {
        let Some((shell, command)) = unwrap_shell(&display.command) else {
            if !display.shell.is_empty() && shell_name(&mut display.command.trim()).is_some() {
                return CommandDisplay { command: Cow::Borrowed(source), shell: String::new() };
            }
            break;
        };
        if !display.shell.is_empty() {
            display.shell.push_str(" → ");
        }
        display.shell.push_str(&shell);
        display.command = Cow::Owned(command);
    }
    display
}

fn token<'a>(rest: &mut &'a str) -> Option<&'a str> {
    let s = rest.trim_start_matches([' ', '\t']);
    let (value, tail) = if let Some(q @ ('"' | '\'')) = s.chars().next() {
        let (word, tail) = s[1..].split_once(q)?;
        if !tail.is_empty() && !tail.starts_with([' ', '\t']) {
            return None;
        }
        (word, tail)
    } else {
        s.split_once([' ', '\t']).unwrap_or((s, ""))
    };
    if value.is_empty() || value.contains(['\n', '\r', '"', '\'', '|', '&', ';', '<', '>', '$', '`', '(', ')']) {
        return None;
    }
    *rest = tail.trim_start_matches([' ', '\t']);
    Some(value)
}

fn shell_name(rest: &mut &str) -> Option<String> {
    let path = token(rest)?;
    let executable = path.rsplit(['/', '\\']).next()?.to_ascii_lowercase();
    let name = executable.strip_suffix(".exe").unwrap_or(&executable);
    matches!(name, "wsl" | "powershell" | "pwsh" | "cmd" | "bash" | "sh" | "zsh" | "fish" | "dash").then(|| name.to_owned())
}

fn unwrap_shell(source: &str) -> Option<(String, String)> {
    let mut rest = source.trim();
    let executable = shell_name(&mut rest)?;
    let name = executable.as_str();
    let shell = match name {
        "wsl" => {
            let mut label = String::from("WSL");
            while rest.starts_with('-') {
                match token(&mut rest)? {
                    "-d" | "--distribution" => {
                        label.push(' ');
                        label.push_str(token(&mut rest).filter(|arg| !arg.starts_with('-'))?);
                    }
                    "-u" | "--user" | "--cd" => {
                        token(&mut rest).filter(|arg| !arg.starts_with('-'))?;
                    }
                    "-e" | "--exec" | "--" => break,
                    _ => return None,
                }
            }
            return (!rest.is_empty() && !rest.starts_with('-')).then(|| (label, rest.to_owned()));
        }
        "powershell" | "pwsh" => {
            loop {
                match token(&mut rest)?.to_ascii_lowercase().as_str() {
                    "-noprofile" | "-nologo" | "-noninteractive" => {}
                    "-command" | "-c" => break,
                    _ => return None,
                }
            }
            if name == "pwsh" {
                "pwsh"
            } else {
                "PowerShell"
            }
        }
        "cmd" => {
            loop {
                match token(&mut rest)?.to_ascii_lowercase().as_str() {
                    "/d" | "/s" | "/q" => {}
                    "/c" => break,
                    _ => return None,
                }
            }
            "cmd"
        }
        "bash" | "sh" | "zsh" | "fish" | "dash" => {
            if !matches!(token(&mut rest)?, "-c" | "-lc" | "-cl") {
                return None;
            }
            name
        }
        _ => return None,
    };
    let command = if let Some(q @ ('"' | '\'')) = rest.chars().next() {
        let inner = rest[1..].strip_suffix(q)?;
        if name == "cmd" {
            if q != '"' || (inner.contains('"') && (!inner.starts_with('"') || inner.matches('"').count() % 2 != 0)) {
                return None;
            }
            inner.to_owned()
        } else {
            unquote(inner, q, matches!(name, "pwsh" | "powershell"))?
        }
    } else if matches!(name, "pwsh" | "powershell" | "cmd") && !rest.contains(['\n', '\r']) && rest.matches('"').count().is_multiple_of(2) && (name == "cmd" || rest.matches('\'').count().is_multiple_of(2))
        || !rest.contains(char::is_whitespace) && !rest.contains(['|', '&', ';', '<', '>', '"', '\'', '\\', '$', '`'])
    {
        rest.to_owned()
    } else {
        return None;
    };
    (!command.trim().is_empty()).then(|| (shell.to_owned(), command))
}

fn unquote(inner: &str, quote: char, powershell: bool) -> Option<String> {
    let mut chars = inner.chars().peekable();
    let mut value = String::with_capacity(inner.len());
    while let Some(c) = chars.next() {
        match c {
            '\'' if quote == '\'' => {
                match chars.next()? {
                    '\'' if powershell => {}
                    '\\' if chars.next()? == '\'' && chars.next()? == '\'' => {}
                    '"' if chars.next()? == '\'' && chars.next()? == '"' && chars.next()? == '\'' => {}
                    _ => return None,
                }
                value.push('\'')
            }
            '"' if quote == '"' => return None,
            '\\' if quote == '"' => match chars.next()? {
                escaped @ ('\\' | '"' | '$' | '`') => value.push(escaped),
                literal => value.extend(['\\', literal]),
            },
            '`' if powershell && quote == '"' && chars.peek() == Some(&'"') => {
                value.push(chars.next()?);
            }
            _ => value.push(c),
        }
    }
    Some(value)
}

#[cfg(test)]
mod tests;
