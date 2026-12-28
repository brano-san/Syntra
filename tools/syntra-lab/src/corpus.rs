use syntra_core::{event::*, ids::NativeId};
use std::{collections::VecDeque, str::FromStr, sync::Arc};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Style {
    Mixed,
    Stress,
    Prose,
    Code,
    GiantBlock,
    GiantParagraph,
    Tools,
}

impl FromStr for Style {
    type Err = &'static str;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "mixed" => Ok(Self::Mixed),
            "stress" => Ok(Self::Stress),
            "prose" => Ok(Self::Prose),
            "code" => Ok(Self::Code),
            "giant-block" => Ok(Self::GiantBlock),
            "giant-paragraph" => Ok(Self::GiantParagraph),
            "tools" => Ok(Self::Tools),
            _ => Err("expected mixed, stress, prose, code, giant-block, giant-paragraph or tools"),
        }
    }
}

const PROSE: &[&str] = &[
    "The reader keeps a bookmark at the first visible line. When the window narrows, long sentences wrap and the bookmark stays with the same word.",
    "Проверка заняла меньше минуты. В первом окне осталась история проекта, во втором видны изменения файла и результат последней сборки.",
    "We sampled the cache after opening each tab. Most pages were shared between views, but the active paragraph needed a separate layout.",
    "Если прокрутить журнал вверх во время ответа, новые строки появляются ниже экрана. Кнопка в углу снова переносит нас к концу переписки.",
    "A retry can arrive after the next request. Match each reply to its original identifier before updating the row or showing an error.",
    "Откройте копию отчёта в соседней панели. После изменения масштаба сравните ширину колонок и отступы рядом с заголовками.",
];
const CODE: &[(&str, &str)] = &[
    ("rust", "fn sum(rows: &[u64]) -> u64 {\n    rows.iter().copied().sum()\n}"),
    ("python", "def recent(rows, limit):\n    return sorted(rows, key=lambda row: row.time)[-limit:]"),
    ("sql", "SELECT project, count(*) AS total\nFROM messages WHERE visible = 1\nGROUP BY project ORDER BY total DESC;"),
    ("typescript", "export function title(name: string) {\n  return name.trim() || 'Без названия';\n}"),
    ("sh", "printf '%s\\n' 'building workspace'\ncargo test --offline --workspace"),
];
const TABLE: &str = "| Stage | Время | Rows |\n|:---|---:|---:|\n| Parse | 4 ms | 121 |\n| Layout | 9 ms | 87 |\n| Paint | 2 ms | 24 |";

struct Generator {
    large_diff: bool,
    state: u64,
    left: usize,
    style: Style,
    index: usize,
    pending: VecDeque<AgentEvent>,
    text: Option<(NativeId, Arc<str>, usize)>,
}

pub fn corpus(words: usize, style: Style, seed: u64) -> impl Iterator<Item = AgentEvent> {
    Generator { large_diff: style == Style::Stress && seed == 42, state: seed, left: words, style, index: 0, pending: VecDeque::new(), text: None }
}

impl Generator {
    fn random(&mut self) -> usize {
        self.state = self.state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.state >> 32) as usize
    }
    fn section(&mut self, n: usize) -> String {
        let mut text = String::new();
        let giant = self.style == Style::GiantBlock;
        let mut remaining = n;
        if giant && n >= 3 {
            text.push_str("```rust\n");
            remaining -= 2;
        }
        let mut part = 0;
        while remaining > 0 {
            let random = self.random();
            let prose = PROSE[random % PROSE.len()];
            let (language, source) = CODE[(random / 7) % CODE.len()];
            let piece = match self.style {
                Style::GiantParagraph | Style::Prose => prose.to_owned(),
                Style::GiantBlock => format!("let sample_{part} = {random};"),
                Style::Code => format!("```{language}\n{source}\n```"),
                Style::Tools => format!("Checked **{}** files. {prose}", random % 350),
                Style::Mixed | Style::Stress => match (self.index + part) % 8 {
                    0 => format!("## Проверка {}\n\n{prose}", self.index),
                    1 => TABLE.into(),
                    2 | 6 => format!("```{language}\n{source}\n```"),
                    3 => format!("> {prose}\n\n- [x] Open [report](./report.md)\n- [ ] Сверить `HEAD`"),
                    4 if self.index.is_multiple_of(9) => format!("Trace `{}`", "a71bef02".repeat(780)),
                    5 => format!("1. **Read** the log.\n2. *Compare* results.\n\n{prose}"),
                    _ => prose.to_owned(),
                },
            };
            let count = piece.split_whitespace().count();
            if count > remaining {
                let mut tail = prose.split_whitespace().cycle();
                for j in 0..remaining {
                    if j != 0 {
                        text.push(' ');
                    }
                    if giant {
                        text.push_str("0;");
                    } else if let Some(word) = tail.next() {
                        text.push_str(word);
                    }
                }
                break;
            }
            text.push_str(&piece);
            remaining -= count;
            if remaining > 0 {
                text.push_str(match self.style {
                    Style::GiantParagraph => " ",
                    Style::GiantBlock => "\n",
                    _ => "\n\n",
                });
            }
            part += 1;
        }
        if giant && n >= 3 {
            text.push_str("\n```");
        }
        text
    }
    fn tool(&mut self, j: usize) {
        let key: NativeId = format!("op-{}-{j}", self.index).into();
        let path = format!("src/view_{}.rs", self.index % 17);
        let (kind, title, input, output) = match (self.index + j) % 5 {
            0 => (OperationKind::Command, "Run tests", "cargo test --offline", "running 8 tests\ntest result: ok. 8 passed\n"),
            1 => (OperationKind::Read, "Read module", "read", "pub fn width() -> u32 { 80 }\n"),
            2 => (OperationKind::Edit, "Widen column", "80 -> 96", "Изменена одна строка.\n"),
            3 => (OperationKind::Search, "Find callers", "rg width src", "src/view.rs:18: width()\n"),
            _ => (OperationKind::List, "List sources", "ls src", "layout.rs\nview.rs\n"),
        };
        let operation = Operation { kind, title: title.into(), input: Some(input.into()), cwd: Some("/work".into()), paths: vec![path.clone()], background: false, invocation: None };
        let changes = if kind == OperationKind::Edit && std::mem::take(&mut self.large_diff) {
            let diff = format!("@@ -1,10000 +1,10000 @@\n{}{}", "-old line\n".repeat(10000), "+new line\n".repeat(10000));
            vec![FileChange { path, moved_to: None, kind: ChangeKind::Modify, added: 10000, removed: 10000, diff: Some(diff.into()) }]
        } else if kind == OperationKind::Edit {
            vec![FileChange { path, moved_to: None, kind: ChangeKind::Modify, added: 1, removed: 1, diff: Some("@@ -1 +1 @@\n-pub fn width() -> u32 { 80 }\n+pub fn width() -> u32 { 96 }\n".into()) }]
        } else {
            vec![]
        };
        let result = OperationResult { status: OperationStatus::Succeeded, exit_code: Some(0), duration_ms: Some((self.random() % 500) as u64), output: None, changes, error: None, streams: None };
        self.pending.extend([AgentEvent::OperationStarted { key: key.clone(), operation }, AgentEvent::OperationOutput { key: key.clone(), chunk: output.into() }, AgentEvent::OperationFinished { key, result }]);
    }
}

