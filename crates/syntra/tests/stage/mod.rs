#![allow(dead_code, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

pub mod icons;
use syntra_gfx::render::Rect;
use syntra::shell::Shell;
use syntra_gfx::a11y::{Node, Role, Tree};
use syntra_gfx::input::{ClipboardContent, CursorIcon, Event, Key, Mods, MouseButton};
use syntra_gfx::shell::{Application, Placement, Waker, WindowCx};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

#[cfg(target_os = "linux")]
use syntra_linux as platform;
#[cfg(windows)]
use syntra_windows as platform;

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
    pub cannot_reopen: bool,
    pub minimized: usize,
    pub tray_failure: bool,
    pub tray: bool,
    pub captured: bool,
    pub quit: bool,
}

impl WindowCx for Desk {
    fn request_frame(&mut self) {}
    fn set_cursor(&mut self, _: CursorIcon) {}
    fn capture_pointer(&mut self, captured: bool) {
        self.captured = captured;
    }
    fn set_title(&mut self, _: &str) {}
    fn activate(&mut self) {
        self.hidden = false;
    }
    fn background_indicator(&mut self, tooltip: Option<&str>) -> bool {
        self.tray = tooltip.is_some() && !self.tray_failure;
        !self.tray_failure
    }
    fn hide(&mut self) {
        self.hidden = true;
    }
    fn can_reopen(&self) -> bool {
        !self.cannot_reopen
    }
    fn minimize(&mut self) {
        self.minimized += 1;
    }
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
    pub size: (u32, u32),
}

pub const PATIENCE: Duration = Duration::from_secs(10);

impl Stage {
    pub fn open(russian: bool, width: u32, height: u32, scale: f32) -> Self {
        Self::open_shell(Shell::new(russian), russian, width, height, scale)
    }

