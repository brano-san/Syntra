#![allow(clippy::unwrap_used)]
use crossbeam_channel::{Sender, bounded};
use syntra::runtime::{Runtime, Cancellation, ports::*};
use syntra_core::command::SessionSpec;
use syntra_core::event::{ImageSource, Scope};
use syntra_core::ids::{ConnectionId, SessionId};
use syntra_core::quota::QuotaScope;
use syntra_core::target::{Target, TargetPath};
use syntra_core::transcript::Block;
use syntra_host::proto::{Request, Reply, FileStat, ImageStamp, Payload};
use syntra_providers::Adapter;
use syntra_ui::effect::{Effect, Update, DecodedImage, OpenAction, ResolvedLink};
use std::ops::Range;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use std::time::Duration;

struct Sink(Sender<Update>);

impl UiSink for Sink {
    fn push(&mut self, update: Update) {
        self.0.send(update).unwrap();
    }
    fn wake(&self) {}
}

struct Store(Sender<Ack>);

impl StorePort for Store {
    fn send(&mut self, ticket: u64, _: Write) -> Result<()> {
        self.0.send(Ack { ticket, result: Ok(Vec::new()) }).map_err(|_| Error::Closed)
    }
}

#[derive(Default)]
struct Files {
    opened: AtomicUsize,
    stats: AtomicUsize,
    images: AtomicUsize,
}

impl HostPort for Files {
    fn send(&mut self, _: HostCommand) -> Result<()> {
        Err(Error::Unsupported)
    }
}

impl AdapterFactory for Files {
    fn create(&self, _: ConnectionId, _: &QuotaScope, _: Option<(SessionId, SessionSpec)>) -> Result<Box<dyn Adapter>> {
        Err(Error::Unsupported)
    }
}

const PHOTO: &[u8] = include_bytes!("../../../assets/icon/hicolor/48x48/apps/syntra.png");
const ROOT: &str = if cfg!(windows) { "C:/project" } else { "/project" };
const ELSEWHERE: &str = if cfg!(windows) { "C:/other/a b.png" } else { "/other/a b.png" };

impl WorkPort for Files {
    fn request(&self, _: &Target, request: Request, _: &Cancellation) -> Result<Reply> {
        match request {
            Request::Stat { path, base } => {
                self.stats.fetch_add(1, Ordering::Relaxed);
                let directory = base.is_none();
                let path = if directory { path } else { ELSEWHERE.into() };
                Ok(Reply::Stat(FileStat { path, directory, size: PHOTO.len() as u64, modified_ms: 0 }))
            }
            Request::ReadImage { root, path, live: None, offset: 0, .. } if root == ELSEWHERE && path == ELSEWHERE => {
                self.images.fetch_add(1, Ordering::Relaxed);
                Ok(Reply::ImageBytes { bytes: Payload(PHOTO.to_vec()), stamp: ImageStamp { id: [1, 2], size: PHOTO.len() as u64, modified_ns: 1 } })
            }
            Request::Read { .. } | Request::ReadImage { .. } => self.forbidden(),
            _ => Err(Error::Unsupported),
        }
    }
    fn resource(&self, _: TargetPath, _: OpenAction, _: Option<u32>, _: Option<DecodedImage>, _: &Cancellation) -> Result<()> {
        self.forbidden()
    }
    fn open_url(&self, _: &str, _: &Cancellation) -> Result<()> {
        self.forbidden()
    }
    fn upload(&self, _: &TargetPath, _: &str, _: Vec<u8>, _: &Cancellation) -> Result<TargetPath> {
        self.forbidden()
    }
    fn read(&self, _: Effect, _: &Cancellation) -> Result<Update> {
        self.forbidden()
    }
    fn page(&self, _: SessionId, _: &Scope, _: Range<u32>, _: &Cancellation) -> Result<Vec<Arc<Block>>> {
        self.forbidden()
    }
    fn copy_text(&self) -> CopyText {
        |_, _, _, _, _, _, _| unreachable!()
    }
}

