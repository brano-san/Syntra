use super::*;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicU64;
use std::time::{Duration, Instant};
use crate::uri;
const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const CHOOSER_WAIT: Duration = Duration::from_secs(3600);

pub(crate) fn request_path(unique_name: &str, token: &str) -> String {
    format!("{PORTAL_PATH}/request/{}/{token}", unique_name.trim_start_matches(':').replace('.', "_"))
}

const SETTINGS: &str = "org.freedesktop.portal.Settings";
const GNOME_MOUSE: &str = "org.gnome.desktop.peripherals.mouse";
fn session() -> Option<Conn<'static>> {
    Conn::open(dbus::load()?, &dbus::session_address()?)
}
fn open_request(parent: &str, method: &str, target: V) -> bool {
    thread_local! {static CONNECTION:std::cell::RefCell<Option<Conn<'static>>>=const{std::cell::RefCell::new(None)};}
    CONNECTION.with_borrow_mut(|connection| {
        if !connection.as_ref().is_some_and(|c| c.drain(|_| {})) {
            *connection = session();
        }
        connection.as_ref().and_then(|c| c.call(PORTAL, PORTAL_PATH, "org.freedesktop.portal.OpenURI", method, &[V::S(parent.into()), target, V::Props(Vec::new())])).is_some()
    })
}
fn setting(namespace: &str, key: &str, v: i64) -> Option<Event> {
    match (namespace, key) {
        (APPEARANCE, "color-scheme") => Some(Event::ThemeChanged { dark: v == 1 }),
        (APPEARANCE, "contrast") => Some(Event::Contrast(v == 1)),
        (APPEARANCE, "reduced-motion") => Some(Event::ReducedMotion(v == 1)),
        (GNOME_INTERFACE, "enable-animations") => Some(Event::ReducedMotion(v == 0)),
        (GNOME_MOUSE, "double-click") => {
            crate::input::set_double_click_time(v);
            None
        }
        _ => None,
    }
}
pub(super) fn change(args: &[Arg]) -> Option<Event> {
    let [Arg::S(ns), Arg::S(key), value] = args else {
        return None;
    };
    setting(ns, key, int(Some(value)))
}
pub(super) fn settings(bus: &Conn, post: &dyn Fn(Event)) {
    bus.add_match("type='signal',sender='org.freedesktop.portal.Desktop',interface='org.freedesktop.portal.Settings',member='SettingChanged'");
    for (ns, key) in [(APPEARANCE, "color-scheme"), (APPEARANCE, "contrast"), (GNOME_INTERFACE, "enable-animations"), (APPEARANCE, "reduced-motion"), (GNOME_MOUSE, "double-click")] {
        if let Some(reply) = bus.call(PORTAL, PORTAL_PATH, SETTINGS, "Read", &[V::S(ns.into()), V::S(key.into())]) {
            if let Some(e) = setting(ns, key, int(reply.first())) {
                post(e);
            }
        }
    }
}

pub fn open_url(parent: &str, url: &str) -> bool {
    uri::web_url(url) && open_request(parent, "OpenURI", V::S(url.to_owned()))
}
pub fn open_path(parent: &str, path: &Path) -> bool {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;
    let Ok(file) = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY).open(path) else {
        return false;
    };
    if !file.metadata().is_ok_and(|m| m.is_file() || m.is_dir()) {
        return false;
    }
    open_request(parent, "OpenFile", V::Fd(file.as_raw_fd()))
}
pub fn reveal(path: &Path) -> bool {
    let Some(uri) = uri::file_uri(path) else {
        return false;
    };
    let name = "org.freedesktop.FileManager1";
    session().and_then(|c| c.call(name, "/org/freedesktop/FileManager1", name, "ShowItems", &[V::Strs(vec![uri]), V::S(String::new())])).is_some()
}
fn chosen(args: &[Arg]) -> Vec<PathBuf> {
    let [Arg::I(0), Arg::L(props)] = args else { return Vec::new() };
    for pair in props {
        let Arg::L(pair) = pair else { continue };
        if let [Arg::S(key), Arg::L(value)] = pair.as_slice() {
            if key == "uris" {
                if let [Arg::L(uris)] = value.as_slice() {
                    return uris.iter().filter_map(|u| uri::local_path(word(Some(u)))).collect();
                }
            }
        }
    }
    Vec::new()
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
            return Some(a);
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
    None
}
