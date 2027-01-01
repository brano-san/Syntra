use super::*;
use crate::app::Tween;
use crate::scroll::{Scroller, Wheel};
use syntra_core::ids::NativeId;
use syntra_core::transcript::{BlockKind, Delivery};
use syntra_gfx::input::{Key, WheelStep};
use std::collections::BTreeSet;

#[derive(Clone, Copy, PartialEq, Hash)]
pub(super) enum Command {
    Jump(BlockId),
    Bookmark(BlockId),
    Page(bool),
}

struct Excerpt {
    prompt: BlockId,
    end: usize,
    russian: bool,
    failed: bool,
    title: String,
    answer: String,
}

#[derive(Default)]
pub(super) struct Navigator {
    excerpt: Option<Excerpt>,
    strokes: Vec<Tween>,
    opacity: Tween,
    preview: Option<BlockId>,
    contracting: bool,
    scroll: Scroller,
    window: Range<usize>,
    pitch: f32,
    bounds: Rect,
    card: Rect,
    hover: Option<BlockId>,
    focus: Option<BlockId>,
    dismissed: bool,
    anchored: Option<BlockId>,
    past: Vec<Scroll>,
    future: Vec<Scroll>,
}

impl Navigator {
    pub fn bytes(&self) -> usize {
        (self.past.capacity() + self.future.capacity()) * size_of::<Scroll>() + self.strokes.capacity() * size_of::<Tween>() + self.excerpt.as_ref().map_or(0, |e| e.title.capacity() + e.answer.capacity())
    }
    pub fn changing(&self) -> bool {
        self.previewing() || self.contracting || self.scroll.moving()
    }
    pub fn invalidate(&mut self, id: BlockId) {
        if self.excerpt.as_ref().is_some_and(|e| (e.prompt.0 as usize..e.end).contains(&(id.0 as usize))) {
            self.excerpt = None;
        }
    }
    pub fn tracking(&self, x: f32, y: f32) -> bool {
        self.bounds.contains(x, y) || self.previewing()
    }
    pub fn previewing(&self) -> bool {
        self.hover.is_some() || self.focus.is_some()
    }
    pub fn anchored(&self, scroll: &Scroll) -> bool {
        matches!(scroll, Scroll::Reading { at, offset: 0. } if Some(at.block) == self.anchored && *at == first(at.block))
    }
    fn close(&mut self) {
        self.focus = None;
        self.hover = None;
        self.card = Rect::default();
        self.dismissed = true;
    }
    fn show(&mut self, i: usize) {
        if !self.window.contains(&i) {
            self.scroll.jump(i.saturating_sub(self.window.len() / 2) as f32 * self.pitch);
        }
    }
}