impl Iterator for Generator {
    type Item = AgentEvent;
    fn next(&mut self) -> Option<Self::Item> {
        if self.pending.is_empty() && self.text.is_none() && self.left > 0 {
            let n = self.left.min(match self.style {
                Style::GiantBlock | Style::GiantParagraph => self.left,
                Style::Tools => 20 + self.random() % 30,
                _ => 100 + self.random() % 180,
            });
            let stress = self.style == Style::Stress;
            let body = if stress && self.index == 10 && self.left > 26_000 {
                format!("```rust\n{}```", "check();\n".repeat(26_000))
            } else if stress && self.left < 280 {
                PROSE[0].split_whitespace().cycle().take(self.left).collect::<Vec<_>>().join(" ")
            } else {
                self.section(n)
            };
            self.left -= if stress { body.split_whitespace().filter(|word| word.chars().any(char::is_alphabetic)).count() } else { n };
            let turn: NativeId = format!("turn-{}", self.index).into();
            let user: NativeId = format!("user-{}", self.index).into();
            let prompt = if self.index.is_multiple_of(2) { "Проверь изменения и покажи результат." } else { "Summarize the latest run." };
            self.pending.push_back(AgentEvent::UserMessage { key: user.clone(), text: prompt.into(), steering: false });
            self.pending.push_back(AgentEvent::TurnStarted { turn, origin: TurnOrigin::User { message: user } });
            let count = match self.style {
                Style::Tools => 4 + self.random() % 5,
                Style::Mixed | Style::Stress => 1 + self.random() % 4,
                _ => 0,
            };
            for j in 0..count {
                self.tool(j);
            }
            if stress && self.index % 256 == 7 {
                let bytes = [
                    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 4, 0, 0, 0, 181, 28, 12, 2, 0, 0, 0, 11, 73, 68, 65, 84, 120, 218, 99, 100, 248, 15, 0, 1, 5, 1, 1, 39, 24, 227, 102, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96,
                    130,
                ];
                self.pending.push_back(AgentEvent::Image { key: format!("image-{}", self.index).into(), image: ImageSource::Encoded { media_type: "image/png".into(), bytes: bytes.into() }, alt: "Lab pixel".into() });
            }
            self.text = Some((format!("answer-{}", self.index).into(), body.into(), 0));
            self.index += 1;
        }
        if let Some(event) = self.pending.pop_front() {
            return Some(event);
        }
        let (key, text, at) = self.text.as_mut()?;
        if *at < text.len() {
            let size = if self.style == Style::Stress && *at == 0 && text.starts_with("```") {
                2
            } else if text.len() > 16384 {
                4096
            } else {
                73
            };
            let end = text.floor_char_boundary((*at + size).min(text.len()));
            let chunk = text[*at..end].into();
            *at = end;
            return Some(AgentEvent::TextDelta { key: key.clone(), text: chunk });
        }
        let (key, text, _) = self.text.take()?;
        self.pending.push_back(AgentEvent::TurnEnded { turn: format!("turn-{}", self.index - 1).into(), outcome: TurnOutcome::Completed });
        Some(AgentEvent::TextFinished { key, text })
    }
}
