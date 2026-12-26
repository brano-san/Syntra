use syntra_lab::{corpus, Style};
use syntra_core::event::{AgentEvent, ImageSource};

#[test]
fn four_histories_count_content_and_streamed_fences() {
    let (mut code, mut tools, mut large, mut images, mut links, mut tables, mut partial, mut long) = (0, 0, 0, 0, 0, 0, 0, 0);
    for seed in 42..46 {
        let mut words = 0;
        let mut chunks = String::new();
        let mut open = false;
        for event in corpus(1_000_000, Style::Stress, seed) {
            match event {
                AgentEvent::TextDelta { text, .. } => {
                    chunks.push_str(&text);
                    open |= chunks.starts_with("```rust\n") && !chunks.contains("\n```");
                }
                AgentEvent::TextFinished { text, .. } => {
                    assert_eq!(&chunks, &*text);
                    if open && text.contains("\n```") {
                        partial += 1
                    }
                    chunks.clear();
                    open = false;
                    words += text.split_whitespace().filter(|s| s.chars().any(char::is_alphabetic)).count();
                    let mut inside = false;
                    for line in text.lines() {
                        if line.starts_with("```") {
                            inside = !inside
                        } else if inside && !line.trim().is_empty() {
                            code += 1
                        }
                    }
                    assert!(!inside);
                    links += text.matches("](./report.md)").count();
                    tables += text.matches("|:---|---:|---:|").count();
                    if text.len() > 128 * 1024 {
                        long += 1
                    }
                }
                AgentEvent::Image { image: ImageSource::Encoded { bytes, .. }, .. } if bytes.starts_with(b"\x89PNG") => images += 1,
                AgentEvent::OperationStarted { .. } => tools += 1,
                AgentEvent::OperationFinished { result, .. } => {
                    for change in result.changes {
                        if let Some(diff) = change.diff {
                            let lines = diff.lines().filter(|l| l.starts_with(['+', '-'])).count();
                            if lines >= 20000 {
                                assert!(diff.len() <= 256 << 10);
                                large += 1
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        assert_eq!(words, 1_000_000);
    }
    println!("code={code} tools={tools} large={large} images={images} links={links} tables={tables} partial={partial} long={long}");
    assert!(code >= 100000 && tools >= 5000 && large == 1 && images > 0 && links > 0 && tables > 0 && partial >= 4 && long >= 4);
}
