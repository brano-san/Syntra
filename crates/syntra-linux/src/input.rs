use syntra_gfx::input::{CursorIcon, Key, Mods, MouseButton, WheelStep};
use std::time::{Duration, Instant};
use std::sync::atomic::{AtomicU32, Ordering};
use winit::event::{MouseButton as WinitButton, MouseScrollDelta};
use winit::keyboard::{Key as WinitKey, KeyCode, KeyLocation, ModifiersState, NamedKey, PhysicalKey};
use winit::cursor::CursorIcon as WinitCursor;
use winit::window::ResizeDirection;

static DOUBLE_CLICK_MS: AtomicU32 = AtomicU32::new(500);
static DOUBLE_CLICK_SLOP: AtomicU32 = AtomicU32::new(4);
const RESIZE_CORNER_FACTOR: f32 = 3.0;

pub(crate) fn wheel(delta: MouseScrollDelta, scale: f32) -> Option<(f32, f32, bool)> {
    let step = WheelStep::default();
    match delta {
        MouseScrollDelta::LineDelta(dx, dy) => Some((-dx, dy, false)),
        MouseScrollDelta::PixelDelta(p) => Some((-p.x as f32 / (step.across() * scale), p.y as f32 / (step.down() * scale), true)),
        _ => None,
    }
}

const FUNCTION_KEYS: [NamedKey; 24] = [
    NamedKey::F1,
    NamedKey::F2,
    NamedKey::F3,
    NamedKey::F4,
    NamedKey::F5,
    NamedKey::F6,
    NamedKey::F7,
    NamedKey::F8,
    NamedKey::F9,
    NamedKey::F10,
    NamedKey::F11,
    NamedKey::F12,
    NamedKey::F13,
    NamedKey::F14,
    NamedKey::F15,
    NamedKey::F16,
    NamedKey::F17,
    NamedKey::F18,
    NamedKey::F19,
    NamedKey::F20,
    NamedKey::F21,
    NamedKey::F22,
    NamedKey::F23,
    NamedKey::F24,
];

const LETTER_KEYS: [KeyCode; 26] = [
    KeyCode::KeyA,
    KeyCode::KeyB,
    KeyCode::KeyC,
    KeyCode::KeyD,
    KeyCode::KeyE,
    KeyCode::KeyF,
    KeyCode::KeyG,
    KeyCode::KeyH,
    KeyCode::KeyI,
    KeyCode::KeyJ,
    KeyCode::KeyK,
    KeyCode::KeyL,
    KeyCode::KeyM,
    KeyCode::KeyN,
    KeyCode::KeyO,
    KeyCode::KeyP,
    KeyCode::KeyQ,
    KeyCode::KeyR,
    KeyCode::KeyS,
    KeyCode::KeyT,
    KeyCode::KeyU,
    KeyCode::KeyV,
    KeyCode::KeyW,
    KeyCode::KeyX,
    KeyCode::KeyY,
    KeyCode::KeyZ,
];

const NUMPAD_DIGITS: [KeyCode; 10] = [KeyCode::Numpad0, KeyCode::Numpad1, KeyCode::Numpad2, KeyCode::Numpad3, KeyCode::Numpad4, KeyCode::Numpad5, KeyCode::Numpad6, KeyCode::Numpad7, KeyCode::Numpad8, KeyCode::Numpad9];

const DIGIT_KEYS: [KeyCode; 10] = [KeyCode::Digit0, KeyCode::Digit1, KeyCode::Digit2, KeyCode::Digit3, KeyCode::Digit4, KeyCode::Digit5, KeyCode::Digit6, KeyCode::Digit7, KeyCode::Digit8, KeyCode::Digit9];

pub(crate) fn layout_key<'a>(location: KeyLocation, logical: &'a WinitKey, unmodified: &'a WinitKey) -> &'a WinitKey {
    if location == KeyLocation::Numpad {
        logical
    } else {
        unmodified
    }
}

pub(crate) fn key(physical: PhysicalKey, unmodified: &WinitKey) -> Key {
    let logical = match unmodified {
        WinitKey::Named(named) => named_key(named),
        WinitKey::Character(text) => latin_letter(text).map(Key::Char),
        _ => None,
    };
    logical.unwrap_or_else(|| match physical {
        PhysicalKey::Code(code) => key_at_us_position(code),
        PhysicalKey::Unidentified(_) => Key::Other,
    })
}

