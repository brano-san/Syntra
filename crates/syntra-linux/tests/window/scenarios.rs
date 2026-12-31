#[path = "xlib.rs"]
mod xlib;

use std::ffi::{c_int, c_uint, c_ulong, CStr};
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

const COMPOSITOR: &str = "SYNTRA_COMPOSITOR";
const SCENARIO: &str = "SYNTRA_WINDOW_SCENARIO";
const HIDDEN_ON_WAYLAND: &str = "minimize_hides_the_window_without_frame_callbacks";
const INHERITED_SOCKET: &str = "broken_inherited_socket_falls_back_to_x11";
const FROZEN_COMPOSITOR: &str = "frames_stopped_later_hide_the_window";
const WITHDRAWN_ON_WAYLAND: &str = "a_hidden_wayland_window_leaves_the_screen_for_good";
const CONTINUOUS_DRAWING: &str = "continuous_drawing_stays_visible";
const SCENARIOS: &[(&str, fn())] = &[
    ("refused_minimize_keeps_drawing", refused_minimize_keeps_drawing),
    ("minimize_reports_each_visibility_change_once", minimize_reports_each_visibility_change_once),
    ("broken_wayland_falls_back_to_x11", broken_wayland_falls_back_to_x11),
    ("missing_portal_reports_the_chooser_and_opens_links_directly", missing_portal_reports_the_chooser_and_opens_links_directly),
    ("clipboard_is_saved_by_the_manager_before_exit", clipboard_is_saved_by_the_manager_before_exit),
    ("clipboard_is_saved_through_multiple", clipboard_is_saved_through_multiple),
    ("large_image_is_saved_before_exit", large_image_is_saved_before_exit),
    ("a_copy_made_right_before_exit_is_saved", a_copy_made_right_before_exit_is_saved),
    ("exit_leaves_the_clipboard_of_another_program", exit_leaves_the_clipboard_of_another_program),
    ("a_vanished_requestor_does_not_spoil_the_exit", a_vanished_requestor_does_not_spoil_the_exit),
    ("another_program_can_copy_during_the_exit", another_program_can_copy_during_the_exit),
    ("exit_is_immediate_without_a_clipboard_manager", exit_is_immediate_without_a_clipboard_manager),
    ("sigterm_ends_the_session", sigterm_ends_the_session),
    ("sigterm_survives_a_full_queue", sigterm_survives_a_full_queue),
    ("failed_opener_is_reported", failed_opener_is_reported),
    (INHERITED_SOCKET, broken_wayland_falls_back_to_x11),
    (WITHDRAWN_ON_WAYLAND, a_hidden_wayland_window_leaves_the_screen_for_good),
    (CONTINUOUS_DRAWING, continuous_drawing_stays_visible),
    (FROZEN_COMPOSITOR, frames_stopped_later_hide_the_window),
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

fn own_folder() -> PathBuf {
    (0..1000).map(|attempt| std::env::temp_dir().join(format!("sw-{}-{attempt}", std::process::id()))).find(|path| std::fs::create_dir(path).is_ok()).expect("a new temporary folder")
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
        let tools = own_folder();
        let mut child = Command::new(std::env::current_exe().unwrap());
        for variable in ["DBUS_SESSION_BUS_ADDRESS", "DBUS_STARTER_ADDRESS", "XDG_RUNTIME_DIR", "WAYLAND_DISPLAY", "WAYLAND_SOCKET"] {
            child.env_remove(variable);
        }
        child.env("DISPLAY", display);
        if name.contains("wayland") {
            child.env("WAYLAND_DISPLAY", "syntra-missing").env("XDG_RUNTIME_DIR", &tools);
        }
        let mut weston = None;
        if *name == INHERITED_SOCKET {
            let (inherited, _) = std::os::unix::net::UnixStream::pair().unwrap();
            child.env_remove("WAYLAND_DISPLAY").env("WAYLAND_SOCKET", "0").stdin(Stdio::from(std::os::fd::OwnedFd::from(inherited)));
        }
        if [HIDDEN_ON_WAYLAND, WITHDRAWN_ON_WAYLAND, CONTINUOUS_DRAWING, FROZEN_COMPOSITOR].contains(name) {
            weston = compositor(&tools);
            if weston.is_none() {
                println!("window scenario {name} skipped: weston is not installed");
                continue;
            }
            child.env(COMPOSITOR, weston.as_ref().unwrap().0.id().to_string());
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
    pace: Duration,
    report: Sender<(Vec<Instant>, Vec<Event>)>,
}

impl Probe {
    fn run(steps: Vec<(u64, Step)>) -> (Vec<Instant>, Vec<Event>) {
        Self::run_at(Duration::from_millis(50), steps)
    }

    fn run_at(pace: Duration, steps: Vec<(u64, Step)>) -> (Vec<Instant>, Vec<Event>) {
        let (report, result) = channel();
        let steps = steps.into_iter().map(|(at, step)| (Duration::from_millis(at), step)).collect();
        let options = WindowOptions { title: "Probe".into(), width: 320., height: 240., min_width: 100., min_height: 100., placement: None, visible: true };
        syntra_linux::run(Self { began: Instant::now(), frames: Vec::new(), events: Vec::new(), steps, pace, report }, options).unwrap();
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
        FrameOutcome { next: Some(self.pace), ime: None }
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

#[derive(Clone, Copy, PartialEq)]
enum Fetch {
    Single,
    Multiple,
}

fn keep_clipboard(target: &'static CStr, fetch: Fetch) -> std::sync::mpsc::Receiver<Vec<u8>> {
    let client = Client::connect();
    let (manager, clipboard, target) = (client.atom(c"CLIPBOARD_MANAGER"), client.atom(c"CLIPBOARD"), client.atom(target));
    let (store, pairs, incremental) = (client.atom(c"PROBE_STORE"), client.atom(c"PROBE_PAIRS"), client.atom(c"INCR"));
    let window = client.window();
    // SAFETY: The display is open and the window belongs to this client.
    unsafe {
        (client.x.own)(client.display, manager, window, 0);
        (client.x.flush)(client.display);
    }
    let (sender, saved) = channel();
    let client = Managed(client);
    std::thread::spawn(move || {
        let Managed(client) = { client };
        let (mut request, mut stored, mut parts) = (None, Vec::new(), false);
        loop {
            let (kind, event) = client.next();
            // SAFETY: Windows and atoms come from the server, output slots are valid and the reply has the XEvent layout.
            unsafe {
                let ready = match kind {
                    SELECTION_REQUEST if event[7] as c_ulong == client.atom(c"SAVE_TARGETS") => {
                        request = Some(event);
                        if fetch == Fetch::Multiple {
                            (client.x.change)(client.display, window, pairs, client.atom(c"ATOM_PAIR"), 32, 0, [target, store].as_ptr().cast(), 2);
                            (client.x.convert)(client.display, clipboard, client.atom(c"MULTIPLE"), pairs, window, 0);
                        } else {
                            (client.x.convert)(client.display, clipboard, target, store, window, 0);
                        }
                        false
                    }
                    SELECTION_NOTIFY => event[7] != 0,
                    PROPERTY_NOTIFY => parts && event[5] as c_ulong == store && event[7] as c_int == 0,
                    _ => false,
                };
                if ready {
                    if kind == SELECTION_NOTIFY && fetch == Fetch::Multiple {
                        assert!(client.claim(window, 0));
                    }
                    let (mut kind, mut format, mut count, mut left, mut data) = (0, 0, 0, 0, std::ptr::null_mut());
                    (client.x.read)(client.display, window, store, 0, 1 << 24, 1, 0, &mut kind, &mut format, &mut count, &mut left, &mut data);
                    if kind == incremental {
                        parts = true;
                    } else {
                        if count != 0 {
                            stored.extend_from_slice(std::slice::from_raw_parts(data, count as usize));
                        }
                        if count == 0 || !parts {
                            sender.send(std::mem::take(&mut stored)).unwrap();
                            let asked = request.take().unwrap();
                            let mut reply = [0; 24];
                            reply[0] = c_int::from(SELECTION_NOTIFY).into();
                            reply[4..9].copy_from_slice(&asked[5..10]);
                            (client.x.send)(client.display, asked[5] as c_ulong, 0, 0, &mut reply);
                        }
                    }
                }
                (client.x.flush)(client.display);
            }
        }
    });
    saved
}

fn quit_after(copy: impl FnOnce(&mut dyn WindowCx) + 'static) -> Duration {
    quit_after_with(copy, || {})
}

fn quit_after_with(copy: impl FnOnce(&mut dyn WindowCx) + 'static, before: impl FnOnce() + 'static) -> Duration {
    let (sender, leaving) = channel();
    Probe::run(vec![
        (300, Box::new(move |_, cx| copy(cx))),
        (
            600,
            Box::new(move |_, cx| {
                cx.hide();
                before();
                sender.send(Instant::now()).unwrap();
                cx.quit();
            }),
        ),
    ]);
    leaving.recv().unwrap().elapsed()
}

fn copy_and_quit() -> Duration {
    quit_after(|cx| assert!(cx.set_clipboard_text("Привет")))
}

fn clipboard_is_saved_by_the_manager_before_exit() {
    let saved = keep_clipboard(c"UTF8_STRING", Fetch::Single);
    let took = copy_and_quit();
    assert_eq!(saved.try_recv().unwrap(), "Привет".as_bytes());
    assert!(took < Duration::from_millis(900), "{took:?}");
}

fn clipboard_is_saved_through_multiple() {
    let saved = keep_clipboard(c"UTF8_STRING", Fetch::Multiple);
    let took = copy_and_quit();
    assert_eq!(saved.try_recv().unwrap(), "Привет".as_bytes());
    assert!(took < Duration::from_millis(900), "{took:?}");
}

fn large_image_is_saved_before_exit() {
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    png.extend([800u32.to_be_bytes(), 800u32.to_be_bytes()].concat());
    png.extend((0..8u32 << 18).flat_map(u32::to_ne_bytes));
    let saved = keep_clipboard(c"image/png", Fetch::Multiple);
    let copied = png.clone();
    let took = quit_after(move |cx| assert!(cx.set_clipboard_png(&copied)));
    assert!(saved.try_recv().unwrap() == png);
    assert!(took < Duration::from_millis(900), "{took:?}");
}

fn a_copy_made_right_before_exit_is_saved() {
    let saved = keep_clipboard(c"UTF8_STRING", Fetch::Multiple);
    Probe::run(vec![(
        400,
        Box::new(|_, cx| {
            assert!(cx.set_clipboard_text("Привет"));
            cx.quit();
        }),
    )]);
    assert_eq!(saved.try_recv().unwrap(), "Привет".as_bytes());
}

fn exit_leaves_the_clipboard_of_another_program() {
    let saved = keep_clipboard(c"UTF8_STRING", Fetch::Single);
    let (copying, other) = (Client::connect(), Client::connect());
    let window = copying.window();
    let quitting = quit_after_with(|cx| assert!(cx.set_clipboard_text("old")), move || assert!(copying.claim(window, 0)));
    // SAFETY: The display stays open until the end of the scenario.
    let owner = unsafe { (other.x.owner)(other.display, other.atom(c"CLIPBOARD")) };
    assert_eq!(owner, window, "{quitting:?}");
    assert!(saved.try_recv().is_err());
}

fn a_vanished_requestor_does_not_spoil_the_exit() {
    let client = Client::connect();
    let (window, manager) = (client.window(), client.atom(c"CLIPBOARD_MANAGER"));
    // SAFETY: The display is open and the window belongs to this client.
    unsafe {
        (client.x.own)(client.display, manager, window, 0);
        (client.x.flush)(client.display);
    }
    let client = Managed(client);
    std::thread::spawn(move || {
        let Managed(client) = { client };
        while client.next().0 != SELECTION_REQUEST {}
        let requestor = client.window();
        // SAFETY: The display is open and the requestor belongs to this client.
        unsafe {
            (client.x.convert)(client.display, client.atom(c"CLIPBOARD"), client.atom(c"UTF8_STRING"), client.atom(c"PROBE_STORE"), requestor, 0);
            (client.x.destroy)(client.display, requestor);
            (client.x.flush)(client.display);
        }
        std::thread::sleep(Duration::from_secs(5));
    });
    copy_and_quit();
}

fn another_program_can_copy_during_the_exit() {
    let (sender, copied) = channel();
    let (answer, kept) = channel();
    let client = Client::connect();
    let window = client.window();
    // SAFETY: The display is open and the window belongs to this client.
    unsafe {
        (client.x.own)(client.display, client.atom(c"CLIPBOARD_MANAGER"), window, 0);
        (client.x.flush)(client.display);
    }
    let client = Managed(client);
    std::thread::spawn(move || {
        let Managed(client) = { client };
        while client.next().0 != SELECTION_REQUEST {}
        answer.send(client.claim(window, copied.recv().unwrap())).unwrap();
        std::mem::forget(client);
        std::thread::sleep(Duration::from_secs(5));
    });
    let clock = Client::connect();
    Probe::run(vec![(300, Box::new(|_, cx| assert!(cx.set_clipboard_text("old")))), (450, Box::new(move |_, _| sender.send(clock.time(clock.window())).unwrap())), (600, Box::new(|_, cx| cx.quit()))]);
    assert!(kept.recv_timeout(Duration::from_secs(2)).unwrap());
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

fn sigterm_survives_a_full_queue() {
    let (_, events) = Probe::run(vec![
        (
            400,
            Box::new(|_, cx| {
                for token in 0..200 {
                    cx.pick_files(token, "Folder", true);
                }
                // SAFETY: The signal goes to this process only.
                unsafe { libc::kill(libc::getpid(), libc::SIGTERM) };
                std::thread::sleep(Duration::from_millis(1500));
            }),
        ),
        (3000, Box::new(|_, cx| cx.quit())),
    ]);
    assert!(events.contains(&Event::SessionEnding));
}

fn opener(script: &str) {
    use std::os::unix::fs::PermissionsExt;
    let tools = PathBuf::from(std::env::var_os("SYNTRA_TOOLS").unwrap());
    let path = tools.join("xdg-open");
    std::fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    // SAFETY: No other thread reads the environment in this scenario.
    unsafe { std::env::set_var("PATH", format!("{}:/usr/bin:/bin", tools.display())) };
}

fn failed_opener_is_reported() {
    let (sender, failures) = channel();
    let late = move || sender.send(()).unwrap();
    opener("sleep 0.2; exit 3");
    assert!(!syntra_linux::open_url("https://example.com/", late.clone()));
    opener("exit 0");
    assert!(syntra_linux::open_url("https://example.com/", late.clone()));
    assert!(failures.try_recv().is_err());
    opener("sleep 4; exit 3");
    let began = Instant::now();
    assert!(syntra_linux::open_url("https://example.com/", late.clone()));
    assert!(began.elapsed() < Duration::from_millis(3900));
    assert!(failures.recv_timeout(Duration::from_secs(3)).is_ok());
}

fn frames_stopped_later_hide_the_window() {
    let compositor: libc::pid_t = std::env::var(COMPOSITOR).unwrap().parse().unwrap();
    // SAFETY: The signal goes to the compositor started for this scenario.
    let signal = move |signal| unsafe { assert_eq!(libc::kill(compositor, signal), 0) };
    let (_, events) = Probe::run(vec![(2500, Box::new(move |_, _| signal(libc::SIGSTOP))), (4500, Box::new(move |_, _| signal(libc::SIGCONT))), (6000, Box::new(|_, cx| cx.quit()))]);
    assert_eq!(visibility(&events), [true, false, true], "{events:?}");
}

fn a_hidden_wayland_window_leaves_the_screen_for_good() {
    let (sender, hidden) = channel();
    let (frames, events) = Probe::run(vec![
        (
            1500,
            Box::new(move |_, cx| {
                assert!(!cx.can_reopen());
                cx.hide();
                sender.send(Instant::now()).unwrap();
            }),
        ),
        (
            2500,
            Box::new(|_, cx| {
                cx.activate();
                cx.request_frame();
            }),
        ),
        (3500, Box::new(|_, cx| cx.quit())),
    ]);
    let at = hidden.recv().unwrap();
    assert!(frames.iter().filter(|frame| **frame < at).count() >= 10);
    assert!(!frames.iter().any(|frame| *frame > at), "frames after leaving the screen");
    assert_eq!(visibility(&events), [true, false], "{events:?}");
}

fn continuous_drawing_stays_visible() {
    let (frames, events) = Probe::run_at(Duration::ZERO, vec![(5000, Box::new(|_, cx| cx.quit()))]);
    assert!(frames.len() > 100, "{} frames", frames.len());
    assert_eq!(visibility(&events), [true], "{events:?}");
}
