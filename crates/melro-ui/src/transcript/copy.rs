use melro_core::phrase::pick;
use std::sync::atomic::{AtomicBool, Ordering};
pub(super) static RUSSIAN: AtomicBool = AtomicBool::new(false);
use crate::markdown::{Markdown, Kind};
use crate::model::{Leaf, OperationField, TextPosition};
use melro_core::event::{ApprovalSubject, ChangeKind, FileChange};
use melro_core::phrase;
use melro_core::transcript::{Block, BlockId, Body};
use std::sync::Arc;
use std::ops::Range;

pub(super) fn pos(block: BlockId, leaf: Leaf, byte: u64) -> TextPosition {
    TextPosition { block, leaf, byte, after: false }
}
pub(super) fn first(block: BlockId) -> TextPosition {
    pos(block, Leaf::Text, 0)
}
pub(super) fn last(block: BlockId) -> TextPosition {
    pos(block, operation(u32::MAX, OperationField::Error, u16::MAX), u64::MAX)
}
pub(super) fn operation(index: u32, field: OperationField, part: u16) -> Leaf {
    Leaf::Operation { index, field, part }
}

pub(super) fn selected(block: BlockId, leaf: Leaf, range: (TextPosition, TextPosition)) -> Range<u64> {
    let (a, b) = range;
    let key = (block, leaf);
    if key < (a.block, a.leaf) || key > (b.block, b.leaf) {
        return 0..0;
    }
    let start = if key == (a.block, a.leaf) { a.byte } else { 0 };
    let end = if key == (b.block, b.leaf) { b.byte } else { u64::MAX };
    start..end
}

fn cut<'a>(text: &'a str, offset: u64, range: &Range<u64>) -> &'a str {
    let start = text.ceil_char_boundary((range.start.saturating_sub(offset) as usize).min(text.len()));
    let end = text.floor_char_boundary((range.end.saturating_sub(offset) as usize).min(text.len()));
    text.get(start..end).unwrap_or_default()
}

fn write(out: &mut String, text: &str, join: &str) {
    if text.is_empty() {
        return;
    }
    if !out.is_empty() && !out.ends_with('\n') {
        out.push_str(join)
    }
    out.push_str(text);
}

pub(crate) fn markdown_text(doc: &Markdown, src: &str, range: Range<u64>, out: &mut String) {
    let mut previous_row = None;
    for part in &doc.parts {
        let r = &part.rich;
        let a = r.visible(range.start as usize);
        let b = r.visible(range.end as usize);
        let text = r.text.get(a..b).unwrap_or_default();
        match &part.kind {
            Kind::Code { content, .. } if r.text.is_empty() => write(out, cut(&src[content.clone()], content.start as u64, &range), "\n"),
            Kind::Cell { row, table, at, .. } => {
                if text.is_empty() && (!r.text.is_empty() || !range.contains(&(*at as u64))) {
                    continue;
                }
                if previous_row == Some((*table, *row)) {
                    out.push('\t');
                } else if previous_row.is_some() || !out.is_empty() && !out.ends_with('\n') {
                    out.push('\n');
                }
                previous_row = Some((*table, *row));
                out.push_str(text);
            }
            Kind::Rule => {}
            _ if !text.is_empty() => {
                if !out.is_empty() && !out.ends_with('\n') {
                    out.push('\n')
                }
                if a == 0 {
                    for _ in 0..part.quote {
                        out.push_str("> ")
                    }
                    for _ in 1..part.depth {
                        out.push_str("  ")
                    }
                }
                out.push_str(text)
            }
            _ => {}
        }
    }
}

pub(super) fn changed_file(change: &FileChange) -> String {
    let verb = match change.kind {
        ChangeKind::Add => phrase!("Create", "Создать"),
        ChangeKind::Modify if change.moved_to.is_some() => phrase!("Move", "Переместить"),
        ChangeKind::Modify => phrase!("Edit", "Изменить"),
        ChangeKind::Delete => phrase!("Delete", "Удалить"),
    };
    let to = change.moved_to.as_ref().map_or_else(String::new, |to| format!(" → {to}"));
    format!("{verb} · {}{to}", change.path)
}

pub(super) fn changed_lines(diff: &str) -> &str {
    diff.strip_prefix("--- ").and_then(|s| s.split_once('\n')).and_then(|(_, rest)| rest.strip_prefix("+++ ")).and_then(|s| s.split_once('\n')).map_or(diff, |(_, body)| body)
}

