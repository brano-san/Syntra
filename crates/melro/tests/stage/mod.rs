#![allow(dead_code, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use melro::shell::Shell;
use melro_gfx::a11y::{Node, Role, Tree};
use melro_gfx::input::{ClipboardContent, CursorIcon, Event, Key, Mods, MouseButton};
use melro_gfx::shell::{Application, Placement, Waker, WindowCx};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

#[cfg(target_os = "linux")]
use melro_linux as platform;
#[cfg(windows)]
use melro_windows as platform;

struct Wake(Sender<()>);

impl Waker for Wake {
    fn wake(&self) {
        let _ = self.0.send(());
    }
}

#[derive(Default)]
pub struct Desk {
    pub clipboard: Option<String>,
    pub clipboard_reads: Vec<u64>,
    pub picks: Vec<(u64, bool)>,
    pub urls: Vec<String>,
    pub spoken: Vec<String>,
    pub hidden: bool,
    pub quit: bool,
}

impl WindowCx for Desk {
    fn request_frame(&mut self) {}
    fn set_cursor(&mut self, _: CursorIcon) {}
    fn capture_pointer(&mut self, _: bool) {}
    fn set_title(&mut self, _: &str) {}
    fn hide(&mut self) {
        self.hidden = true;
    }
    fn minimize(&mut self) {}
    fn toggle_maximize(&mut self) {}
    fn placement(&self) -> Option<Placement> {
        None
    }
    fn drag_threshold(&self) -> f32 {
        4.0
    }
    fn request_clipboard(&mut self, token: u64) {
        self.clipboard_reads.push(token);
    }
    fn set_clipboard_text(&mut self, text: &str) -> bool {
        self.clipboard = Some(text.to_owned());
        true
    }
    fn set_clipboard_png(&mut self, _: &[u8]) -> bool {
        true
    }
    fn open_url(&mut self, url: &str) -> bool {
        self.urls.push(url.to_owned());
        true
    }
    fn open_path(&mut self, _: &Path) -> bool {
        true
    }
    fn reveal_path(&mut self, _: &Path) -> bool {
        true
    }
    fn pick_files(&mut self, token: u64, _: &str, folders: bool) {
        self.picks.push((token, folders));
    }
    fn pick_save(&mut self, token: u64, _: &str, _: &str) {
        self.picks.push((token, false));
    }
    fn announce(&mut self, text: &str, _: bool) {
        self.spoken.push(text.to_owned());
    }
    fn quit(&mut self) {
        self.quit = true;
    }
}

pub struct Stage {
    pub shell: Shell,
    pub desk: Desk,
    pub screen: platform::Offscreen,
    wakes: Receiver<()>,
    shots: Option<PathBuf>,
    size: (u32, u32),
}

pub const PATIENCE: Duration = Duration::from_secs(20);

impl Stage {
    pub fn open(russian: bool, width: u32, height: u32, scale: f32) -> Self {
        let mut shell = Shell::new(russian);
        let mut desk = Desk::default();
        let (sender, wakes) = channel();
        shell.start(Arc::new(Wake(sender)), &mut desk);
        let mut stage = Self { shell, desk, screen: screen(width, height, scale), wakes, shots: std::env::var_os("MELRO_SHOTS").map(PathBuf::from), size: (width, height) };
        stage.event(Event::Resized { width, height });
        stage.event(Event::ScaleChanged(scale));
        stage.event(Event::Focus(true));
        stage.event(Event::Visible(true));
        stage.screen.prepare(&mut stage.shell);
        stage
    }

    pub fn resize(&mut self, width: u32, height: u32, scale: f32) {
        self.screen = screen(width, height, scale);
        self.size = (width, height);
        self.event(Event::DeviceLost);
        self.event(Event::Resized { width, height });
        self.event(Event::ScaleChanged(scale));
        self.settle();
    }

    pub fn event(&mut self, event: Event) {
        self.shell.event(event, &mut self.desk);
    }

    pub fn step(&mut self, wait: Duration) {
        if self.wakes.recv_timeout(wait).is_ok() {
            while self.wakes.try_recv().is_ok() {}
            self.event(Event::Wake);
        }
        self.event(Event::Timer);
        self.screen.prepare(&mut self.shell);
    }

    pub fn settle(&mut self) {
        for _ in 0..12 {
            self.step(Duration::from_millis(10));
        }
    }

    pub fn wait(&mut self, what: &str, mut ready: impl FnMut(&Tree) -> bool) -> Tree {
        let deadline = Instant::now() + PATIENCE;
        loop {
            self.step(Duration::from_millis(15));
            let tree = self.tree();
            if ready(&tree) {
                return tree;
            }
            if Instant::now() > deadline {
                self.shot("timeout");
                panic!("timed out waiting for {what}\n{}", describe(&tree));
            }
        }
    }