fn latin_letter(text: &str) -> Option<char> {
    let mut chars = text.chars();
    let c = chars.next()?;
    (chars.next().is_none() && c.is_ascii_alphabetic()).then(|| c.to_ascii_uppercase())
}

fn named_key(named: &NamedKey) -> Option<Key> {
    let key = match named {
        NamedKey::ArrowUp => Key::Up,
        NamedKey::ArrowDown => Key::Down,
        NamedKey::ArrowLeft => Key::Left,
        NamedKey::ArrowRight => Key::Right,
        NamedKey::PageUp => Key::PageUp,
        NamedKey::PageDown => Key::PageDown,
        NamedKey::Home => Key::Home,
        NamedKey::End => Key::End,
        NamedKey::Enter => Key::Enter,
        NamedKey::Escape => Key::Escape,
        NamedKey::Backspace => Key::Backspace,
        NamedKey::Delete => Key::Delete,
        NamedKey::Insert => Key::Insert,
        NamedKey::Tab => Key::Tab,
        NamedKey::ContextMenu => Key::Apps,
        other => return FUNCTION_KEYS.iter().position(|f| f == other).map(|i| Key::F(i as u8 + 1)),
    };
    Some(key)
}

fn key_at_us_position(code: KeyCode) -> Key {
    if let Some(i) = LETTER_KEYS.iter().position(|&k| k == code) {
        return Key::Char((b'A' + i as u8) as char);
    }
    if let Some(i) = DIGIT_KEYS.iter().position(|&k| k == code).or_else(|| NUMPAD_DIGITS.iter().position(|&k| k == code)) {
        return Key::Char((b'0' + i as u8) as char);
    }
    match code {
        KeyCode::Space => Key::Space,
        KeyCode::Backquote => Key::Char('`'),
        KeyCode::Comma => Key::Char(','),
        KeyCode::Period => Key::Char('.'),
        KeyCode::Equal => Key::Char('='),
        KeyCode::Minus => Key::Char('-'),
        KeyCode::Backslash | KeyCode::IntlBackslash => Key::Char('\\'),
        KeyCode::Slash => Key::Char('/'),
        _ => Key::Other,
    }
}

pub(crate) fn mods(state: ModifiersState) -> Mods {
    Mods { ctrl: state.control_key(), shift: state.shift_key(), alt: state.alt_key() }
}

pub(crate) fn mouse_button(button: WinitButton) -> Option<MouseButton> {
    match button {
        WinitButton::Left => Some(MouseButton::Left),
        WinitButton::Right => Some(MouseButton::Right),
        WinitButton::Middle => Some(MouseButton::Middle),
        WinitButton::Back => Some(MouseButton::Back),
        WinitButton::Forward => Some(MouseButton::Forward),
        _ => None,
    }
}

pub(crate) fn cursor(icon: CursorIcon) -> WinitCursor {
    match icon {
        CursorIcon::Default => WinitCursor::Default,
        CursorIcon::Grabbing => WinitCursor::Grabbing,
        CursorIcon::NotAllowed => WinitCursor::NotAllowed,
        CursorIcon::Text => WinitCursor::Text,
        CursorIcon::Hand => WinitCursor::Pointer,
        CursorIcon::ResizeHorizontal => WinitCursor::EwResize,
        CursorIcon::ResizeVertical => WinitCursor::NsResize,
    }
}

