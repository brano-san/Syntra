use super::*;
use crate::app::paint::center;
use crate::transcript::{Content, ContentType, icons::Glyph};

#[derive(Clone, Copy, PartialEq, Debug)]
pub(in crate::app) enum Command {
    Close,
    Zoom(i16),
    Wrap,
    CopySource,
    CopyTsv,
    CopyPlain,
    File(bool),
    Page(bool),
}

pub(super) struct Expanded {
    pub block: Content,
    pub zoom: i16,
    pub initial_zoom: i16,
    pub wrap: bool,
    pub closing: Option<Instant>,
    pub focused: Option<Step>,
}

impl Expanded {
    pub(super) fn title(&self, russian: bool) -> String {
        let (en, ru) = match &self.block.kind {
            ContentType::Table => ("Table", "Таблица"),
            ContentType::Formula => ("Equation", "Формула"),
            ContentType::Output => ("Command output", "Вывод команды"),
            ContentType::Diff(file) => (file.as_str(), file.as_str()),
            ContentType::Code(lang) if lang.eq_ignore_ascii_case("mermaid") => ("Diagram", "Схема"),
            ContentType::Code(lang) if !lang.is_empty() => (lang.as_str(), lang.as_str()),
            ContentType::Code(_) => ("Code", "Код"),
        };
        let mut title = if russian { ru } else { en }.to_owned();
        if self.block.partial {
            title.push_str(if russian { " · фрагмент" } else { " · excerpt" });
        }
        title
    }

    fn can_wrap(&self) -> bool {
        match &self.block.kind {
            ContentType::Table => true,
            ContentType::Code(lang) if matches!(lang.as_str(), "diff" | "patch" | "mermaid") => false,
            ContentType::Code(_) | ContentType::Output => self.block.source.len() <= 65536,
            _ => false,
        }
    }
}

pub(super) struct TablePanel {
    pub bounds: Rect,
    pub inset: f32,
    stacked: bool,
    split_tools: bool,
}

impl Viewer {
    pub(super) fn table_panel(&self, ui: &mut Ui<'_, impl TextBackend>, window: Rect) -> Option<TablePanel> {
        let expanded = self.content.as_ref().filter(|e| e.block.kind == ContentType::Table)?;
        let rich = self.rich.as_ref()?;
        let k = ui.scale;
        let margin = (24. * k).min(window.w.min(window.h) * 0.04);
        let limit = window.inset(margin, margin);
        let inset = (limit.w * 0.1 - 20. * k).clamp(8. * k, 16. * k);
        let padding = 2. * (inset + 10. * k);
        let text_scale = ui.text_scale;
        ui.text_scale *= expanded.initial_zoom as f32 * 0.01;
        let measured = rich.view.table_size(ui, &rich.doc, (limit.w - padding).max(1.), expanded.wrap);
        ui.text_scale = text_scale;
        let (width, height) = measured?;
        let toolbar = ui.measure(&expanded.title(ui.russian), Style::Strong).ceil() + 302. * k;
        let w = (width + padding).max(toolbar).min(limit.w);
        let stacked = w < toolbar;
        let split_tools = w < 248. * k;
        let header = (54. + 34. * (f32::from(stacked) + f32::from(split_tools))) * k;
        let h = (height + header + if self.find { 48. * k } else { 6. * k }).min(limit.h);
        let bounds = limit.inset((limit.w - w) * 0.5, (limit.h - h) * 0.5);
        Some(TablePanel { bounds, inset, stacked, split_tools })
    }

    fn set_content(&mut self, content: Expanded) {
        let text = content.block.source.clone();
        self.matches = Matches::default();
        self.page.position = at(0);
        self.page.rendered = true;
        self.page.result = Some(FilePreview::Text { text: text.clone(), truncated: false });
        self.rich = Some(RichFile::new(self.page.key, text, self.page.position));
        self.content = Some(content);
    }

