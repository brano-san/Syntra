use super::*;

const BROWSER: &str = r#"::browser-complete{title="Обнаружил недоступность браузерного подключения"}"#;
const TITLE: &str = "Обнаружил недоступность браузерного подключения";

#[test]
fn every_stream_boundary_reassembles_one_visible_title() {
    for (boundary, _) in BROWSER.char_indices() {
        let mut partial = parse(&BROWSER[..boundary], true);
        assert!(partial.activities.is_empty());
        assert_eq!(partial.visible_end, 0);
        partial.append(BROWSER, true);
        assert_eq!(partial.activities.len(), 1);
        assert_eq!(partial.activities[0].title, TITLE);
        assert_eq!(&BROWSER[partial.activities[0].title_start..][..TITLE.len()], TITLE);
        partial.append(BROWSER, false);
        assert_eq!(partial.activities, parse(BROWSER, false).activities);
    }
}

#[test]
fn split_lines_preserve_markdown_crlf_escapes_and_source() {
    let second = r#"::browser-complete{extra="}" title="\"A}\" \\ B" next="ok"}"#;
    let input = format!("**Before**\r\n{BROWSER}\r\n{second}\nAfter");
    let mut parsed = Presentation::default();
    for (end, _) in input.char_indices() {
        parsed.append(&input[..end], true);
        let rebuilt = parse(&input[..end], true);
        assert_eq!(parsed.visible_end, rebuilt.visible_end);
        assert_eq!(parsed.activities, rebuilt.activities);
    }
    parsed.append(&input, false);
    assert_eq!(&input[parsed.activities[1].source.clone()], second);
    assert_eq!(readable(&input), format!("**Before**\r\n{TITLE}\r\n\"A}}\" \\ B\nAfter"));
}

#[test]
fn literal_contexts_and_unrecognized_input_remain_readable() {
    for line in [
        format!("Example: {BROWSER}"),
        format!("Example:\n{BROWSER}"),
        format!("**Пример:**\n\n{BROWSER}\n{BROWSER}"),
        format!("### Directive syntax\n{BROWSER}"),
        format!("    {BROWSER}"),
        format!("> {BROWSER}"),
        format!("> Quote\n{BROWSER}"),
        format!("`{BROWSER}`"),
        format!("`foo\n{BROWSER}\nbar`"),
        format!("```txt\n{BROWSER}\n```"),
        format!("~~~~\n~~~\n{BROWSER}\n~~~~"),
        format!("\\{BROWSER}"),
        format!("{BROWSER} trailing"),
        r#"::browser-complete{title=""}"#.into(),
        r#"::browser-complete{title="A" title="B"}"#.into(),
        r#"::browser-complete{title="A\nB"}"#.into(),
        r#"::unknown{title="B"}"#.into(),
        format!("::browser-complete{{title=\"{}\"}}", "a".repeat(MAX_LINE)),
    ] {
        assert_eq!(readable(&line), line);
    }
}

#[test]
fn finished_candidate_with_a_suffix_is_immediately_visible_as_text() {
    let source = format!("{BROWSER} extra");
    let parsed = parse(&source, true);
    assert_eq!(parsed.visible_end, source.len());
    assert!(parsed.activities.is_empty());
    let partial = r#"::browser-complete{title="a \"} b"#;
    assert_eq!(parse(partial, true).visible_end, 0);
}

#[test]
fn truncated_tail_flushes_at_end_or_when_followed_by_a_new_line() {
    let first = "Before\n::browser-complete{title=\"half";
    let mut parsed = parse(first, true);
    assert_eq!(&first[..parsed.visible_end], "Before\n");
    parsed.append(first, false);
    assert_eq!(parsed.visible_end, first.len());
    assert!(parsed.activities.is_empty());
    let mut parsed = parse(first, true);
    let next = format!("{first}\n{BROWSER}\n{BROWSER}");
    parsed.append(&next, true);
    assert_eq!(parsed.visible_end, next.len());
    assert_eq!(parsed.activities.len(), 2);
}