pub(crate) fn resize_edge(x: f32, y: f32, (w, h): (f32, f32), border: f32) -> Option<ResizeDirection> {
    let corner = border * RESIZE_CORNER_FACTOR;
    let (left, right, top, bottom) = (x < border, x >= w - border, y < border, y >= h - border);
    let (near_left, near_right, near_top, near_bottom) = (x < corner, x >= w - corner, y < corner, y >= h - corner);
    let direction = match () {
        _ if (top && near_left) || (left && near_top) => ResizeDirection::NorthWest,
        _ if (top && near_right) || (right && near_top) => ResizeDirection::NorthEast,
        _ if (bottom && near_left) || (left && near_bottom) => ResizeDirection::SouthWest,
        _ if (bottom && near_right) || (right && near_bottom) => ResizeDirection::SouthEast,
        _ if top => ResizeDirection::North,
        _ if bottom => ResizeDirection::South,
        _ if left => ResizeDirection::West,
        _ if right => ResizeDirection::East,
        _ => return None,
    };
    Some(direction)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Origin {
    New,
    Known,
    Unknown,
}

const STRAY_PREEDIT: Duration = Duration::from_millis(150);
const STRAY_COMMIT: Duration = Duration::from_secs(2);

pub(crate) struct Composition {
    ordered: bool,
    enabled: Option<Instant>,
    active: bool,
    ended: bool,
    cancelled: bool,
}
impl Composition {
    pub(crate) fn new(ordered: bool) -> Self {
        Self { ordered, enabled: None, active: false, ended: false, cancelled: false }
    }
    pub(crate) fn enabled(&mut self, now: Instant) {
        self.enabled = Some(now);
        self.cancelled &= !self.ordered;
    }
    pub(crate) fn disabled(&mut self) {
        self.enabled = None;
        self.cancelled |= std::mem::take(&mut self.active) | std::mem::take(&mut self.ended);
    }
    fn stray(&self, now: Instant, within: Duration) -> bool {
        self.cancelled && self.enabled.is_some_and(|since| now.saturating_duration_since(since) < within)
    }
    pub(crate) fn preedit(&mut self, empty: bool, now: Instant) -> bool {
        if empty {
            self.ended |= std::mem::take(&mut self.active);
            return false;
        }
        if self.enabled.is_none() || self.active || self.stray(now, STRAY_PREEDIT) {
            return false;
        }
        self.active = true;
        self.ended = false;
        self.cancelled = false;
        true
    }
    pub(crate) fn commit(&mut self, now: Instant) -> Origin {
        let stray = self.stray(now, STRAY_COMMIT);
        let cancelled = std::mem::take(&mut self.cancelled);
        let known = std::mem::take(&mut self.active) | std::mem::take(&mut self.ended);
        match self.enabled {
            _ if known => Origin::Known,
            None if cancelled => Origin::Known,
            Some(_) if !stray => Origin::New,
            _ => Origin::Unknown,
        }
    }
}

pub(crate) fn set_double_click_time(ms: i64) {
    if (100..=5000).contains(&ms) {
        DOUBLE_CLICK_MS.store(ms as u32, Ordering::Relaxed);
    }
}

pub(crate) fn double_click_time() -> Duration {
    Duration::from_millis(DOUBLE_CLICK_MS.load(Ordering::Relaxed).into())
}

pub(crate) fn load_mouse_settings() {
    use std::io::Read;
    let Some(dir) = std::env::var_os("XDG_CONFIG_HOME").map(std::path::PathBuf::from).filter(|p| p.is_absolute()).or_else(|| std::env::var_os("HOME").map(|p| std::path::PathBuf::from(p).join(".config"))) else { return };
    for path in ["gtk-3.0/settings.ini", "gtk-4.0/settings.ini", "kdeglobals"] {
        if path == "kdeglobals" && !std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|s| s.contains("KDE")) {
            continue;
        }
        let Ok(file) = std::fs::File::open(dir.join(path)) else { continue };
        let mut text = String::new();
        if file.take(65536).read_to_string(&mut text).is_err() {
            continue;
        }
        for line in text.lines() {
            let Some((name, value)) = line.split_once('=') else { continue };
            let Ok(value) = value.trim().parse::<i64>() else { continue };
            match name.trim() {
                "gtk-double-click-time" | "DoubleClickInterval" => set_double_click_time(value),
                "gtk-double-click-distance" if (1..=64).contains(&value) => DOUBLE_CLICK_SLOP.store(value as u32, Ordering::Relaxed),
                _ => {}
            }
        }
    }
}

#[derive(Default)]
pub(crate) struct Clicks {
    last: Option<(MouseButton, Instant, f32, f32, u8)>,
}

impl Clicks {
    pub(crate) fn press(&mut self, button: MouseButton, at: Instant, x: f32, y: f32, scale: f32) -> u8 {
        let slop = DOUBLE_CLICK_SLOP.load(Ordering::Relaxed) as f32 * scale;
        let clicks = match self.last {
            Some((b, t, lx, ly, count)) if count < 3 && b == button && at.duration_since(t) <= double_click_time() && (x - lx).abs() <= slop && (y - ly).abs() <= slop => count + 1,
            _ => 1,
        };
        self.last = Some((button, at, x, y, clicks));
        clicks
    }

    pub(crate) fn reset(&mut self) {
        self.last = None;
    }
}
#[cfg(test)]
mod tests;
