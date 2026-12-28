use super::*;
use crate::markdown::{Kind, Markdown};
use crate::transcript::Search;
use syntra_core::document::BlockMeta;
use syntra_core::transcript::Block;

mod input;
mod content;
mod paint;
mod source;
#[cfg(test)]
mod tests;

const HISTORY: usize = 8;
const MAX_RICH_BYTES: usize = 65536;
const MAX_RICH_LINES: usize = 1500;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Step {
    Back,
    Forward,
    Mode(bool),
    Find,
    Next(bool),
    Copy,
    Open,
    Reveal,
    More,
    Content(content::Command),
}

fn markdown(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(_, ext)| ["md", "markdown", "mdown", "mkd"].iter().any(|e| ext.eq_ignore_ascii_case(e)))
}

fn destination(link: &str) -> (&str, Option<u32>, Option<String>) {
    if link.contains("://") && !link.starts_with("file:") {
        return (link, None, None);
    }
    let Some((path, fragment)) = link.rsplit_once('#') else { return (link, None, None) };
    let line = fragment.strip_prefix('L').and_then(|s| s.split('-').next()?.parse::<u32>().ok()).filter(|&n| n > 0);
    if line.is_some() {
        (path, line, None)
    } else if (path.is_empty() || markdown(path)) && !fragment.contains(['/', '\\']) {
        (path, None, (!fragment.is_empty()).then(|| decoded(fragment)))
    } else {
        (link, None, None)
    }
}

pub(super) fn document_link(link: &mut String) -> Option<String> {
    let (path, line, fragment) = destination(link);
    if path == link || path.is_empty() {
        return None;
    }
    *link = if let Some(line) = line { format!("{path}:{line}") } else { path.to_string() };
    fragment
}

fn path_from(file: &str, link: &str) -> String {
    if link.starts_with(['/', '\\']) || link.as_bytes().get(1) == Some(&b':') || link.get(..5).is_some_and(|s| s.eq_ignore_ascii_case("file:")) {
        return link.to_owned();
    }
    let dir = file.rfind(['/', '\\']).map_or("", |i| &file[..=i]);
    format!("{dir}{link}")
}

fn decoded(link: &str) -> String {
    let mut bytes = vec![];
    let mut remaining = link.as_bytes();
    while let Some((&b, tail)) = remaining.split_first() {
        if let [b'%', a, b, suffix @ ..] = remaining {
            if let (Some(a), Some(b)) = ((*a as char).to_digit(16), (*b as char).to_digit(16)) {
                bytes.push((a * 16 + b) as u8);
                remaining = suffix;
                continue;
            }
        }
        bytes.push(b);
        remaining = tail;
    }
    String::from_utf8(bytes).unwrap_or_else(|_| link.into())
}

fn heading(text: &str, slug: &str) -> Option<usize> {
    let slug = slug.to_lowercase();
    let mut counts = HashMap::new();
    for part in Markdown::parse(text).parts {
        if !matches!(part.kind, Kind::Heading(_)) {
            continue;
        }
        let title = part.rich.text.trim().to_lowercase();
        let mut id = title.chars().filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_')).collect::<String>().replace(' ', "-");
        let n = counts.entry(id.clone()).or_insert(0);
        if *n > 0 {
            id.push_str(&format!("-{n}"));
        }
        *n += 1;
        if id == slug || title == slug {
            return part.rich.origin();
        }
    }
    None
}

fn at(byte: usize) -> Scroll {
    Scroll::Reading { at: TextPosition { block: BlockId(0), leaf: Leaf::Text, byte: byte as u64, after: false }, offset: 0. }
}

struct RichFile {
    view: TranscriptView,
    doc: Document,
}

impl RichFile {
    fn new(key: u64, text: Arc<str>, scroll: Scroll) -> Self {
        let block = Arc::new(Block { id: BlockId(0), revision: 1, at_ms: 0, body: Body::Plan { key: "document".into(), steps: vec![], proposal: Some(text) } });
        let mut doc = Document::new(vec![BlockMeta::of(&block)]);
        doc.supply([block]);
        Self { view: TranscriptView::new(SessionId(key), ViewState { scroll, ..Default::default() }), doc }
    }
}

#[derive(Clone)]
struct Page {
    key: u64,
    source: TargetPath,
    line: Option<u32>,
    result: Option<FilePreview>,
    rendered: bool,
    position: Scroll,
    offset: f32,
}

impl Page {
    fn new(key: u64, source: TargetPath, line: Option<u32>) -> Self {
        Self { key, source, line, result: None, rendered: false, position: at(0), offset: 0. }
    }
}

#[derive(Default)]
struct Matches {
    query: String,
    offsets: Vec<usize>,
    index: usize,
}

pub(super) struct Viewer {
    page: Page,
    content: Option<content::Expanded>,
    parent: Option<Box<Popup>>,
    root: Option<TargetPath>,
    back: VecDeque<Page>,
    forward: Vec<Page>,
    rich: Option<RichFile>,
    body: Rect,
    lines: Vec<u32>,
    source: source::Selection,
    step: f32,
    reveal: Option<usize>,
    pub(super) anchor: Option<String>,
    resolving: Option<u64>,
    pub(super) find: bool,
    more: bool,
    matches: Matches,
    captured: bool,
}

