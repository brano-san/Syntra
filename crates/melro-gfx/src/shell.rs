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

pub struct ClipboardImage {
    pub png: Vec<u8>,
}

pub trait Waker: Send + Sync {
    fn wake(&self);
}

pub trait WindowCx {
    fn request_frame(&mut self);
    fn set_cursor(&mut self, cursor: CursorIcon);
    fn capture_pointer(&mut self, on: bool);
    fn set_title(&mut self, title: &str);
    fn minimize(&mut self);
    fn toggle_maximize(&mut self);
    fn placement(&self) -> Option<Placement>;
    fn drag_threshold(&self) -> f32;
    fn clipboard_text(&mut self) -> Option<String>;
    fn clipboard_image(&mut self) -> Option<ClipboardImage>;
    fn set_clipboard_text(&mut self, text: &str) -> bool;
    fn set_clipboard_png(&mut self, png: &[u8]) -> bool;
    fn open_url(&mut self, url: &str) -> bool;
    fn open_path(&mut self, path: &Path) -> bool;
    fn reveal_path(&mut self, path: &Path) -> bool;
    fn pick_files(&mut self, title: &str, folders: bool) -> Vec<std::path::PathBuf>;
    fn pick_save(&mut self, title: &str, name: &str) -> Option<std::path::PathBuf>;
    fn announce(&mut self, text: &str, urgent: bool);
    fn quit(&mut self);
}

pub trait Application {
    fn start(&mut self, waker: Arc<dyn Waker>, cx: &mut dyn WindowCx);
    fn event(&mut self, event: Event, cx: &mut dyn WindowCx);
    fn hit_area(&self, x: f32, y: f32) -> HitArea;
    fn frame<B: TextBackend>(&mut self, gfx: &mut Gfx<B>, info: FrameInfo) -> FrameOutcome;
    fn accessibility(&mut self) -> Option<Tree>;
    fn stop(&mut self);
}
