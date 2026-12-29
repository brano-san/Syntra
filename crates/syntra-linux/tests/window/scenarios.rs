#[path = "xlib.rs"]
mod xlib;

use std::ffi::{c_int, c_uint, c_ulong};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};
use syntra_gfx::a11y::Tree;
use syntra_gfx::input::{Event, HitArea};
use syntra_gfx::shell::{Application, FrameInfo, FrameOutcome, Waker, WindowCx, WindowOptions};
use syntra_gfx::text::{Gfx, TextBackend};
use xlib::*;

const SCENARIO: &str = "SYNTRA_WINDOW_SCENARIO";
const HIDDEN_ON_WAYLAND: &str = "minimize_hides_the_window_without_frame_callbacks";
const SCENARIOS: &[(&str, fn())] = &[
    ("refused_minimize_keeps_drawing", refused_minimize_keeps_drawing),
    ("minimize_reports_each_visibility_change_once", minimize_reports_each_visibility_change_once),
    ("broken_wayland_falls_back_to_x11", broken_wayland_falls_back_to_x11),
    ("missing_portal_reports_the_chooser_and_opens_links_directly", missing_portal_reports_the_chooser_and_opens_links_directly),
    ("clipboard_is_saved_by_the_manager_before_exit", clipboard_is_saved_by_the_manager_before_exit),
    ("exit_is_immediate_without_a_clipboard_manager", exit_is_immediate_without_a_clipboard_manager),
    ("sigterm_ends_the_session", sigterm_ends_the_session),
    (HIDDEN_ON_WAYLAND, minimize_hides_the_window_without_frame_callbacks),
];

struct Server(Child);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn server() -> Option<(Server, String)> {
    let child = Command::new("Xvfb").args(["-displayfd", "1", "-nolisten", "tcp", "-nolisten", "unix", "-screen", "0", "800x600x24"]).stdout(Stdio::piped()).stderr(Stdio::null()).spawn();
    let mut server = Server(child.ok()?);
    let mut number = String::new();
    BufReader::new(server.0.stdout.take().unwrap()).read_line(&mut number).unwrap();
    Some((server, format!(":{}", number.trim())))
}