pub(super) fn approval_text(subject: &ApprovalSubject) -> String {
    match subject {
        ApprovalSubject::Command { command, cwd, extra, .. } => std::iter::once(command).chain(cwd).chain(extra).map(String::as_str).collect::<Vec<_>>().join("\n"),
        ApprovalSubject::Tool { name, input } => format!("{name}\n{input}"),
        ApprovalSubject::Edit { changes } => changes.iter().flat_map(|c| std::iter::once(changed_file(c)).chain(c.diff.as_deref().map(|diff| changed_lines(diff).to_owned()))).collect::<Vec<_>>().join("\n"),
        ApprovalSubject::Questions(items) => items.iter().map(|q| q.text.as_str()).collect::<Vec<_>>().join("\n"),
    }
}

pub fn copy_text(blocks: &[Arc<Block>], from: TextPosition, to: TextPosition, out: &mut String) {
    localized(blocks, from, to, out, RUSSIAN.load(Ordering::Relaxed), "")
}
pub(super) fn localized(blocks: &[Arc<Block>], from: TextPosition, to: TextPosition, out: &mut String, ru: bool, root: &str) {
    let range = (from.min(to), from.max(to));
    for block in blocks.iter().filter(|b| b.id >= range.0.block && b.id <= range.1.block) {
        let selection = |leaf| selected(block.id, leaf, range);
        let text_range = selection(Leaf::Text);
        let plain = |out: &mut String, s: &str| write(out, cut(s, 0, &text_range), "\n");
        match &block.body {
            Body::User { text, .. } => plain(out, text),
            Body::Assistant { text, .. } => markdown_text(&Markdown::parse(text), text, text_range, out),
            Body::Notice { text, detail, .. } => {
                let text = pick(text, ru);
                plain(out, &text);
                if let Some(detail) = detail {
                    write(out, cut(&pick(detail, ru), text.len() as u64 + 1, &text_range), "\n")
                }
            }
            Body::Image { alt, .. } => plain(out, &pick(alt, ru)),
            Body::Approval { request, resolution, .. } => {
                let mut s = pick(&approval_text(&request.subject), ru).into_owned();
                if let Some(reason) = &request.reason {
                    s.push('\n');
                    s.push_str(&pick(reason, ru));
                }
                if let ApprovalSubject::Questions(items) = &request.subject {
                    for q in items {
                        for part in std::iter::once(&q.header).chain(q.choices.iter().flat_map(|c| [&c.label, &c.description])).filter(|s| !s.is_empty()) {
                            s.push('\n');
                            s.push_str(&pick(part, ru));
                        }
                    }
                }
                if resolution.is_none() {
                    for opt in &request.options {
                        s.push('\n');
                        s.push_str(&crate::strings::Lang(ru).option(opt));
                    }
                }
                plain(out, &s)
            }
            Body::Boundary { .. } => plain(out, "---"),
            Body::Plan { steps, proposal, .. } => {
                let mut offset = 0;
                for step in steps {
                    let step = pick(&step.text, ru);
                    write(out, cut(&step, offset, &text_range), "\n");
                    offset += step.len() as u64 + 1;
                }
                match proposal.as_deref().filter(|text| !super::cards::restates(text, steps)) {
                    Some(text) if steps.is_empty() => markdown_text(&Markdown::parse(text), text, text_range, out),
                    Some(text) => write(out, cut(text, offset, &text_range), "\n"),
                    None => {}
                }
            }
            Body::Work(group) => {
                let mut offset = 0;
                for note in &group.reasoning {
                    let note = pick(note, ru);
                    write(out, cut(&note, offset, &text_range), "\n");
                    offset += note.len() as u64 + 1;
                }
                for (i, record) in group.operations.iter().enumerate() {
                    let mut field = |kind, part, base, s: &str| write(out, cut(s, base, &selection(operation(i as u32, kind, part))), "\n");
                    field(OperationField::Title, 0, 0, super::work::relative(&pick(&record.operation.title, ru), root));
                    if record.operation.input.is_some() {
                        field(OperationField::Input, 0, 0, &super::work::input(&record.operation, root, ru))
                    }
                    field(OperationField::Output, 0, record.output.dropped, &pick(&record.output.text, ru));
                    for (n, change) in record.result.changes.iter().enumerate() {
                        if let Some(diff) = &change.diff {
                            field(OperationField::Diff, n as u16, 0, diff)
                        }
                    }
                    if let Some(error) = &record.result.error {
                        field(OperationField::Error, 0, 0, &pick(error, ru))
                    }
                }
            }
        }
    }
}
