#[path = "../playground/landscape.rs"]
mod art;
use syntra_gfx::{
    render::{Color, Rect},
    text::{FontFamily, FontStyle, Gfx, TextBackend},
    input::*,
    shell::*,
    a11y::{Tree, Node, Role},
    paragraph::{TextLayout, Span},
};
use std::sync::Arc;
use unicode_segmentation::UnicodeSegmentation;

const PAGE: Color = Color::rgb(0xf4f5ef);
const WHITE: Color = Color::rgb(0xffffff);
const INK: Color = Color::rgb(0x13343b);
const SOFT: Color = Color::rgb(0x536d70);
const LINE: Color = Color::rgb(0xd8e2de);
const TEAL: Color = Color::rgb(0x07675f);
const MINT: Color = Color::rgb(0xdff3ea);
const TEXT: &str = "Вечерний свет скользит по склонам. На воде дрожат последние лучи солнца. 🌄\n\nThe path winds through the pines to the lake.\n\n山の向こうに日が沈み、湖が黄金色に輝く。\n\nتغرب الشمس خلف الجبال وتلمع البحيرة بهدوء.";
const CODE: &str = "fn horizon(t: f32) -> f32 {\n    let wave = t.sin();\n    0.5 + wave * 0.2\n}\n\nlet light = horizon(0.8);";
const NAMES: [(&str, &str); 4] = [("Journal", "Дневник"), ("Source", "Код"), ("Prints", "Фото"), ("Palette", "Палитра")];
const ICONS: [&str; 4] = ["\u{e8a5}", "\u{e943}", "\u{e91b}", "\u{e790}"];
const EDIT: u64 = 3;
const TAB: u64 = 10;

#[derive(Default)]
struct Editor {
    value: String,
    byte: usize,
    preedit: Preedit,
    bounds: Rect,
    origin: f32,
    layout: Option<TextLayout>,
}

impl Editor {
    fn insert(&mut self, s: &str) {
        let s = &s[..s.floor_char_boundary(4096usize.saturating_sub(self.value.len()))];
        let single = s.replace(['\r', '\n', '\t'], " ");
        self.value.insert_str(self.byte, &single);
        self.byte += single.len();
        self.preedit = Preedit::default();
    }
    fn key(&mut self, key: Key) {
        if !self.preedit.text.is_empty() {
            return;
        }
        let prev = self.value[..self.byte].grapheme_indices(true).next_back().map_or(0, |(i, _)| i);
        let next = self.byte + self.value[self.byte..].graphemes(true).next().map_or(0, str::len);
        match key {
            Key::Backspace => {
                self.value.drain(prev..self.byte);
                self.byte = prev;
            }
            Key::Delete => {
                self.value.drain(self.byte..next);
            }
            Key::Left => self.byte = prev,
            Key::Right => self.byte = next,
            Key::Home => self.byte = 0,
            Key::End => self.byte = self.value.len(),
            _ => {}
        }
    }
    fn draw<B: TextBackend>(&mut self, g: &mut Gfx<B>, k: f32, focused: bool, hint: &str) -> Option<Rect> {
        let box_ = self.bounds;
        g.dl.round_rect(box_, WHITE, 13. * k);
        g.dl.outline(box_, if focused { TEAL } else { LINE }, 13. * k, if focused { 1.5 * k } else { k });
        g.text(box_.x + 19. * k, box_.y + 34. * k, "\u{e70f}", FontStyle::new(FontFamily::Icons, 17. * k, false), TEAL, 25. * k);
        let mut field = box_.inset(18. * k, 0.);
        field.x += 34. * k;
        field.w -= 34. * k;
        let style = FontStyle::new(FontFamily::Ui, 17. * k, false);
        let mut value = self.value.clone();
        let compose = &self.preedit.text;
        value.insert_str(self.byte, compose);
        let end = self.byte + compose.len();
        let mut marked = Span::new(self.byte..end, style, TEAL);
        marked.underline = true;
        let spans = [Span::new(0..self.byte, style, INK), marked, Span::new(end..value.len(), style, INK)];
        let mut layout = TextLayout::new(field.w, field.h, 32. * k, false);
        while !layout.step(g, &value, &spans, 4096) {}
        let cursor = self.byte + self.preedit.cursor.unwrap_or(compose.len()).min(compose.len());
        let dx = layout.caret(cursor, false).x;
        self.origin = field.x - (dx - field.w + 2. * k).max(0.);
        g.dl.set_clip(Some(field));
        if value.is_empty() {
            g.text(field.x, field.y + 34. * k, hint, style, SOFT, field.w);
        }
        layout.draw(g, &value, &spans, self.origin, field.y, 0..1);
        self.layout = Some(layout);
        let caret = Rect::new(self.origin + dx, field.y + 16. * k, 1.5 * k, 23. * k);
        if focused {
            g.dl.rect(caret, TEAL);
        }
        g.dl.set_clip(None);
        focused.then_some(caret)
    }
}

