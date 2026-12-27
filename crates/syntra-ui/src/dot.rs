use crate::theme::Palette;
use crate::ui::{TextRole, Ui};
use std::fmt;
use std::num::NonZeroU16;
use std::sync::Arc;
use syntra_gfx::input::{Key, Mods, MouseButton};
use syntra_gfx::render::{Color, Rect};
use syntra_gfx::text::TextBackend;
use vt100::{CursorStyle, MouseProtocolEncoding, MouseProtocolMode};

#[cfg(test)]
mod tests;

const INPUT_BYTES: usize = 16 * 1024;
const MAX_ROWS: u16 = 100;
const MAX_COLS: u16 = 240;

#[derive(Clone, Debug)]
pub enum State {
    Closed,
    Unavailable,
    Error,
    Frame(Frame),
}

#[derive(Clone)]
pub struct Frame(Arc<vt100::Screen>);

impl fmt::Debug for Frame {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Frame").field("size", &self.0.size()).finish_non_exhaustive()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct Input(Vec<u8>);

impl fmt::Debug for Input {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Input").field("bytes", &self.0.len()).finish_non_exhaustive()
    }
}

impl Input {
    pub fn into_bytes(self) -> Vec<u8> {
        self.0
    }
}

pub struct Terminal(vt100::Parser<Replies>);

#[derive(Default)]
struct Replies(Vec<u8>);

impl vt100::Callbacks for Replies {
    fn unhandled_csi(&mut self, screen: &mut vt100::Screen, first: Option<u8>, second: Option<u8>, params: &[&[u16]], command: char) {
        if first.is_some() || second.is_some() || self.0.len() > INPUT_BYTES - 16 {
            return;
        }
        match (params, command) {
            ([[5]], 'n') => self.0.extend_from_slice(b"\x1b[0n"),
            ([[6]], 'n') => {
                let (row, col) = cursor_position(screen);
                self.0.extend_from_slice(format!("\x1b[{};{}R", row + 1, col + 1).as_bytes());
            }
            ([[0]] | [], 'c') => self.0.extend_from_slice(b"\x1b[?1;2c"),
            _ => {}
        }
    }
}

fn cursor_position(screen: &vt100::Screen) -> (u16, u16) {
    let (row, col) = screen.cursor_position();
    let (rows, cols) = screen.size();
    (row.min(rows.get() - 1), col.min(cols.get() - 1))
}

fn dimensions(rows: u16, cols: u16) -> (NonZeroU16, NonZeroU16) {
    let rows = NonZeroU16::new(rows.clamp(2, MAX_ROWS)).unwrap_or(NonZeroU16::MIN);
    let cols = NonZeroU16::new(cols.clamp(2, MAX_COLS)).unwrap_or(NonZeroU16::MIN);
    (rows, cols)
}

impl Terminal {
    pub fn new(rows: u16, cols: u16) -> Self {
        let (rows, cols) = dimensions(rows, cols);
        Self(vt100::Parser::new_with_callbacks(rows, cols, 0, Replies::default()))
    }

    pub fn resize(&mut self, rows: u16, cols: u16) {
        let (rows, cols) = dimensions(rows, cols);
        if self.0.screen().size() != (rows, cols) {
            self.0.set_size(rows, cols);
        }
    }

    pub fn process(&mut self, data: &[u8]) -> Vec<u8> {
        self.0.process(data);
        std::mem::take(&mut self.0.callbacks_mut().0)
    }

    pub fn snapshot(&self) -> State {
        State::Frame(Frame(Arc::new(self.0.screen().clone())))
    }
}

impl Frame {
    fn cell_size(&self, area: Rect) -> (f32, f32) {
        let (rows, cols) = self.0.size();
        (area.w / f32::from(cols.get()), area.h / f32::from(rows.get()))
    }

    pub fn cursor(&self, area: Rect) -> Option<Rect> {
        if self.0.hide_cursor() || area.w <= 0. || area.h <= 0. {
            return None;
        }
        let (row, col) = cursor_position(&self.0);
        let (w, h) = self.cell_size(area);
        Some(Rect::new(area.x + f32::from(col) * w, area.y + f32::from(row) * h, w, h).snap())
    }

