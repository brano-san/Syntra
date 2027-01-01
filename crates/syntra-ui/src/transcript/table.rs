use super::*;
use crate::markdown::Part;
use cache::Format;
use pulldown_cmark::Alignment;

pub(super) struct Geometry {
    key: u64,
    natural: f32,
    starts: Vec<usize>,
    widths: Vec<f32>,
    intrinsic: Vec<f32>,
    numeric: Vec<bool>,
    rows: Vec<usize>,
    tops: Vec<f32>,
}

impl Geometry {
    pub(super) fn cells(&self) -> usize {
        self.starts.len()
    }

    pub fn weight(&self) -> usize {
        size_of::<Self>() + (self.starts.capacity() + self.rows.capacity()) * size_of::<usize>() + 16 + (self.widths.capacity() + self.intrinsic.capacity() + self.tops.capacity()) * 4 + self.numeric.capacity()
    }
}

impl TranscriptView {
    pub(crate) fn table_size(&self, ui: &mut Ui<'_, impl TextBackend>, doc: &Document, available: f32, wrap: bool) -> Option<(f32, f32)> {
        let block = doc.block(BlockId(0))?;
        let Body::Plan { proposal: Some(source), .. } = &block.body else { return None };
        let format = TableFormat { available, pad: ui.px(11.), expanded: true, wrap };
        let geo = match cache::table_geometry(self.id).filter(|g| g.key == format.key(ui, g.natural)) {
            Some(geo) => geo,
            None => {
                let mut cache = cache::take(self.id, block);
                let md = cache.markdown(source);
                let measured = match md.parts.first()?.kind {
                    Kind::Cell { table, .. } => {
                        let count = md.parts.iter().take_while(|part| matches!(part.kind, Kind::Cell { table: t, .. } if t == table)).count();
                        format.measure(ui, &mut cache, &mut FrameStats::default(), &md.parts[..count], table)
                    }
                    _ => return None,
                };
                cache::put(self.id, block.id, cache);
                measured
            }
        };
        let bar = if geo.widths.iter().sum::<f32>() > available + 0.5 { ui.px(6.) } else { 0. };
        let height = geo.tops.last()? + bar + ui.px(12.) + ui.px(scene::gap(&block.body, false));
        Some((geo.natural.min(available), height))
    }

    pub(crate) fn table_anchor(&mut self, byte: usize, viewport: Rect) -> Option<Scroll> {
        let geometry = cache::table_geometry(self.id)?;
        let index = geometry.starts.partition_point(|&start| start <= byte).saturating_sub(1);
        let row = geometry.rows.partition_point(|&start| start <= index).saturating_sub(1);
        let column = index - geometry.rows[row];
        let x = geometry.widths[..column].iter().sum::<f32>();
        let width = geometry.widths[column];
        let max = (geometry.widths.iter().sum::<f32>() - self.metrics[0]).max(0.);
        let aim = (x - (self.metrics[0] - width).max(0.) * 0.5).clamp(0., max);
        self.interact.pan.insert((BlockId(0), Leaf::Text, 0), (aim, 0.));
        let y = (geometry.tops[row] - viewport.h * 0.4).max(0.) / self.metrics[1].max(0.01);
        Some(Scroll::Reading { at: first(BlockId(0)), offset: (y as f64).min(self.scroll.max) })
    }
}

impl cache::Cache {
    pub(super) fn large_table(&mut self, text: &str) -> bool {
        if let Some((_, yes)) = self.large_table_len.filter(|&(n, _)| n == text.len()) {
            return yes;
        }
        let yes = text.len() <= 512 * 1024
            && text[..text.floor_char_boundary(2048)].lines().any(|line| {
                let line = line.trim();
                line.contains('|') && line.contains('-') && line.bytes().all(|c| b"|-: \t".contains(&c)) && line.split('|').filter(|col| col.contains('-')).count().saturating_mul(memchr::memchr_iter(b'\n', text.as_bytes()).count()) <= 24_000
            });
        self.large_table_len = Some((text.len(), yes));
        yes
    }
}

#[derive(Clone, Copy)]
struct TableFormat {
    available: f32,
    pad: f32,
    expanded: bool,
    wrap: bool,
}

fn cell_text(cell: &Part, numeric: bool, wrapped: bool) -> (LayoutText<'_>, f32) {
    let align = match cell.kind {
        Kind::Cell { alignment: Alignment::Right, .. } => 1.,
        Kind::Cell { alignment: Alignment::Center, .. } => 0.5,
        Kind::Cell { alignment: Alignment::None, .. } if numeric => 1.,
        _ => 0.,
    };
    if wrapped && align != 0. {
        (LayoutText::AlignedCell { rich: &cell.rich, centered: align == 0.5 }, 0.)
    } else {
        (LayoutText::Styled(&cell.rich), align)
    }
}

