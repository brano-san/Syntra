use syntra_core::phrase::pick;
use crate::markdown::{Markdown, Kind};
use crate::model::{Expanded, Leaf, OperationField, TextPosition, ViewState};
use super::work::{self, Entry, Timeline};
use syntra_core::event::{ApprovalSubject, ChangeKind, FileChange};
use syntra_core::phrase;
use syntra_core::records::ActivityDetail;
use syntra_core::transcript::{Block, BlockId, Body, WorkGroup};
use std::collections::HashSet;
use std::sync::Arc;
use std::ops::Range;

pub(super) fn pos(block: BlockId, leaf: Leaf, byte: u64) -> TextPosition {
    TextPosition { block, leaf, byte, after: false }
}
pub(super) fn first(block: BlockId) -> TextPosition {
    pos(block, Leaf::Text, 0)
}
pub(super) fn selection_start(block: BlockId) -> TextPosition {
    TextPosition { after: true, ..first(block) }
}
pub(super) fn last(block: BlockId) -> TextPosition {
    pos(block, operation(u32::MAX, OperationField::Error, u16::MAX), u64::MAX)
}
pub(super) fn operation(index: u32, field: OperationField, part: u16) -> Leaf {
    Leaf::Operation { index, field, part }
}

#[derive(Debug, PartialEq)]
pub struct ActivityView {
    codex: bool,
    detail: ActivityDetail,
    expanded: Vec<Expanded>,
    folded: HashSet<(BlockId, Leaf)>,
    more: HashSet<(BlockId, u32)>,
}

pub(super) struct Span {
    pub leaf: Leaf,
    pub range: Range<u64>,
    note: Option<(usize, u64)>,
}

impl Span {
    fn field(leaf: Leaf) -> Self {
        Self { leaf, range: 0..u64::MAX, note: None }
    }

    pub(super) fn includes(&self, leaf: Leaf, origin: u64) -> bool {
        self.leaf == leaf && self.note.is_none_or(|(_, base)| base <= origin && origin <= self.range.end)
    }
}

impl ActivityView {
    pub(super) fn capture(state: &ViewState, interact: &super::Interactions, detail: ActivityDetail, blocks: std::ops::RangeInclusive<BlockId>) -> Self {
        Self {
            codex: interact.codex,
            detail,
            expanded: state.expanded.iter().copied().filter(|e| blocks.contains(&e.block)).collect(),
            folded: interact.folded_files.iter().copied().filter(|(id, _)| blocks.contains(id)).collect(),
            more: interact.more.iter().copied().filter(|(id, _)| blocks.contains(id)).collect(),
        }
    }

    pub(super) fn ranges(&self, timeline: &Timeline, group: &WorkGroup, block: BlockId, range: (TextPosition, TextPosition), ru: bool) -> Vec<Span> {
        let mut spans = Vec::new();
        timeline.visible(block, &self.expanded, |entry| match entry {
            Entry::Reasoning(i, offset) => {
                let base = offset as u64;
                let end = base + pick(&group.reasoning[i], ru).len() as u64;
                spans.push(Span { leaf: Leaf::Text, range: base..end, note: Some((i, base)) });
            }
            Entry::Operation(i) => {
                use OperationField::*;
                let record = &group.operations[i];
                let index = i as u32;
                let field = |kind| Span::field(operation(index, kind, 0));
                let changes = &record.result.changes;
                let edit = work::is_edit(record);
                let single = edit && changes.len() == 1;
                spans.push(field(Title));
                let expand = Expanded::new(block, work::solo(group).is_none().then_some(index));
                if !self.expanded.contains(&expand) {
                    return;
                }
                if record.operation.input.is_some() && !(edit && changes.iter().any(|c| c.diff.is_some())) {
                    spans.push(field(Input));
                }
                if record.output.end() > 0 {
                    spans.push(field(Output));
                }
                let limit = if self.more.contains(&(block, index)) { changes.len() } else { 6 };
                for (part, change) in changes.iter().take(limit).enumerate() {
                    let leaf = operation(index, Diff, part as u16);
                    if let Some(diff) = change.diff.as_deref().filter(|_| single || !self.folded.contains(&(block, leaf))) {
                        let mut span = Span::field(leaf);
                        span.range.start = (diff.len() - changed_lines(diff).len()) as u64;
                        spans.push(span);
                    }
                }
                if work::separate_error(record).is_some() {
                    spans.push(field(Error));
                }
            }
            _ => {}
        });
        if spans.is_empty() {
            return spans;
        }
        let locate = |p: TextPosition| {
            if p.block < block || p == selection_start(block) {
                Some((0, 0))
            } else if p.block > block || p == last(block) {
                Some((spans.len() - 1, u64::MAX))
            } else {
                spans.iter().position(|span| span.includes(p.leaf, p.byte)).map(|i| (i, p.byte))
            }
        };
        let (Some(a), Some(b)) = (locate(range.0), locate(range.1)) else { return Vec::new() };
        let (start, from) = a.min(b);
        let (end, to) = a.max(b);
        spans[start].range.start = spans[start].range.start.max(from);
        spans[end].range.end = spans[end].range.end.min(to);
        spans.truncate(end + 1);
        spans.drain(..start);
        spans
    }
}