    fn pointer(&self, area: Rect, x: f32, y: f32, code: u8, release: bool, mods: Mods) -> Option<Input> {
        if !area.contains(x, y) || self.0.mouse_protocol_mode() == MouseProtocolMode::None {
            return None;
        }
        let (w, h) = self.cell_size(area);
        let (col, row) = (((x - area.x) / w) as u16 + 1, ((y - area.y) / h) as u16 + 1);
        let modifier = 4 * u8::from(mods.shift) + 8 * u8::from(mods.alt) + 16 * u8::from(mods.ctrl);
        let encoding = self.0.mouse_protocol_encoding();
        if encoding == MouseProtocolEncoding::Sgr {
            let suffix = if release { 'm' } else { 'M' };
            return Some(Input(format!("\x1b[<{};{col};{row}{suffix}", modifier + code).into_bytes()));
        }
        let mut bytes = vec![0x1b, b'[', b'M', 32 + modifier + if release { 3 } else { code }];
        for n in [col, row] {
            if encoding == MouseProtocolEncoding::Utf8 {
                bytes.extend_from_slice(char::from_u32(u32::from(n) + 32)?.encode_utf8(&mut [0; 4]).as_bytes());
            } else {
                bytes.push(u8::try_from(n + 32).ok()?);
            }
        }
        Some(Input(bytes))
    }

    pub fn mouse(&self, area: Rect, x: f32, y: f32, button: MouseButton, pressed: bool, mods: Mods) -> Option<Input> {
        if !pressed && self.0.mouse_protocol_mode() == MouseProtocolMode::Press {
            return None;
        }
        self.pointer(area, x, y, mouse_code(button)?, !pressed, mods)
    }

    pub fn motion(&self, area: Rect, x: f32, y: f32, button: Option<MouseButton>, mods: Mods) -> Option<Input> {
        match self.0.mouse_protocol_mode() {
            MouseProtocolMode::AnyMotion => {}
            MouseProtocolMode::ButtonMotion if button.is_some() => {}
            _ => return None,
        }
        self.pointer(area, x, y, 32 + button.and_then(mouse_code).unwrap_or(3), false, mods)
    }

    pub fn scroll(&self, area: Rect, x: f32, y: f32, dy: f32, mods: Mods) -> Option<Input> {
        if !dy.is_finite() || dy == 0. {
            return None;
        }
        self.pointer(area, x, y, if dy > 0. { 64 } else { 65 }, false, mods)
    }

    pub fn plain_text(&self) -> String {
        self.0.contents()
    }

    pub fn empty_codex_prompt(&self) -> bool {
        self.codex_prompt(2, "› Ask Codex to do anything", false)
    }

    pub fn selected_dot_command(&self) -> bool {
        self.codex_prompt(6, "› /dot", true)
    }