impl TranscriptView {
    pub(crate) fn set_bookmarks(&mut self, bookmarks: Arc<BTreeSet<(Option<NativeId>, BlockId)>>) {
        self.state.bookmarks = bookmarks;
        self.idle = None;
    }
    pub(crate) fn history_available(&self) -> (bool, bool) {
        (!self.navigator.past.is_empty(), !self.navigator.future.is_empty())
    }
    pub(crate) fn navigate_history(&mut self, back: bool) -> bool {
        let nav = &mut self.navigator;
        let (source, target) = if back { (&mut nav.past, &mut nav.future) } else { (&mut nav.future, &mut nav.past) };
        let Some(anchor) = source.pop() else { return false };
        target.push(self.state.scroll);
        nav.close();
        self.scroll.halt();
        self.scroll.pinned = matches!(anchor, Scroll::Reading { at, offset: 0. } if at == first(at.block));
        nav.anchored = match anchor {
            Scroll::Reading { at, .. } => Some(at.block),
            _ => None,
        };
        self.commit(anchor, self.scroll.top, scroll::Input::new("action", "prompt_history", 0.));
        self.scroll.local = None;
        true
    }
    fn current_prompt(&self, doc: &Document) -> usize {
        let i = if matches!(self.state.scroll, Scroll::Follow) { doc.len() } else { self.heights.at(self.scroll.top + 0.5) };
        doc.prompts().partition_point(|id| id.0 as usize <= i).saturating_sub(1)
    }
    pub(super) fn navigate(&mut self, command: Command, doc: &Document) {
        match command {
            Command::Jump(id) if doc.prompts().binary_search(&id).is_ok() => {
                let nav = &mut self.navigator;
                nav.close();
                nav.future.clear();
                if nav.past.len() == 64 {
                    nav.past.remove(0);
                }
                nav.past.push(self.state.scroll);
                nav.anchored = Some(id);
                self.reveal(id);
                self.scroll.pinned = true;
            }
            Command::Bookmark(id) if doc.prompts().binary_search(&id).is_ok() => {
                let key = (self.state.stream.clone(), id);
                let marks = Arc::make_mut(&mut self.state.bookmarks);
                if !marks.remove(&key) {
                    marks.insert(key);
                }
            }
            Command::Page(down) => {
                self.navigator.scroll.page(down);
            }
            _ => {}
        }
    }
    pub(crate) fn prompt_button(&self, node: u64) -> bool {
        self.interact.hits.iter().any(|h| h.id == node && matches!(h.action, Action::Navigate(Command::Jump(_))))
    }
    pub(crate) fn preview_button(&self, node: u64) -> bool {
        self.interact.hits.iter().any(|h| h.id == node && matches!(h.action, Action::CopyPreview(..)))
    }
    pub(crate) fn focused_prompt(&self) -> Option<u64> {
        let prompt = self.navigator.focus?;
        self.interact.hits.iter().find(|h| h.action == Action::Navigate(Command::Jump(prompt))).map(|h| h.id)
    }
    pub(crate) fn dismiss_navigation(&mut self) {
        self.navigator.close();
        self.idle = None;
    }
    pub(crate) fn leave_prompts(&mut self) {
        self.navigator.focus = None;
        self.idle = None;
    }
    pub(crate) fn focus_feed(&mut self) {
        self.leave_prompts();
        self.interact.release();
    }
    pub(crate) fn keyboard_preview(&self) -> bool {
        self.navigator.focus.is_some()
    }
    pub(crate) fn has_preview(&self) -> bool {
        self.navigator.previewing()
    }
    pub(super) fn navigator_event(&mut self, event: &Event, doc: &Document, step: WheelStep) -> bool {
        let prompts = doc.prompts();
        if prompts.len() < 2 || self.interact.drag.is_some() {
            return false;
        }
        let nav = &mut self.navigator;
        match *event {
            Event::MouseMove { x, y, .. } => {
                nav.dismissed = false;
                if nav.bounds.contains(x, y) {
                    nav.focus = None;
                }
            }
            Event::Wheel { x, y, dx, dy, precise, mods } if dy != 0. && nav.scroll.max() > 0. && (nav.bounds.contains(x, y) || nav.card.contains(x, y)) => {
                if let Some(wheel) = Wheel::new((dx, dy), precise, mods, step, self.metrics[1]) {
                    nav.scroll.wheel(wheel);
                }
                return true;
            }
            Event::Wheel { .. } => nav.close(),
            Event::MouseDown { x, y, .. } if !nav.card.contains(x, y) && !nav.bounds.contains(x, y) => nav.close(),
            Event::Focus(false) | Event::Visible(false) => nav.close(),
            Event::A11yReveal(id) => return self.interact.hits.iter().any(|h| h.id == id && matches!(h.action, Action::Navigate(_))),
            Event::A11yFocus(id) => {
                if let Some(Action::Navigate(command)) = self.interact.hits.iter().find(|h| h.id == id).map(|h| &h.action) {
                    if let Command::Jump(prompt) = command {
                        nav.focus = Some(*prompt);
                        self.interact.release();
                    }
                    return true;
                }
                if self.interact.nodes.iter().any(|n| n.id == id) {
                    nav.focus = None;
                }
            }
            Event::Key { key: Key::Escape, pressed: true, .. } if nav.previewing() => {
                nav.close();
                return true;
            }
            Event::Key { key, mods, pressed: true, repeat } if !mods.ctrl && !mods.shift && (nav.focus.is_some() || mods.alt && matches!(key, Key::Up | Key::Down)) => {
                let index = nav.focus.and_then(|id| prompts.binary_search(&id).ok()).unwrap_or_else(|| self.current_prompt(doc));
                let i = match key {
                    Key::Up => index.saturating_sub(1),
                    Key::Down => (index + 1).min(prompts.len() - 1),
                    Key::PageUp => index.saturating_sub(self.navigator.window.len()),
                    Key::PageDown => (index + self.navigator.window.len()).min(prompts.len() - 1),
                    Key::Home => 0,
                    Key::End => prompts.len() - 1,
                    Key::Enter | Key::Space => {
                        if !repeat {
                            self.navigate(if key == Key::Enter { Command::Jump(prompts[index]) } else { Command::Bookmark(prompts[index]) }, doc);
                        }
                        return true;
                    }
                    _ => return false,
                };
                self.navigator.focus = Some(prompts[i]);
                self.navigator.show(i);
                self.interact.release();
                return true;
            }
            _ => {}
        }
        false
    }
    pub(super) fn draw_navigator<B: TextBackend>(&mut self, ui: &mut Ui<'_, B>, area: Rect, doc: &Document, status: &SessionStatus, out: &mut Vec<Effect>) {
        let prompts = doc.prompts();
        let k = ui.scale;
        let pitch = 10. * k;
        let p = ui.palette;
        let count = (((area.h - 40. * k) / pitch) as usize).clamp(1, 38).min(prompts.len());
        if prompts.len() < 2 {
            self.navigator = Navigator::default();
            return;
        }
        if area.h < 42. * k || area.w < 100. * k {
            let nav = &mut self.navigator;
            nav.close();
            nav.bounds = Rect::default();
            nav.preview = None;
            nav.opacity = Tween::default();
            nav.strokes.clear();
            nav.contracting = false;
            return;
        }
        let current = self.current_prompt(doc);
        let rail = ui.prompt_rail(area);
        let x = (area.x + rail.inset).round();
        let left = area.x + 2. * k;
        let top = (area.y + (area.h - count as f32 * pitch) * 0.5).round();
        let w = x + rail.length + rail.gap * 0.25 - left;
        let nav = &mut self.navigator;
        nav.bounds = Rect::new(left, top - pitch, w, (count + 2) as f32 * pitch);
        let hovering = ui.hovered(nav.bounds) && self.interact.drag.is_none() && !nav.dismissed;
        let over_card = ui.hovered(nav.card) && self.interact.drag.is_none();
        let focused = nav.focus.and_then(|id| prompts.binary_search(&id).ok());
        if focused.is_none() {
            nav.focus = None;
        }
        let list = Rect::new(left - 4. * k, top, w + 4. * k, count as f32 * pitch);
        let resized = nav.scroll.view() != list.h || nav.pitch != pitch;
        nav.pitch = pitch;
        nav.scroll.layout(prompts.len() as f32 * pitch, list.h);
        nav.window = nav.scroll.rows(pitch, prompts.len());
        if resized || !hovering && !over_card && !nav.scroll.moving() {
            nav.show(focused.unwrap_or(current));
            nav.scroll.layout(prompts.len() as f32 * pitch, list.h);
        }
        nav.scroll.advance(ui);
        nav.window = nav.scroll.rows(pitch, prompts.len());
        let scrolled = nav.scroll.offset();
        let (earlier, later) = (scrolled > 0., !nav.scroll.at_end());
        let window = nav.window.clone();
        let selected = ui.pointer.filter(|&(_, y)| hovering && y >= list.y && y < list.bottom()).map(|(_, y)| (((y - top + scrolled) / pitch) as usize).min(prompts.len() - 1));
        nav.hover = if over_card { nav.hover } else { selected.map(|i| prompts[i]) };
        let active = focused.or_else(|| nav.hover.and_then(|id| prompts.binary_search(&id).ok())).filter(|i| window.contains(i));
        nav.card = Rect::default();
        for down in [false, true] {
            if !(if down { later } else { earlier }) {
                continue;
            }
            let y = if down { top + pitch * count as f32 } else { top - pitch };
            let rect = Rect::new(left, y, w, pitch);
            let name = if down { ui.say("Later prompts", "Следующие запросы") } else { ui.say("Earlier prompts", "Предыдущие запросы") };
            ui.gfx.dl.chevron((x + 3. * k, y + pitch * 0.5), 7. * k, if down { 90. } else { -90. }, 1.3 * k, if ui.hovered(rect) { p.text } else { p.decoration });
            self.nav_button(Command::Page(down), rect, format_args!("{name}"), None);
        }
        let center = |i: usize| top + i as f32 * pitch + pitch * 0.5 - scrolled;
        let opacity = self.navigator.opacity.step(ui, f32::from(active.is_some()), if active.is_some() { 130 } else { 95 }, true);
        self.navigator.contracting = active.is_none() && opacity > 0.;
        self.navigator.strokes.resize_with(count + 1, Tween::default);
        let hits = self.interact.hits.len();
        let strokes = ui.gfx.dl.instances.len();
        for i in window.clone() {
            let id = prompts[i];
            let y = center(i);
            let booked = self.state.bookmarks.contains(&(self.state.stream.clone(), id));
            let target = active.map_or(0., |selected| [1., 0.62, 0.32, 0.12, 0.][selected.abs_diff(i).min(4)]);
            let Some(stroke) = self.navigator.strokes.get_mut(i - window.start) else { break };
            let reach = stroke.follow(ui, target, 110);
            self.navigator.contracting |= reach != target;
            let color = if booked {
                p.accent
            } else if i == current {
                p.text
            } else {
                p.text.alpha((84. + 171. * reach).round() as u8)
            };
            let rest = if i == current { 0.45 } else { 0.25 };
            let length = rail.length * (rest + (1. - rest) * reach);
            let h = (if i == current || booked { 2. } else { 1.25 + 0.75 * reach } * k).round().max(1.);
            ui.gfx.dl.round_rect(Rect::new(x, y - h * 0.5, length, h), color, h * 0.5);
            if booked {
                ui.gfx.dl.circle(Rect::new(x - (6. * k).min(rail.inset), y - 1.6 * k, 3.2 * k, 3.2 * k), if i == current { p.text } else { p.accent });
            }
            let rect = Rect::new(left, y - pitch * 0.5, w, pitch);
            if focused == Some(i) {
                ui.gfx.dl.outline(rect, p.focus, 3. * k, k);
            }
            self.nav_button(Command::Jump(id), rect, format_args!("{} {} / {}", ui.say("Prompt", "Запрос"), i + 1, prompts.len()), Some(booked));
        }
        if earlier || later {
            ui.gfx.dl.confine(strokes, list);
            for hit in &mut self.interact.hits[hits..] {
                hit.rect = frame::intersect(hit.rect, list);
                hit.reach = frame::intersect(hit.reach, list);
            }
        }
        let (i, title, answer) = if let Some(i) = active {
            self.navigator.preview = Some(prompts[i]);
            let (title, answer) = self.excerpt(doc, i, out, ui.russian, status);
            (i, title, answer)
        } else if let Some(e) = self.navigator.excerpt.as_ref().filter(|e| opacity > 0. && self.navigator.preview == Some(e.prompt)) {
            let Some(i) = prompts.binary_search(&e.prompt).ok().filter(|i| window.contains(i)) else { return };
            (i, e.title.clone(), e.answer.clone())
        } else {
            return;
        };
        let id = prompts[i];
        let booked = self.state.bookmarks.contains(&(self.state.stream.clone(), id));
        let end = x + rail.length + rail.gap * 0.75;
        let width = (area.right() - end - 12. * k).min(320. * k);
        let height = (area.h - 6. * k).min(28. * k + ui.line_height(TextRole::Strong) + 3. * ui.line_height(TextRole::Caption));
        let y = (center(i) - height * 0.5).clamp(area.y + 2. * k, area.bottom() - height - 2. * k);
        let rect = Rect::new(end - (1. - opacity) * rail.gap * 0.375, y, width, height);
        let start = ui.gfx.dl.instances.len();
        let bookmark = draw_card(ui, rect, &title, &answer, booked);
        ui.gfx.dl.fade(start, opacity);
        if active.is_some() {
            let bridge = Rect::new(left + w, y, rect.right() - left - w, height);
            self.navigator.card = bridge;
            self.nav_button(Command::Jump(id), bridge, format_args!("{title}. {answer}"), None);
            let name = if booked { ui.say("Remove bookmark", "Убрать закладку") } else { ui.say("Bookmark prompt", "Добавить закладку") };
            self.nav_button(Command::Bookmark(id), bookmark, format_args!("{name}"), Some(booked));
        }
    }

