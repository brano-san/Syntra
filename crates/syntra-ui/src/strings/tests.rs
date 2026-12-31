use super::{Label, Lang, Language, ALL};
use syntra_core::records::Settings;

fn placeholders(text: &str) -> Vec<&str> {
    let mut result = Vec::new();
    let mut rest = text;
    while let Some((head, tail)) = rest.split_once('{') {
        assert!(!head.contains('}'));
        let (key, tail) = tail.split_once('}').unwrap();
        assert_eq!(key, "count");
        result.push(key);
        rest = tail;
    }
    assert!(!rest.contains('}'));
    result.sort_unstable();
    result
}

#[test]
fn language_registry_roundtrips_and_unknown_values_preserve_other_settings() {
    assert_eq!(Settings::default().language, Language::English);
    for (setting, expected) in [("{}", Language::English), (r#"{"language":"xx","sidebar_open":false}"#, Language::English), (r#"{"language":"system"}"#, Language::System), (r#"{"language":"russian"}"#, Language::Russian)] {
        let settings: Settings = serde_json::from_str(setting).unwrap();
        assert_eq!(settings.language, expected);
        assert_eq!(settings.sidebar_open, !setting.contains("sidebar_open"));
    }
    assert!(!Language::English.russian(true));
    assert!(Language::System.russian(true));
    assert!(!Language::System.russian(false));
    assert!(Language::Russian.russian(false));
    let mut names = std::collections::HashSet::new();
    for language in Language::OPTIONS {
        let settings = Settings { language, ..Default::default() };
        let stored = serde_json::to_string(&settings).unwrap();
        let restored: Settings = serde_json::from_str(&stored).unwrap();
        assert_eq!(restored.language, language);
        assert!(names.insert(Lang(false).language_name(language)));
    }
}

#[test]
fn catalogue_is_complete_with_matching_placeholders() {
    for &key in ALL {
        let en = Lang(false).t(key);
        let ru = Lang(true).t(key);
        assert!(!en.trim().is_empty() && !ru.trim().is_empty(), "{key:?}");
        assert_eq!(placeholders(en), placeholders(ru), "{key:?}");
    }
    assert_eq!(Lang(false).with_count(Label::CompletedCount, 48), "Completed · 48");
    assert_eq!(Lang(true).with_count(Label::HistoryCount, 52), "История · 52");
}

#[test]
fn missing_icon_names_the_project_menu_action() {
    for l in [Lang(true), Lang(false)] {
        assert!(l.t(Label::IconMissing).contains(l.t(Label::ChangeIcon)));
    }
}

#[test]
fn calendar_plural_and_decimal_follow_the_chosen_language() {
    let [en, ru] = [Lang(false), Lang(true)];
    assert_eq!(en.clock(-60_000, 0), "12-31 23:59");
    assert_eq!(ru.clock(-60_000, 0), "31.12 23:59");
    assert_eq!(ru.clock(0, 60_000), "00:00");
    assert_eq!(en.decimal(12.5), "12.5");
    assert_eq!(ru.decimal(12.5), "12,5");
    assert_eq!([0, 1, 2, 5, 11, 12, 14, 21, 22, 111].map(|n| ru.plural(n)), [2, 0, 1, 2, 2, 2, 2, 0, 1, 2]);
    assert_eq!([0, 1, 2, 11, 21].map(|n| en.plural(n)), [1, 0, 1, 1, 1]);
}

#[test]
fn durations_and_amounts_follow_the_chosen_language() {
    use crate::{duration::elapsed, transcript::metrics::compact};
    for (value, en, ru) in [(0., "0", "0"), (0.05, "0.1", "0,1"), (12.5, "12.5", "12,5"), (99.96, "100", "100"), (1234.5, "1234.5", "1234,5")] {
        assert_eq!([Lang(false).decimal(value), Lang(true).decimal(value)], [en, ru]);
    }
    for (value, en, ru) in [(9_999, "9999", "9999"), (12_500, "12.5K", "12,5 тыс."), (3_400_000, "3.4M", "3,4 млн")] {
        assert_eq!([compact(value, false), compact(value, true)], [en, ru]);
    }
    for ms in [1_000, 61_000, 3_661_000, 90_061_000] {
        let [en, ru] = [elapsed(ms, false), elapsed(ms, true)];
        assert!(!cyrillic(&en) && cyrillic(&ru), "{en} / {ru}");
        let digits = |text: &str| text.chars().filter(char::is_ascii_digit).collect::<String>();
        assert_eq!(digits(&en), digits(&ru));
    }
}

fn cyrillic(text: &str) -> bool {
    text.chars().any(|c| ('\u{400}'..='\u{4ff}').contains(&c))
}

#[test]
fn repeated_catalogue_labels_share_one_translation() {
    let separate = [Label::ShortAsk, Label::ExtraHighShort, Label::ChatFinished, Label::SignedOut, Label::DefaultModelValue];
    let mut seen = std::collections::HashMap::new();
    for &key in ALL.iter().filter(|key| !separate.contains(key)) {
        let (en, ru) = (Lang(false).t(key), Lang(true).t(key));
        assert!(key == Label::English || cyrillic(ru), "{key:?} has no Russian text: {ru}");
        assert!(key == Label::Russian || !cyrillic(en), "{key:?} has Russian text in English: {en}");
        let (first, translation) = *seen.entry(en).or_insert((key, ru));
        assert_eq!(translation, ru, "{first:?} and {key:?} translate {en:?} differently");
    }
}

fn direct_pairs(source: &str) -> Vec<(&str, &str)> {
    let quote = |text: &str, at: usize| text[..at].bytes().rev().take_while(|&byte| byte == b'\\').count() % 2 == 0;
    source
        .match_indices("\",")
        .filter_map(|(end, _)| {
            let start = source[..end].rmatch_indices('"').find(|&(at, _)| quote(source, at))?.0;
            let rest = source[end + 2..].trim_start().strip_prefix('"')?;
            let close = rest.match_indices('"').find(|&(at, _)| quote(rest, at))?.0;
            let (en, ru) = (&source[start + 1..end], &rest[..close]);
            let tail = rest[close + 1..].trim_start();
            let alone = source[..start].trim_end().ends_with(['(', ':']) && tail.strip_prefix(',').unwrap_or(tail).trim_start().starts_with([')', ';']);
            (alone && en.contains(char::is_alphabetic) && !cyrillic(en) && cyrillic(ru)).then_some((en, ru))
        })
        .collect()
}

#[test]
fn a_text_written_in_place_keeps_the_translation_used_elsewhere() {
    let sample = r#"say("a \"b\"", "б"); phrase!("c", "д \"е\"",); Key:"f","ж"; ("Read", "file", "Прочитал", ["файл"]); [("g", 1), ("h", x)]; say(x, "и")"#;
    assert_eq!(direct_pairs(sample), [(r#"a \"b\""#, "б"), ("c", r#"д \"е\""#), ("f", "ж")]);
    let known: std::collections::HashMap<_, _> = include_str!("varied.txt").lines().filter_map(|line| line.split_once(" = ")).map(|(en, all)| (en, all.split(" | ").collect::<Vec<_>>())).collect();
    let files: Vec<_> = ["src", "../syntra/src"].into_iter().flat_map(sources).collect();
    let mut found = std::collections::BTreeMap::<&str, std::collections::BTreeSet<&str>>::new();
    let mut pairs = 0;
    for (en, ru) in files.iter().flat_map(|(_, source)| direct_pairs(source)) {
        pairs += 1;
        found.entry(en).or_default().insert(ru);
    }
    assert!(pairs > 1000, "only {pairs} pairs were found");
    let varied: Vec<_> = found.iter().filter(|(en, all)| all.len() > 1 && !known.get(*en).is_some_and(|known| all.iter().all(|ru| known.contains(ru)))).collect();
    assert!(varied.is_empty(), "reuse one translation or list the difference in varied.txt: {varied:#?}");
}

fn sources(folder: &str) -> Vec<(String, String)> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(folder);
    let mut folders = vec![root.clone()];
    let mut files = Vec::new();
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                if path.file_name().unwrap() != "tests" {
                    folders.push(path);
                }
            } else if path.extension().is_some_and(|ext| ext == "rs") && path.file_name().unwrap() != "tests.rs" {
                files.push((path.strip_prefix(&root).unwrap().to_string_lossy().replace('\\', "/"), std::fs::read_to_string(&path).unwrap()));
            }
        }
    }
    files
}