pub(super) fn work_ranges(group: &WorkGroup, block: BlockId, range: (TextPosition, TextPosition), ru: bool, root: &str, activity: Option<&ActivityView>) -> Vec<Span> {
    if let Some(view) = activity {
        let timeline = Timeline::new(group, view.detail, root, ru);
        return view.ranges(&timeline, group, block, range, ru);
    }
    let (a, b) = range;
    if a.block == b.block && a.leaf == b.leaf && matches!(a.leaf, Leaf::Operation { index, .. } if (index as usize) < group.operations.len()) {
        return vec![Span { leaf: a.leaf, range: a.byte..b.byte, note: None }];
    }
    Vec::new()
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

pub(super) fn cut<'a>(text: &'a str, offset: u64, range: &Range<u64>) -> &'a str {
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
            Kind::Code { .. } => write(out, text, "\n"),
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
                if a == 0 && r.origin().is_some_and(|origin| range.start < origin as u64) {
                    for line in text.split_inclusive('\n') {
                        for _ in 0..part.quote {
                            out.push_str("> ")
                        }
                        for _ in 1..part.depth {
                            out.push_str("  ")
                        }
                        out.push_str(line);
                    }
                } else {
                    out.push_str(text)
                }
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
        subject if crate::strings::plan(subject).is_some() => crate::strings::plan(subject).unwrap_or_default().to_owned(),
        ApprovalSubject::Tool { name, input } => format!("{name}\n{input}"),
        ApprovalSubject::Edit { changes } => changes.iter().flat_map(|c| std::iter::once(changed_file(c)).chain(c.diff.as_deref().map(|diff| changed_lines(diff).to_owned()))).collect::<Vec<_>>().join("\n"),
        ApprovalSubject::Questions(items) => items.iter().map(|q| q.text.as_str()).collect::<Vec<_>>().join("\n"),
    }
}

pub(super) fn option_offset(request: &syntra_core::event::ApprovalRequest, index: usize, ru: bool) -> usize {
    let subject = pick(&approval_text(&request.subject), ru).len();
    let reason = request.reason.as_ref().map_or(0, |reason| 1 + pick(reason, ru).len());
    subject + reason + 1 + request.options.iter().take(index).map(|opt| 1 + crate::strings::Lang(ru).option(opt).len()).sum::<usize>()
}

pub fn copy_text(blocks: &[Arc<Block>], from: TextPosition, to: TextPosition, out: &mut String, ru: bool, root: &str, activity: Option<&ActivityView>) {
    let range = (from.min(to), from.max(to));
    for block in blocks.iter().filter(|b| b.id >= range.0.block && b.id <= range.1.block) {
        let selection = |leaf| selected(block.id, leaf, range);
        let text_range = selection(Leaf::Text);
        let plain = |out: &mut String, s: &str| write(out, cut(s, 0, &text_range), "\n");
        match &block.body {
            Body::User { answers: Some(reply), .. } | Body::Approval { answers: Some(reply), .. } => plain(out, &reply.copy_text()),
            Body::User { text, .. } => plain(out, text),
            Body::Assistant { text, complete, .. } if activity.is_some_and(|view| view.codex) => markdown_text(&Markdown::codex_localized(text, !complete, ru), text, text_range, out),
            Body::Assistant { text, .. } => markdown_text(&Markdown::parse(text), text, text_range, out),
            Body::Notice { text, detail, .. } | Body::Cybersecurity { text, detail, .. } => {
                let text = pick(text, ru);
                plain(out, &text);
                let collapsed = matches!(block.body, Body::Notice { severity: syntra_core::event::Severity::Warning, .. }) && activity.is_some_and(|view| !view.expanded.contains(&Expanded::new(block.id, None)));
                if let Some(detail) = detail.as_ref().filter(|_| !collapsed) {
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
                match crate::strings::plan(&request.subject) {
                    Some(text) => {
                        markdown_text(&Markdown::parse(text), text, text_range.clone(), out);
                        if let Some(rest) = s.get(text.len() + 1..) {
                            write(out, cut(rest, text.len() as u64 + 1, &text_range), "\n");
                        }
                    }
                    None => plain(out, &s),
                }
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
                for span in work_ranges(group, block.id, range, ru, root, activity) {
                    let mut append = |base, text: &str| write(out, cut(text, base, &span.range), "\n");
                    if let Some((i, base)) = span.note {
                        append(base, &pick(&group.reasoning[i], ru));
                    }
                    if let Leaf::Operation { index, field, part } = span.leaf {
                        let r = &group.operations[index as usize];
                        match field {
                            OperationField::Title => append(0, &work::row_title(r, root, ru)),
                            OperationField::Input => append(0, &work::input(&r.operation, root, ru)),
                            OperationField::Output => append(r.output.dropped, &pick(&r.output.text, ru)),
                            OperationField::Diff => {
                                if let Some(diff) = r.result.changes.get(part as usize).and_then(|c| c.diff.as_deref()) {
                                    append(0, diff);
                                }
                            }
                            OperationField::Error => {
                                if let Some(error) = &r.result.error {
                                    append(0, &pick(error, ru));
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