impl Viewer {
    pub(super) fn new(key: u64, source: TargetPath, line: Option<u32>, root: Option<&TargetPath>) -> Self {
        let root = root.filter(|r| r.target == source.target && !r.path.is_empty()).cloned();
        Self {
            page: Page::new(key, source, line),
            content: None,
            parent: None,
            root,
            back: VecDeque::new(),
            forward: vec![],
            rich: None,
            body: Rect::default(),
            lines: vec![],
            source: source::Selection::default(),
            step: 1.,
            reveal: None,
            anchor: None,
            resolving: None,
            find: false,
            more: false,
            captured: false,
            matches: Matches::default(),
        }
    }

    pub(super) fn source_offset(&self) -> f32 {
        self.page.offset
    }

    pub(super) fn scroll_source(&mut self, offset: f32) {
        self.reveal = None;
        self.page.offset = offset;
    }

    fn panel(&self) -> Panel {
        if self.content.is_some() {
            Panel::Expanded(self.page.key)
        } else {
            Panel::Preview(self.page.key, self.page.source.clone(), self.page.line)
        }
    }

    pub(super) fn loaded(&mut self, key: u64, result: FilePreview) {
        if key != self.page.key {
            return;
        }
        self.page.result = Some(result);
        self.page.rendered = self.page.line.is_none();
        self.prepare();
        if let Some(line) = self.page.line {
            self.reveal = Some(line.saturating_sub(1) as usize);
        }
        if let Some(slug) = self.anchor.take() {
            self.jump_heading(&slug);
        }
    }

    fn prepare(&mut self) {
        self.source = source::Selection::default();
        self.rich = None;
        self.matches = Matches::default();
        self.reveal = None;
        self.resolving = None;
        self.lines.clear();
        let Some(FilePreview::Text { text, truncated }) = &self.page.result else { return };
        let mut start = 0;
        for line in text.split_inclusive('\n') {
            self.lines.push(start);
            start += line.len() as u32;
        }
        if markdown(&self.page.source.path) && !truncated && text.len() <= MAX_RICH_BYTES && self.lines.len() <= MAX_RICH_LINES {
            self.rich = Some(RichFile::new(self.page.key, text.clone(), self.page.position));
        } else {
            self.page.rendered = false;
        }
    }

    fn visit(&mut self, page: Page) {
        if self.back.len() == HISTORY {
            self.back.pop_front();
        }
        if self.page.result.is_some() {
            self.back.push_back(self.page.clone());
        }
        self.forward.clear();
        self.page = page;
        self.anchor = None;
        self.find = false;
        self.prepare();
    }

    fn travel(&mut self, back: bool) {
        if back {
            let Some(page) = self.back.pop_back() else { return };
            if self.page.result.is_some() {
                self.forward.push(self.page.clone());
            }
            self.page = page;
        } else {
            let Some(page) = self.forward.pop() else { return };
            self.back.push_back(self.page.clone());
            self.page = page;
        }
        self.anchor = None;
        self.find = false;
        self.prepare();
    }

    fn jump_heading(&mut self, slug: &str) {
        if self.rich.is_some() {
            if let Some(FilePreview::Text { text, .. }) = &self.page.result {
                if let Some(byte) = heading(text, slug) {
                    self.seek(byte);
                }
            }
        }
    }

    fn seek(&mut self, byte: usize) {
        if let Some(rich) = self.rich.as_mut().filter(|_| self.page.rendered) {
            self.page.position = if self.content.as_ref().is_some_and(|c| c.block.kind == crate::transcript::ContentType::Table) { rich.view.table_anchor(byte, self.body).unwrap_or_else(|| at(byte)) } else { at(byte) };
            rich.view.document_anchor(self.page.position);
        } else {
            self.reveal = Some(self.line_for(byte));
        }
    }

    fn line_for(&self, byte: usize) -> usize {
        self.lines.partition_point(|&offset| offset as usize <= byte).saturating_sub(1)
    }

    fn mode(&mut self, rendered: bool) {
        if rendered == self.page.rendered || self.rich.is_none() {
            return;
        }
        self.source = source::Selection::default();
        if rendered {
            let index = (self.page.offset / self.step) as usize;
            let byte = self.lines.get(index).copied().unwrap_or_default();
            self.page.rendered = true;
            self.seek(byte as usize);
        } else {
            self.page.rendered = false;
            self.page.offset = match self.page.position {
                Scroll::Reading { at, .. } => self.line_for(at.byte as usize) as f32 * self.step,
                Scroll::Follow => f32::MAX,
            };
        }
    }

    fn search(&mut self, query: &str) {
        if query == self.matches.query {
            return;
        }
        self.matches = Matches::default();
        if !query.is_empty() {
            if let Some(FilePreview::Text { text, .. }) = &self.page.result {
                self.matches.query = query.to_string();
                self.matches.offsets.extend(Search::new(query).ranges(text).take(10000).map(|r| r.start));
                if let Some(&first) = self.matches.offsets.first() {
                    self.seek(first);
                }
            }
        }
    }

    fn next(&mut self, forward: bool) {
        let n = self.matches.offsets.len();
        if n > 0 {
            self.matches.index = (self.matches.index + if forward { 1 } else { n - 1 }) % n;
            self.seek(self.matches.offsets[self.matches.index]);
        }
    }
}
