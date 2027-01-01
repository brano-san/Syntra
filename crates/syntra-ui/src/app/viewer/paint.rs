use super::*;
use crate::app::paint::center;
use crate::transcript::icons::Glyph;
use resources::{filename, fit, preview_message};
use syntra_gfx::paragraph::{Span, TextLayout};
use unicode_segmentation::UnicodeSegmentation;

impl Viewer {
    fn header<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, sf: &mut Surface, r: Rect) -> f32 {
        let k = ui.scale;
        let l = Lang(ui.russian);
        let p = ui.palette;
        let control = |action| Action::Viewer(self.page.key, action);
        let mut x = r.x + 8. * k;
        let y = r.y + 7. * k;
        let size = 30. * k;
        let mut right = r.right() - size - 7. * k;
        sf.button(ui, Rect::new(right, y, size, size), Action::Dismiss, l.t(L::Close), "×");
        if !self.back.is_empty() || !self.forward.is_empty() {
            for (step, glyph, label, disabled) in [(Step::Back, "←", L::Back, self.back.is_empty()), (Step::Forward, "→", L::Forward, self.forward.is_empty())] {
                sf.button(ui, Rect::new(x, y, size, size), if disabled { Action::Disabled } else { control(step) }, l.t(label), glyph);
                x += size;
            }
        }
        let find = ui.say("Find in document", "Найти в документе");
        for (step, glyph, label) in [(Step::More, Glyph::Menu, Glyph::Menu.label(ui.russian)), (Step::Find, Glyph::Search, find)] {
            right -= size;
            let rect = Rect::new(right, y, size, size);
            if if step == Step::More { self.more } else { self.find } {
                ui.gfx.dl.round_rect(rect.inset(k, k), p.selected, 5. * k);
            }
            glyph.draw(ui, rect, p.secondary, true);
            if let Some(node) = sf.put(rect, control(step), Role::Button, label) {
                node.show_help = true;
                node.help = Some(label.to_owned());
            }
        }
        let mut bottom = r.y + 44. * k;
        let mut title_right = right;
        if self.rich.is_some() {
            let names = [ui.say("Preview", "Просмотр"), ui.say("Source", "Исходный код")];
            let widths = names.map(|s| ui.measure(s, Style::Control).ceil() + 20. * k);
            let width = widths.iter().sum::<f32>();
            let (mut left, top) = if right - x < width + 140. * k {
                bottom += 35. * k;
                (x, y + 36. * k)
            } else {
                title_right -= width + 10. * k;
                (title_right, y)
            };
            ui.gfx.dl.round_rect(Rect::new(left, top, width, size), p.background, 7. * k);
            for (i, name) in names.into_iter().enumerate() {
                let rect = Rect::new(left, top, widths[i], size);
                let active = self.page.rendered == (i == 0);
                if active || ui.hovered(rect) {
                    ui.gfx.dl.round_rect(rect.inset(2. * k, 2. * k), if active { p.selected } else { p.hover }, 5. * k);
                }
                center(ui, rect, name, Style::Control, if active { p.text } else { p.secondary });
                if let Some(node) = sf.put(rect, control(Step::Mode(i == 0)), Role::Button, name) {
                    node.selected = Some(active);
                }
                left += widths[i];
            }
        }
        ui.label(Rect::new(x + 6. * k, y, (title_right - x - 14. * k).max(0.), size), filename(&self.page.source.path), Style::Strong, p.text);
        if self.more {
            let labels = [(Step::Copy, l.t(L::CopyPath)), (Step::Open, ui.say("Open externally", "Открыть в системе")), (Step::Reveal, l.t(L::Reveal))];
            let mut x = r.x + 8. * k;
            let direct = crate::effect::opens_directly(&self.page.source.path);
            for (step, name) in labels.into_iter().filter(|(step, _)| direct || *step != Step::Open) {
                let w = ui.measure(name, Style::Control).ceil() + 18. * k;
                if x + w > r.right() - 8. * k {
                    bottom += size;
                    x = r.x + 8. * k;
                }
                sf.button(ui, Rect::new(x, bottom, w, size), control(step), name, name);
                x += w;
            }
            bottom += size + 4. * k;
        }
        bottom
    }

    fn draw_source<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, sf: &mut Surface, field: u64, text: &str, truncated: bool) {
        let k = ui.scale;
        let p = ui.palette;
        let body = self.body;
        let key = self.page.key;
        let h = self.step;
        let lines = self.lines.len();
        let count = lines + usize::from(truncated);
        if let Some(index) = self.reveal.take() {
            self.page.scroll.jump((index as f32 - (body.h * 0.4 / h).floor()).max(0.) * h);
        }
        let total = count as f32 * h;
        self.page.scroll.layout(total, body.h);
        self.source.scroll(ui, body, &mut self.page.scroll);
        self.source.rows.clear();
        self.page.scroll.advance(ui);
        let offset = self.page.scroll.offset();
        if total > body.h {
            let thumb = (body.h * body.h / total).max(24. * k).min(body.h);
            let y = body.y + offset / (total - body.h) * (body.h - thumb);
            let thumb_bounds = Rect::new(body.right() + 6. * k, y, 3. * k, thumb);
            ui.gfx.dl.round_rect(thumb_bounds, p.track, 2. * k);
            sf.feedback.scroll_thumb(ui, thumb_bounds, body.h, total - body.h, Some(field));
        }
        let skip = (offset / h) as usize;
        let first = ui.gfx.dl.instances.len();
        let digits = ui.measure(&"0".repeat(lines.max(1).to_string().len()), Style::Code);
        let gutter = digits + 14. * k;
        let style = ui.style(Style::Code);
        let tab = ui.measure("0", Style::Code).max(1.) * 4.;
        let current = self.matches.offsets.get(self.matches.index).map(|&byte| self.line_for(byte));
        let mut search = Search::new(&self.matches.query);
        for i in skip..count.min(skip + (body.h / h).ceil() as usize + 1) {
            let row = Rect::new(body.x, body.y + i as f32 * h - offset, body.w, h);
            let bounds = Rect::new(row.x + gutter, row.y, (row.w - gutter).max(1.), h);
            let mut s = Lang(ui.russian).t(L::Truncated);
            if let Some(&start) = self.lines.get(i) {
                let end = self.lines.get(i + 1).map_or(text.len(), |&b| b as usize);
                s = text[start as usize..end].trim_end_matches(['\n', '\r']);
                let line = start as usize..start as usize + s.len();
                let mut from = line.start;
                let number = (i + 1).to_string();
                let w = ui.measure(&number, Style::Code);
                ui.label(Rect::new(row.x + digits - w, row.y, w + 1., h), &number, Style::Code, p.secondary);
                if self.page.line == Some(i as u32 + 1) || current == Some(i) {
                    ui.gfx.dl.round_rect(row, p.selection, 3. * k);
                }
                if current == Some(i) {
                    let matched = self.matches.offsets[self.matches.index] - start as usize;
                    let keep = (bounds.w / tab * 1.8) as usize;
                    let cut = s.floor_char_boundary(matched.saturating_sub(keep).min(s.len()));
                    let cut = s[..matched.min(s.len())].grapheme_indices(true).rev().find(|(i, _)| *i <= cut).map_or(0, |(i, _)| i);
                    s = &s[cut..];
                    from += cut;
                }
                if s.len() > 4096 {
                    s = &s[..s.grapheme_indices(true).find(|(i, _)| *i >= 4096).map_or(s.len(), |(i, _)| i)];
                }
                let spans = [Span::new(0..s.len(), style, p.text)];
                let mut layout = TextLayout::new(bounds.w, h, tab, false);
                layout.step(ui.gfx, s, &spans, s.len().max(1));
                let mut highlight = |range, color| {
                    for cell in layout.selection(range) {
                        ui.gfx.dl.rect(Rect::new(bounds.x + cell.x, bounds.y + cell.y, cell.w, cell.h), color);
                    }
                };
                if let Some(selected) = self.source.selected() {
                    highlight(selected.start.saturating_sub(from)..selected.end.saturating_sub(from).min(s.len()), if p.dark { Color::rgb(0x324a65) } else { Color::rgb(0xc4d8ef) });
                }
                if !self.matches.query.is_empty() {
                    for range in search.ranges(s) {
                        highlight(range, p.accent.alpha(85));
                    }
                }
                layout.draw(ui.gfx, s, &spans, bounds.x, bounds.y, 0..1);
                self.source.rows.push(source::Row { bounds, line, shown: from..from + s.len(), layout });
            } else {
                ui.label(bounds, s, Style::Code, p.text);
            }
            sf.tree.nodes.push(Node::new(key.wrapping_add(i as u64 + 1) ^ 1 << 62, Some(key), Role::Text, s, overlap(row, body)));
        }
        if self.source.extend(text) {
            ui.animate();
        }
        ui.gfx.dl.confine(first, body);
    }

    pub(super) fn image(&self, effect: Effect) -> Effect {
        let Effect::DecodeImage { key, target, base, source: ImageSource::Path(path), max_side } = effect else { return effect };
        let path = path_from(&self.page.source.path, &path);
        if let Some(root) = &self.root {
            if !(path.starts_with("//") || path.starts_with("\\\\")) && (!path.contains("://") || path.get(..5).is_some_and(|s| s.eq_ignore_ascii_case("file:"))) {
                return Effect::DecodeImage { key, target, base: root.path.to_string(), source: ImageSource::Path(path), max_side };
            }
        }
        Effect::DecodeImage { key, target, base, source: ImageSource::Remote(path), max_side }
    }
}

