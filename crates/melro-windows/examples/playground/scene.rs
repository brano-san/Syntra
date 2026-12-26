use melro_gfx::{
    render::{Color, Rect},
    text::{Gfx, TextBackend, FontStyle, FontFamily},
    input::*,
    shell::*,
    paragraph::{Paragraph, Span},
    a11y::{Node, Role, Tree},
};
use unicode_segmentation::UnicodeSegmentation;
use std::sync::Arc;

const BODY: &str = "The last light catches the ridge before the valley turns blue. 🌄\n\nТропа ведёт к озеру, где отражаются горы.\n\n山の向こうに日が沈み、静かな湖が黄金色に輝く。\n\nتغرب الشمس خلف الجبال وتلمع البحيرة بهدوء.";
const INK: Color = Color::rgb(0x132d35);
const SOFT: Color = Color::rgb(0x51686f);
const TEAL: Color = Color::rgb(0x087368);
const PAPER: Color = Color::rgb(0xfaf9f5);
const LINE: Color = Color::rgb(0xd7e0da);
const SKY: u64 = 11;
const CODE: &str = "fn horizon(t: f32) -> f32 {\n    let wave = t.sin();\n    0.5 + wave * 0.2\n}\n\nlet light = horizon(0.8);";
const CAPTION: [HitArea; 3] = [HitArea::Close, HitArea::Maximize, HitArea::Minimize];

fn landscape() -> Vec<u8> {
    let mut pixels = Vec::with_capacity(640 * 480 * 4);
    let mix = |a: [f32; 3], b: [f32; 3], t: f32| -> [f32; 3] { std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t.clamp(0., 1.)) };
    let mut noise = 7u32;
    for row in 0..480 {
        for col in 0..640 {
            let (x, y) = (col as f32 / 640., row as f32 / 480.);
            noise = noise.wrapping_mul(1664525).wrapping_add(1013904223);
            let grain = (noise >> 24) as f32 / 255. - 0.5;
            let sun = ((x - 0.64) * 1.333).hypot(y - 0.31);
            let mut c = mix([91., 145., 159.], [255., 181., 116.], y * 1.9);
            c = mix(c, [255., 248., 185.], (0.22 - sun).max(0.) * 2.);
            if sun < 0.097 {
                c = [255., 244., 192.];
            }
            for (i, color) in [[152., 112., 124.], [89., 100., 131.], [45., 87., 111.], [16., 63., 76.]].into_iter().enumerate() {
                let n = i as f32;
                let ridge = 0.39 + n * 0.085 + 0.12 * (x * 6. + n * 1.8).sin() + 0.031 * (x * 25. + n * 7.).cos() + 0.014 * (x * 57.).sin() + 0.004 * (x * 183.).cos();
                if y >= ridge {
                    c = color;
                }
            }
            if y > 0.72 {
                c = mix([193., 173., 151.], [26., 82., 104.], (y - 0.72) * 3.);
                let ripple = (y * 365. + x * 14.).sin();
                if (x - 0.64 + 0.032 * ripple).abs() < 0.08 && ripple + grain > 0.1 {
                    c = [255., 207., 132.];
                }
                if y > 0.80 + x * 0.44 + 0.011 * (x * 87.).cos() || y > 0.85 + (1. - x) * 0.82 {
                    c = [10., 46., 58.];
                }
            }
            pixels.extend(c.map(|v| (v + grain * 12.) as u8));
            pixels.push(255);
        }
    }
    pixels
}

#[derive(Default)]
pub struct Playground {
    width: f32,
    scale: f32,
    body: Rect,
    input: Rect,
    dragging: bool,
    selection: (usize, usize),
    press: Option<(f32, f32)>,
    motion: Option<(f32, f32)>,
    editing: bool,
    value: String,
    preedit: String,
}

impl Playground {
    #[cfg(test)]
    pub fn selected() -> Self {
        Self { selection: (4, 14), ..Default::default() }
    }
    fn range(&self) -> std::ops::Range<usize> {
        let (a, b) = self.selection;
        a.min(b)..a.max(b)
    }
}