fn compositor(folder: &Path) -> Option<Server> {
    std::fs::set_permissions(folder, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    let child = Command::new("weston").args(["--backend=headless-backend.so", "--socket=syntra-weston", "--idle-time=0", "--no-config"]).env("XDG_RUNTIME_DIR", folder).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    let server = Server(child.ok()?);
    let until = Instant::now() + Duration::from_secs(10);
    while !folder.join("syntra-weston").exists() {
        assert!(Instant::now() < until, "weston did not start");
        std::thread::sleep(Duration::from_millis(20));
    }
    Some(server)
}

pub fn main() {
    if let Ok(name) = std::env::var(SCENARIO) {
        let (_, scenario) = SCENARIOS.iter().find(|(known, _)| *known == name).unwrap();
        return scenario();
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "--list") {
        return;
    }
    let filters: Vec<&String> = args.iter().filter(|arg| !arg.starts_with('-')).collect();
    let mut failed = Vec::new();
    for (name, _) in SCENARIOS.iter().filter(|(name, _)| filters.is_empty() || filters.iter().any(|filter| name.contains(filter.as_str()))) {
        let Some((_server, display)) = server() else {
            println!("window scenarios skipped: Xvfb is not installed");
            return;
        };
        let tools = std::env::temp_dir().join(format!("sw-{}", std::process::id()));
        std::fs::create_dir_all(&tools).unwrap();
        let mut child = Command::new(std::env::current_exe().unwrap());
        for variable in ["DBUS_SESSION_BUS_ADDRESS", "DBUS_STARTER_ADDRESS", "XDG_RUNTIME_DIR", "WAYLAND_DISPLAY", "WAYLAND_SOCKET"] {
            child.env_remove(variable);
        }
        child.env("DISPLAY", display);
        if name.contains("wayland") {
            child.env("WAYLAND_DISPLAY", "syntra-missing").env("XDG_RUNTIME_DIR", &tools);
        }
        let mut weston = None;
        if *name == HIDDEN_ON_WAYLAND {
            weston = compositor(&tools);
            if weston.is_none() {
                println!("window scenario {name} skipped: weston is not installed");
                continue;
            }
            child.env_remove("DISPLAY").env("WAYLAND_DISPLAY", "syntra-weston").env("XDG_RUNTIME_DIR", &tools);
        }
        let mut child = Server(child.env(SCENARIO, name).env("SYNTRA_TOOLS", &tools).spawn().unwrap());
        let until = Instant::now() + Duration::from_secs(40);
        let status = loop {
            match child.0.try_wait().unwrap() {
                None if Instant::now() < until => std::thread::sleep(Duration::from_millis(20)),
                status => break status,
            }
        };
        drop(weston);
        let _ = std::fs::remove_dir_all(&tools);
        let passed = status.is_some_and(|status| status.success());
        println!("window scenario {name} ... {}", if passed { "ok" } else { "FAILED" });
        if !passed {
            failed.push(*name);
        }
    }
    assert!(failed.is_empty(), "failed: {failed:?}");
}

type Step = Box<dyn FnOnce(&mut Probe, &mut dyn WindowCx)>;

struct Probe {
    began: Instant,
    frames: Vec<Instant>,
    events: Vec<Event>,
    steps: Vec<(Duration, Step)>,
    report: Sender<(Vec<Instant>, Vec<Event>)>,
}

impl Probe {
    fn run(steps: Vec<(u64, Step)>) -> (Vec<Instant>, Vec<Event>) {
        let (report, result) = channel();
        let steps = steps.into_iter().map(|(at, step)| (Duration::from_millis(at), step)).collect();
        let options = WindowOptions { title: "Probe".into(), width: 320., height: 240., min_width: 100., min_height: 100., placement: None, visible: true };
        syntra_linux::run(Self { began: Instant::now(), frames: Vec::new(), events: Vec::new(), steps, report }, options).unwrap();
        result.try_recv().unwrap()
    }
}

impl Application for Probe {
    fn start(&mut self, waker: Arc<dyn Waker>, _: &mut dyn WindowCx) {
        self.began = Instant::now();
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_millis(20));
            waker.wake();
        });
    }
    fn event(&mut self, event: Event, cx: &mut dyn WindowCx) {
        if matches!(event, Event::Wake) {
            if self.steps.first().is_some_and(|(at, _)| self.began.elapsed() >= *at) {
                let (_, step) = self.steps.remove(0);
                step(self, cx);
            }
            return;
        }
        if matches!(event, Event::SessionEnding) {
            cx.quit();
        }
        if !matches!(event, Event::Timer) {
            self.events.push(event);
        }
    }
    fn hit_area(&self, _: f32, _: f32) -> HitArea {
        HitArea::Client
    }
    fn frame<B: TextBackend>(&mut self, _: &mut Gfx<B>, _: FrameInfo) -> FrameOutcome {
        self.frames.push(Instant::now());
        FrameOutcome { next: Some(Duration::from_millis(50)), ime: None }
    }
    fn accessibility(&mut self) -> Option<Tree> {
        None
    }
    fn stop(&mut self) {
        self.report.send((std::mem::take(&mut self.frames), std::mem::take(&mut self.events))).unwrap();
    }
}

fn visibility(events: &[Event]) -> Vec<bool> {
    events.iter().filter_map(|event| if let Event::Visible(shown) = event { Some(*shown) } else { None }).collect()
}

fn refused_minimize_keeps_drawing() {
    let (sender, minimized) = channel();
    let (frames, events) = Probe::run(vec![
        (
            800,
            Box::new(move |_, cx| {
                cx.minimize();
                cx.request_frame();
                sender.send(Instant::now()).unwrap();
            }),
        ),
        (3000, Box::new(|_, cx| cx.quit())),
    ]);
    let since = minimized.recv().unwrap() + Duration::from_millis(300);
    let drawn = frames.iter().filter(|at| **at > since).count();
    assert!(drawn >= 10, "{drawn} frames after a refused request");
    assert!(!visibility(&events).contains(&false), "{events:?}");
}