    fn codex_prompt(&self, cursor: u16, expected: &str, selected: bool) -> bool {
        let (row, col) = self.0.cursor_position();
        let (rows, cols) = self.0.size();
        if self.0.hide_cursor() || col != cursor || row < 4 || row + 4 != rows.get() {
            return false;
        }
        let line = |r| self.0.contents_between(r, 0, r, cols.get());
        if line(row).trim_end_matches(' ') != expected {
            return false;
        }
        let above = line(row - 1);
        let below = line(row + 1);
        let blank = above.trim_matches(' ').is_empty() && below.trim_matches(' ').is_empty();
        if !blank && (above != below || above != "─".repeat(usize::from(cols.get()))) {
            return false;
        }
        let header = |r| {
            let text = line(r);
            let Some(version) = text.trim().strip_prefix(">_ OpenAI Codex (v").and_then(|v| v.strip_suffix(')')) else { return false };
            version.starts_with(|c: char| c.is_ascii_digit()) && version.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'+'))
        };
        if !(0..(row - 2).min(16)).any(header) {
            return false;
        }
        if selected {
            line(row - 2).trim_end_matches(' ') == "› /dot  open your Dot conversation"
        } else {
            line(row + 3).trim_start().starts_with("← for agents · ? for shortcuts")
        }
    }

    pub fn bytes(&self) -> usize {
        let (rows, cols) = self.0.size();
        size_of::<vt100::Screen>() + 2 * usize::from(rows.get()) * (size_of::<vt100::Cell>() * usize::from(cols.get()) + size_of::<Vec<vt100::Cell>>())
    }

    pub fn text(&self, text: &str) -> Option<Input> {
        (!text.is_empty() && text.len() <= INPUT_BYTES && !text.contains(char::is_control)).then(|| Input(text.as_bytes().to_vec()))
    }

    pub fn paste(&self, text: &str) -> Option<Input> {
        if text.is_empty() || text.len() > INPUT_BYTES || text.contains(|c: char| c.is_control() && !matches!(c, '\r' | '\n' | '\t')) {
            return None;
        }
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        if self.0.bracketed_paste() {
            (text.len() + 12 <= INPUT_BYTES).then(|| Input(format!("\x1b[200~{text}\x1b[201~").into_bytes()))
        } else {
            self.text(&text.replace(['\n', '\t'], " "))
        }
    }

    pub fn key(&self, key: Key, mods: Mods) -> Option<Input> {
        let modifier = 1 + u8::from(mods.shift) + 2 * u8::from(mods.alt) + 4 * u8::from(mods.ctrl);
        let cursor = |letter: char, application: bool| match modifier {
            1 if application => format!("\x1bO{letter}"),
            1 => format!("\x1b[{letter}"),
            _ => format!("\x1b[1;{modifier}{letter}"),
        };
        let special = |number: u8| if modifier == 1 { format!("\x1b[{number}~") } else { format!("\x1b[{number};{modifier}~") };
        let app = self.0.application_cursor();
        let bytes = match key {
            Key::Up => cursor('A', app),
            Key::Down => cursor('B', app),
            Key::Right => cursor('C', app),
            Key::Left => cursor('D', app),
            Key::Home => cursor('H', app),
            Key::End => cursor('F', app),
            Key::Insert => special(2),
            Key::Delete => special(3),
            Key::PageUp => special(5),
            Key::PageDown => special(6),
            Key::F(n @ 1..=4) => cursor(char::from(b'P' + n - 1), true),
            Key::F(n @ 5..=12) => special([15, 17, 18, 19, 20, 21, 23, 24][usize::from(n - 5)]),
            Key::Tab if mods.shift => "\x1b[Z".into(),
            Key::Tab => "\t".into(),
            Key::Escape => "\x1b".into(),
            Key::Backspace if mods.alt => "\x1b\x7f".into(),
            Key::Backspace if mods.ctrl => "\x08".into(),
            Key::Backspace => "\x7f".into(),
            Key::Enter if mods.alt => "\x1b\r".into(),
            Key::Enter if mods.shift || mods.ctrl => "\n".into(),
            Key::Enter => "\r".into(),
            Key::Space if mods.ctrl && !mods.alt => "\0".into(),
            Key::Char(c) if mods.ctrl && !mods.alt && matches!(c.to_ascii_uppercase(), '@'..='_') => return Some(Input(vec![c as u8 & 31])),
            Key::Char(c) if mods.alt && !mods.ctrl && c.is_ascii_graphic() => format!("\x1b{}", if mods.shift { c.to_ascii_uppercase() } else { c.to_ascii_lowercase() }),
            _ => return None,
        };
        Some(Input(bytes.into_bytes()))
    }
}

fn mouse_code(button: MouseButton) -> Option<u8> {
    match button {
        MouseButton::Left => Some(0),
        MouseButton::Middle => Some(1),
        MouseButton::Right => Some(2),
        MouseButton::Back | MouseButton::Forward => None,
    }
}

fn metrics<B: TextBackend>(ui: &mut Ui<'_, B>) -> (f32, f32) {
    (ui.measure("M", TextRole::Code).max(1.), ui.line_height(TextRole::Code).max(1.))
}

pub fn viewport<B: TextBackend>(ui: &mut Ui<'_, B>, area: Rect) -> Rect {
    let (w, h) = metrics(ui);
    Rect { w: area.w.min((w * f32::from(MAX_COLS)).ceil()), h: area.h.min(h * f32::from(MAX_ROWS)), ..area }
}

pub fn size<B: TextBackend>(ui: &mut Ui<'_, B>, area: Rect) -> (u16, u16) {
    let (w, h) = metrics(ui);
    let (rows, cols) = dimensions((area.h / h) as u16, (area.w / w) as u16);
    (rows.get(), cols.get())
}

