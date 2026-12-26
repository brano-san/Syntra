use super::*;
use crate::transcript::copy::markdown_text;
fn visible(doc: &Markdown, s: &str) -> String {
    let mut out = String::new();
    markdown_text(doc, s, 0..u64::MAX, &mut out);
    out
}

#[test]
fn every_split() {
    for src in [
        "# Title\n\nHi *мир* and **bold** ~~bad~~ [name][x].\n\n- [x] yep\n  - nested\n  - list\n\n> https://example.com and src/lib.rs:3:7\n\n| key | value |\n| --- | --- |\n| foo | `bar` |\n\n~~~rust\nlet x = 1;\n~~~\n\n![img](a.png)\n\n---\n\n[x]: https://example.com\n",
        "alpha\n\n```py\nprint(12)\n```\n\n**tail**\n\n[r]: ./ok\n\n[ref][r]",
        "before\n\n1. one\n\n2. two\n   > hi\n\n> quote\n> *end*\n\n# last\n\n```\nunclosed",
    ] {
        let full = Markdown::parse(src);
        for (i, _) in src.char_indices() {
            let mut md = Markdown::parse(&src[..i]);
            md.append(src);
            assert_eq!(md.parts, full.parts, "split {i}");
            assert_eq!(visible(&md, src), visible(&full, src));
        }
    }
}

#[test]
fn maps_and_targets() {
    let src = "**hello** [world](https://example.com) `src/lib.rs:2:4`\n\n- [x] ok";
    let doc = Markdown::parse(src);
    let rich = &doc.parts[0].rich;
    assert_eq!(rich.source(0, false), 2);
    assert_eq!(rich.source(5, true), 7);
    assert_eq!(rich.runs.iter().filter_map(|s| s.style.link.as_deref()).collect::<Vec<_>>(), ["https://example.com", "src/lib.rs:2:4"]);
    assert_eq!(visible(&doc, src), "hello world src/lib.rs:2:4\n- [x] ok");
}

#[test]
fn lexer_resumes() {
    let mut state = None;
    let mut out = Vec::new();
    let syntax = syntax::language("rust").unwrap();
    syntax::highlight(syntax, "/* abc", &mut state, &mut out);
    assert!(state.is_some());
    out.clear();
    syntax::highlight(syntax, "abc */ fn", &mut state, &mut out);
    assert_eq!(out.last().unwrap().2, syntax::Tone::Keyword);
    assert_eq!(state, None);
}

#[test]
fn streamed_one_character_at_a_time() {
    for src in [
        "Hello [label][ref]\n\n```rust\nlet a = `x`;\nprintln!();\n```\n\n[ref]: https://x.test/path\n\n[ref]\n",
        "- first\n\n- second\n\npara\n\n~~~text\nx\n~~~\n\n> end",
        "```rust\n\n```\n\n[see][a]\n\n[a]: https://x.org",
        "alpha\n\n```rust\nabc\n```x\n```\n\nlast",
        "[ref]: https://example.com\n\nA paragraph.\n\nAnother [ref] here.",
        "Head\n====\n\nTable\n\nA | B\n--|--\nx|y\n\nEnd\n",
    ] {
        let mut md = Markdown::default();
        for (i, c) in src.char_indices() {
            let partial = &src[..i + c.len_utf8()];
            md.append(partial);
            assert_eq!(md.parts, Markdown::parse(partial).parts, "{partial:?}");
        }
    }
}

#[test]
fn lines_stay_apart_and_words_are_not_files() {
    let doc = Markdown::parse("1\n2\n3\n");
    assert_eq!(doc.parts[0].rich.text, "1\n2\n3");
    for word in ["/login", "/clear", "and/or", "9/10", "26/12/2026", "etc."] {
        assert!(!is_link(word, false), "{word}");
    }
    assert!(is_link("src/app", true) && !is_link("9/10", true));
    for path in ["/etc/hosts", "/readme.md", "src/main.rs:12", "file:///C:/a%20b.txt", "./run", "crates/melro/src", "D:\\work"] {
        assert!(is_link(path, false), "{path}");
    }
}