    pub fn open_shell(mut shell: Shell, russian: bool, width: u32, height: u32, scale: f32) -> Self {
        if russian {
            let data = PathBuf::from(std::env::var_os("SYNTRA_DATA").unwrap());
            assert!(data.parent().and_then(Path::file_name).is_some_and(|p| p.to_string_lossy().starts_with(&format!("syntra-stage-{}-", std::process::id()))));
            std::fs::create_dir_all(&data).unwrap();
            let store = syntra_store::Store::open(data.join("syntra.db")).unwrap();
            let mut settings = store.snapshot().unwrap().wait().unwrap().settings;
            settings.language = syntra_core::records::Language::System;
            store.save_settings(settings).unwrap().wait().unwrap();
        }
        let mut desk = Desk::default();
        let (sender, wakes) = channel();
        shell.start(Arc::new(Wake(sender)), &mut desk);
        let mut stage = Self { shell, desk, screen: screen(width, height, scale), wakes, shots: std::env::var_os("SYNTRA_SHOTS").map(PathBuf::from), size: (width, height) };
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

    pub fn wake_without_paint(&mut self, wait: Duration) {
        if self.wakes.recv_timeout(wait).is_ok() {
            while self.wakes.try_recv().is_ok() {}
            self.event(Event::Wake);
        }
    }

    pub fn step(&mut self, wait: Duration) {
        self.prepare(wait);
    }

    fn prepare(&mut self, wait: Duration) -> bool {
        if self.wakes.recv_timeout(wait).is_ok() {
            while self.wakes.try_recv().is_ok() {}
            self.event(Event::Wake);
        }
        self.event(Event::Timer);
        self.screen.prepare(&mut self.shell).next == Some(Duration::ZERO)
    }

    pub fn settle(&mut self) {
        self.step(Duration::ZERO);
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
                self.shot(&format!("{}-timeout", env!("CARGO_CRATE_NAME")));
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
        let node = self.node(role, name);
        self.hit(node.bounds);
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
        if mods.ctrl && matches!(key, Key::Char('d' | '\\')) || mods == Mods::CTRL_SHIFT && key == Key::Char('m') {
            let start = Instant::now();
            let mut pending = self.prepare(Duration::ZERO);
            while pending && start.elapsed() < Duration::from_millis(250) {
                pending = self.prepare(Duration::from_millis(12));
            }
        } else {
            self.settle();
        }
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
        let pixels = self.pixels();
        let (width, height) = self.size;
        std::fs::create_dir_all(&folder).unwrap();
        let file = std::fs::File::create(folder.join(format!("{name}.png"))).unwrap();
        png(file, width, height, &pixels);
    }

    pub fn pixels(&mut self) -> Vec<u8> {
        let image = self.screen.shot(&mut self.shell).expect("the frame renders");
        #[cfg(windows)]
        let pixels = image.rgba;
        #[cfg(target_os = "linux")]
        let pixels = image.pixels;
        pixels
    }

    pub fn close(mut self) {
        self.shutdown();
        assert!(self.desk.quit, "the window did not close");
    }

    fn shutdown(&mut self) {
        if self.desk.quit {
            return;
        }
        self.event(Event::CloseRequested);
        let deadline = Instant::now() + Duration::from_secs(5);
        while !self.desk.quit && Instant::now() < deadline {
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

pub fn lab_dir() -> PathBuf {
    std::env::var_os("SYNTRA_FAKES").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_syntra")).parent().unwrap().to_owned())
}
pub fn fake_providers(folder: &Path) {
    let suffix = std::env::consts::EXE_SUFFIX;
    let built = lab_dir();
    std::fs::create_dir_all(folder).unwrap();
    for name in ["claude", "codex"] {
        std::fs::copy(built.join(format!("fake-{name}{suffix}")), folder.join(format!("{name}{suffix}"))).expect("build syntra-lab first: cargo build -p syntra-lab --bins");
    }
}

pub struct Workshop(pub PathBuf);

impl Workshop {
    pub fn new() -> Self {
        let unique = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let folder = std::env::temp_dir().join(format!("syntra-stage-{}-{unique}", std::process::id()));
        std::fs::create_dir(&folder).unwrap();
        #[cfg(windows)]
        let folder = {
            let path = folder.canonicalize().unwrap().into_os_string().into_string().unwrap();
            PathBuf::from(path.strip_prefix(r"\\?\").filter(|p| p.as_bytes().get(1) == Some(&b':')).unwrap_or(&path))
        };
        let shop = Self(folder);
        let bin = shop.0.join(".local/bin");
        fake_providers(&bin);
        std::fs::write(bin.join(".syntra-lab-claude-usage"), []).unwrap();
        // SAFETY: Each integration binary runs one test and configures its environment before starting the shell.
        unsafe {
            std::env::set_var("PATH", &bin);
            std::env::set_var("SYNTRA_PATH_ONLY", "1");
            std::env::set_var("SYNTRA_ISOLATED_DISCOVERY", "1");
            std::env::set_var("HOME", &shop.0);
            #[cfg(windows)]
            for variable in ["USERPROFILE", "APPDATA", "LOCALAPPDATA"] {
                std::env::set_var(variable, &shop.0);
            }
            std::env::set_var("SYNTRA_DATA", shop.0.join("data"));
            std::env::set_var("SYNTRA_HOST", env!("CARGO_BIN_EXE_syntra"));
        }
        shop
    }

    pub fn use_provider_defaults(&self) {
        self.provider_defaults(false);
    }

    pub fn provider_defaults(&self, auto_titles: bool) {
        use syntra_core::event::ProviderKind;
        use syntra_core::records::{DefaultModel, ProviderDefaults};
        let data = self.0.join("data");
        std::fs::create_dir_all(&data).unwrap();
        let initial = !data.join("syntra.db").exists();
        let store = syntra_store::Store::open(data.join("syntra.db")).unwrap();
        let mut settings = store.snapshot().unwrap().wait().unwrap().settings;
        settings.provider_updates = Some(false);
        if initial && !auto_titles {
            settings.model_titles = false;
            settings.claude_model_titles = false;
        }
        settings.provider_defaults = ProviderKind::ALL.map(|p| (p, ProviderDefaults { model: DefaultModel::Provider, effort: None })).into();
        store.save_settings(settings).unwrap().wait().unwrap();
    }

    pub fn start(&self, russian: bool, width: u32, height: u32, scale: f32) -> Stage {
        self.use_provider_defaults();
        let mut s = Stage::open(russian, width, height, scale);
        s.wait("initial tab", |t| has(t, Role::Edit, ""));
        self.add(&mut s, "Orchard");
        s
    }

    pub fn add(&self, s: &mut Stage, name: &str) {
        let path = self.0.join(name);
        std::fs::create_dir_all(path.join("src")).unwrap();
        std::fs::write(path.join("src/main.rs"), "fn main() {}\n").unwrap();
        let label = if s.find(Role::Button, "Add project").is_some() { "Add project" } else { "Добавить проект" };
        s.click(Role::Button, label);
        s.pick(vec![path]);
        s.wait(name, |t| has(t, Role::TreeItem, name) && has(t, Role::Button, name));
    }
}

impl Drop for Workshop {
    fn drop(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(2);
        while let Err(e) = std::fs::remove_dir_all(&self.0) {
            if cfg!(windows) && e.raw_os_error() == Some(32) && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(40));
                continue;
            }
            eprintln!("cleanup {:?}: {e}", self.0);
            assert!(std::thread::panicking());
            break;
        }
    }
}

pub fn png(file: impl std::io::Write, width: u32, height: u32, pixels: &[u8]) {
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    encoder.write_header().unwrap().write_image_data(pixels).unwrap();
}

pub fn has(tree: &Tree, role: Role, name: &str) -> bool {
    tree.nodes.iter().any(|n| n.role == role && n.name.contains(name))
}

pub fn center(r: Rect) -> (f32, f32) {
    (r.x + r.w / 2., r.y + r.h / 2.)
}

pub fn nodes(t: &Tree, role: Role) -> Vec<&Node> {
    t.nodes.iter().filter(|n| n.role == role).collect()
}

impl Stage {
    pub fn node(&mut self, role: Role, name: &str) -> Node {
        self.find(role, name).unwrap_or_else(|| {
            self.shot(&format!("{}-missing", env!("CARGO_CRATE_NAME")));
            panic!("no {role:?} {name:?}\n{}", describe(&self.tree()))
        })
    }

    pub fn import_provider(&mut self, name: &str) {
        let control = self
            .tree()
            .nodes
            .into_iter()
            .find(|node| node.role == Role::Button && node.expanded.is_some() && (syntra_core::event::ProviderKind::ALL.iter().any(|p| node.name == p.display_name()) || syntra_core::event::AcpAgent::ALL.iter().any(|p| node.name == p.label())))
            .unwrap();
        self.hit(control.bounds);
        self.click(Role::MenuItem, name);
    }

    pub fn hit(&mut self, r: Rect) {
        let (x, y) = center(r);
        self.click_at(x, y);
    }

    pub fn pane(&mut self, index: usize) -> Rect {
        nodes(&self.tree(), Role::TabList)[index].bounds
    }

    pub fn in_pane(&mut self, index: usize, role: Role, name: &str) -> Node {
        let tree = self.tree();
        let strip = nodes(&tree, Role::TabList)[index].bounds;
        let pane = nodes(&tree, Role::Pane).into_iter().find(|p| p.bounds.x == strip.x && p.bounds.y == strip.y).unwrap();
        tree.nodes
            .iter()
            .find(|n| {
                let (x, y) = center(n.bounds);
                n.role == role && n.name.contains(name) && pane.bounds.contains(x, y)
            })
            .unwrap_or_else(|| panic!("no {role:?} {name:?} in pane {index}\n{}", describe(&tree)))
            .clone()
    }

    pub fn press(&mut self, p: (f32, f32), button: MouseButton) {
        let (x, y) = p;
        self.move_to(p);
        self.event(Event::MouseDown { x, y, button, clicks: 1, mods: Mods::NONE });
    }

    pub fn move_to(&mut self, (x, y): (f32, f32)) {
        self.event(Event::MouseMove { x, y, mods: Mods::NONE });
        self.settle();
    }

    pub fn release(&mut self, (x, y): (f32, f32), button: MouseButton) {
        self.event(Event::MouseUp { x, y, button, mods: Mods::NONE });
        self.settle();
    }

    pub fn drag(&mut self, from: (f32, f32), to: (f32, f32)) {
        self.press(from, MouseButton::Left);
        self.move_to(to);
        self.release(to, MouseButton::Left);
    }

    pub fn wheel(&mut self, r: Rect, dy: f32) {
        let (x, y) = center(r);
        self.event(Event::Wheel { x, y, dx: 0., dy, precise: true, mods: Mods::NONE });
        self.settle();
    }

    pub fn ctrl(&mut self, c: char) {
        self.key(Key::Char(c), Mods::CTRL)
    }

    pub fn say(&mut self, index: usize, text: &str) {
        let edit = self.in_pane(index, Role::Edit, "");
        self.hit(edit.bounds);
        self.text(text);
        self.key(Key::Enter, Mods::NONE);
    }

    pub fn select(&mut self, index: usize, provider: &str) {
        let model = self.in_pane(index, Role::Button, "Model ·");
        self.hit(model.bounds);
        self.click(Role::Button, "Choose model");
        self.click(Role::MenuItem, provider);
        self.key(Key::Escape, Mods::NONE);
        self.settle();
        self.key(Key::Escape, Mods::NONE);
        self.settle();
        self.in_pane(index, Role::Button, &format!("Model · {provider}"));
    }

    pub fn pair(&mut self) {
        self.select(0, "Claude");
        self.ctrl('\\');
        self.select(1, "Codex");
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        self.shutdown();
    }
}

pub fn count(t: &Tree, role: Role, name: &str) -> usize {
    t.nodes.iter().filter(|n| n.role == role && n.name == name).count()
}

impl Stage {
    pub fn answer(&mut self, answer: &str) {
        self.wait(answer, |t| count(t, Role::Text, answer) > 0 && !has(t, Role::Button, "Stop") && count(t, Role::Button, "Остановить") == 0);
    }

    pub fn sample(&self, pixels: &[u8], x: f32, y: f32) -> [u8; 4] {
        let start = 4 * (y as usize * self.size.0 as usize + x as usize);
        pixels[start..start + 4].try_into().unwrap()
    }

    pub fn crop(&self, pixels: &[u8], r: Rect) -> Vec<u8> {
        let mut out = Vec::new();
        for y in r.y as usize..r.bottom() as usize {
            let start = 4 * (y * self.size.0 as usize + r.x as usize);
            out.extend_from_slice(&pixels[start..start + 4 * r.w as usize]);
        }
        out
    }

    pub fn restart(self, russian: bool, scale: f32) -> Self {
        let (w, h) = self.size;
        self.close();
        Self::open(russian, w, h, scale)
    }

    pub fn open_workers(&mut self) {
        self.pair();
        self.say(1, "slow 20");
        self.wait_text("streaming");
        self.say(0, "agents 2 tasks 3");
        self.wait("agents and tasks", |t| count(t, Role::Button, "2 agents · 3 tasks") == 1 && count(t, Role::Text, "started") == 1 && count(t, Role::Button, "Stop") == 2);
        let both = self.node(Role::Button, "2 agents · 3 tasks");
        self.hit(both.bounds);
        assert_eq!(count(&self.tree(), Role::MenuItem, "Running agents · 2"), 1);
        assert_eq!(count(&self.tree(), Role::MenuItem, "Background tasks · 3"), 1);
        assert_eq!(count(&self.tree(), Role::MenuItem, "Review changes"), 2);
        assert_eq!(count(&self.tree(), Role::MenuItem, "Run background tests"), 3);
    }
}

pub fn bilingual_frames(sizes: &[(u32, u32, f32)]) {
    let shop = Workshop::new();
    let mut s = shop.start(false, 1280, 720, 1.);
    s.pair();
    s.say(0, "mixed");
    s.say(1, "plan");
    s.wait("table and plan", |t| has(t, Role::Text, "Build") && has(t, Role::Text, "Run tests") && !has(t, Role::Button, "Stop"));
    for language in ["en", "ru"] {
        if language == "ru" {
            s = s.restart(true, 1.);
            s.wait("Russian controls and history", |t| has(t, Role::Button, "Новый чат") && has(t, Role::Text, "Build") && has(t, Role::Text, "Run tests"));
        }
        for &(w, h, scale) in sizes {
            s.resize(w, h, scale);
            for (theme, dark) in [("dark", true), ("light", false)] {
                s.event(Event::ThemeChanged { dark });
                s.settle();
                let t = s.tree();
                assert_eq!(nodes(&t, Role::List).len(), 2);
                assert_eq!(count(&t, Role::Text, "Build"), 1);
                assert!(has(&t, Role::Button, if language == "ru" { "Копировать" } else { "Copy" }));
                s.shot(&format!("{language}-{theme}-{w}x{h}-{scale}"));
            }
        }
    }
    s.close();
}