#[test]
fn fractions_shown_to_the_user_use_the_language_separator() {
    const PENDING: [(&str, &str); 3] = [("app/composer/attachments.rs", "{:.1} {unit}"), ("app/process_usage.rs", "{:.1} {}"), ("app/suggestions/native.rs", "{percent:.1}%")];
    let mut violations = Vec::new();
    for (file, source) in sources("src") {
        let lines: Vec<_> = source.lines().collect();
        for (index, line) in lines.iter().enumerate() {
            let fraction = line.contains("format!(") && (1..=3).any(|digits| line.contains(&format!(":.{digits}}}")));
            let localized = lines[index..].iter().take_while(|line| **line != "}").take(28).any(|line| line.contains(".replace('.', \",\")"));
            if fraction && !localized && file != "strings.rs" && !PENDING.iter().any(|(pending, text)| file == *pending && line.contains(text)) {
                violations.push(format!("{file}:{} {}", index + 1, line.trim()));
            }
        }
    }
    assert!(violations.is_empty(), "use Lang::decimal:\n{}", violations.join("\n"));
}

#[test]
fn direct_menu_label_alert_and_accessibility_literals_require_translation() {
    let mut violations = Vec::new();
    for (file, source) in sources("src") {
        for (index, line) in source.lines().enumerate() {
            let direct = ["Item::new(", ".error(", ".announce("].into_iter().find_map(|prefix| line.split_once(prefix).map(|(_, rest)| rest));
            let label = line.split_once(".label(").and_then(|(_, rest)| rest.split_once(", Style::")).and_then(|(args, _)| args.rsplit_once(", ")).map(|(_, label)| label).filter(|text| text.ends_with('"'));
            let accessible = line.split_once(".put(").and_then(|(_, rest)| rest.split_once("Role::")).and_then(|(_, rest)| rest.split_once(", ")).map(|(_, label)| label);
            for arg in [direct, label, accessible].into_iter().flatten() {
                let Some((literal, _)) = arg.trim_start().strip_prefix('"').and_then(|s| s.split_once('"')) else { continue };
                if literal.chars().any(char::is_alphabetic) && !matches!(literal, "Syntra" | "Fast" | "Remote Control") {
                    violations.push(format!("{}:{} {literal}", file, index + 1));
                }
            }
        }
    }
    assert!(violations.is_empty(), "{}", violations.join("\n"));
}