struct Drag {
    tab: usize,
    from: (f32, f32),
    at: Option<(f32, f32)>,
    threshold: f32,
}

#[derive(Default)]
pub struct Gallery {
    ru: bool,
    size: Rect,
    scale: f32,
    tabs: [Vec<usize>; 2],
    active: [Option<usize>; 2],
    strips: [Rect; 2],
    labels: [Rect; 4],
    drag: Option<Drag>,
    focus: Option<u64>,
    editor: Editor,
    body: Rect,
    paragraph: Option<TextLayout>,
    selection: (usize, usize),
    selecting: bool,
    prints: [Rect; 2],
    print: usize,
}

impl Gallery {
    pub fn new() -> Self {
        // SAFETY: The system language query takes no pointers.
        let ru = unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() & 1023 == 25 };
        let mut gallery = Self { ru, tabs: [vec![0, 1], vec![2, 3]], active: [Some(0), Some(2)], selection: ("Вечерний ".len(), "Вечерний свет скользит по склонам".len()), focus: Some(EDIT), ..Default::default() };
        gallery.editor.insert(gallery.tr("Evening at the lake", "Вечер у озера"));
        gallery
    }
    fn tr(&self, en: &'static str, ru: &'static str) -> &'static str {
        if self.ru {
            ru
        } else {
            en
        }
    }
    fn label(&self, id: usize) -> &'static str {
        let (en, ru) = NAMES[id];
        self.tr(en, ru)
    }
    fn range(&self) -> std::ops::Range<usize> {
        let (a, b) = self.selection;
        a.min(b)..a.max(b)
    }
    fn tab_at(&self, x: f32, y: f32) -> Option<usize> {
        self.labels.iter().position(|r| r.contains(x, y))
    }
    fn activate(&mut self, id: usize) {
        if let Some(side) = self.tabs.iter().position(|v| v.contains(&id)) {
            self.active[side] = Some(id);
            self.focus = Some(TAB + id as u64);
            self.editor.preedit = Preedit::default();
        }
    }
    fn destination(&self, x: f32, y: f32) -> Option<(usize, usize)> {
        let side = self.strips.iter().position(|r| r.contains(x, y))?;
        let pos = self.tabs[side].partition_point(|&id| {
            let r = self.labels[id];
            r.x + 0.5 * r.w < x
        });
        Some((side, pos))
    }
    fn drop_tab(&mut self, id: usize, x: f32, y: f32) {
        let Some((side, mut pos)) = self.destination(x, y) else { return };
        for (i, tabs) in self.tabs.iter_mut().enumerate() {
            if let Some(at) = tabs.iter().position(|&t| t == id) {
                tabs.remove(at);
                if i == side && at < pos {
                    pos -= 1;
                }
                if self.active[i] == Some(id) {
                    self.active[i] = tabs.first().copied();
                }
                break;
            }
        }
        self.tabs[side].insert(pos, id);
        self.activate(id);
    }
    fn hit(&self, x: f32, y: f32) -> usize {
        self.paragraph.as_ref().map_or(0, |p| p.hit(TEXT, x - self.body.x, y - self.body.y).0)
    }
    fn press(&mut self, x: f32, y: f32, threshold: f32) {
        self.selecting = false;
        self.focus = None;
        self.editor.preedit = Preedit::default();
        if let Some(tab) = self.tab_at(x, y) {
            self.activate(tab);
            self.drag = Some(Drag { tab, from: (x, y), at: None, threshold });
        } else if self.editor.bounds.contains(x, y) {
            self.focus = Some(EDIT);
            if let Some(layout) = &self.editor.layout {
                self.editor.byte = layout.hit(&self.editor.value, x - self.editor.origin, 0.).0;
            }
        } else if self.body.contains(x, y) {
            let i = self.hit(x, y);
            self.selection = (i, i);
            self.selecting = true;
        } else if let Some(i) = self.prints.iter().position(|r| r.contains(x, y)) {
            self.print = i;
        }
    }
    fn motion(&mut self, x: f32, y: f32) -> bool {
        if self.selecting {
            self.selection.1 = self.hit(x, y);
            return true;
        }
        if let Some(d) = &mut self.drag {
            if d.at.is_some() || (x - d.from.0).hypot(y - d.from.1) >= d.threshold {
                d.at = Some((x, y));
                return true;
            }
        }
        false
    }
    fn release(&mut self, x: f32, y: f32) {
        self.motion(x, y);
        self.selecting = false;
        if let Some(Drag { tab, at: Some(_), .. }) = self.drag.take() {
            self.drop_tab(tab, x, y);
        }
    }

    fn journal<B: TextBackend>(&mut self, g: &mut Gfx<B>, area: Rect) {
        let k = self.scale;
        g.text(area.x, area.y + 16. * k, "18:42   /   LAKE COMO", FontStyle::new(FontFamily::Mono, 13. * k, false), TEAL, area.w);
        g.text(area.x, area.y + 65. * k, self.tr("The last light", "Последний луч"), FontStyle::new(FontFamily::Serif, 37. * k, false), INK, area.w);
        let y = area.y + 88. * k;
        let width = area.w;
        let spans = [Span::new(0..TEXT.len(), FontStyle::new(FontFamily::Ui, 17. * k, false), INK)];
        if self.body.w != width || self.paragraph.is_none() {
            let mut p = TextLayout::new(width, 25. * k, 40. * k, true);
            while !p.step(g, TEXT, &spans, 1024) {}
            self.paragraph = Some(p);
        }
        if let Some(p) = &self.paragraph {
            self.body = Rect::new(area.x, y, width, p.height().min(area.bottom() - y));
            g.dl.set_clip(Some(self.body));
            for r in p.selection(self.range()) {
                g.dl.round_rect(Rect::new(area.x + r.x, y + r.y, r.w, r.h), Color::rgb(0xade8d6), 3. * k);
            }
            p.draw(g, TEXT, &spans, area.x, y, 0..p.lines().len());
            g.dl.set_clip(None);
        }
    }

    fn pictures<B: TextBackend>(&mut self, g: &mut Gfx<B>, area: Rect) {
        let k = self.scale;
        for id in [1, 2] {
            if g.textures.get(id).is_none() {
                let mut pixels = art::landscape();
                if id == 2 {
                    for p in pixels.as_chunks_mut::<4>().0 {
                        let [r, b] = [p[0], p[2]];
                        p[0] = b / 2;
                        p[1] = (u16::from(p[1]) * 3 / 4) as u8;
                        p[2] = r.saturating_add(38);
                    }
                }
                if g.textures.insert(id, 640, 480, pixels).is_err() {
                    g.text(area.x, area.y + 24. * k, self.tr("Image unavailable", "Изображение недоступно"), FontStyle::new(FontFamily::Ui, 16. * k, false), INK, area.w);
                    return;
                }
            }
        }
        let picture = Rect::new(area.x, area.y, area.w, area.h - 66. * k);
        let w = picture.w.max(picture.h * 4. / 3.);
        let h = w * 0.75;
        g.dl.set_clip(Some(picture));
        g.image(1 + self.print as u64, Rect::new(area.x + (picture.w - w) * 0.5, area.y + (picture.h - h) * 0.5, w, h));
        g.dl.set_clip(None);
        let caption = if self.print == 0 { self.tr("Alpenglow", "На закате") } else { self.tr("Blue hour", "Сумерки") };
        let mut style = FontStyle::new(FontFamily::Serif, 22. * k, false);
        style.italic = true;
        g.text(area.x, area.bottom() - 13. * k, caption, style, INK, area.w - 150. * k);
        for (i, r) in self.prints.iter_mut().enumerate() {
            *r = Rect::new(area.right() - (116. - 64. * i as f32) * k, area.bottom() - 40. * k, 52. * k, 39. * k);
            g.image(1 + i as u64, *r);
            if i == self.print {
                g.dl.outline(r.inset(-4. * k, -4. * k), TEAL, 4. * k, 2. * k);
            }
        }
    }

    fn panel<B: TextBackend>(&mut self, g: &mut Gfx<B>, side: usize, card: Rect) {
        let k = self.scale;
        g.dl.shadow(card, INK.alpha(20), 16. * k, 8. * k);
        g.dl.round_rect(card, WHITE, 16. * k);
        g.dl.outline(card, LINE, 16. * k, k);
        self.strips[side] = Rect::new(card.x, card.y, card.w, 56. * k);
        g.dl.rect(Rect::new(card.x, card.y + 55. * k, card.w, k), LINE);
        let tab_width = ((card.w - 24. * k) / self.tabs[side].len().max(1) as f32).min(130. * k);
        for (i, &id) in self.tabs[side].iter().enumerate() {
            let r = Rect::new(card.x + 12. * k + i as f32 * tab_width, card.y + 10. * k, tab_width - 4. * k, 35. * k);
            self.labels[id] = r;
            let selected = self.active[side] == Some(id);
            if selected {
                g.dl.round_rect(r, MINT, 9. * k);
            }
            let color = if selected { TEAL } else { SOFT };
            g.text(r.x + 12. * k, r.y + 23. * k, ICONS[id], FontStyle::new(FontFamily::Icons, 15. * k, false), color, 20. * k);
            g.text(r.x + 36. * k, r.y + 23. * k, self.label(id), FontStyle::new(FontFamily::Ui, 15. * k, selected), color, r.w - 40. * k);
        }
        let area = Rect::new(card.x + 25. * k, card.y + 79. * k, card.w - 50. * k, card.h - 105. * k);
        match self.active[side] {
            Some(0) => self.journal(g, area),
            Some(1) => {
                g.dl.round_rect(area, INK, 12. * k);
                for (i, line) in CODE.lines().enumerate() {
                    g.text(area.x + 18. * k, area.y + (34. + i as f32 * 26.) * k, line, FontStyle::new(FontFamily::Mono, 15. * k, false), MINT, area.w - 36. * k);
                }
            }
            Some(2) => self.pictures(g, area),
            Some(3) => {
                for (i, hex) in [0x103f4c, 0x2d576f, 0x596483, 0x98707c, 0xffb574].into_iter().enumerate() {
                    let row = area.h / 5.;
                    let y = area.y + i as f32 * row;
                    g.dl.round_rect(Rect::new(area.x, y, area.w - 115. * k, row - 10. * k), Color::rgb(hex), 8. * k);
                    g.text(area.right() - 96. * k, y + row * 0.5, &format!("#{hex:06X}"), FontStyle::new(FontFamily::Mono, 16. * k, false), INK, 100. * k);
                }
            }
            _ => {
                g.text(area.x, area.y + 22. * k, self.tr("Drag a tab here", "Перетащите сюда вкладку"), FontStyle::new(FontFamily::Ui, 16. * k, false), SOFT, area.w);
            }
        }
    }
}

