use super::*;

struct Rule {
    base: Option<usize>,
    directory: bool,
    keep: bool,
    pattern: String,
}

struct RulesLimit;
impl From<RulesLimit> for HostError {
    fn from(_: RulesLimit) -> Self {
        Self::new(HostErrorKind::TooLarge, "ignore rules exceeded the search budget")
    }
}

#[derive(Default)]
pub(super) struct Rules {
    rules: Vec<Rule>,
    bytes: usize,
    steps: usize,
    pub(super) truncated: bool,
}

impl Rules {
    pub(super) fn enter(&mut self, dir: &Path, base: usize) -> Result<usize, HostError> {
        let start = self.rules.len();
        let path = dir.join(".gitignore");
        match fs::symlink_metadata(&path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(start),
            Err(_) => {
                self.truncated = true;
                return Ok(start);
            }
            Ok(meta) if linked(&meta) || !meta.is_file() => return Ok(start),
            _ => {}
        }
        let limit = (256 << 10) - self.bytes;
        let mut file = Vec::new();
        let read = File::open(path).and_then(|f| f.take(limit as u64 + 1).read_to_end(&mut file));
        if file.len() > limit {
            return Err(RulesLimit.into());
        }
        self.bytes += file.len();
        if read.is_err() {
            self.truncated = true;
            return Ok(start);
        }
        let file = file.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&file);
        for bytes in file.split(|b| *b == b'\n') {
            if bytes.starts_with(b"#") {
                continue;
            }
            let Some(line) = std::str::from_utf8(bytes).ok().filter(|s| !s.contains('\0')) else {
                self.truncated = true;
                continue;
            };
            let line = line.strip_suffix('\r').unwrap_or(line);
            let trimmed = line.trim_end_matches(' ');
            let escaped = trimmed.len() < line.len() && trimmed.bytes().rev().take_while(|&b| b == b'\\').count() % 2 == 1;
            let end = trimmed.len() + usize::from(escaped);
            add_rule(&mut self.rules, &line[..end], base)?;
        }
        Ok(start)
    }

    pub(super) fn leave(&mut self, start: usize) {
        self.rules.truncate(start);
    }

    pub(super) fn ignored(&mut self, path: &str, name: &str, directory: bool) -> Result<bool, HostError> {
        for rule in self.rules.iter().rev() {
            if rule.directory && !directory {
                continue;
            }
            let candidate = rule.base.map_or(name, |at| &path[at..]);
            if matches_path(&rule.pattern, candidate, &mut self.steps)? {
                return Ok(!rule.keep);
            }
        }
        Ok(false)
    }
}

fn add_rule(rules: &mut Vec<Rule>, line: &str, base: usize) -> Result<(), RulesLimit> {
    let keep = line.starts_with('!');
    let line = line.strip_prefix('!').unwrap_or(line);
    let directory = line.ends_with('/');
    let line = line.strip_suffix('/').unwrap_or(line);
    let base = line.contains('/').then_some(base);
    let pattern = line.strip_prefix('/').unwrap_or(line);
    if !pattern.is_empty() {
        if rules.len() >= 4096 || pattern.len() > MAX_PATH {
            return Err(RulesLimit);
        }
        let mut pattern = pattern.to_owned();
        if cfg!(windows) {
            pattern.make_ascii_lowercase()
        }
        rules.push(Rule { base, directory, keep, pattern });
    }
    Ok(())
}

fn matches_path(mut pattern: &str, mut path: &str, steps: &mut usize) -> Result<bool, RulesLimit> {
    let mut star = None;
    let mut recursive = None;
    loop {
        *steps += 1;
        if *steps > 64 << 20 {
            return Err(RulesLimit);
        }
        if pattern.is_empty() && path.is_empty() {
            return Ok(true);
        }
        if let Some(after) = pattern.strip_prefix("**/") {
            recursive = Some((after, path));
            pattern = after;
            star = None;
            continue;
        }
        if pattern == "**" {
            return Ok(true);
        }
        if let Some(after) = pattern.strip_prefix('*') {
            pattern = after.trim_start_matches('*');
            star = Some((pattern, path));
            continue;
        }
        if let Some(ch) = path.chars().next() {
            let matched = if pattern.starts_with('?') && ch != '/' {
                Some(&pattern[1..])
            } else if pattern.starts_with('[') && ch != '/' {
                bracket(&pattern[1..], ch)
            } else {
                pattern.strip_prefix('\\').unwrap_or(pattern).strip_prefix(ch)
            };
            if let Some(after) = matched {
                if ch == '/' {
                    star = None;
                }
                pattern = after;
                path = &path[ch.len_utf8()..];
                continue;
            }
        }
        if let Some((after, old)) = star {
            if let Some(ch) = old.chars().next().filter(|ch| *ch != '/') {
                path = &old[ch.len_utf8()..];
                pattern = after;
                star = Some((pattern, path));
                continue;
            }
        }
        let Some((after, old)) = recursive else { return Ok(false) };
        let Some((_, rest)) = old.split_once('/') else { return Ok(false) };
        pattern = after;
        path = rest;
        recursive = Some((pattern, path));
        star = None;
    }
}

fn bracket(pattern: &str, ch: char) -> Option<&str> {
    let (set, after) = pattern.split_once(']')?;
    let negative = set.starts_with(['!', '^']);
    let mut chars = set[usize::from(negative)..].chars();
    let mut found = false;
    while let Some(first) = chars.next() {
        if chars.as_str().starts_with('-') && chars.as_str().len() > 1 {
            chars.next();
            found |= (first..=chars.next()?).contains(&ch);
        } else {
            found |= first == ch;
        }
    }
    (found != negative).then_some(after)
}