    fn nav_button(&mut self, command: Command, rect: Rect, label: std::fmt::Arguments<'_>, selected: Option<bool>) {
        let id = cache::hash((self.id, "navigator", command, selected.is_some()));
        let mut name = self.interact.node_name(id);
        let _ = name.write_fmt(label);
        let mut node = Node::new(id, None, if matches!(command, Command::Bookmark(_)) { Role::ToggleButton } else { Role::Button }, name, rect);
        node.focusable = true;
        node.selected = selected;
        self.interact.write_node(node);
        self.interact.hits.push(Hit { rect, reach: rect, action: Action::Navigate(command), id });
    }

    fn excerpt(&mut self, doc: &Document, i: usize, out: &mut Vec<Effect>, russian: bool, status: &SessionStatus) -> (String, String) {
        let id = doc.prompts()[i];
        let end = doc.prompts().get(i + 1).map_or(doc.len(), |id| id.0 as usize);
        let last_failed = end == doc.len() && status.turn.is_none() && matches!(status.last_outcome, Some(TurnOutcome::Failed { .. }));
        if let Some(e) = self.navigator.excerpt.as_ref().filter(|e| e.prompt == id && e.end == end && e.russian == russian && e.failed == last_failed) {
            return (e.title.clone(), e.answer.clone());
        }
        let range = id.0 as usize + 1..end;
        let at = range.clone().find(|&j| doc.metas()[j].kind == BlockKind::Assistant && doc.metas()[j].bytes > 0).or_else(|| range.rev().find(|&j| doc.metas()[j].kind == BlockKind::Notice)).map(|j| BlockId(j as u32));
        let say = |en, ru| if russian { ru } else { en };
        let loading = say("Loading…", "Загрузка…");
        for block in [Some(id), at].into_iter().flatten() {
            if doc.block(block).is_none() && !self.failed_blocks.contains(&block.0) && self.requests.len() < 4096 && self.requests.insert(block.0) {
                out.push(Effect::LoadBlocks { session: self.session, stream: self.scope(), blocks: block.0..block.0 + 1 });
            }
        }
        let mut failed = false;
        let title = match doc.block(id).map(|b| &b.body) {
            Some(Body::User { text, delivery, .. }) => {
                failed = *delivery == Delivery::Rejected;
                let title = plain(text);
                if !title.is_empty() {
                    title
                } else if text.trim().is_empty() {
                    say("Attachment", "Вложение").into()
                } else {
                    say("Formatted prompt", "Форматированный запрос").into()
                }
            }
            _ if self.failed_blocks.contains(&id.0) => say("Could not load", "Не удалось загрузить").into(),
            _ => loading.into(),
        };
        let answer = match at.map(|a| doc.block(a).map(|b| &b.body)) {
            Some(Some(Body::Assistant { text, complete, .. })) if self.interact.codex => {
                let source = &text[..text.floor_char_boundary(text.len().min(4096))];
                excerpt(Markdown::codex(source, !complete || source.len() < text.len()))
            }
            Some(Some(Body::Assistant { text, .. })) => plain(text),
            Some(Some(Body::Notice { severity: Severity::Error, text, .. } | Body::Cybersecurity { severity: Severity::Error, text, .. })) => format!("{} · {}", say("Error", "Ошибка"), plain(text)),
            Some(None) if at.is_some_and(|id| self.failed_blocks.contains(&id.0)) => say("Could not load", "Не удалось загрузить").into(),
            Some(None) => loading.into(),
            _ if failed => say("Message rejected", "Сообщение отклонено").into(),
            _ if last_failed => say("Reply failed", "Ошибка при получении ответа").into(),
            _ if end == doc.len() => say("Waiting for a reply…", "Ожидание ответа…").into(),
            _ => String::new(),
        };
        let answer = if answer.is_empty() { say("No text reply", "Нет текстового ответа").into() } else { answer };
        if doc.block(id).is_some() && at.is_none_or(|a| doc.block(a).is_some()) {
            self.navigator.excerpt = Some(Excerpt { prompt: id, end, russian, failed: last_failed, title: title.clone(), answer: answer.clone() });
        }
        (title, answer)
    }
}