impl Application for Gallery {
    fn start(&mut self, _: Arc<dyn Waker>, _: &mut dyn WindowCx) {}
    fn stop(&mut self) {}
    fn event(&mut self, event: Event, cx: &mut dyn WindowCx) {
        match event {
            Event::CloseRequested | Event::SessionEnding => cx.quit(),
            Event::MouseDown { x, y, button: MouseButton::Left, .. } => self.press(x, y, cx.drag_threshold()),
            Event::MouseMove { x, y, .. } => {
                let moved = self.motion(x, y);
                let icon = if self.drag.is_some() {
                    CursorIcon::Grabbing
                } else if self.editor.bounds.contains(x, y) || self.body.contains(x, y) {
                    CursorIcon::Text
                } else if self.tab_at(x, y).is_some() || self.prints.iter().any(|r| r.contains(x, y)) {
                    CursorIcon::Hand
                } else {
                    CursorIcon::Default
                };
                cx.set_cursor(icon);
                if !moved {
                    return;
                }
            }
            Event::MouseUp { x, y, button: MouseButton::Left, .. } => self.release(x, y),
            Event::CaptureLost | Event::Focus(false) | Event::Key { key: Key::Escape, pressed: true, .. } => {
                self.selecting = false;
                self.drag = None;
                self.editor.preedit = Preedit::default();
            }
            Event::Key { key: Key::Char('C'), pressed: true, mods, .. } if mods.ctrl && !self.range().is_empty() => {
                cx.set_clipboard_text(&TEXT[self.range()]);
                return;
            }
            Event::Key { key: Key::Char('V'), pressed: true, mods, .. } if mods.ctrl && self.focus == Some(EDIT) => {
                cx.request_clipboard(EDIT);
                return;
            }
            Event::Clipboard { token: EDIT, content } if self.focus == Some(EDIT) => {
                if let Some(s) = content.text {
                    self.editor.insert(&s);
                }
            }
            Event::Key { key: Key::Tab, pressed: true, mods, .. } => {
                let mut order = vec![EDIT];
                order.extend(self.tabs.iter().flatten().map(|&id| TAB + id as u64));
                let at = order.iter().position(|&id| Some(id) == self.focus).unwrap_or(0);
                let next = order[(at + if mods.shift { order.len() - 1 } else { 1 }) % order.len()];
                if next == EDIT {
                    self.focus = Some(EDIT);
                } else {
                    self.activate((next - TAB) as usize);
                }
            }
            Event::Key { key, pressed: true, .. } if self.focus == Some(EDIT) => self.editor.key(key),
            Event::Text(s) if self.focus == Some(EDIT) => self.editor.insert(&s),
            Event::Preedit(p) if self.focus == Some(EDIT) => self.editor.preedit = p,
            Event::A11yFocus(EDIT) => self.focus = Some(EDIT),
            Event::A11yInvoke(id) | Event::A11yFocus(id) if (TAB..TAB + 4).contains(&id) => self.activate((id - TAB) as usize),
            Event::A11ySetValue { id: EDIT, value } => {
                self.editor.value.clear();
                self.editor.byte = 0;
                self.editor.insert(&value);
            }
            _ => return,
        }
        cx.request_frame();
    }

