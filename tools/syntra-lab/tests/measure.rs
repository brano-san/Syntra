#![allow(clippy::unwrap_used, clippy::expect_used)]
use syntra_lab::{corpus, Style};
use syntra_core::{
    event::{AgentEvent, Scope, SessionEvent},
    ids::{SessionId, ConnectionId},
    session::{SessionState, Change},
    document::{Document, Applied},
};
use std::{
    process::Command,
    time::{Instant, Duration},
};
use serde_json::Value;

const LAB: &str = env!("CARGO_BIN_EXE_syntra-lab");

#[test]
fn cli_matches_public_iterator_and_reduces_without_missing_patches() {
    for style in ["mixed", "code", "prose", "tools", "giant-paragraph", "giant-block"] {
        let result = Command::new(LAB).args(["corpus", "--seed", "10", "--words", "513", "--style", style]).output().unwrap();
        assert!(result.status.success());
        let mut state = SessionState::new(SessionId(1), Default::default());
        state.connecting(ConnectionId(2));
        let mut doc = Document::default();
        let data = String::from_utf8(result.stdout).unwrap();
        let mut expected = corpus(513, style.parse().unwrap(), 10);
        let mut words = 0;
        let mut output = String::new();
        let mut turns = 0;
        for (i, line) in data.lines().enumerate() {
            let event: AgentEvent = serde_json::from_str(line).unwrap();
            assert_eq!(expected.next().as_ref(), Some(&event));
            match &event {
                AgentEvent::TextDelta { text, .. } => output.push_str(text),
                AgentEvent::TextFinished { text, .. } => {
                    assert_eq!(&output, &**text);
                    words += text.split_whitespace().count();
                    output.clear();
                    turns += 1;
                    if style == "giant-block" {
                        assert!(text.starts_with("```rust\n") && text.ends_with("\n```"));
                    }
                    if style == "giant-paragraph" {
                        assert!(!text.contains('\n'));
                    }
                }
                _ => {}
            }
            assert!(state.apply(SessionEvent { session: SessionId(1), connection: ConnectionId(2), at_ms: i as i64, scope: Scope::Foreground, event }));
            for change in state.take_batch().iter().flat_map(|batch| batch.changes.iter()) {
                if let Change::Block { patch, .. } = change {
                    assert!(!matches!(doc.apply(patch.clone()), Applied::Missing(_)));
                }
            }
        }
        assert!(expected.next().is_none());
        assert_eq!(words, 513);
        assert!(state.status().turn.is_none());
        assert_eq!(state.status().finished_turns, turns);
        assert_eq!(doc.len(), state.transcript().len());
        if style.starts_with("giant-") {
            assert_eq!(turns, 1);
        }
    }
}

#[test]
fn corpus_has_variety_and_exact_edges() {
    for style in [Style::Mixed, Style::Prose, Style::Code, Style::Tools, Style::GiantParagraph, Style::GiantBlock] {
        assert!(corpus(0, style, 0).next().is_none());
        for n in 1..50 {
            let words: usize = corpus(n, style, 3).filter_map(|e| if let AgentEvent::TextFinished { text, .. } = e { Some(text.split_whitespace().count()) } else { None }).sum();
            assert_eq!(words, n);
        }
        assert!(!corpus(500, style, 0).eq(corpus(500, style, 1)));
    }
    let mut body = String::new();
    let mut diff = false;
    let mut output = false;
    for event in corpus(4000, Style::Mixed, 44) {
        match event {
            AgentEvent::TextFinished { text, .. } => body.push_str(&text),
            AgentEvent::OperationFinished { result, .. } => diff |= result.changes.iter().any(|change| change.diff.is_some()),
            AgentEvent::OperationOutput { chunk, .. } => output |= !chunk.is_empty(),
            _ => {}
        }
    }
    assert!(diff && output);
    for marker in ["Проверка", "Stage", "```rust", "```python", "```sql", "|---", "[report]"] {
        assert!(body.contains(marker), "{marker}");
    }
    assert!(body.lines().any(|line| line.len() > 4096));
}

#[test]
fn million_word_paragraph_is_one_block() {
    let mut finals = 0;
    let mut bytes = 0;
    for event in corpus(1_000_000, Style::GiantParagraph, u64::MAX) {
        match event {
            AgentEvent::TextDelta { text, .. } => bytes += text.len(),
            AgentEvent::TextFinished { text, .. } => {
                assert_eq!(text.len(), bytes);
                assert_eq!(text.split_whitespace().count(), 1_000_000);
                finals += 1;
            }
            _ => {}
        }
    }
    assert_eq!(finals, 1);
}

#[test]
fn benchmarks_report_real_samples() {
    let start = Instant::now();
    for (name, expected) in [("core", 3), ("layout", 2)] {
        let output = Command::new(LAB).args(["bench", name]).output().unwrap();
        assert!(output.status.success());
        let stdout = String::from_utf8(output.stdout).unwrap();
        assert!(stdout.starts_with("benchmark"));
        let mut metrics = 0;
        for line in stdout.lines().filter(|l| l.starts_with('{')) {
            let metric: Value = serde_json::from_str(line).unwrap();
            assert!(metric["iterations"].as_u64().unwrap() >= 1000);
            let ns = ["median_ns", "p95_ns", "worst_ns"].map(|k| metric[k].as_u64().unwrap());
            assert!(ns.is_sorted() && ns[0] > 0);
            assert!(metric["units_per_second"].as_f64().unwrap() > 0.);
            metrics += 1;
        }
        assert_eq!(metrics, expected);
    }
    assert!(start.elapsed() < Duration::from_secs(60));
}