fn plain(text: &str) -> String {
    let source = &text[..text.floor_char_boundary(text.len().min(2048))];
    excerpt(Markdown::parse(source))
}

fn excerpt(md: Markdown) -> String {
    md.parts.iter().filter(|p| matches!(p.kind, Kind::Prose | Kind::Heading(_) | Kind::Cell { .. } | Kind::Activity(_))).flat_map(|p| p.rich.text.split_whitespace()).take(96).collect::<Vec<_>>().join(" ")
}

fn draw_card<B: TextBackend>(ui: &mut Ui<'_, B>, rect: Rect, title: &str, answer: &str, booked: bool) -> Rect {
    let p = ui.palette;
    let k = ui.scale;
    let start = ui.gfx.dl.instances.len();
    ui.gfx.dl.shadow(rect, p.shadow, 11. * k, 12. * k);
    ui.gfx.dl.round_rect(rect, p.raised.alpha(255), 11. * k);
    ui.gfx.dl.outline(rect, p.outline, 11. * k, k);
    let pad = 12. * k;
    let line = ui.line_height(TextRole::Strong);
    let bookmark = Rect::new(rect.right() - 36. * k, (rect.y + pad + line * 0.5 - 15. * k).min(rect.bottom() - 30. * k), 30. * k, 30. * k);
    let title_area = Rect::new(rect.x + pad, rect.y + pad, bookmark.x - rect.x - pad, line);
    ui.label(title_area, title, TextRole::Strong, p.text);
    let role = TextRole::Caption;
    let spans = [syntra_gfx::paragraph::Span::new(0..answer.len(), ui.style(role), p.secondary)];
    let mut paragraph = crate::doc::Paragraph::new(answer, &spans, (rect.w - 2. * pad).max(1.), ui.line_height(role), 4. * pad, true);
    paragraph.layout(ui.gfx);
    let y = title_area.bottom() + 4. * k;
    let lines = (((rect.bottom() - y) / ui.line_height(role)) as usize).min(3).min(paragraph.lines().len());
    if lines > 0 {
        paragraph.draw(ui.gfx, rect.x + pad, y, 0..lines, rect);
    }
    let hover = ui.hovered(bookmark);
    if hover {
        ui.gfx.dl.round_rect(bookmark, p.selected, 6. * k);
    }
    let color = if booked {
        p.accent
    } else if hover {
        p.text
    } else {
        p.secondary
    };
    let point = |(x, y): (f32, f32)| (bookmark.x + x * k, bookmark.y + y * k);
    ui.gfx.dl.polyline(&[(10., 22.), (10., 8.), (20., 8.), (20., 22.), (15., 18.), (10., 22.)].map(point), 1.5 * k, color);
    if booked {
        ui.gfx.dl.rect(Rect::new(bookmark.x + 10. * k, bookmark.y + 8. * k, 10. * k, 10. * k), color);
    }
    ui.gfx.dl.confine(start + 1, rect);
    bookmark
}
