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
fn direct_menu_label_alert_and_accessibility_literals_require_translation() {
    let mut folders = vec![std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src")];
    let mut violations = Vec::new();
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                if path.file_name().unwrap() != "tests" {
                    folders.push(path);
                }
                continue;
            }
            if path.extension().is_none_or(|ext| ext != "rs") || path.file_name().unwrap() == "tests.rs" {
                continue;
            }
            let source = std::fs::read_to_string(&path).unwrap();
            for (index, line) in source.lines().enumerate() {
                let direct = ["Item::new(", ".error(", ".announce("].into_iter().find_map(|prefix| line.split_once(prefix).map(|(_, rest)| rest));
                let label = line.split_once(".label(").and_then(|(_, rest)| rest.split_once(", Style::")).and_then(|(args, _)| args.rsplit_once(", ")).map(|(_, label)| label).filter(|text| text.ends_with('"'));
                let accessible = line.split_once(".put(").and_then(|(_, rest)| rest.split_once("Role::")).and_then(|(_, rest)| rest.split_once(", ")).map(|(_, label)| label);
                for arg in [direct, label, accessible].into_iter().flatten() {
                    let Some((literal, _)) = arg.trim_start().strip_prefix('"').and_then(|s| s.split_once('"')) else { continue };
                    if literal.chars().any(char::is_alphabetic) && !matches!(literal, "Syntra" | "Fast" | "Remote Control") {
                        violations.push(format!("{}:{} {literal}", path.display(), index + 1));
                    }
                }
            }
        }
    }
    assert!(violations.is_empty(), "{}", violations.join("\n"));
}
