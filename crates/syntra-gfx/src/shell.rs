use crate::a11y::Tree;
use crate::input::{CursorIcon, Event, HitArea};
use crate::render::Rect;
use crate::text::{Gfx, TextBackend};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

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
    fn request_frame(&mut self);
    fn set_cursor(&mut self, cursor: CursorIcon);
    fn capture_pointer(&mut self, on: bool);
    fn set_title(&mut self, title: &str);
    fn hide(&mut self);
    fn minimize(&mut self);
    fn toggle_maximize(&mut self);
    fn placement(&self) -> Option<Placement>;
    fn drag_threshold(&self) -> f32;
    fn double_click_time(&self) -> Duration {
        Duration::from_millis(500)
    }
    fn start_dictation(&mut self, _token: u64) -> bool {
        false
    }
    fn stop_dictation(&mut self) {}
    fn request_clipboard(&mut self, token: u64);
    fn paste_primary(&mut self, _token: u64) -> bool {
        false
    }
    fn set_clipboard_text(&mut self, text: &str) -> bool;
    fn set_clipboard_png(&mut self, png: &[u8]) -> bool;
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
