use crate::a11y::Tree;
use crate::input::{CursorIcon, Event, HitArea};
use crate::paragraph::TextLayout;
use crate::render::Rect;
use crate::text::{FontStyle, Gfx, TextBackend};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const SHUTDOWN_GRACE: Duration = Duration::from_secs(2);

#[derive(Clone, Debug)]
pub struct WindowOptions {
    pub title: String,
    pub width: f32,
    pub height: f32,
    pub min_width: f32,
    pub min_height: f32,
    pub placement: Option<Placement>,
    pub visible: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub maximized: bool,
    pub monitor: [i32; 2],
    pub dpi: u32,
}

impl Placement {
    pub fn valid(self) -> bool {
        (160..=65536).contains(&self.width) && (100..=65536).contains(&self.height) && (48..=960).contains(&self.dpi) && self.x != i32::MIN && self.y != i32::MIN
    }

    pub fn fit(mut self, origin: [i32; 2], work: [i32; 4], dpi: u32, minimum: (f32, f32)) -> Option<Self> {
        if !self.valid() || !(48..=960).contains(&dpi) {
            return None;
        }
        let ratio = f64::from(dpi) / f64::from(self.dpi);
        let dimension = |offset: i32, size: u32, axis: usize, min: f32| {
            let from = work[axis];
            let to = work[axis + 2];
            let limit = to.checked_sub(from).filter(|n| *n > 0)?;
            let floor = ((min * dpi as f32 / 96.).ceil() as i32).clamp(1, limit);
            let scaled = ((f64::from(size) * ratio).round() as i32).clamp(floor, limit);
            let relative = f64::from(offset.saturating_sub(self.monitor[axis]));
            let start = origin[axis].saturating_add((relative * ratio).round() as i32).clamp(from, to - scaled);
            Some((start, scaled as u32))
        };
        (self.x, self.width) = dimension(self.x, self.width, 0, minimum.0)?;
        (self.y, self.height) = dimension(self.y, self.height, 1, minimum.1)?;
        self.monitor = origin;
        self.dpi = dpi;
        Some(self)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameInfo {
    pub width: f32,
    pub height: f32,
    pub scale: f32,
    pub now: Instant,
    pub maximized: bool,
    pub focused: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FrameOutcome {
    pub next: Option<Duration>,
    pub ime: Option<Rect>,
}

pub trait Waker: Send + Sync {
    fn wake(&self);
}

pub trait WindowCx {
    fn attention(&mut self) {}
    fn activate(&mut self) {}
    fn background_indicator(&mut self, _tooltip: Option<&str>) -> bool {
        !cfg!(windows)
    }
    fn request_close(&mut self) -> bool {
        false
    }
    fn activate_with(&mut self, _token: &str) {
        self.activate();
    }
    fn request_frame(&mut self);
    fn set_cursor(&mut self, cursor: CursorIcon);
    fn capture_pointer(&mut self, on: bool);
    fn set_title(&mut self, title: &str);
    fn hide(&mut self);
    fn can_reopen(&self) -> bool {
        true
    }
    fn minimize(&mut self);
    fn toggle_maximize(&mut self);
    fn placement(&self) -> Option<Placement>;
    fn restore_placement(&mut self, _placement: Placement) {}
    fn drag_threshold(&self) -> f32;
    fn double_click_time(&self) -> Duration {
        Duration::from_millis(500)
    }
    fn start_dictation(&mut self, _token: u64) -> bool {
        false
    }
    fn stop_dictation(&mut self) {}
    fn cancel_composition(&mut self) {}
    fn text_layout(&mut self, _text: &str, _style: FontStyle, _width: f32, _line_height: f32, _cut: Option<(f32, f32, f32)>) -> Option<TextLayout> {
        None
    }
    fn request_clipboard(&mut self, token: u64);
    fn held_after_failed_paste(&self) -> bool {
        false
    }
    fn mark_held_input(&mut self) -> bool {
        false
    }
    fn paste_primary(&mut self, _token: u64) -> bool {
        false
    }
    fn set_clipboard_text(&mut self, text: &str) -> bool;
    fn set_clipboard_png(&mut self, png: &[u8]) -> bool;
    fn os_version(&self) -> String {
        String::new()
    }
    fn open_url(&mut self, url: &str) -> bool;
    fn open_path(&mut self, path: &Path) -> bool;
    fn reveal_path(&mut self, path: &Path) -> bool;
    fn pick_files(&mut self, token: u64, title: &str, folders: bool);
    fn pick_file(&mut self, token: u64, title: &str, _extensions: &'static [&'static str]) {
        self.pick_files(token, title, false);
    }
    fn pick_save(&mut self, token: u64, title: &str, name: &str);
    fn announce(&mut self, text: &str, urgent: bool);
    fn quit(&mut self);
}

pub trait Application {
    const MANAGES_FRAME: bool = false;

    fn render_frame<B: TextBackend>(&mut self, gfx: &mut Gfx<B>, info: FrameInfo) -> FrameOutcome {
        if !Self::MANAGES_FRAME {
            gfx.begin(Default::default());
        }
        self.frame(gfx, info)
    }

    fn prefers_hardware(&self) -> bool {
        true
    }

    fn start(&mut self, waker: Arc<dyn Waker>, cx: &mut dyn WindowCx);
    fn event(&mut self, event: Event, cx: &mut dyn WindowCx);
    fn hit_area(&self, x: f32, y: f32) -> HitArea;
    fn frame<B: TextBackend>(&mut self, gfx: &mut Gfx<B>, info: FrameInfo) -> FrameOutcome;
    fn accessibility(&mut self) -> Option<Tree>;
    fn accessibility_if_changed(&mut self, previous: &Tree) -> Option<Tree> {
        self.accessibility().filter(|tree| tree != previous)
    }
    fn stop(&mut self);
}