    pub(in crate::app) fn finish_content<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, first: usize) -> Option<Option<Popup>> {
        let start = self.content.as_ref()?.closing?;
        let progress = (ui.now.saturating_duration_since(start).as_secs_f32() / 0.125).min(1.);
        if ui.animate && progress < 1. {
            ui.gfx.dl.fade(first, 1. - progress * progress);
            ui.animate();
            None
        } else {
            ui.gfx.dl.fade(first, 0.);
            ui.next_frame = Some(Duration::ZERO);
            Some(self.parent.take().map(|p| *p))
        }
    }

    pub(in crate::app) fn range_failed(&mut self, session: SessionId, stream: &Scope, block: syntra_core::transcript::BlockId, leaf: crate::model::Leaf, from: u64) {
        if let Some(page) = self.content.as_mut().and_then(|expanded| expanded.block.pages.as_mut()) {
            if session == page.session && *stream == page.stream && block == page.block && leaf == page.leaf && page.pending == Some(from) {
                page.pending = None;
            }
        }
    }

    pub(in crate::app) fn receive_range(&mut self, session: SessionId, stream: &Scope, range: &doc::LeafPage) {
        let Some(block) = self.content.as_mut().map(|expanded| &mut expanded.block) else { return };
        let Some(page) = &mut block.pages else { return };
        if session != page.session || *stream != page.stream || range.block != page.block || range.leaf != page.leaf || range.revision != page.revision || page.pending.is_none_or(|from| range.from.wrapping_sub(from) > 3) {
            return;
        }
        page.pending = None;
        page.total = Some(range.total);
        if range.text.is_empty() {
            if page.from == 0 && range.total == block.source.len() as u64 {
                block.partial = false;
                block.pages = None;
            }
            return;
        }
        page.from = range.from;
        block.source = range.text.clone();
        block.partial = page.from != 0 || range.total > range.text.len() as u64;
        if let Some(expanded) = self.content.take() {
            self.set_content(expanded);
        }
    }

    pub(super) fn content_header<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, sf: &mut Surface, r: Rect, panel: Option<&TablePanel>) -> f32 {
        let Some(expanded) = &self.content else { return r.y };
        let key = self.page.key;
        let action = |command| Action::Viewer(key, Step::Content(command));
        let p = ui.palette;
        let k = ui.scale;
        let mut x = r.x + 12. * k;
        let mut y = r.y + 8. * k;
        let size = 30. * k;
        let title = expanded.title(ui.russian);
        let table = matches!(expanded.block.kind, ContentType::Table);
        let wrap = expanded.can_wrap();
        let tools = (5. + f32::from(table) + f32::from(wrap)) * size + 22. * k;
        let mut right = r.right() - size - 8. * k;
        let stacked = panel.map_or(right - x < tools + 180. * k, |panel| panel.stacked);
        sf.button(ui, Rect::new(right, y, size, size), action(Command::Close), Lang(ui.russian).t(L::Close), "×");
        if let Some(page) = &expanded.block.pages {
            let end = page.from.saturating_add(expanded.block.source.len() as u64);
            for (next, label, icon, allowed) in [(false, ui.say("Previous page", "Предыдущая страница"), "←", page.from > 0), (true, ui.say("Next page", "Следующая страница"), "→", page.total.is_none_or(|total| total > end))] {
                sf.button(ui, Rect::new(x, y, size, size), if allowed { action(Command::Page(next)) } else { Action::Disabled }, label, icon);
                x += size;
            }
            x += 6. * k;
        }
        if expanded.block.files.len() > 1 {
            for (next, label, icon) in [(false, ui.say("Previous file", "Предыдущий файл"), "‹"), (true, ui.say("Next file", "Следующий файл"), "›")] {
                sf.button(ui, Rect::new(x, y, size, size), action(Command::File(next)), label, icon);
                x += size;
            }
            x += 6. * k;
        }
        let title_width = right - x - if stacked { 0. } else { tools };
        ui.label(Rect::new(x, y, (title_width - 8. * k).max(0.), size), &title, Style::Strong, p.text);
        if stacked {
            y += size + 4. * k;
            right = r.right() - 8. * k;
        }
        let mut button = |ui: &mut Ui<'_, B>, y: f32, right: &mut f32, step, icon: Glyph, name: &str, active, width: f32| {
            *right -= width;
            let rect = Rect::new(*right, y, width, size);
            if active {
                ui.gfx.dl.round_rect(rect.inset(k, k), p.selected, 5. * k);
            }
            let disabled = matches!(step, Step::Content(Command::Zoom(-1)) if expanded.zoom <= 70) || matches!(step, Step::Content(Command::Zoom(1)) if expanded.zoom >= 250);
            if step == Step::Content(Command::Zoom(0)) {
                if ui.hovered(rect) {
                    ui.gfx.dl.round_rect(rect, p.hover, 5. * k);
                }
                center(ui, rect, &format!("{}%", expanded.zoom), Style::Code, p.secondary);
            } else {
                icon.draw(
                    ui,
                    rect,
                    if disabled {
                        p.decoration
                    } else if active {
                        p.accent
                    } else {
                        p.secondary
                    },
                    true,
                );
            }
            if let Some(node) = sf.put(rect, if disabled { Action::Disabled } else { Action::Viewer(key, step) }, Role::Button, name) {
                if step == Step::Content(Command::Zoom(0)) {
                    node.value = Some(format!("{}%", expanded.zoom));
                }
                node.show_help = true;
                node.help = Some(name.into());
                if matches!(step, Step::Content(Command::Wrap) | Step::Find | Step::More) {
                    node.selected = Some(active);
                }
            }
        };
        if table {
            button(ui, y, &mut right, Step::More, Glyph::Menu, ui.say("Copy options", "Варианты копирования"), self.more, size);
        }
        button(ui, y, &mut right, Step::Content(Command::CopySource), Glyph::Copy, if table { ui.say("Copy Markdown", "Копировать Markdown") } else { Glyph::Copy.label(ui.russian) }, false, size);
        button(ui, y, &mut right, Step::Find, Glyph::Search, if table { ui.say("Find in table", "Найти в таблице") } else { ui.say("Find", "Найти") }, self.find, size);
        if wrap {
            button(ui, y, &mut right, Step::Content(Command::Wrap), Glyph::Wrap, Glyph::Wrap.label(ui.russian), expanded.wrap, size);
        }
        if panel.is_some_and(|panel| panel.split_tools) {
            right = r.right() - 8. * k;
            y += size + 4. * k;
        }
        button(ui, y, &mut right, Step::Content(Command::Zoom(1)), Glyph::ZoomIn, Glyph::ZoomIn.label(ui.russian), false, size);
        button(ui, y, &mut right, Step::Content(Command::Zoom(0)), Glyph::ZoomIn, ui.say("Reset zoom", "Сбросить масштаб"), false, 52. * k);
        button(ui, y, &mut right, Step::Content(Command::Zoom(-1)), Glyph::ZoomOut, Glyph::ZoomOut.label(ui.russian), false, size);
        y += size + 6. * k;
        if let Some(step) = expanded.focused {
            if let Some((id, _, _)) = sf.actions.iter().rev().find(|(_, action, _)| *action == Action::Viewer(key, step)) {
                if let Some(node) = sf.tree.nodes.iter().find(|n| n.id == *id && n.role == Role::Button) {
                    ui.gfx.dl.outline(node.bounds.inset(k, k), p.focus, 5. * k, k);
                    sf.tree.focus = Some(*id);
                }
            } else if let Some(expanded) = &mut self.content {
                expanded.focused = None;
            }
        }
        ui.gfx.dl.rect(Rect::new(r.x, y, r.w, k), p.border);
        y + 10. * k
    }
}