fn manage_windows() {
    let client = Client::connect();
    let (state, hidden, minimize) = (client.atom(c"_NET_WM_STATE"), client.atom(c"_NET_WM_STATE_HIDDEN"), client.atom(c"WM_CHANGE_STATE"));
    // SAFETY: The display stays open for the whole process and events are read with their Xlib layouts.
    unsafe {
        (client.x.select)(client.display, (client.x.root)(client.display), ROOT_MANAGER);
        (client.x.flush)(client.display);
    }
    std::thread::spawn({
        let client = Managed(client);
        move || {
            let Managed(client) = { client };
            loop {
                let (kind, event) = client.next();
                // SAFETY: Window identifiers come from the server and the property data outlives its call.
                unsafe {
                    match kind {
                        MAP_REQUEST => {
                            (client.x.map)(client.display, event[5] as c_ulong);
                        }
                        CONFIGURE_REQUEST => {
                            (client.x.resize)(client.display, event[5] as c_ulong, 0, 0, event[7] as c_uint, (event[7] >> 32) as c_uint);
                        }
                        CLIENT_MESSAGE if event[5] as c_ulong == minimize => {
                            let window = event[4] as c_ulong;
                            (client.x.change)(client.display, window, state, 4, 32, 0, [hidden].as_ptr().cast(), 1);
                            (client.x.unmap)(client.display, window);
                            (client.x.flush)(client.display);
                            std::thread::sleep(Duration::from_millis(1500));
                            (client.x.delete)(client.display, window, state);
                            (client.x.map)(client.display, window);
                        }
                        _ => {}
                    }
                    (client.x.flush)(client.display);
                }
            }
        }
    });
}

struct Managed(Client);
// SAFETY: The connection moves to one thread and is not used elsewhere afterwards.
unsafe impl Send for Managed {}

fn minimize_reports_each_visibility_change_once() {
    manage_windows();
    let (sender, minimized) = channel();
    let (frames, events) = Probe::run(vec![
        (
            800,
            Box::new(move |_, cx| {
                cx.minimize();
                sender.send(Instant::now()).unwrap();
            }),
        ),
        (3500, Box::new(|_, cx| cx.quit())),
    ]);
    assert_eq!(visibility(&events), [true, false, true], "{events:?}");
    let at = minimized.recv().unwrap();
    assert!(!frames.iter().any(|frame| *frame > at + Duration::from_millis(500) && *frame < at + Duration::from_millis(1400)));
    assert!(frames.iter().any(|frame| *frame > at + Duration::from_millis(1700)));
}

fn minimize_hides_the_window_without_frame_callbacks() {
    let (sender, minimized) = channel();
    let (frames, events) = Probe::run(vec![
        (
            1500,
            Box::new(move |_, cx| {
                cx.minimize();
                sender.send(Instant::now()).unwrap();
            }),
        ),
        (4000, Box::new(|_, cx| cx.quit())),
    ]);
    let at = minimized.recv().unwrap();
    assert!(frames.iter().filter(|frame| **frame < at).count() >= 10);
    assert_eq!(visibility(&events), [true, false], "{events:?}");
    assert!(!frames.iter().any(|frame| *frame > at + Duration::from_millis(1500)));
}

fn broken_wayland_falls_back_to_x11() {
    let (frames, _) = Probe::run(vec![(600, Box::new(|_, cx| cx.quit()))]);
    assert!(!frames.is_empty());
}

fn missing_portal_reports_the_chooser_and_opens_links_directly() {
    use std::os::unix::fs::PermissionsExt;
    let tools = PathBuf::from(std::env::var_os("SYNTRA_TOOLS").unwrap());
    let (opened, script) = (tools.join("opened"), tools.join("xdg-open"));
    std::fs::write(&script, format!("#!/bin/sh\nprintf '%s\\n' \"$1\" >> '{}'\n", opened.display())).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
    // SAFETY: No other thread exists yet.
    unsafe { std::env::set_var("PATH", format!("{}:/usr/bin:/bin", tools.display())) };
    let file = tools.join("a b.txt");
    std::fs::write(&file, "text").unwrap();
    let paths = file.clone();
    let (_, events) = Probe::run(vec![
        (
            300,
            Box::new(move |_, cx| {
                cx.pick_files(7, "Folder", true);
                assert!(cx.open_url("https://example.com/a?b"));
                assert!(cx.open_path(&paths));
                assert!(cx.reveal_path(&paths));
                assert!(!cx.reveal_path(Path::new("/missing/file")));
            }),
        ),
        (1200, Box::new(|_, cx| cx.quit())),
    ]);
    assert!(events.contains(&Event::PickFailed { token: 7 }), "{events:?}");
    assert!(!events.iter().any(|event| matches!(event, Event::Picked { .. })));
    let mut lines: Vec<String> = std::fs::read_to_string(opened).unwrap().lines().map(str::to_owned).collect();
    lines.sort();
    let folder = format!("file://{}", tools.display());
    assert_eq!(lines, [folder.clone(), format!("{folder}/a%20b.txt"), "https://example.com/a?b".to_owned()]);
}