impl App {
    pub(in crate::app) fn draw_preview<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, pop: &mut Popup, ime: &mut Option<Rect>) {
        let Some(v) = pop.viewer.as_mut() else { return };
        let key = v.page.key;
        let k = ui.scale;
        let p = ui.palette;
        let l = self.lang();
        let inset = if self.size.w < 640. * k { 8. * k } else { (self.size.w * 0.08).max((self.size.w - 1000. * k) * 0.5) };
        let panel = v.table_panel(ui, self.size);
        let r = if let Some(panel) = &panel {
            ui.gfx.dl.rect(self.size, gallery::BACKDROP);
            panel.bounds
        } else if v.content.is_some() {
            ui.gfx.dl.rect(self.size, Color::rgba(0x07090c96));
            let pad = (self.size.w * 0.023).min(44. * k);
            self.size.inset(pad, (self.size.h * 0.048).min(46. * k))
        } else {
            self.size.inset(inset, self.size.h * 0.08)
        };
        let sf = &mut self.surface;
        sf.hits.set_layer(3);
        let title = v.content.as_ref().map(|content| content.title(ui.russian));
        sf.group(Role::Dialog, title.as_deref().unwrap_or(l.t(L::Preview)), r, Region::Menu, key);
        let close = if v.content.is_some() { Action::Viewer(key, Step::Content(content::Command::Close)) } else { Action::Dismiss };
        sf.put(self.size, close, Role::Pane, l.t(L::Close));
        sf.put(r, Action::Disabled, Role::Pane, title.as_deref().unwrap_or(&v.page.source.path));
        ui.gfx.dl.shadow(r, p.shadow, 12. * k, 16. * k);
        ui.gfx.dl.round_rect(r, p.input, 12. * k);
        ui.gfx.dl.outline(r, p.border, 12. * k, k);
        let mut top = if v.content.is_some() { v.content_header(ui, sf, r, panel.as_ref()) } else { v.header(ui, sf, r) };
        let query = if v.find { pop.editor.draft.text.trim() } else { "" };
        v.search(query);
        if v.find {
            let hint = ui.say("Find in document", "Найти в документе");
            let field = Rect::new(r.x + 14. * k, top, (r.w - 184. * k).max(1.), 34. * k);
            ui.gfx.dl.round_rect(field, p.background, 6. * k);
            ui.gfx.dl.outline(field, p.focus, 6. * k, k);
            *ime = pop.editor.draw(ui, field.inset(10. * k, 7. * k), true, hint);
            if let Some(n) = sf.put(field, Action::Field(Field::Dialog(pop.field)), Role::Edit, hint) {
                pop.editor.describe(n, usize::MAX);
            }
            let n = v.matches.offsets.len();
            let label = if n == 0 { "0".to_string() } else { format!("{} / {n}", v.matches.index + 1) };
            center(ui, Rect::new(field.right(), top, 80. * k, 34. * k), &label, Style::Caption, p.secondary);
            for (i, (step, label, icon)) in [(Step::Next(false), ui.say("Previous match", "Предыдущее совпадение"), "↑"), (Step::Next(true), ui.say("Next match", "Следующее совпадение"), "↓"), (Step::Find, l.t(L::Close), "×")].into_iter().enumerate()
            {
                sf.button(ui, Rect::new(field.right() + (80. + 27. * i as f32) * k, top, 27. * k, 34. * k), Action::Viewer(key, step), label, icon);
            }
            top += 42. * k;
        }
        let bottom = if panel.is_some() { 6. } else { 16. };
        let inset = panel.as_ref().map_or(16. * k, |panel| panel.inset);
        let body = Rect::new(r.x + inset, top, (r.w - 2. * inset).max(1.), (r.bottom() - top - bottom * k).max(1.));
        v.body = body;
        let step = ui.line_height(Style::Code).max(1.);
        if v.step != step {
            v.page.scroll.carry(v.page.scroll.offset() / v.step * step);
            v.step = step;
        }
        if let Some(size) = fit(&self.image_info, key, body) {
            if ui.gfx.image(key, size) {
                sf.tree.nodes.push(Node::new(key ^ 1 << 62, Some(key), Role::Image, filename(&v.page.source.path), size));
                return;
            }
        }
        let message = match &v.page.result {
            Some(FilePreview::Text { text, truncated }) => {
                if let Some(rich) = v.rich.as_mut().filter(|_| v.page.rendered) {
                    let context = doc::DocContext { root: &v.page.source, status: &SessionStatus::default(), budget: &self.layout_budget, find: &v.matches.query, images: &self.image_info, wheel: self.wheel_step, leaves: &[] };
                    let mut effects = vec![];
                    let column = body.inset(10. * k, 0.);
                    ui.palette.background = p.input;
                    let text_scale = ui.text_scale;
                    if let Some(expanded) = &v.content {
                        ui.text_scale *= expanded.zoom as f32 * 0.01;
                        rich.view.expand_page(&expanded.block.kind, expanded.wrap, expanded.block.pages.as_ref().is_some_and(|p| p.from != 0));
                    }
                    rich.view.column_frame(ui, body, column, &mut rich.doc, &context, &mut effects);
                    ui.text_scale = text_scale;
                    ui.palette.background = p.background;
                    rich.view.accessibility(key, &mut sf.tree.nodes);
                    v.page.position = rich.view.state().scroll;
                    self.effects.extend(effects.into_iter().map(|e| v.image(e)));
                } else {
                    v.draw_source(ui, sf, pop.field, &text.clone(), *truncated);
                }
                return;
            }
            Some(FilePreview::Empty) => l.t(L::PreviewEmpty).into(),
            Some(FilePreview::Binary) => l.t(L::PreviewBinary).into(),
            Some(FilePreview::Failed(reason)) => format!("{}. {}", l.t(L::PreviewError), l.pick(reason)),
            _ => match self.image_info.iter().find(|i| i.key == key) {
                Some(info) => info.error.as_ref().map_or_else(|| l.t(L::ImageDisplayFailed).to_owned(), |error| l.image_reason(error).into_owned()),
                None => {
                    center(ui, body, "…", Style::Control, p.secondary);
                    return;
                }
            },
        };
        preview_message(ui, body, &message, p.secondary);
        sf.put(body, Action::Disabled, Role::Status, &message);
    }
}