    pub fn wait_text(&mut self, text: &str) -> Tree {
        self.wait(text, |tree| tree.nodes.iter().any(|node| shows(node, text)))
    }

    pub fn tree(&mut self) -> Tree {
        self.shell.accessibility().unwrap_or_default()
    }

    pub fn find(&mut self, role: Role, name: &str) -> Option<Node> {
        self.tree().nodes.into_iter().find(|node| node.role == role && node.name.contains(name))
    }

    pub fn click(&mut self, role: Role, name: &str) {
        let Some(node) = self.find(role, name) else {
            self.shot("missing");
            panic!("no {role:?} named {name}\n{}", describe(&self.tree()));
        };
        self.click_at(node.bounds.x + node.bounds.w / 2.0, node.bounds.y + node.bounds.h / 2.0);
    }

    pub fn click_at(&mut self, x: f32, y: f32) {
        self.event(Event::MouseMove { x, y, mods: Mods::default() });
        self.event(Event::MouseDown { x, y, button: MouseButton::Left, clicks: 1, mods: Mods::default() });
        self.event(Event::MouseUp { x, y, button: MouseButton::Left, mods: Mods::default() });
        self.settle();
    }

    pub fn key(&mut self, key: Key, mods: Mods) {
        self.event(Event::Key { key, mods, pressed: true, repeat: false });
        self.event(Event::Key { key, mods, pressed: false, repeat: false });
        self.settle();
    }

    pub fn text(&mut self, text: &str) {
        self.event(Event::Text(text.to_owned()));
        self.settle();
    }

    pub fn paste(&mut self, content: ClipboardContent) {
        self.key(Key::Char('v'), Mods { ctrl: true, ..Mods::default() });
        let token = self.desk.clipboard_reads.pop().expect("the app asked for the clipboard");
        self.event(Event::Clipboard { token, content });
        self.settle();
    }

    pub fn pick(&mut self, paths: Vec<PathBuf>) {
        let (token, _) = self.desk.picks.pop().expect("the app opened a picker");
        self.event(Event::Picked { token, paths });
        self.settle();
    }

    pub fn shot(&mut self, name: &str) {
        let Some(folder) = self.shots.clone() else { return };
        let image = self.screen.shot(&mut self.shell).expect("the frame renders");
        #[cfg(windows)]
        let pixels = image.rgba;
        #[cfg(target_os = "linux")]
        let pixels = image.pixels;
        std::fs::create_dir_all(&folder).unwrap();
        let file = std::fs::File::create(folder.join(format!("{name}.png"))).unwrap();
        let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), image.width, image.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        encoder.write_header().unwrap().write_image_data(&pixels).unwrap();
    }

    pub fn close(mut self) {
        self.event(Event::CloseRequested);
        let deadline = Instant::now() + Duration::from_secs(5);
        while !self.desk.quit {
            assert!(Instant::now() < deadline, "the window did not close");
            self.step(Duration::from_millis(10));
        }
    }
}

fn screen(width: u32, height: u32, scale: f32) -> platform::Offscreen {
    #[cfg(windows)]
    return platform::Offscreen::new(width, height, scale, false).expect("an offscreen device");
    #[cfg(target_os = "linux")]
    return platform::Offscreen::new(width, height, scale).expect("an offscreen device");
}

pub fn shows(node: &Node, text: &str) -> bool {
    node.name.contains(text) || node.value.as_ref().is_some_and(|value| value.contains(text))
}

pub fn describe(tree: &Tree) -> String {
    tree.nodes.iter().map(|node| format!("{:?} {:?} {:?} {:?}\n", node.role, node.name, node.value.as_deref().map(|value| value.chars().take(120).collect::<String>()), node.bounds)).collect()
}

pub fn fake_providers(folder: &Path) {
    let suffix = std::env::consts::EXE_SUFFIX;
    let built = std::env::var_os("MELRO_FAKES").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_melro")).parent().unwrap().to_owned());
    std::fs::create_dir_all(folder).unwrap();
    for name in ["claude", "codex"] {
        std::fs::copy(built.join(format!("fake-{name}{suffix}")), folder.join(format!("{name}{suffix}"))).expect("build melro-lab first: cargo build -p melro-lab --bins");
    }
    let mut paths = vec![folder.to_owned()];
    paths.extend(std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()));
    // SAFETY: Tests call this before starting any thread that reads the environment.
    unsafe { std::env::set_var("PATH", std::env::join_paths(paths).unwrap()) };
}