fn rgb(r: u8, g: u8, b: u8) -> Color {
    Color::rgb(u32::from_be_bytes([0, r, g, b]))
}

fn color(value: vt100::Color, default: Color) -> Color {
    const ANSI: [u32; 16] = [0x000000, 0xcd0000, 0x00cd00, 0xcdcd00, 0x0000ee, 0xcd00cd, 0x00cdcd, 0xe5e5e5, 0x7f7f7f, 0xff0000, 0x00ff00, 0xffff00, 0x5c5cff, 0xff00ff, 0x00ffff, 0xffffff];
    match value {
        vt100::Color::Default => default,
        vt100::Color::Rgb(r, g, b) => rgb(r, g, b),
        vt100::Color::Idx(i @ 0..=15) => Color::rgb(ANSI[usize::from(i)]),
        vt100::Color::Idx(i @ 16..=231) => {
            let n = i - 16;
            let level = |v| if v == 0 { 0 } else { 55 + 40 * v };
            rgb(level(n / 36), level(n / 6 % 6), level(n % 6))
        }
        vt100::Color::Idx(i) => {
            let gray = 8 + 10 * (i - 232);
            rgb(gray, gray, gray)
        }
    }
}

fn foreground(cell: &vt100::Cell, palette: &Palette) -> Color {
    if cell.bgcolor() == vt100::Color::Default {
        if let vt100::Color::Idx(i @ 0..=15) = cell.fgcolor() {
            return match i % 8 {
                0 => palette.secondary,
                1 => palette.red,
                2 => palette.green,
                3 => palette.amber,
                4 => palette.blue,
                5 => Color::rgb(if palette.dark { 0xff87ff } else { 0x870087 }),
                6 => Color::rgb(if palette.dark { 0x5fd7d7 } else { 0x005f5f }),
                _ => palette.text,
            };
        }
    }
    color(cell.fgcolor(), palette.text)
}

pub fn draw<B: TextBackend>(ui: &mut Ui<'_, B>, area: Rect, frame: &Frame) {
    if area.w <= 0. || area.h <= 0. {
        return;
    }
    let start = ui.gfx.dl.instances.len();
    let (w, h) = frame.cell_size(area);
    let (rows, cols) = frame.0.size();
    let mut style = ui.style(TextRole::Code);
    let metrics = ui.gfx.metrics(style);
    let baseline = (h + metrics.ascent - metrics.descent) / 2.;
    let palette = ui.palette;
    ui.gfx.dl.rect(area, palette.code);
    for row in 0..rows.get() {
        let y = area.y + h * f32::from(row);
        for col in 0..cols.get() {
            let Some(cell) = frame.0.cell(row, col) else { continue };
            if cell.is_wide_continuation() {
                continue;
            }
            let x = area.x + w * f32::from(col);
            let rect = Rect::new(x, y, if cell.is_wide() { 2. * w } else { w }, h);
            let mut fg = foreground(cell, &palette);
            let mut bg = color(cell.bgcolor(), palette.code);
            if cell.inverse() {
                std::mem::swap(&mut fg, &mut bg);
            }
            if bg != palette.code {
                ui.gfx.dl.rect(rect, bg);
            }
            if cell.dim() {
                fg = fg.alpha(170);
            }
            if cell.has_contents() && cell.contents() != " " {
                style.bold = cell.bold();
                style.italic = cell.italic();
                ui.gfx.text(x, (y + baseline).round(), cell.contents(), style, fg, f32::INFINITY);
            }
            if cell.underline() {
                ui.gfx.dl.rect(Rect::new(x, rect.bottom() - 2., rect.w, 1.), fg);
            }
        }
    }
    if let Some(rect) = frame.cursor(area) {
        let line = ui.px(1.).max(1.);
        match frame.0.cursor_style() {
            CursorStyle::BlinkUnderline | CursorStyle::SteadyUnderline => ui.gfx.dl.rect(Rect::new(rect.x, rect.bottom() - line, rect.w, line), palette.text),
            CursorStyle::BlinkBlock | CursorStyle::SteadyBlock => ui.gfx.dl.rect(rect, palette.text.alpha(110)),
            _ => ui.gfx.dl.rect(Rect::new(rect.x, rect.y, line, rect.h), palette.text),
        }
    }
    ui.gfx.dl.confine(start, area);
}