    fn hit_area(&self, x: f32, y: f32) -> HitArea {
        if self.scale == 0. || y >= 48. * self.scale {
            return HitArea::Client;
        }
        [HitArea::Close, HitArea::Maximize, HitArea::Minimize].get(((self.size.w - x) / (46. * self.scale)) as usize).copied().unwrap_or(HitArea::Caption)
    }

    fn accessibility(&mut self) -> Option<Tree> {
        let mut nodes = vec![Node::new(1, None, Role::Window, "Syntra", self.size)];
        for (side, tabs) in self.tabs.iter().enumerate() {
            let parent = 5 + side as u64;
            nodes.push(Node::new(parent, Some(1), Role::TabList, self.tr("Tabs", "Вкладки"), self.strips[side]));
            for &id in tabs {
                let mut n = Node::new(TAB + id as u64, Some(parent), Role::Tab, self.label(id), self.labels[id]);
                n.selected = Some(Some(id) == self.active[side]);
                n.focusable = true;
                nodes.push(n);
            }
        }
        if self.active.contains(&Some(0)) {
            nodes.push(Node::new(2, Some(1), Role::Text, TEXT, self.body));
        }
        let mut input = Node::new(EDIT, Some(1), Role::Edit, self.tr("Caption", "Подпись"), self.editor.bounds);
        input.focusable = true;
        input.value = Some(self.editor.value.clone());
        nodes.push(input);
        Some(Tree { nodes, focus: self.focus })
    }

