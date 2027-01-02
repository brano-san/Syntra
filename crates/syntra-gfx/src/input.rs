use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
    Back,
    Forward,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct Mods {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

impl Mods {
    pub const NONE: Self = Self { ctrl: false, shift: false, alt: false };
    pub const CTRL: Self = Self { ctrl: true, shift: false, alt: false };
    pub const SHIFT: Self = Self { ctrl: false, shift: true, alt: false };
    pub const CTRL_SHIFT: Self = Self { ctrl: true, shift: true, alt: false };
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Key {
    Up,
    Down,
    Left,
    Right,
    PageUp,
    PageDown,
    Home,
    End,
    Enter,
    Escape,
    Backspace,
    Delete,
    Insert,
    Tab,
    Space,
    F(u8),
    Char(char),
    Apps,
    Other,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Preedit {
    pub text: String,
    pub cursor: Option<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DropPhase {
    Over,
    Drop,
    Leave,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClipboardContent {
    pub failed: bool,
    pub text: Option<String>,
    pub png: Option<Vec<u8>>,
    pub files: Vec<PathBuf>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WheelStep {
    pub lines: f32,
    pub chars: f32,
}

impl WheelStep {
    pub const PAGE: f32 = f32::INFINITY;
    pub const LINE: f32 = 22.;
    pub const CHAR: f32 = 19.;

    pub fn across(self) -> f32 {
        self.chars * Self::CHAR
    }

    pub fn down(self) -> f32 {
        self.lines * Self::LINE
    }
}

impl Default for WheelStep {
    fn default() -> Self {
        Self { lines: 3., chars: 3. }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Resized { width: u32, height: u32 },
    ScaleChanged(f32),
    MouseMove { x: f32, y: f32, mods: Mods },
    MouseDown { x: f32, y: f32, button: MouseButton, clicks: u8, mods: Mods },
    MouseUp { x: f32, y: f32, button: MouseButton, mods: Mods },
    Wheel { x: f32, y: f32, dx: f32, dy: f32, precise: bool, mods: Mods },
    MouseLeave,
    CaptureLost,
    Key { key: Key, mods: Mods, pressed: bool, repeat: bool },
    Text(String),
    CompositionStart,
    Preedit(Preedit),
    Commit(String),
    Files { x: f32, y: f32, phase: DropPhase, paths: Vec<PathBuf> },
    Focus(bool),
    Visible(bool),
    ThemeChanged { dark: bool },
    Contrast(bool),
    ReducedMotion(bool),
    WheelStep(WheelStep),
    A11yInvoke(u64),
    A11yFocus(u64),
    A11ySetValue { id: u64, value: String },
    A11ySelect { id: u64, start: usize, end: usize },
    A11yScrollText { id: u64, at: usize, top: bool },
    A11yReveal(u64),
    Dictated { token: u64, text: Option<String> },
    Clipboard { token: u64, content: ClipboardContent },
    Picked { token: u64, paths: Vec<PathBuf> },
    PickFailed { token: u64 },
    DeviceLost,
    TrayOpen,
    CloseRequested,
    SessionEnding,
    InputCaughtUp,
    Timer,
    Wake,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum CursorIcon {
    #[default]
    Default,
    Text,
    Hand,
    ResizeHorizontal,
    ResizeVertical,
    Grabbing,
    NotAllowed,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum HitArea {
    #[default]
    Client,
    Caption,
    Minimize,
    Maximize,
    Close,
}