impl Files {
    fn forbidden<T>(&self) -> Result<T> {
        self.opened.fetch_add(1, Ordering::Relaxed);
        Err(Error::Unsupported)
    }
}

#[test]
fn local_image_previews_use_the_image_reader_without_opening_external_apps() {
    let (tx, rx) = bounded(64);
    let work = Arc::new(Files::default());
    let runtime = Runtime::spawn(Startup::default(), |input| Ports { ui: Box::new(Sink(tx)), host: Box::<Files>::default(), adapters: Box::<Files>::default(), work: work.clone(), store: Box::new(Store(input.store)) }).unwrap();
    let next = || rx.recv_timeout(Duration::from_secs(2)).unwrap();
    assert!(matches!(next(), Update::Loaded(_)));
    let mut invalid = vec![r"\\server\dir\x", r"\\?\C:\file", r"/\server/dir", "a.txt:stream", "a\0b"];
    if cfg!(windows) {
        invalid.extend(["CON", "dir/LPT1.png", "NUL.txt", "aux.dat"]);
    }
    let resolve = |link: &str| {
        runtime.effect(Effect::ResolveLink { request: 1, target: Target::Local, base: ROOT.into(), link: link.into() }).unwrap();
        next()
    };
    for path in &invalid {
        assert!(matches!(resolve(path), Update::Link { link: ResolvedLink::Blocked { .. }, .. }));
    }
    assert_eq!(work.stats.load(Ordering::Relaxed), 0);
    let uri = if cfg!(windows) { "file:///C:/other/a%20b.png" } else { "file:///other/a%20b.png" };
    assert!(matches!(resolve(uri), Update::Link { link: ResolvedLink::File { outside: true, .. }, .. }));
    for path in [uri, ELSEWHERE, "../other/a b.png"] {
        runtime.effect(Effect::DecodeImage { key: 42, target: Target::Local, base: ROOT.into(), source: ImageSource::Path(path.into()), max_side: 640 }).unwrap();
        assert!(matches!(next(), Update::FileImage { key: 42, file, image } if file.target == Target::Local && file.path == path && image.original == (48, 48)));
    }
    let long = "x".repeat(8192);
    for path in invalid.into_iter().chain(["folder/../alias.png", "a\n.png", "a\u{202e}.png", &long]) {
        runtime.effect(Effect::DecodeImage { key: 1, target: Target::Local, base: ROOT.into(), source: ImageSource::Path(path.into()), max_side: 32 }).unwrap();
        assert!(matches!(next(), Update::Image { image: Err(_), .. }));
    }
    assert!(runtime.join().unwrap().store_flushed);
    assert_eq!(work.images.load(Ordering::Relaxed), 3);
    assert_eq!(work.opened.load(Ordering::Relaxed), 0);
}

#[test]
fn seeded_separator_variants_preserve_the_selected_wsl_target() {
    let target = Target::wsl("guid", "Ubuntu", "dev");
    let targets = std::slice::from_ref(&target);
    let rounds = std::env::var("SYNTRA_TEST_ROUNDS").map_or(32, |n| n.parse::<u32>().unwrap());
    let mut seed = 0xd972_a49cu32;
    for _ in 0..rounds {
        let mut mixed = |path: &str| {
            path.chars()
                .map(|ch| {
                    seed ^= seed << 13;
                    seed ^= seed >> 17;
                    seed ^= seed << 5;
                    if ch == '/' && seed & 1 == 0 {
                        '\\'
                    } else {
                        ch
                    }
                })
                .collect::<String>()
        };
        let picked = |path: &str| syntra_ui::effect::picked_path(targets, Target::Local, path);
        let source = picked(&mixed("//wsl.localhost/Ubuntu/home/dev/src/main.rs")).unwrap();
        assert_eq!(source.target, target);
        assert_eq!(source.path.as_ref(), "/home/dev/src/main.rs");
        for bad in ["//server/share/test", "//wsl$/Ubuntu/project/../outside", "//wsl.localhost/Unknown/file", "//?/C:/work/a"] {
            assert!(picked(&mixed(bad)).is_err());
        }
    }
}
