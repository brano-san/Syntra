#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub(crate) enum Tone {
    Plain,
    Keyword,
    String,
    Comment,
    Number,
    Type,
    Function,
    Macro,
    Attribute,
    Value,
    Field,
    Escape,
    Punctuation,
    Added,
    Removed,
}

pub(crate) struct Syntax {
    pub(crate) name: &'static str,
    exts: &'static [&'static str],
    line: &'static [&'static str],
    block: &'static [(&'static str, &'static str)],
    quotes: &'static [u8],
    char_quote: bool,
    ident_extra: &'static [u8],
    keywords: &'static [&'static str],
    nocase: bool,
    markup: bool,
    diff: bool,
}

const fn syn(name: &'static str, exts: &'static [&'static str], line: &'static [&'static str], block: &'static [(&'static str, &'static str)], quotes: &'static [u8], keywords: &'static [&'static str]) -> Syntax {
    Syntax { name, exts, line, block, quotes, char_quote: false, ident_extra: &[], keywords, nocase: false, markup: false, diff: false }
}

const C_BLOCK: &[(&str, &str)] = &[("/*", "*/")];
const SLASH: &[&str] = &["//"];
const HASH: &[&str] = &["#"];
const DQ: &[u8] = b"\"";
const DQ_SQ: &[u8] = b"\"'";
const DQ_SQ_BT: &[u8] = b"\"'`";

const RUST: &[&str] = &[
    "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern", "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref", "return", "self", "Self", "static", "struct", "super", "trait",
    "true", "type", "unsafe", "use", "where", "while",
];
const C: &[&str] = &[
    "#define",
    "#elif",
    "#else",
    "#endif",
    "#if",
    "#ifdef",
    "#ifndef",
    "#include",
    "#pragma",
    "#undef",
    "auto",
    "bool",
    "break",
    "case",
    "catch",
    "char",
    "class",
    "const",
    "constexpr",
    "continue",
    "default",
    "delete",
    "do",
    "double",
    "else",
    "enum",
    "explicit",
    "extern",
    "false",
    "float",
    "for",
    "friend",
    "goto",
    "if",
    "inline",
    "int",
    "long",
    "namespace",
    "new",
    "noexcept",
    "nullptr",
    "operator",
    "override",
    "private",
    "protected",
    "public",
    "register",
    "return",
    "short",
    "signed",
    "sizeof",
    "static",
    "struct",
    "switch",
    "template",
    "this",
    "throw",
    "true",
    "try",
    "typedef",
    "typename",
    "union",
    "unsigned",
    "using",
    "virtual",
    "void",
    "volatile",
    "while",
    "cbuffer",
    "float2",
    "float3",
    "float4",
    "uint",
    "half",
    "in",
    "out",
    "inout",
    "uniform",
];
const CSHARP: &[&str] = &[
    "abstract",
    "as",
    "async",
    "await",
    "base",
    "bool",
    "break",
    "byte",
    "case",
    "catch",
    "char",
    "class",
    "const",
    "continue",
    "decimal",
    "default",
    "delegate",
    "do",
    "double",
    "else",
    "enum",
    "event",
    "false",
    "finally",
    "float",
    "for",
    "foreach",
    "get",
    "if",
    "in",
    "int",
    "interface",
    "internal",
    "is",
    "let",
    "lock",
    "long",
    "namespace",
    "new",
    "null",
    "object",
    "out",
    "override",
    "params",
    "private",
    "protected",
    "public",
    "readonly",
    "record",
    "ref",
    "return",
    "sealed",
    "set",
    "static",
    "string",
    "struct",
    "switch",
    "this",
    "throw",
    "true",
    "try",
    "typeof",
    "using",
    "var",
    "virtual",
    "void",
    "while",
    "yield",
];
const GO: &[&str] =
    &["break", "case", "chan", "const", "continue", "default", "defer", "else", "fallthrough", "false", "for", "func", "go", "goto", "if", "import", "interface", "map", "nil", "package", "range", "return", "select", "struct", "switch", "true", "type", "var"];
const JS: &[&str] = &[
    "async",
    "await",
    "break",
    "case",
    "catch",
    "class",
    "const",
    "continue",
    "default",
    "delete",
    "do",
    "else",
    "enum",
    "export",
    "extends",
    "false",
    "finally",
    "for",
    "from",
    "function",
    "if",
    "implements",
    "import",
    "in",
    "instanceof",
    "interface",
    "let",
    "new",
    "null",
    "of",
    "private",
    "public",
    "return",
    "static",
    "super",
    "switch",
    "this",
    "throw",
    "true",
    "try",
    "type",
    "typeof",
    "undefined",
    "var",
    "void",
    "while",
    "yield",
];
const PYTHON: &[&str] = &[
    "False", "None", "True", "and", "as", "assert", "async", "await", "break", "class", "continue", "def", "del", "elif", "else", "except", "finally", "for", "from", "global", "if", "import", "in", "is", "lambda", "nonlocal", "not", "or", "pass", "raise", "return",
    "self", "try", "while", "with", "yield",
];
const SHELL: &[&str] = &["case", "do", "done", "echo", "elif", "else", "esac", "exit", "export", "fi", "for", "function", "if", "in", "local", "read", "return", "set", "shift", "then", "unset", "until", "while"];
const POWERSHELL: &[&str] =
    &["begin", "break", "catch", "class", "continue", "do", "else", "elseif", "end", "exit", "filter", "finally", "for", "foreach", "function", "if", "in", "param", "process", "return", "switch", "throw", "trap", "try", "until", "while", "$true", "$false", "$null"];
const SQL: &[&str] = &[
    "add", "all", "alter", "and", "as", "asc", "begin", "between", "by", "case", "create", "delete", "desc", "distinct", "drop", "else", "end", "exists", "from", "group", "having", "in", "index", "inner", "insert", "into", "is", "join", "key", "left", "like", "limit",
    "not", "null", "on", "or", "order", "outer", "primary", "right", "select", "set", "table", "then", "union", "update", "values", "view", "when", "where", "with",
];
const LITERALS: &[&str] = &["true", "false", "null", "yes", "no", "on", "off"];
const CSS: &[&str] = &["!important", "@media", "@import", "@font-face", "@keyframes", "@supports"];

pub(crate) static SYNTAXES: &[Syntax] = &[
    Syntax { char_quote: true, ..syn("Rust", &["rs"], SLASH, C_BLOCK, DQ_SQ, RUST) },
    Syntax { char_quote: true, ident_extra: b"#", ..syn("C/C++", &["c", "h", "cpp", "cc", "cxx", "hpp", "hh", "hxx", "inl", "ino", "hlsl", "glsl", "fx", "vert", "frag", "m", "mm"], SLASH, C_BLOCK, DQ_SQ, C) },
    Syntax { char_quote: true, ..syn("C#", &["cs", "csx"], SLASH, C_BLOCK, DQ_SQ, CSHARP) },
    Syntax { char_quote: true, ..syn("Go", &["go"], SLASH, C_BLOCK, b"\"`'", GO) },
    syn("JavaScript", &["js", "mjs", "cjs", "jsx", "ts", "mts", "cts", "tsx", "vue", "svelte"], SLASH, C_BLOCK, DQ_SQ_BT, JS),
    syn("Python", &["py", "pyw", "pyi", "gyp"], HASH, &[("\"\"\"", "\"\"\""), ("'''", "'''")], DQ_SQ, PYTHON),
    Syntax { ident_extra: b"$", ..syn("Shell", &["sh", "bash", "zsh", "ksh", "fish", "bashrc", "zshrc", "profile"], HASH, &[], DQ_SQ, SHELL) },
    Syntax { ident_extra: b"$-", nocase: true, ..syn("PowerShell", &["ps1", "psm1", "psd1"], HASH, &[("<#", "#>")], DQ_SQ, POWERSHELL) },
    Syntax { nocase: true, ..syn("SQL", &["sql"], &["--"], C_BLOCK, DQ_SQ, SQL) },
    syn("JSON", &["json", "jsonc", "json5", "geojson", "ndjson", "jsonl", "har", "ipynb", "webmanifest"], SLASH, C_BLOCK, DQ, LITERALS),
    syn("TOML", &["toml", "lock"], HASH, &[], DQ_SQ, LITERALS),
    syn("YAML", &["yml", "yaml"], HASH, &[], DQ_SQ, LITERALS),
    Syntax { markup: true, ..syn("XML", &["xml", "html", "htm", "xhtml", "shtml", "svg", "xaml", "csproj", "vcxproj", "props", "targets", "plist", "resx", "config", "manifest", "nuspec", "xsd", "xsl"], &[], &[("<!--", "-->")], DQ_SQ, &[]) },
    Syntax { ident_extra: b"@-", ..syn("CSS", &["css", "scss", "less"], &[], C_BLOCK, DQ_SQ, CSS) },
    syn("Markdown", &["md", "markdown", "mdx"], &[], &[("<!--", "-->")], b"`", &[]),
    Syntax { diff: true, ..syn("Diff", &["diff", "patch"], &[], &[], &[], &[]) },
];
fn ident(c: u8, extra: &[u8]) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c >= 0x80 || extra.contains(&c)
}

fn is_keyword(s: &Syntax, word: &str) -> bool {
    if s.nocase {
        s.keywords.iter().any(|k| k.eq_ignore_ascii_case(word))
    } else {
        s.keywords.contains(&word)
    }
}

fn push(out: &mut Vec<(u32, u32, Tone)>, a: usize, b: usize, tone: Tone) {
    if a >= b {
        return;
    }
    match out.last_mut() {
        Some(last) if last.2 == tone && last.1 == a as u32 => last.1 = b as u32,
        _ => out.push((a as u32, b as u32, tone)),
    }
}

fn starts(b: &[u8], i: usize, p: &str, nocase: bool) -> bool {
    b.get(i..i + p.len()).is_some_and(|w| if nocase { w.eq_ignore_ascii_case(p.as_bytes()) } else { w == p.as_bytes() })
}

fn char_end(b: &[u8], i: usize) -> usize {
    match b.get(i + 1) {
        Some(b'\\') => (i + 3..b.len().min(i + 12)).find(|&j| b[j] == b'\'').map_or(i, |j| j + 1),
        Some(&c) => {
            let n = match c {
                0xF0.. => 4,
                0xE0.. => 3,
                0xC0.. => 2,
                _ => 1,
            };
            if b.get(i + 1 + n) == Some(&b'\'') {
                i + 2 + n
            } else {
                i
            }
        }
        None => i,
    }
}

fn string_end(b: &[u8], i: usize, q: u8) -> usize {
    let mut j = i + 1;
    while j < b.len() {
        match b[j] {
            b'\\' if q != b'`' || j + 1 < b.len() => j += 2,
            c if c == q => return j + 1,
            _ => j += 1,
        }
    }
    b.len()
}

fn quoted(line: &str, mut start: usize, end: usize, tone: Tone, out: &mut Vec<(u32, u32, Tone)>) {
    while let Some(offset) = line[start..end].find('\\') {
        let a = start + offset;
        push(out, start, a, tone);
        let rest = &line[a + 1..end];
        let count = match rest.as_bytes().first() {
            Some(b'u') if rest.as_bytes().get(1..5).is_some_and(|s| s.iter().all(u8::is_ascii_hexdigit)) => 5,
            Some(b'x') if rest.as_bytes().get(1..3).is_some_and(|s| s.iter().all(u8::is_ascii_hexdigit)) => 3,
            _ => rest.chars().next().map_or(0, char::len_utf8),
        };
        start = a + 1 + count;
        push(out, a, start, Tone::Escape);
    }
    push(out, start, end, tone);
}

fn identifier(s: &Syntax, word: &str, before: &str, after: &str, tag: bool) -> Tone {
    let next = after.trim_start();
    let prefix = before.trim_end();
    if s.markup {
        return if tag { Tone::Attribute } else { Tone::Plain };
    }
    if s.name == "Markdown" {
        return if prefix.ends_with('[') {
            Tone::Field
        } else if before.trim_start().starts_with('#') {
            Tone::Keyword
        } else {
            Tone::Plain
        };
    }
    if prefix.ends_with('@') || prefix.ends_with("#[") || prefix.ends_with("#![") {
        return Tone::Attribute;
    }
    if s.name == "Rust" && next.starts_with('!') && !next.starts_with("!=") {
        return Tone::Macro;
    }
    if (next.starts_with(':') && !next.starts_with("::")) || s.name == "TOML" && next.starts_with('=') || prefix.ends_with('.') && !next.starts_with('(') {
        return Tone::Field;
    }
    if matches!(word, "true" | "false" | "null" | "True" | "False" | "None" | "undefined" | "nil" | "NULL" | "NaN" | "Infinity" | "self" | "this") {
        return Tone::Value;
    }
    if matches!(word, "i8" | "i16" | "i32" | "i64" | "i128" | "u8" | "u16" | "u32" | "u64" | "u128" | "f32" | "f64" | "usize" | "isize" | "str" | "int" | "float" | "bool" | "char" | "string" | "boolean" | "number" | "void" | "any" | "unknown") {
        return Tone::Type;
    }
    if is_keyword(s, word) {
        return Tone::Keyword;
    }
    if next.starts_with('(') || prefix.ends_with("fn") && before.ends_with(' ') || matches!(s.name, "Shell" | "PowerShell") && (prefix.is_empty() || prefix.ends_with('|')) && !word.starts_with('$') {
        return Tone::Function;
    }
    if word.starts_with('$') {
        return Tone::Field;
    }
    if word.as_bytes()[0].is_ascii_uppercase() {
        return if word.len() > 1 && !word.bytes().any(|b| b.is_ascii_lowercase()) { Tone::Value } else { Tone::Type };
    }
    Tone::Plain
}

pub(crate) fn highlight(s: &Syntax, line: &str, state: &mut Option<u8>, out: &mut Vec<(u32, u32, Tone)>) {
    let b = line.as_bytes();
    if s.diff {
        let tone = match b.first() {
            Some(b'+') => Tone::Added,
            Some(b'-') => Tone::Removed,
            Some(b'@') => Tone::Keyword,
            _ => Tone::Plain,
        };
        return push(out, 0, b.len(), tone);
    }

    let mut i = 0;
    let mut tag = false;
    while i < b.len() {
        if let Some(k) = (*state).filter(|k| (*k as usize) < s.block.len()) {
            let end = s.block[k as usize].1;
            let stop = (i..b.len()).find(|&j| starts(b, j, end, false)).map_or(b.len(), |j| {
                *state = None;
                j + end.len()
            });
            push(out, i, stop, Tone::Comment);
            i = stop;
            continue;
        }
        if let Some(k) = s.block.iter().position(|(open, _)| starts(b, i, open, false)) {
            *state = Some(k as u8);
            push(out, i, i + s.block[k].0.len(), Tone::Comment);
            i += s.block[k].0.len();
            continue;
        }
        if s.line.iter().any(|p| starts(b, i, p, s.nocase)) {
            return push(out, i, b.len(), Tone::Comment);
        }
        let c = b[i];
        if s.markup && c == b'<' {
            let mut j = i + 1;
            while j < b.len() && matches!(b[j], b'/' | b'?' | b'!') {
                j += 1;
            }
            let start = j;
            while j < b.len() && (ident(b[j], b"-:.")) {
                j += 1;
            }
            push(out, i, start, Tone::Punctuation);
            push(out, start, j, Tone::Keyword);
            tag = true;
            i = j;
            continue;
        }
        if s.markup && c == b'>' {
            tag = false;
        }
        if s.quotes.contains(&c) && (!s.markup || tag) {
            let end = if c == b'\'' && s.char_quote { char_end(b, i) } else { string_end(b, i, c) };
            if end > i {
                let key = line[end..].trim_start().starts_with([':', '=']) && matches!(s.name, "JSON" | "YAML" | "TOML" | "JavaScript");
                quoted(line, i, end, if key { Tone::Field } else { Tone::String }, out);
                i = end;
                continue;
            }
        }
        let prev_ident = i > 0 && ident(b[i - 1], s.ident_extra);
        if c.is_ascii_digit() && !prev_ident && !s.markup {
            let mut j = i + 1;
            while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == b'.' || b[j] == b'_') {
                j += 1;
            }
            push(out, i, j, Tone::Number);
            i = j;
            continue;
        }
        if ident(c, s.ident_extra) && !c.is_ascii_digit() {
            let mut j = i + 1;
            while j < b.len() && ident(b[j], s.ident_extra) {
                j += 1;
            }
            let word = &line[i..j];
            push(out, i, j, identifier(s, word, &line[..i], &line[j..], tag));
            i = j;
            continue;
        }
        let n = line[i..].chars().next().map_or(1, char::len_utf8);
        push(
            out,
            i,
            i + n,
            if s.name == "Markdown" && matches!(c, b'#' | b'>' | b'*' | b'_') {
                Tone::Keyword
            } else if c.is_ascii_punctuation() {
                Tone::Punctuation
            } else {
                Tone::Plain
            },
        );
        i += n;
    }
}

pub(crate) fn language(name: &str) -> Option<&'static Syntax> {
    let n = name.to_ascii_lowercase();
    let ext = match n.as_str() {
        "typescript" => "ts",
        "csharp" => "cs",
        "c++" => "cpp",
        "golang" => "go",
        "pwsh" => "ps1",
        "console" => "sh",
        other => other,
    };
    SYNTAXES.iter().find(|s| s.name.eq_ignore_ascii_case(ext) || s.exts.contains(&ext))
}
