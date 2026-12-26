#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod stage;

use syntra_gfx::a11y::Role;
use syntra_gfx::input::{Event, Key, Mods};
use syntra_gfx::shell::Application;
use syntra_core::{
    ids::{ProjectId, WorkspaceId},
    records::{Project, Workspace},
    target::{Target, TargetPath},
};
use stage::*;
use std::path::{Path, PathBuf};

const BLOCK: usize = 8;
const TOLERANCE: i32 = 20;
const DIFFERENT_PER_MILLE: usize = 1;

struct Picture {
    width: usize,
    height: usize,
    pixels: Vec<u8>,
}

impl Picture {
    fn read(path: &Path) -> Self {
        let mut reader = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(path).unwrap())).read_info().unwrap();
        let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut pixels).unwrap();
        assert_eq!((info.color_type, info.bit_depth), (png::ColorType::Rgba, png::BitDepth::Eight));
        Self { width: info.width as usize, height: info.height as usize, pixels }
    }

    fn block(&self, x: usize, y: usize) -> [i32; 3] {
        let (right, bottom) = ((x + BLOCK).min(self.width), (y + BLOCK).min(self.height));
        let mut sum = [0; 3];
        for row in y..bottom {
            for column in x..right {
                for (total, value) in sum.iter_mut().zip(&self.pixels[(row * self.width + column) * 4..]) {
                    *total += *value as i32;
                }
            }
        }
        sum.map(|v| v / ((right - x) * (bottom - y)) as i32)
    }

    fn different(&self, other: &Self) -> usize {
        assert_eq!((self.width, self.height), (other.width, other.height));
        let blocks = (0..self.height).step_by(BLOCK).flat_map(|y| (0..self.width).step_by(BLOCK).map(move |x| (x, y)));
        blocks.filter(|&(x, y)| self.block(x, y).iter().zip(other.block(x, y)).any(|(a, b)| (a - b).abs() > TOLERANCE)).count()
    }

    fn limit(&self) -> usize {
        self.width.div_ceil(BLOCK) * self.height.div_ceil(BLOCK) * DIFFERENT_PER_MILLE / 1000
    }

    fn shifted(&self, columns: usize) -> Self {
        let mut pixels = self.pixels.clone();
        for (to, from) in pixels.chunks_exact_mut(self.width * 4).zip(self.pixels.chunks_exact(self.width * 4)) {
            to[columns * 4..].copy_from_slice(&from[..from.len() - columns * 4]);
        }
        Self { pixels, ..*self }
    }
}

fn check(s: &mut Stage, name: &str, failures: &mut Vec<String>) {
    s.event(Event::MouseLeave);
    s.settle();
    let actual = Picture { width: s.size.0 as usize, height: s.size.1 as usize, pixels: s.pixels() };
    let file = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/baselines").join(std::env::consts::OS).join(format!("{name}.png"));
    let write = |path: &Path| {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        png(std::fs::File::create(path).unwrap(), actual.width as u32, actual.height as u32, &actual.pixels);
    };
    if std::env::var_os("SYNTRA_BASELINES").is_some_and(|v| v == "write") {
        write(&file);
    }
    let expected = Picture::read(&file);
    assert!(expected.different(&expected.shifted(4)) > expected.limit(), "{name}: the comparison misses a shift by four pixels");
    let different = expected.different(&actual);
    if different > expected.limit() {
        let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}.png"));
        write(&path);
        failures.push(format!("{name}: {different} blocks differ, {} allowed, see {}", expected.limit(), path.display()));
    }
}

#[test]
#[ignore = "Compares with pictures recorded on one machine. Run with --ignored, set SYNTRA_BASELINES=write to record"]
fn screens_match_the_recorded_pictures() {
    let shop = Workshop::new();
    let data = shop.0.join("data");
    std::fs::create_dir_all(&data).unwrap();
    let root = TargetPath { target: Target::Local, path: shop.0.join("Orchard").to_str().unwrap().into() };
    let project = Project { id: ProjectId(1), name: "Orchard".into(), workspaces: vec![Workspace { id: WorkspaceId(2), root }], collapsed: false, archived: false, order: 1, icon_revision: 0, has_icon: false };
    let store = syntra_store::Store::open(data.join("syntra.db")).unwrap();
    store.create_project(project).unwrap().wait().unwrap();
    drop(store);
    let mut failures = Vec::new();
    let mut s = shop.start(false, 1280, 720, 1.);
    s.event(Event::ReducedMotion(true));
    s.wait("initial limits", |t| t.nodes.iter().any(|n| n.name == "Usage limits" && n.value.as_deref().is_some_and(|v| v.matches("used 11%").count() == 2)));
    check(&mut s, "new-chat", &mut failures);
    assert!(!s.shell.prefers_hardware());
    s.say(0, "mixed");
    s.wait("answer", |t| nodes(t, Role::Button).iter().any(|n| n.name == "Copy") && count(t, Role::Button, "Stop") == 0);
    check(&mut s, "one-chat", &mut failures);
    assert!(s.shell.prefers_hardware());
    s.key(Key::F(1), Mods::NONE);
    s.wait_text("Ctrl+Shift+PgUp");
    check(&mut s, "keys", &mut failures);
    s.key(Key::Escape, Mods::NONE);
    s.resize(1920, 1080, 1.);
    s.ctrl('b');
    for _ in 0..3 {
        s.ctrl('\\');
    }
    s.select(1, "Codex");
    s.say(1, "mixed");
    s.say(2, "question");
    s.wait("answers", |t| nodes(t, Role::Button).iter().filter(|n| n.name == "Copy").count() >= 2 && count(t, Role::Button, "Stop") == 1 && has(t, Role::Button, "Answer"));
    check(&mut s, "four-panes", &mut failures);
    s.event(Event::ThemeChanged { dark: false });
    s.settle();
    check(&mut s, "four-panes-light", &mut failures);
    s.resize(1920, 1080, 1.5);
    s.settle();
    check(&mut s, "four-panes-150", &mut failures);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
