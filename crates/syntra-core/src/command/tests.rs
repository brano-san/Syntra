use super::*;

fn lowercase_copy_marker(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    let prefixed = ["bearer ", "bearer\t", "sk-", "ghp_", "github_pat_", "-----begin private key", "-----begin rsa private key", "-----begin openssh private key"];
    let starts_word = |before: &str| !before.ends_with(|c: char| c.is_ascii_alphanumeric()) || ["\\n", "\\r", "\\t"].iter().any(|escape| before.ends_with(escape));
    if prefixed.iter().any(|&prefix| text.match_indices(prefix).any(|(i, _)| starts_word(&text[..i]))) {
        return true;
    }
    let fields = ["authorization", "cookie", "password", "access_token", "refresh_token", "client_secret", "api_key", "api-key", "apikey", "accesstoken", "refreshtoken", "clientsecret", "token"];
    fields.iter().any(|&field| {
        text.match_indices(field).any(|(at, name)| {
            let rest = &text[at + name.len()..];
            if field == "token" {
                let before = &text[..at];
                if let Some(prefix) = before.strip_suffix("--") {
                    if !prefix.is_empty() && !prefix.ends_with([' ', '\t', '\n', '"', '\'']) && !prefix.ends_with("\\n") && !prefix.ends_with("\\t") {
                        return false;
                    }
                    let argument = rest.strip_prefix("\",\"").filter(|_| prefix.ends_with("[\"") || prefix.ends_with(",\""));
                    let value = rest.strip_prefix('=').or_else(|| rest.strip_prefix(char::is_whitespace)).or_else(|| rest.strip_prefix("\\t")).or(argument);
                    let value = value.map(|v| v.trim_matches([' ', '\t', '\\', '"', '\'', '}', ']', ','])).unwrap_or_default();
                    return !value.is_empty() && !value.starts_with(['$', '<', '-']);
                }
                if before.ends_with(|c: char| c.is_alphanumeric() || matches!(c, '_' | '-')) && !before.ends_with("\\n") && !before.ends_with("\\t") {
                    return false;
                }
                let Some(value) = rest.trim_start_matches(['\\', '"', '\'', ' ', '\t']).strip_prefix([':', '=']) else { return false };
                let literal = value.trim_start().trim_start_matches('\\');
                let Some(quote @ ('"' | '\'')) = literal.chars().next() else { return false };
                let Some((key, _)) = literal[1..].split_once(quote) else { return false };
                let key = key.trim_end_matches('\\');
                return key.len() >= 16 && !key.contains(char::is_whitespace) && key.bytes().any(|b| b.is_ascii_alphabetic()) && key.bytes().any(|b| b.is_ascii_digit());
            }
            let rest = rest.strip_prefix('s').unwrap_or(rest);
            let tail = rest.trim_start_matches(['\\', '"', '\'', ' ', '\t']);
            tail.starts_with([':', '=', '>'])
                || text[..at].ends_with('-') && (rest.is_empty() || rest.starts_with(char::is_whitespace) || rest.starts_with(['"', '\'']) || tail.starts_with(','))
                || text[..at].ends_with('"') && rest.starts_with('"')
                || rest.starts_with(" is ")
        })
    })
}

#[test]
fn credential_scan_matches_the_previous_search_on_generated_text() {
    let fragments = [
        "bearer ",
        "bearer\t",
        "sk-",
        "ghp_",
        "github_pat_",
        "-----begin private key",
        "-----BEGIN RSA PRIVATE KEY",
        "-----begin openssh private key",
        "authorization",
        "cookie",
        "password",
        "access_token",
        "refresh_token",
        "client_secret",
        "api_key",
        "api-key",
        "apikey",
        "accesstoken",
        "refreshtoken",
        "clientsecret",
        "token",
        "token",
        "token",
        "--token",
        "\"--token\",\"",
        "s",
        " is ",
        "is",
        ":",
        "=",
        ">",
        "-",
        "--",
        "_",
        "\"",
        "'",
        "\\",
        "\\n",
        "\\r",
        "\\t",
        "\n",
        "\t",
        " ",
        ",",
        "[",
        "]",
        "}",
        "$",
        "<",
        "a",
        "be",
        "co",
        "7",
        "abcdefgh12345678",
        "abcdefghijklmnop",
        "1234567812345678",
        "é",
        "пароль",
        "İ",
        "K",
        "\u{a0}",
        "😀",
    ];
    let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
    let mut next = |limit: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % limit as u64) as usize
    };
    let mut found = [0; 2];
    for _ in 0..400_000 {
        let mut text = String::new();
        for _ in 0..1 + next(7) {
            let fragment = fragments[next(fragments.len())];
            match next(4) {
                0 => text.push_str(&fragment.to_uppercase()),
                1 => text.extend(fragment.chars().enumerate().map(|(at, c)| if at % 2 == 0 { c.to_ascii_uppercase() } else { c })),
                2 => text.extend(fragment.chars().take(1 + next(fragment.chars().count()))),
                _ => text.push_str(fragment),
            }
        }
        let expected = lowercase_copy_marker(&text);
        assert_eq!(credential_marker(&text), expected, "{text:?}");
        found[usize::from(expected)] += 1;
    }
    assert!(found.iter().all(|count| *count > 20_000), "{found:?}");
}

#[test]
#[ignore = "manual timing, run with --release"]
fn credential_scan_timing() {
    let text = "   Compiling syntra-core v0.7.0 (C:/work/syntra)\ntest session::tests::result_is_kept ... ok\nwarning: unused import `std::path::Path`\n".repeat(1500);
    for (name, scan) in [("previous", lowercase_copy_marker as fn(&str) -> bool), ("current", credential_marker)] {
        let start = std::time::Instant::now();
        for _ in 0..200 {
            assert!(!scan(std::hint::black_box(&text)));
        }
        println!("{name}: {} bytes, {:?} each", text.len(), start.elapsed() / 200);
    }
}