impl Viewer {
    pub(in crate::app) fn inner_focus(&self) -> Option<u64> {
        if self.find || !self.page.rendered || self.content.as_ref().is_some_and(|c| c.focused.is_some()) {
            return None;
        }
        self.rich.as_ref()?.view.focused_node()
    }
    pub(in crate::app) fn content_focus(&self) -> Option<Action> {
        let content = self.content.as_ref()?;
        Some(Action::Viewer(self.page.key, content.focused.unwrap_or(Step::Content(Command::Close))))
    }
    pub(in crate::app) fn focus_step(&mut self, key: u64, step: Step) {
        if let Some(content) = self.content.as_mut().filter(|_| self.page.key == key) {
            content.focused = Some(step);
            if let Some(rich) = &mut self.rich {
                rich.view.focus_feed();
            }
        }
    }
}

impl App {
    pub(in crate::app) fn open_content(&mut self, block: Content, source: TargetPath) {
        let key = token();
        let parent = self.popup.take().filter(|p| matches!(p.kind, Panel::Workers(..)) || p.viewer.as_ref().is_some_and(|v| v.content.is_none())).map(Box::new);
        let root = parent.as_ref().map_or(Some(&source), |p| p.viewer.as_ref().and_then(|v| v.root.as_ref()));
        let mut viewer = Viewer::new(key, source.clone(), None, root);
        let wrap = block.kind == ContentType::Table && block.source.len() <= 65536;
        viewer.parent = parent;
        let zoom = if block.kind == ContentType::Table { self.settings.table_zoom.clamp(70, 250) } else { 100 };
        viewer.set_content(Expanded { block, wrap, zoom, initial_zoom: zoom, closing: None, focused: None });
        self.show(Panel::Expanded(key), Rect::default());
        if let Some(p) = &mut self.popup {
            p.viewer = Some(Box::new(viewer));
        }
    }