impl Application for Playground {
    fn start(&mut self, _: Arc<dyn Waker>, _: &mut dyn WindowCx) {}
    fn stop(&mut self) {}
    fn event(&mut self, e: Event, cx: &mut dyn WindowCx) {
        match e {
            Event::CloseRequested => cx.quit(),
            Event::MouseDown { x, y, button: MouseButton::Left, .. } => {
                self.editing = self.input.contains(x, y);
                self.dragging = self.body.contains(x, y);
                if self.dragging {
                    self.press = Some((x, y));
                    self.motion = None;
                } else {
                    self.selection = (0, 0);
                }
            }
            Event::MouseMove { x, y, .. } => {
                if self.dragging {
                    self.motion = Some((x, y));
                }
                cx.set_cursor(if self.body.contains(x, y) || self.input.contains(x, y) { CursorIcon::Text } else { CursorIcon::Default });
            }
            Event::MouseUp { x, y, .. } => {
                if self.dragging {
                    self.motion = Some((x, y));
                }
                self.dragging = false;
            }
            Event::CaptureLost => self.dragging = false,
            Event::Key { key: Key::Char('C'), pressed: true, mods, .. } if mods.ctrl && !self.range().is_empty() => {
                cx.set_clipboard_text(&BODY[self.range()]);
            }
            Event::Key { key: Key::Backspace, pressed: true, .. } if self.editing => {
                if let Some((i, _)) = self.value.grapheme_indices(true).next_back() {
                    self.value.truncate(i);
                }
            }
            Event::Text(s) if self.editing => self.value.push_str(&s),
            Event::Preedit(p) if self.editing => self.preedit = p.text,
            Event::A11yFocus(3) => self.editing = true,
            Event::A11ySetValue { id: 3, value } => self.value = value,
            _ => {}
        }
    }
    fn hit_area(&self, x: f32, y: f32) -> HitArea {
        if y >= 42. * self.scale || self.scale == 0. {
            return HitArea::Client;
        }
        CAPTION.get(((self.width - x) / (44. * self.scale)) as usize).copied().unwrap_or(HitArea::Caption)
    }
    fn accessibility(&mut self) -> Option<Tree> {
        let root = Node::new(1, None, Role::Window, "Melro", Rect::new(0., 0., self.width, self.input.bottom()));
        let mut edit = Node::new(3, Some(1), Role::Edit, "Field note", self.input);
        edit.focusable = true;
        edit.value = Some(self.value.clone());
        Some(Tree { nodes: vec![root, Node::new(2, Some(1), Role::Text, BODY, self.body), edit], focus: self.editing.then_some(3) })
    }
    fn frame<B: TextBackend>(&mut self, g: &mut Gfx<B>, info: FrameInfo) -> FrameOutcome {
        let k = info.scale;
        let w = info.width;
        let h = info.height;
        self.width = w;
        self.scale = k;
        g.dl.clear = PAPER;
        let ui = |size: f32, bold| FontStyle::new(FontFamily::Ui, size * k, bold);
        let mono = |size: f32| FontStyle::new(FontFamily::Mono, size * k, false);
        let serif = |size: f32| FontStyle::new(FontFamily::Serif, size * k, false);
        let pad = 24. * k;
        let column = w / 4.;
        let inner = column - 2. * pad;
        let x = |n: usize| n as f32 * column + pad;
        g.dl.circle(Rect::new(pad, 16. * k, 10. * k, 10. * k), TEAL);
        g.text(pad + 18. * k, 26. * k, "Melro", ui(14., true), INK, column);
        g.text(pad + 76. * k, 26. * k, "Playground", ui(14., false), SOFT, column);
        for (i, icon) in ["\u{e8bb}", if info.maximized { "\u{e923}" } else { "\u{e922}" }, "\u{e921}"].iter().enumerate() {
            g.text(w - (28. + i as f32 * 44.) * k, 26. * k, icon, FontStyle::new(FontFamily::Icons, 12. * k, false), INK, 40. * k);
        }
        g.dl.rect(Rect::new(0., 42. * k, w, 1.), LINE);
        for (n, title) in ["Field notes", "Source", "Alpenglow", "Your note"].iter().enumerate() {
            if n > 0 {
                g.dl.rect(Rect::new(column * n as f32, 43. * k, 1., h), LINE);
            }
            g.text(x(n), 81. * k, &format!("0{}  /  {}", n + 1, ["TEXT", "RUST", "IMAGE", "INPUT"][n]), mono(12.), TEAL, inner);
            g.text(x(n), 122. * k, title, serif(28.), INK, inner);
        }
        let top = 154. * k;
        let spans = [Span::new(0..BODY.len(), ui(16., false), INK)];
        let mut p = Paragraph::new(BODY, &spans, inner, 23. * k, 48. * k, true);
        p.layout(g);
        self.body = Rect::new(x(0), top, inner, p.height().min(h - top));
        let hit = |(px, py)| p.hit(px - x(0), py - top);
        if let Some(pos) = self.press.take() {
            let i = hit(pos);
            self.selection = (i, i);
        }
        if let Some(pos) = self.motion.take() {
            self.selection.1 = hit(pos);
        }
        for mut r in p.selection_rects(self.range()) {
            r.x += x(0);
            r.y += top;
            g.dl.rect(r, Color::rgb(0xb9e8d8));
        }
        p.draw(g, x(0), top, 0..p.lines().len(), self.body);
        let code = Rect::new(x(1), top, inner, 190. * k);
        g.dl.round_rect(code, Color::rgb(0x16333d), 11. * k);
        let mut code_spans = vec![];
        let mut start = 0;
        for token in CODE.split_inclusive(|c: char| !c.is_alphanumeric() && c != '_') {
            let end = start + token.len();
            let color = match token.trim() {
                "fn" | "let" => 0xf7a885,
                "horizon(" => 0x87e6cc,
                _ => 0xebf4ef,
            };
            code_spans.push(Span::new(start..end, mono(13.), Color::rgb(color)));
            start = end;
        }
        let area = code.inset(13. * k, 15. * k);
        let mut rust = Paragraph::new(CODE, &code_spans, area.w, 22. * k, 32. * k, true);
        rust.layout(g);
        rust.draw(g, area.x, area.y, 0..rust.lines().len(), area);
        if g.textures.get(SKY).is_none() && g.textures.insert(SKY, 640, 480, landscape()).is_err() {
            g.text(x(2), top + 20. * k, "Texture budget exceeded", ui(14., false), INK, inner);
        }
        let picture = Rect::new(x(2), top, inner, inner * 0.75);
        g.image(SKY, picture);
        let mut caption = serif(16.);
        caption.italic = true;
        g.text(x(2), picture.bottom() + 27. * k, "Evening on the lake", caption, SOFT, inner);
        let input = Rect::new(x(3), top, inner, 50. * k);
        self.input = input;
        g.dl.shadow(input, INK.alpha(27), 13. * k, 6. * k);
        g.dl.round_rect(input, Color::rgb(0xffffff), 13. * k);
        g.dl.outline(input, if self.editing { TEAL } else { Color::rgb(0xb6c9c4) }, 13. * k, k);
        let field = input.inset(14. * k, 6. * k);
        let style = ui(16., false);
        let first = g.dl.instances.len();
        let base = top + 31. * k;
        let mut ime = None;
        if self.value.is_empty() && !self.editing {
            g.text(field.x, base, "Write a note…", style, SOFT, field.w);
        } else {
            let width = g.measure(&self.value, style) + g.measure(&self.preedit, style);
            let x = field.x - (width - field.w + 2. * k).max(0.);
            let offset = g.text(x, base, &self.value, style, INK, f32::INFINITY);
            g.text(x + offset, base, &self.preedit, style, TEAL, f32::INFINITY);
            if self.editing {
                let caret = Rect::new(x + width, base - 16. * k, k, 20. * k);
                g.dl.rect(caret, TEAL);
                ime = Some(caret);
            }
        }
        g.dl.confine(first, field);
        g.text(x(3), input.bottom() + 33. * k, "Select text in Field notes.", ui(14., false), SOFT, inner);
        g.text(x(3), input.bottom() + 55. * k, "Use Ctrl+C to copy it.", ui(14., false), SOFT, inner);
        FrameOutcome { ime, next: None }
    }
}