    fn frame<B: TextBackend>(&mut self, g: &mut Gfx<B>, info: FrameInfo) -> FrameOutcome {
        let (w, h, k) = (info.width, info.height, info.scale);
        self.size = Rect::new(0., 0., w, h);
        if k != self.scale {
            self.paragraph = None;
        }
        self.scale = k;
        let pad = 26. * k;
        let ui = |px, bold| FontStyle::new(FontFamily::Ui, px * k, bold);
        g.dl.clear = PAGE;
        g.dl.circle(Rect::new(pad, 19. * k, 12. * k, 12. * k), TEAL);
        g.text(pad + 21. * k, 31. * k, "Syntra", ui(16., true), INK, 60. * k);
        g.text(pad + 79. * k, 31. * k, self.tr("Gallery", "Галерея"), ui(16., false), SOFT, 140. * k);
        for (i, icon) in ["\u{e8bb}", if info.maximized { "\u{e923}" } else { "\u{e922}" }, "\u{e921}"].iter().enumerate() {
            g.text(w - (29. + i as f32 * 46.) * k, 30. * k, icon, FontStyle::new(FontFamily::Icons, 12. * k, false), INK, 40. * k);
        }
        if !self.active.contains(&Some(0)) {
            self.body = Rect::default();
        }
        self.prints = [Rect::default(); 2];
        let width = (w - 2. * pad - 20. * k) * 0.5;
        for i in 0..2 {
            self.panel(g, i, Rect::new(pad + i as f32 * (width + 20. * k), 57. * k, width, h - 184. * k));
        }
        self.editor.bounds = Rect::new(pad, h - 108. * k, w - 2. * pad, 56. * k);
        let hint = self.tr("Add a caption…", "Добавьте подпись…");
        let ime = self.editor.draw(g, k, info.focused && self.focus == Some(EDIT), hint);
        g.text(pad, h - 20. * k, self.tr("Drag tabs between panels  •  Select text and press Ctrl+C to copy", "Перетащите вкладку в соседнюю панель  •  Выделите текст и нажмите Ctrl+C"), ui(14., false), SOFT, w - 170. * k);
        g.text(w - pad - 52. * k, h - 20. * k, &format!("{:.0}%", 100. * k), FontStyle::new(FontFamily::Mono, 14. * k, false), TEAL, 60. * k);
        if let Some(Drag { tab, at: Some((x, y)), .. }) = &self.drag {
            if let Some((side, pos)) = self.destination(*x, *y) {
                let strip = self.strips[side];
                let left = self.tabs[side].get(pos).map_or_else(|| self.tabs[side].last().map_or(strip.x + 12. * k, |&i| self.labels[i].right() + 4. * k), |&i| self.labels[i].x);
                g.dl.rect(Rect::new(left - 3. * k, strip.y + 8. * k, 2. * k, 40. * k), TEAL);
            }
            let r = Rect::new(*x - 55. * k, *y + 10. * k, 110. * k, 36. * k);
            g.dl.round_rect(r, TEAL, 8. * k);
            g.text(r.x + 14. * k, r.y + 23. * k, self.label(*tab), ui(15., true), WHITE, r.w - 20. * k);
        }
        FrameOutcome { ime, next: None }
    }
}
