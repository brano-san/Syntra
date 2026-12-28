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