fn keep_clipboard() -> std::sync::mpsc::Receiver<String> {
    let client = Client::connect();
    let (manager, clipboard, text, store) = (client.atom(c"CLIPBOARD_MANAGER"), client.atom(c"CLIPBOARD"), client.atom(c"UTF8_STRING"), client.atom(c"PROBE_STORE"));
    // SAFETY: The display is open and creates a window owned by this client.
    let window = unsafe {
        let window = (client.x.window)(client.display, (client.x.root)(client.display), 0, 0, 1, 1, 0, 0, 0);
        (client.x.select)(client.display, window, PROPERTY_CHANGES);
        (client.x.own)(client.display, manager, window, 0);
        (client.x.flush)(client.display);
        window
    };
    let (sender, saved) = channel();
    let client = Managed(client);
    std::thread::spawn(move || {
        let Managed(client) = { client };
        let mut request = None;
        loop {
            let (kind, event) = client.next();
            // SAFETY: Windows and atoms come from the server, output slots are valid and the reply has the XEvent layout.
            unsafe {
                if kind == SELECTION_REQUEST {
                    assert_eq!(event[7] as c_ulong, client.atom(c"SAVE_TARGETS"));
                    request = Some(event);
                    (client.x.convert)(client.display, clipboard, text, store, window, 0);
                } else if kind == SELECTION_NOTIFY {
                    let (mut kind, mut format, mut count, mut left, mut data) = (0, 0, 0, 0, std::ptr::null_mut());
                    (client.x.read)(client.display, window, store, 0, 1024, 1, 0, &mut kind, &mut format, &mut count, &mut left, &mut data);
                    assert!(!data.is_null());
                    sender.send(String::from_utf8_lossy(std::slice::from_raw_parts(data, count as usize)).into_owned()).unwrap();
                    let asked = request.take().unwrap();
                    let mut reply = [0; 24];
                    reply[0] = c_int::from(SELECTION_NOTIFY).into();
                    reply[4..9].copy_from_slice(&asked[5..10]);
                    (client.x.send)(client.display, asked[5] as c_ulong, 0, 0, &mut reply);
                }
                (client.x.flush)(client.display);
            }
        }
    });
    saved
}

fn copy_and_quit() -> Duration {
    let (sender, leaving) = channel();
    Probe::run(vec![
        (300, Box::new(|_, cx| assert!(cx.set_clipboard_text("Привет")))),
        (
            600,
            Box::new(move |_, cx| {
                cx.hide();
                sender.send(Instant::now()).unwrap();
                cx.quit();
            }),
        ),
    ]);
    leaving.recv().unwrap().elapsed()
}

fn clipboard_is_saved_by_the_manager_before_exit() {
    let saved = keep_clipboard();
    let took = copy_and_quit();
    assert_eq!(saved.try_recv().unwrap(), "Привет");
    assert!(took < Duration::from_millis(900), "{took:?}");
}

fn exit_is_immediate_without_a_clipboard_manager() {
    let took = copy_and_quit();
    assert!(took < Duration::from_millis(500), "{took:?}");
}

fn sigterm_ends_the_session() {
    let (_, events) = Probe::run(vec![(
        400,
        Box::new(|_, _| {
            // SAFETY: The signal goes to this process only.
            unsafe { libc::kill(libc::getpid(), libc::SIGTERM) };
        }),
    )]);
    assert!(events.contains(&Event::SessionEnding));
}
