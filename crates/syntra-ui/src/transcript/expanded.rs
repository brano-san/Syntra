use super::*;

#[derive(Clone, PartialEq)]
pub(super) enum Source {
    Table(Range<usize>),
    Formula(Range<usize>),
    Code(Range<usize>, String),
    Field(Leaf, Option<Range<usize>>),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum ContentType {
    Table,
    Formula,
    Code(String),
    Output,
    Diff(String),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Paging {
    pub session: SessionId,
    pub stream: Scope,
    pub block: BlockId,
    pub revision: u32,
    pub leaf: Leaf,
    pub from: u64,
    pub total: Option<u64>,
    pub pending: Option<u64>,
}

#[derive(Debug, PartialEq)]
pub(crate) struct FileDiff {
    pub name: String,
    pub source: Arc<str>,
    pub pages: Option<Paging>,
}

#[derive(Debug, PartialEq)]
pub(crate) struct Content {
    pub kind: ContentType,
    pub source: Arc<str>,
    pub files: Vec<FileDiff>,
    pub position: usize,
    pub partial: bool,
    pub pages: Option<Paging>,
}

impl Content {
    fn new(kind: ContentType, source: Arc<str>) -> Self {
        Self { kind, source, files: vec![], position: 0, partial: false, pages: None }
    }

    pub fn copy(&self, as_tsv: bool) -> String {
        if self.kind != ContentType::Table {
            return self.source.to_string();
        }
        copy_cells(&Markdown::parse(&self.source).parts, as_tsv)
    }
}

fn spreadsheet_formula(value: &str) -> bool {
    let value = value.trim();
    if value.starts_with(['=', '@']) {
        return true;
    }
    if value.len() == 1 || !value.starts_with(['+', '-']) {
        return false;
    }
    let number = value.strip_suffix('%').unwrap_or(value);
    !number.replace(',', ".").parse::<f64>().is_ok_and(f64::is_finite) && !grouped_number(&number[1..])
}

fn grouped_number(number: &str) -> bool {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let Some(separator) = number.chars().find(|c| !c.is_ascii_digit()) else { return false };
    if !matches!(separator, ',' | '.' | ' ' | '\u{a0}' | '\u{202f}') {
        return false;
    }
    let integer = match number.split_once(|c| c != separator && matches!(c, ',' | '.')) {
        Some((integer, fraction)) if digits(fraction) => integer,
        Some(_) => return false,
        None => number,
    };
    let Some((head, rest)) = integer.split_once(separator) else { return false };
    head.len() <= 3 && digits(head) && rest.split(separator).all(|s| s.len() == 3 && digits(s))
}

fn copy_cells(cells: &[crate::markdown::Part], as_tsv: bool) -> String {
    let mut result = String::new();
    for part in cells {
        let Kind::Cell { column, row, .. } = part.kind else { continue };
        if column != 0 {
            result.push_str(if as_tsv { "\t" } else { "  |  " });
        } else if row != 0 {
            result.push('\n');
        }
        let quote = as_tsv && part.rich.text.contains(['\n', '\r', '\t', '"']);
        if quote {
            result.push('"');
        }
        if as_tsv && spreadsheet_formula(&part.rich.text) {
            result.push('\'');
        }
        if quote {
            result.push_str(&part.rich.text.replace('"', "\"\""));
            result.push('"');
        } else {
            result.push_str(&part.rich.text);
        }
    }
    result
}

impl TranscriptView {
    fn parsed(&self, block: &Block, text: &str) -> Rc<Markdown> {
        cache::parsed(self.id, block).unwrap_or_else(|| {
            if let (true, Body::Assistant { complete, .. }) = (self.interact.codex, &block.body) {
                return Rc::new(Markdown::codex_localized(text, !complete, self.russian));
            }
            Rc::new(Markdown::parse(text))
        })
    }

    pub(super) fn mapped_code(&self, block: &Block, text: &str, range: &Range<usize>) -> Option<Arc<str>> {
        if text.len() > 65536 && matches!(block.body, Body::Assistant { .. }) && cache::parsed(self.id, block).is_none() {
            return None;
        }
        self.parsed(block, text).parts.iter().find_map(|part| (matches!(&part.kind, Kind::Code { content, .. } if content == range) && !part.rich.text.is_empty()).then(|| Arc::from(part.rich.text.as_str())))
    }

    pub(super) fn table_text(&self, block: &Block, range: Range<usize>, tsv: bool) -> Option<String> {
        let text = match &block.body {
            Body::Assistant { text, .. } => text.as_str(),
            Body::Plan { proposal: Some(text), .. } => text.as_ref(),
            _ => return None,
        };
        let raw = text.get(range.clone())?;
        let doc = self.parsed(block, text);
        let belongs = |p: &crate::markdown::Part| matches!(p.kind, Kind::Cell { table, .. } if table == range.start);
        let start = doc.parts.iter().position(belongs)?;
        let cells = &doc.parts[start..];
        if tsv {
            let n = cells.iter().take_while(|p| belongs(p)).count();
            return Some(copy_cells(&cells[..n], true));
        }
        let first = &cells[0];
        if first.quote == 0 && first.depth == 0 {
            return Some(raw.to_owned());
        }
        let mut source = String::with_capacity(raw.len());
        for (i, mut line) in raw.split_inclusive('\n').enumerate() {
            if i != 0 {
                for _ in 0..first.quote {
                    line = line.trim_start_matches([' ', '\t']).strip_prefix('>').unwrap_or(line);
                }
                line = line.trim_start_matches([' ', '\t']);
            }
            source.push_str(line);
        }
        Some(source)
    }
}

impl Source {
    pub(super) fn resolve(self, block: &Block, context: &DocContext, view: &TranscriptView) -> Option<Content> {
        let russian = view.russian;
        let state = &view.interact;
        match &block.body {
            Body::Assistant { .. } | Body::Plan { proposal: Some(_), .. } => {
                let (kind, range) = match self {
                    Self::Table(range) => return Some(Content::new(ContentType::Table, view.table_text(block, range, false)?.into())),
                    Self::Formula(range) => (ContentType::Formula, range),
                    Self::Code(range, language) => (ContentType::Code(language), range),
                    _ => return None,
                };
                let text = match &block.body {
                    Body::Assistant { text, .. } => text.as_str(),
                    Body::Plan { proposal: Some(text), .. } => text.as_ref(),
                    _ => return None,
                };
                let mapped = matches!(kind, ContentType::Code(_)).then(|| view.mapped_code(block, text, &range)).flatten();
                let source = mapped.or_else(|| text.get(range).map(Arc::from))?;
                Some(Content::new(kind, source))
            }
            Body::Work(group) => {
                let Self::Field(leaf @ Leaf::Operation { index, field, part }, range) = self else { return None };
                let record = group.operations.get(index as usize)?;
                let page = state.pages.get(&(block.id, leaf)).and_then(|page| page.resolve(context, block, leaf));
                let paging = || Paging {
                    session: view.session,
                    stream: view.scope(),
                    block: block.id,
                    revision: block.revision,
                    leaf,
                    from: page.map_or_else(|| if field == OperationField::Output { record.output.dropped } else { 0 }, |p| p.from),
                    total: page.map(|p| p.total).or_else(|| (field == OperationField::Output).then(|| record.output.end())),
                    pending: None,
                };
                if field == OperationField::Diff {
                    let change = record.result.changes.get(part as usize)?;
                    let title = work::relative(change.moved_to.as_ref().unwrap_or(&change.path), &context.root.path).to_owned();
                    let mut content = Content::new(ContentType::Diff(title), page.map(|p| p.text.clone()).or_else(|| change.diff.clone())?);
                    content.partial = page.is_some_and(|p| p.from != 0 || p.total > p.text.len() as u64) || page.is_none() && (65533..=65536).contains(&content.source.len());
                    content.pages = content.partial.then(paging);
                    if page.is_none() && part < 256 {
                        for (i, file) in record.result.changes.iter().take(256).enumerate() {
                            if let Some(diff) = &file.diff {
                                if i == part as usize {
                                    content.position = content.files.len();
                                }
                                let pages = (65533..=65536).contains(&diff.len()).then(|| Paging { leaf: operation(index, field, i as u16), ..paging() });
                                let name = work::relative(file.moved_to.as_ref().unwrap_or(&file.path), &context.root.path).to_owned();
                                content.files.push(FileDiff { name, source: diff.clone(), pages });
                            }
                        }
                    }
                    return Some(content);
                }
                let command = field == OperationField::Input && work::is_command(&record.operation);
                let kind = if command { ContentType::Code("sh".into()) } else { ContentType::Output };
                if let Some(page) = page {
                    let mut content = Content::new(kind, page.text.clone());
                    content.partial = page.from != 0 || page.total > page.text.len() as u64;
                    content.pages = content.partial.then(paging);
                    return Some(content);
                }
                let raw = match field {
                    OperationField::Input => work::input(&record.operation, &context.root.path, russian),
                    OperationField::Output => pick(&record.output.text, russian),
                    OperationField::Error => pick(record.result.error.as_deref()?, russian),
                    _ => return None,
                };
                let mut content = Content::new(kind, Arc::from(raw.get(range.unwrap_or(0..raw.len()))?));
                content.partial = if field == OperationField::Output { record.output.dropped != 0 } else { (65533..=65536).contains(&content.source.len()) };
                content.pages = content.partial.then(paging);
                Some(content)
            }
            _ => None,
        }
    }
}

pub(super) struct Layout {
    pub kind: ContentType,
    pub wrap: bool,
    continued: bool,
}

impl TranscriptView {
    #[cfg(test)]
    pub(crate) fn expand_content(&mut self, kind: &ContentType, wrap: bool) {
        self.expand_page(kind, wrap, false);
    }

    pub(crate) fn expand_page(&mut self, kind: &ContentType, wrap: bool, continued: bool) {
        let region = (BlockId(0), Leaf::Text, 0);
        if matches!(kind, ContentType::Code(_)) {
            self.interact.code_options.insert((region, code::OptionKind::Numbers));
        }
        if self.interact.expanded_content.as_ref().is_some_and(|old| old.wrap != wrap) {
            self.interact.pan.clear();
        }
        self.interact.expanded_content = Some(Layout { kind: kind.clone(), wrap, continued });
    }
}

impl<'d, B: TextBackend> Builder<'_, 'd, '_, B> {
    pub(super) fn expand_icon(&mut self, rect: Rect, glyph: icons::Glyph, source: Source) {
        self.icon(rect, glyph, Action::Enlarge(self.block.id, self.block.revision, source));
    }

    pub(super) fn expanded_body(&mut self, text: &'d str, layout: &Layout) {
        let (language, file) = match &layout.kind {
            ContentType::Table | ContentType::Formula => {
                let plan = self.cache.markdown(text);
                self.markdown(&plan, text);
                return;
            }
            ContentType::Code(lang) if lang.eq_ignore_ascii_case("mermaid") => {
                self.fence(text, 0, lang, None, None);
                return;
            }
            ContentType::Diff(file) => ("diff", Some(file.as_str())),
            ContentType::Code(lang) => (lang.as_str(), None),
            ContentType::Output => ("", None),
        };
        if layout.wrap {
            self.wrapped_code(text, 0, language, matches!(layout.kind, ContentType::Code(_)), None);
        } else {
            self.mapped_listing(code::Listing { text, base: 0, leaf: Leaf::Text, language, file, lines: None, max_height: None, fold: false }, None, layout.continued);
        }
    }
}