    pub(super) fn content_command(&mut self, command: Command, cx: &mut dyn WindowCx) {
        let Some(v) = self.popup.as_mut().and_then(|p| p.viewer.as_mut()) else { return };
        let Some(expanded) = &mut v.content else { return };
        match command {
            Command::Close => {
                if v.captured {
                    cx.capture_pointer(false);
                }
                if self.motion {
                    expanded.closing.get_or_insert_with(Instant::now);
                } else {
                    self.popup = v.parent.take().map(|p| *p);
                }
            }
            Command::Zoom(n) => {
                expanded.zoom = if n == 0 { 100 } else { (expanded.zoom + n * 10).clamp(70, 250) };
            }
            Command::Wrap if expanded.can_wrap() => expanded.wrap = !expanded.wrap,
            Command::CopySource | Command::CopyPlain | Command::CopyTsv => {
                let result = (command != Command::CopySource).then(|| expanded.block.copy(command == Command::CopyTsv));
                let value = result.as_deref().unwrap_or(&expanded.block.source);
                let text = !value.is_empty() && cx.set_clipboard_text(value);
                let action = Action::Viewer(v.page.key, Step::Content(command));
                self.copy_source = None;
                self.copied = self.surface.hits.iter().find(|h| text && self.surface.actions[h.action].1 == action).map(|h| (h.area, Instant::now()));
                if text {
                    cx.announce(self.lang().t(L::Copied), false);
                } else {
                    self.error(self.lang().t(L::Clipboard));
                }
            }
            Command::Page(next) => {
                let Some(page) = &mut expanded.block.pages else { return };
                let from = if next { page.from.saturating_add(expanded.block.source.len() as u64) } else { page.from.saturating_sub(65536) };
                if from != page.from && page.total.is_none_or(|total| from < total) {
                    page.pending = Some(from);
                    self.effects.push(Effect::LoadLeaf { session: page.session, stream: page.stream.clone(), block: page.block, leaf: page.leaf, from, limit: 65536 });
                }
            }
            Command::File(next) if expanded.block.files.len() > 1 => {
                let Some(mut expanded) = v.content.take() else { return };
                let block = &mut expanded.block;
                let n = block.files.len();
                block.position = (block.position + if next { 1 } else { n - 1 }) % n;
                let file = &block.files[block.position];
                block.kind = ContentType::Diff(file.name.clone());
                block.source = file.source.clone();
                block.pages = file.pages.clone();
                block.partial = block.pages.is_some();
                v.set_content(expanded);
            }
            _ => {}
        }
    }
}