impl TableFormat {
    fn key(&self, ui: &Ui<'_, impl TextBackend>, natural: f32) -> u64 {
        let width = if self.expanded { self.available.min(natural) } else { self.available };
        cache::hash((width.to_bits(), ui.style(TextRole::Control), ui.style(TextRole::Code), self.wrap, self.pad.to_bits(), self.expanded))
    }

    fn measure(&self, ui: &mut Ui<'_, impl TextBackend>, cache: &mut cache::Cache, stats: &mut FrameStats, cells: &[Part], table: usize) -> Rc<Geometry> {
        let role = TextRole::Control;
        let Self { available, pad, expanded, wrap } = *self;
        if let Some(geometry) = cache.tables.get(&table).filter(|g| g.cells() == cells.len() && g.key == self.key(ui, g.natural)) {
            return geometry.clone();
        }
        let _span = syntra_gfx::diagnostics::span("table.measure");
        let mut widths = Vec::<f32>::new();
        let mut numeric = Vec::new();
        let mut rows = vec![];
        let mut starts = Vec::with_capacity(cells.len());
        let mut intrinsic = Vec::with_capacity(cells.len());
        let mut seen = HashMap::new();
        for (i, cell) in cells.iter().enumerate() {
            if let Kind::Cell { column, row, at, .. } = cell.kind {
                starts.push(at);
                if column == 0 {
                    rows.push(i);
                }
                if widths.len() <= column {
                    widths.resize(column + 1, ui.px(60.));
                    numeric.resize(column + 1, true);
                }
                let text = cell.rich.text.trim();
                if row > 0 && !text.is_empty() {
                    let value = text.trim_end_matches(char::is_alphabetic).trim_end();
                    numeric[column] &= value.chars().any(|c| c.is_ascii_digit()) && value.chars().all(|c| c.is_ascii_digit() || c.is_whitespace() || "+-−,%.eE→".contains(c));
                }
                let mut width = 0.;
                for run in &cell.rich.runs {
                    let font = cache::run_font(ui, role, &run.style);
                    let text = &cell.rich.text[run.shown.clone()];
                    width += *seen.entry((text, font)).or_insert_with(|| ui.gfx.measure(text, font));
                }
                let inner = width.ceil() + 2.;
                let outer = inner + 2. * pad;
                intrinsic.push(inner);
                widths[column] = widths[column].max(outer);
            }
        }
        rows.push(cells.len());
        if expanded && wrap {
            let cap = ui.px(448. * ui.text_scale);
            for width in &mut widths {
                *width = width.min(cap);
            }
        }
        let total: f32 = widths.iter().sum();
        let key = self.key(ui, total);
        if wrap && !expanded && widths.len() == 2 && total > available {
            let value = widths[1].min((available * 0.58).max(available - widths[0])).ceil();
            widths[0] = available - value;
            widths[1] = value;
        } else if wrap && total > available {
            let mut min = ui.px(if expanded { 98. } else { 124. } * ui.text_scale);
            let mut max = total;
            for _ in 0..18 {
                let cap = (min + max) * 0.5;
                if widths.iter().map(|w| w.min(cap)).sum::<f32>() > available {
                    max = cap
                } else {
                    min = cap
                }
            }
            for w in &mut widths {
                *w = w.min(min.floor());
            }
        } else if !expanded {
            let extra = (available - total).max(0.) / widths.len().max(1) as f32;
            for w in &mut widths {
                *w += extra;
            }
        }
        let h = ui.line_height(role) + pad;
        let mut tops = vec![0.];
        let mut top = 0.;
        for pair in rows.windows(2) {
            let mut height = h;
            if wrap {
                for (column, index) in (pair[0]..pair[1]).enumerate() {
                    let width = (widths[column] - 2. * pad).max(1.);
                    if intrinsic[index] > width {
                        let format = Format { role, width, color: ui.palette.text, wrap: true };
                        let layout = cache.layout(ui, cell_text(&cells[index], numeric[column], true).0, format, None, stats);
                        height = height.max(layout.layout.height() + pad);
                    }
                }
            }
            top += height;
            tops.push(top);
        }
        let geometry = Rc::new(Geometry { key, natural: total, starts, widths, intrinsic, numeric, rows, tops });
        cache.tables.insert(table, geometry.clone());
        geometry
    }
}