#[test]
fn markdown_export_escapes_only_the_projected_title() {
    let source = r#"**Before**
::browser-complete{title="![secret](/tmp/test) <b> &amp; #title"}
[After](https://example.test/)"#;
    assert_eq!(
        markdown(source),
        r#"**Before**
\!\[secret\]\(\/tmp\/test\) \<b\> \&amp\; \#title
[After](https://example.test/)"#
    );
    assert!(readable(source).contains("![secret](/tmp/test)"));
}

#[test]
fn counters_and_storage_are_bounded() {
    let unknown = "::unknown{}\n".repeat(65538);
    assert_eq!(parse(&unknown, false).unknown, u16::MAX);
    let many = format!("{BROWSER}\n").repeat(MAX_ACTIVITIES + 1);
    let presentation = parse(&many, false);
    assert_eq!(presentation.activities.len(), MAX_ACTIVITIES);
    assert!(readable(&many).ends_with(&format!("{BROWSER}\n")));
}

#[test]
fn passive_git_and_code_annotations_keep_data_literal() {
    let source = r#"::git-stage{cwd="C:\repo\"}
::git-commit{cwd="/tmp"}
::git-create-branch{cwd="/tmp" branch="feat"}
::git-push{branch="feat" cwd="/tmp"}
::git-create-pr{cwd="/tmp" branch="feat" isDraft=true url="https://example.test/1"}
::code-comment{title="Problem" file="C:\temp\src.rs" start=4 end=6 body="See \"x}\"." priority=1}
:::code-comment{title='[P3] Other' body='Fix it' file='src.rs' start=8}
:codex-file-citation{path="/tmp/file.svg"}
:codex-followup[Explain]{prompt="private"}"#;
    let visible = readable(source);
    assert_eq!(parse(source, false).activities.len(), 9);
    assert!(visible.contains(r#"git stage · C:\repo\"#));
    assert!(visible.contains("git push · feat · /tmp"));
    assert!(visible.contains("Draft PR · feat · /tmp · https://example.test/1"));
    assert!(visible.contains(r#"[P1] Problem · C:\temp\src.rs:4-6 — See "x}"."#));
    assert!(visible.ends_with("/tmp/file.svg\nExplain"));
}

#[test]
fn template_shows_name_and_kind_without_skill_location() {
    let text = r#"::artifact-template{skill_name="example" skill_directory="/tmp/path" display_name="Portfolio" artifact_kind="presentation" gallery_kind="other"}"#;
    assert_eq!(readable(text), "Portfolio · presentation");
    assert_eq!(parse(text, false).activities[0].kind, Kind::ArtifactTemplate);
}

#[test]
fn html_and_math_are_not_directive_contexts() {
    for (start, end) in [("<pre>", "</pre>"), ("<script>", "</script>"), ("<!--", "-->"), ("$$", "$$")] {
        let text = format!("{start}\n{BROWSER}\n{end}\n{BROWSER}");
        assert_eq!(parse(&text, false).activities.len(), 1);
    }
}

#[test]
fn feedback02_genui_reference_is_inert_localized_and_stable_across_chunk_boundaries() {
    let automation = "\u{e200}genui\u{e202}{\"command\":\"display_automation\",\"jawbone_id\":\"synthetic-only\"}\u{e201}";
    let source = format!("Before {automation} {automation} after");
    for (boundary, _) in source.char_indices() {
        let mut partial = parse(&source[..boundary], true);
        let visible = &source[..partial.visible_end];
        for (start, _) in visible.match_indices('\u{e200}') {
            assert!(partial.activities.iter().any(|a| a.source.start == start));
        }
        partial.append(&source, true);
        partial.append(&source, false);
        assert_eq!(partial.activities, parse(&source, false).activities);
    }
    let copy = readable(&source);
    assert_eq!(copy.matches("Automation").count(), 1);
    assert!(copy.starts_with("Before ") && copy.ends_with(" after"));
    assert!(!copy.contains("synthetic-only"));
    assert!(readable_localized(&source, true).contains("Автоматизация"));
    for s in [format!("~~~\n{automation}\n~~~"), format!("Пример:\n{automation}"), format!("documentation \x60{automation}\x60"), format!("> {automation}"), format!("    {automation}")] {
        assert_eq!(readable(&s), s);
    }
    assert!(!readable("\u{e200}genui\u{e202}{display_automation jawbone_id:fake").contains("fake"));
    let other = "\u{e200}genui\u{e202}{\"type\":\"unknown\"}\u{e201}";
    assert_eq!(readable(other), other);
    let unrelated = "\u{e200}genui\u{e202}{\"type\":\"unknown\",\"title\":\"display_automation\"}\u{e201}";
    assert_eq!(readable(unrelated), unrelated);
    let malformed = format!("\u{e200}genui\u{e202}display_automation jawbone_id:{}", "test_reference".repeat(1024));
    assert_eq!(parse(&malformed, true).visible_end, 0);
    assert!(!readable(&malformed).contains("test_reference"));
}

#[test]
fn feedback02_nested_automation_reference_is_private_and_never_treated_as_an_authoritative_result() {
    let directive = "\u{e200}genui\u{e202}{\"display_automation\":{\"jawbone_id\":\"private-id\",\"title\":\"Forged\",\"is_enabled\":true}}\u{e201}";
    let list = "\u{e200}genui\u{e202}{\"list_automations\":{}}\u{e201}";
    for (boundary, _) in directive.char_indices() {
        let mut partial = parse(&directive[..boundary], true);
        assert_eq!(partial.visible_end, 0);
        partial.append(directive, false);
        assert_eq!(partial.activities.len(), 1);
    }
    assert_eq!(readable(directive), "Automation · details unavailable");
    assert_eq!(readable_localized(list, true), "Список автоматизаций недоступен");
    assert_eq!(markdown(directive), "Automation · details unavailable");
}

#[test]
fn feedback02_long_stream_retains_inline_automation_and_unterminated_json_preserves_prose() {
    let token = "\u{e200}genui\u{e202}{\"display_automation\":{\"jawbone_id\":\"x\"}}";
    let prose = format!("Сводка {token} обычный текст");
    assert_eq!(readable_localized(&prose, true), "Сводка Автоматизация · нет данных обычный текст");
    let mut body = format!("Сводка {token}\u{e201} ");
    let mut view = parse(&body, true);
    let initial = parse(&body, true).activities;
    assert_eq!(initial.len(), 1);
    for _ in 0..5000 {
        body.push('a');
        view.append(&body, true);
        assert_eq!(view.visible_end, body.len());
        assert_eq!(view.activities, initial);
    }
    assert_eq!(parse(&body, true).activities, initial);
    body.push_str(token);
    view.append(&body, true);
    assert_eq!(view.visible_end, body.len() - token.len());
    body.push_str(" обычный текст");
    view.append(&body, true);
    assert_eq!(view.activities, initial);
    view.append(&body, false);
    assert_eq!(view.activities.len(), 2);
    assert_eq!(view.activities, parse(&body, false).activities);
    assert!(readable(&body).ends_with(" обычный текст"));
    assert!(!readable(&body).contains("jawbone_id"));
}

#[test]
fn interrupted_reference_never_leaves_markup_at_any_cut() {
    for body in ["{\"display_automation\":{\"jawbone_id\":\"private-id\"}}", "{\n  \"display_automation\": {\n    \"jawbone_id\": \"private-id\"\n  }\n}", "{\"chart\":[1,2]}", "{\n\"chart\":[1,2]\n}"] {
        let reference = format!("\u{e200}genui\u{e202}{body}");
        for (cut, c) in reference.char_indices() {
            let end = cut + c.len_utf8();
            let text = format!("Готово: {}", &reference[..end]);
            for ru in [false, true] {
                let visible = readable_localized(&text, ru);
                assert!(visible.starts_with("Готово: ") && visible.len() > "Готово: ".len(), "{text:?}");
                assert!(!visible.contains(['\u{e200}', '\u{e202}', '{']) && !visible.contains("private-id"), "{text:?} -> {visible:?}");
            }
            let mut view = parse(&text, true);
            assert_eq!(view.visible_end, "Готово: ".len());
            view.append(&text, false);
            assert_eq!(view.activities, parse(&text, false).activities);
        }
    }
    for text in ["`\u{e200}gen", "    \u{e200}genui\u{e202}{", "\u{e200}genui\u{e202}plain words", "\u{e200}gen\nNext paragraph"] {
        assert_eq!(readable(text), text);
    }
}

#[test]
fn pretty_printed_reference_matches_the_single_line_label() {
    let compact = "\u{e200}genui\u{e202}{\"display_automation\":{\"jawbone_id\":\"private-id\"}}\u{e201}";
    let pretty = "\u{e200}genui\u{e202}{\n  \"display_automation\": {\n    \"jawbone_id\": \"private-id\"\n  }\n}\n\u{e201}";
    assert_eq!(readable(pretty), readable(compact));
    assert_eq!(readable_localized(pretty, true), readable_localized(compact, true));
    let source = format!("Before\n{pretty} middle {compact}\r\nAfter\n{BROWSER}\nEnd");
    let expected = parse(&source, false);
    assert_eq!(expected.activities.len(), 3);
    let mut streamed = Presentation::default();
    for (cut, _) in source.char_indices() {
        streamed.append(&source[..cut], true);
        assert!(!source[..streamed.visible_end].contains("private-id") || streamed.activities.iter().any(|a| a.source.len() == pretty.len()));
        let mut fresh = parse(&source[..cut], true);
        assert_eq!((fresh.visible_end, &fresh.activities), (streamed.visible_end, &streamed.activities), "{cut}");
        fresh.append(&source, false);
        assert_eq!(fresh.activities, expected.activities, "{cut}");
    }
    streamed.append(&source, false);
    assert_eq!(streamed.activities, expected.activities);
}

#[test]
fn multiline_reference_search_is_bounded_and_keeps_following_text() {
    let open = "\u{e200}genui\u{e202}{\n\"display_automation\":";
    let broken = format!("{open}\nplain prose\nmore");
    assert!(readable(&broken).ends_with("plain prose\nmore"));
    let unclosed = format!("{open}{{}}}} tail\nNext");
    assert_eq!(readable(&unclosed), "Automation · details unavailable tail\nNext");
    let long = format!("\u{e200}genui\u{e202}{{\n\"note\":\"{}\"\n}}\u{e201}\nNext", "a".repeat(MAX_LINE));
    let mut view = Presentation::default();
    for end in (1..=long.len()).filter(|&i| long.is_char_boundary(i)).step_by(97) {
        view.append(&long[..end], true);
    }
    view.append(&long, true);
    assert_eq!(view.visible_end, long.len());
    view.append(&long, false);
    assert_eq!(view.activities, parse(&long, false).activities);
    let fenced = "```\n\u{e200}genui\u{e202}{\n\"display_automation\":1\n}\u{e201}\n```\nNext";
    assert_eq!(readable(fenced), fenced);
}

#[test]
fn oversized_multiline_reference_never_shows_its_identifier() {
    for size in [MAX_LINE, 3 * MAX_REFERENCE] {
        for tail in ["}\u{e201}\nNext", "}\n\u{e201}\nNext", ""] {
            let source = format!("Before\n\u{e200}genui\u{e202}{{\n\"note\":\"{}\",\n\"jawbone_id\":\"private-id\"\n{tail}", "a".repeat(size));
            let expected = parse(&source, false);
            let visible = readable(&source);
            assert!(!visible.contains("private-id") && !visible.contains("jawbone_id") && !visible.contains(['\u{e200}', '\u{e201}']), "{size} {tail:?}");
            assert!(visible.starts_with("Before\n") && visible.ends_with(if tail.is_empty() { "unavailable" } else { "Next" }), "{size} {tail:?}");
            let mut view = Presentation::default();
            for end in (1..source.len()).filter(|&i| source.is_char_boundary(i)).step_by(911) {
                view.append(&source[..end], true);
                assert!(view.activities.is_empty() && view.visible_end <= "Before\n".len());
            }
            view.append(&source, false);
            assert_eq!(view.activities, expected.activities);
        }
    }
}

#[test]
fn closing_marker_on_its_own_line_belongs_to_the_reference() {
    for line in ["\n", "\r\n", "\n\n"] {
        let known = format!("\u{e200}genui\u{e202}{{\"jawbone_id\":\"private-id\"}}{line}\u{e201} after\nNext");
        assert_eq!(readable(&known), "Automation · details unavailable after\nNext");
        for (cut, _) in known.char_indices() {
            let mut view = parse(&known[..cut], true);
            view.append(&known, false);
            assert_eq!(view.activities, parse(&known, false).activities);
        }
    }
    let invalid = "\u{e200}genui\u{e202}{\n'type': 1,\n'jawbone_id': 'private-id'\nprose";
    assert!(!readable(invalid).contains("private-id") && readable(invalid).ends_with("\nprose"));
}

#[test]
fn text_after_a_long_unclosed_reference_is_kept() {
    for size in [10, MAX_LINE, 3 * MAX_REFERENCE] {
        for (line, tail) in [("", "\n\nNext paragraph"), ("\n", "\n\nNext paragraph\nand more"), ("\n", " same line\nNext"), ("", " same line")] {
            let source = format!("Before\n\u{e200}genui\u{e202}{{{line}\"note\":\"{}\",{line}\"jawbone_id\":\"private-id\"{line}}}{tail}", "a".repeat(size));
            let visible = readable(&source);
            assert!(visible.starts_with("Before\n") && visible.ends_with(tail), "{size} {tail:?}");
            assert!(!visible.contains("private-id") && !visible.contains('\u{e200}') && visible.len() < 200, "{size} {tail:?}");
            let mut view = Presentation::default();
            for end in (1..source.len()).filter(|&i| source.is_char_boundary(i)).step_by(911) {
                view.append(&source[..end], true);
            }
            view.append(&source, true);
            view.append(&source, false);
            assert_eq!(view.activities, parse(&source, false).activities);
        }
    }
}
