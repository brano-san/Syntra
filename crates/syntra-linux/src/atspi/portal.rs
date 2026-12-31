use super::*;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicU64;
use std::time::{Duration, Instant};
use crate::uri;
const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const CHOOSER_WAIT: Duration = Duration::from_secs(3600);
const CANCELLED: i64 = 1;
const LATE_ERRORS: Duration = Duration::from_secs(30);

pub(crate) fn request_path(unique_name: &str, token: &str) -> String {
    format!("{PORTAL_PATH}/request/{}/{token}", unique_name.trim_start_matches(':').replace('.', "_"))
}

const SETTINGS: &str = "org.freedesktop.portal.Settings";
const GNOME_MOUSE: &str = "org.gnome.desktop.peripherals.mouse";
fn session() -> Option<Conn<'static>> {
    Conn::open(dbus::load()?, &dbus::session_address()?)
}
fn open_request(parent: &str, method: &str, target: V) -> Result<(), Refusal> {
    thread_local! {static CONNECTION:std::cell::RefCell<Option<Conn<'static>>>=const{std::cell::RefCell::new(None)};}
    CONNECTION.with_borrow_mut(|connection| {
        if !connection.as_ref().is_some_and(|c| c.drain(|_| {})) {
            *connection = session();
        }
        let connection = connection.as_ref().ok_or(Refusal::Missing)?;
        connection.request(PORTAL, PORTAL_PATH, "org.freedesktop.portal.OpenURI", method, &[V::S(parent.into()), target, V::Props(Vec::new())]).map(|_| ())
    })
}
fn open_directly(target: &str, patience: Duration, late: impl FnOnce() + Send + 'static) -> bool {
    use std::process::{Command, Stdio};
    let Ok(mut child) = Command::new("xdg-open").arg(target).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() else { return false };
    let began = Instant::now();
    let (sender, finished) = crossbeam_channel::bounded(0);
    let _ = std::thread::Builder::new().name("syntra-open".into()).spawn(move || {
        let opened = child.wait().is_ok_and(|status| status.success());
        if sender.send(opened).is_err() && !opened && began.elapsed() < LATE_ERRORS {
            late();
        }
    });
    finished.recv_timeout(patience).unwrap_or(true)
}

#[derive(Default)]
pub(super) struct Motion {
    animations_off: bool,
    reduced: bool,
}

impl Motion {
    fn event(&self) -> Event {
        Event::ReducedMotion(self.animations_off || self.reduced)
    }
}

fn setting(motion: &mut Motion, namespace: &str, key: &str, v: i64) -> Option<Event> {
    match (namespace, key) {
        (APPEARANCE, "color-scheme") => Some(Event::ThemeChanged { dark: v == 1 }),
        (APPEARANCE, "contrast") => Some(Event::Contrast(v == 1)),
        (APPEARANCE, "reduced-motion") => {
            motion.reduced = v == 1;
            Some(motion.event())
        }
        (GNOME_INTERFACE, "enable-animations") => {
            motion.animations_off = v == 0;
            Some(motion.event())
        }
        (GNOME_MOUSE, "double-click") => {
            crate::input::set_double_click_time(v);
            None
        }
        _ => None,
    }
}
pub(super) fn change(motion: &mut Motion, args: &[Arg]) -> Option<Event> {
    let [Arg::S(ns), Arg::S(key), value] = args else {
        return None;
    };
    setting(motion, ns, key, int(Some(value)))
}
pub(super) fn settings(bus: &Conn, motion: &mut Motion, post: &dyn Fn(Event)) {
    bus.add_match("type='signal',sender='org.freedesktop.portal.Desktop',interface='org.freedesktop.portal.Settings',member='SettingChanged'");
    for (ns, key) in [(APPEARANCE, "color-scheme"), (APPEARANCE, "contrast"), (GNOME_INTERFACE, "enable-animations"), (APPEARANCE, "reduced-motion"), (GNOME_MOUSE, "double-click")] {
        if let Some(reply) = bus.call(PORTAL, PORTAL_PATH, SETTINGS, "Read", &[V::S(ns.into()), V::S(key.into())]) {
            if let Some(e) = setting(motion, ns, key, int(reply.first())) {
                post(e);
            }
        }
    }
}

pub fn open_url(parent: &str, url: &str, patience: Duration, late: impl FnOnce() + Send + 'static) -> bool {
    uri::web_url(url)
        && match open_request(parent, "OpenURI", V::S(url.to_owned())) {
            Ok(()) => true,
            Err(Refusal::Missing) => open_directly(url, patience, late),
            Err(Refusal::Failed) => false,
        }
}
pub fn open_path(parent: &str, path: &Path, patience: Duration, late: impl FnOnce() + Send + 'static) -> bool {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;
    let Ok(file) = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY).open(path) else {
        return false;
    };
    if !file.metadata().is_ok_and(|m| m.is_file() || m.is_dir()) {
        return false;
    }
    match open_request(parent, "OpenFile", V::Fd(file.as_raw_fd())) {
        Ok(()) => true,
        Err(Refusal::Missing) => uri::file_uri(path).is_some_and(|uri| open_directly(&uri, patience, late)),
        Err(Refusal::Failed) => false,
    }
}
pub fn reveal(path: &Path, patience: Duration, late: impl FnOnce() + Send + 'static) -> bool {
    let Some(uri) = uri::file_uri(path) else {
        return false;
    };
    let name = "org.freedesktop.FileManager1";
    match session().ok_or(Refusal::Missing).and_then(|c| c.request(name, "/org/freedesktop/FileManager1", name, "ShowItems", &[V::Strs(vec![uri]), V::S(String::new())])) {
        Ok(_) => true,
        Err(Refusal::Missing) => path.exists() && path.parent().and_then(uri::file_uri).is_some_and(|folder| open_directly(&folder, patience, late)),
        Err(Refusal::Failed) => false,
    }
}
pub fn notify(title: &str, body: &str) -> bool {
    let name = "org.freedesktop.Notifications";
    let body = body.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let values = [V::S("Syntra".into()), V::U(0), V::S("syntra".into()), V::S(title.into()), V::S(body), V::Strs(Vec::new()), V::Props(Vec::new()), V::I(-1)];
    session().is_some_and(|c| c.request(name, "/org/freedesktop/Notifications", name, "Notify", &values).is_ok())
}
pub(super) fn chosen(args: &[Arg]) -> Option<Vec<PathBuf>> {
    let props = match args {
        [Arg::I(0), Arg::L(props)] => props,
        [Arg::I(CANCELLED), ..] => return Some(Vec::new()),
        _ => return None,
    };
    for pair in props {
        let Arg::L(pair) = pair else { continue };
        if let [Arg::S(key), Arg::L(value)] = pair.as_slice() {
            if key == "uris" {
                if let [Arg::L(uris)] = value.as_slice() {
                    let paths: Vec<_> = uris.iter().filter_map(|u| uri::local_path(word(Some(u)))).collect();
                    return (!paths.is_empty()).then_some(paths);
                }
            }
        }
    }
    None
}
pub fn pick(parent: &str, title: &str, folders: bool, name: Option<&str>, extensions: &[&str]) -> Option<Vec<PathBuf>> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let address = dbus::session_address()?;
    let api = dbus::load()?;
    let conn = Conn::open(api, &address)?;
    let token = format!("syntra{}_{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
    let expected = request_path(&conn.me, &token);
    conn.add_match(&format!("type='signal',sender='org.freedesktop.portal.Desktop',interface='org.freedesktop.portal.Request',member='Response',path='{expected}'"));

    let mut options = vec![("handle_token".to_owned(), V::S(token)), ("modal".to_owned(), V::B(true))];
    let method = if let Some(name) = name {
        options.push(("current_name".into(), V::S(name.into())));
        "SaveFile"
    } else {
        options.push(("multiple".into(), V::B(extensions.is_empty())));
        options.push(("directory".into(), V::B(folders)));
        if !extensions.is_empty() {
            let patterns = extensions
                .iter()
                .map(|ext| {
                    let mut pattern = String::from("*.");
                    for ch in ext.chars() {
                        pattern.extend(['[', ch.to_ascii_lowercase(), ch.to_ascii_uppercase(), ']']);
                    }
                    pattern
                })
                .collect();
            options.push(("filters".into(), V::FileFilter(title.into(), patterns)));
        }
        "OpenFile"
    };
    let reply = conn.call(PORTAL, PORTAL_PATH, "org.freedesktop.portal.FileChooser", method, &[V::S(parent.into()), V::S(title.into()), V::Props(options)])?;
    let handle = match reply.first() {
        Some(Arg::S(h)) => h.clone(),
        _ => expected,
    };
    let until = Instant::now() + CHOOSER_WAIT;
    while Instant::now() < until {
        let mut answer = None;
        // SAFETY: The private connection and its D-Bus objects remain live for these calls.
        let alive = conn.drain(|msg| unsafe {
            if (api.msg_type)(msg) == TYPE_SIGNAL && text((api.member)(msg)) == "Response" && text((api.path)(msg)) == handle {
                answer = Some(chosen(&args(api, msg)));
            }
        });
        if let Some(a) = answer {
            return a;
        }
        if !alive {
            return None;
        }
        if !conn.pending() {
            let mut fd = watch(conn.fd());
            // SAFETY: The poll count matches the initialized descriptor slice.
            unsafe { libc::poll(&mut fd, 1, until.saturating_duration_since(Instant::now()).as_millis() as i32) };
        }
    }
    conn.call(PORTAL, &handle, "org.freedesktop.portal.Request", "Close", &[]);
    None
}