impl<B: TextBackend> Builder<'_, '_, '_, B> {
    pub(super) fn table(&mut self, cells: &[Part], table: usize) {
        let Some(Kind::Cell { end, .. }) = cells.first().map(|cell| &cell.kind) else { return };
        let expanded = self.interact.expanded_content.as_ref();
        let pair = matches!(cells.get(2).map(|p| &p.kind), Some(Kind::Cell { column: 0, row: 1, .. }));
        let wrap = expanded.map_or(pair && cells.len() <= 256 && self.w >= self.px(270.), |layout| layout.wrap);
        let role = TextRole::Control;
        let pad = if expanded.is_some() { self.px(11.) } else { (self.w * 0.022).clamp(self.px(8.), self.px(11.)) };
        let expanded = expanded.is_some();
        let geo = TableFormat { available: self.w, wrap, pad, expanded }.measure(self.ui, self.cache, self.stats, cells, table);
        let area = self.w.min(geo.widths.iter().sum::<f32>());
        let left = ((self.w - area) * 0.5).floor();
        let n = geo.rows.len().saturating_sub(1);
        if n == 0 {
            return;
        }
        let region = (self.block.id, Leaf::Text, table);
        let max = (geo.widths.iter().sum::<f32>() - area).max(0.);
        let scroll = self.interact.pan.get(&region).map_or(0., |p| p.0.min(max).round());
        if !expanded {
            let size = self.px(27.).min(self.w / 3.);
            let slot = |i: f32| Rect::new(self.w - size * i, self.y, size, size);
            let [markdown, sheets, expand] = [3., 2., 1.].map(slot);
            for (rect, glyph, tsv) in [(markdown, icons::Glyph::CopyMarkdown, false), (sheets, icons::Glyph::CopyTsv, true)] {
                self.icon(rect, glyph, Action::CopyTable(self.block.id, self.block.revision, table..*end, tsv));
            }
            self.expand_icon(expand, icons::Glyph::ExpandTable, expanded::Source::Table(table..*end));
            self.y += size;
        }
        let y = self.y;
        let height = geo.tops[n];
        let top = self.window.start + (self.window.end - self.window.start) / 3. - self.px(12.);
        let sticky = if expanded { (top - y).clamp(0., (height - geo.tops[1]).max(0.)) } else { 0. };
        let first = geo.tops.partition_point(|&t| t + y < self.window.start).saturating_sub(1).max(1);
        let last = geo.tops.partition_point(|&t| t + y <= self.window.end).min(n);
        for row in (first..last).chain(std::iter::once(0)) {
            let h = geo.tops[row + 1] - geo.tops[row];
            let dy = y + if row == 0 { sticky } else { geo.tops[row] };
            let clip_top = if row == 0 { dy } else { dy.max(y + sticky + geo.tops[1]) };
            let clip = Rect::new(left, clip_top, area, dy + h - clip_top);
            if clip.h <= 0. || dy + h < self.window.start || dy > self.window.end {
                continue;
            }
            let mut x = left - scroll;
            for cell in &cells[geo.rows[row]..geo.rows[row + 1]] {
                let Kind::Cell { column, .. } = cell.kind else { continue };
                let w = geo.widths[column];
                let rect = Rect::new(x, dy, w, h);
                x += w;
                if rect.right() < left || rect.x > area + left {
                    continue;
                }
                let first = self.scene.items.len();
                if row == 0 {
                    self.item(rect, Draw::Fill(if expanded { self.ui.palette.selected } else { self.ui.palette.input }, 0.), None);
                }
                self.item(Rect::new(rect.x, rect.bottom() - 1., rect.w, 1.), Draw::Fill(self.ui.palette.border, 0.), None);
                if column != 0 {
                    self.item(Rect::new(rect.x, rect.y, 1., rect.h), Draw::Fill(self.ui.palette.border, 0.), None);
                }
                let mut cell_rect = rect.inset(pad, pad / 2.);
                let width = cell_rect.w.min(geo.intrinsic[geo.rows[row] + column]).max(1.);
                let format = Format { role, width, color: self.ui.palette.text, wrap };
                let (source, align) = cell_text(cell, geo.numeric[column], wrap && geo.intrinsic[geo.rows[row] + column] > width);
                let layout = self.cache.layout(self.ui, source, format, None, self.stats);
                if align != 0. {
                    let text_width = layout.layout.lines().iter().map(|line| line.width).fold(0., f32::max);
                    let shift = ((cell_rect.w - text_width).max(0.) * align).floor();
                    cell_rect.x += shift;
                    cell_rect.w -= shift;
                }
                self.item(cell_rect, Draw::Text(Leaf::Text, layout), None);
                for item in &mut self.scene.items[first..] {
                    item.clip = Some(clip);
                }
            }
        }
        self.item(Rect::new(left, y, area, height), Draw::Border(self.ui.palette.border, self.px(5.)), None);
        self.y += height;
        if max > 0.5 {
            let edge = self.px(2.);
            for (show, x) in [(scroll > 0.5, 0.), (max - scroll > 0.5, area - edge)] {
                if show {
                    self.item(Rect::new(x, y, edge, height), Draw::Fill(self.ui.palette.secondary.alpha(90), 0.), None);
                }
            }
            self.y += self.px(6.);
            self.bar(Rect::new(0., y, area, self.y - y), Some(region), true, scroll as f64, max as f64);
        }
    }
}
