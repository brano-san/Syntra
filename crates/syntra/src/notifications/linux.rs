use super::*;
use dbus::arg::{PropMap, Variant};
use dbus::blocking::Connection;
use dbus::{Message, MessageType};
use std::time::Duration;

const SERVICE: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";
const TIMEOUT: Duration = Duration::from_secs(2);

struct Session {
    bus: Connection,
    live: VecDeque<(String, u32, Option<Destination>)>,
}

impl Session {
    fn new() -> Result<Self, dbus::Error> {
        Self::listen(Connection::new_session()?)
    }

    fn listen(bus: Connection) -> Result<Self, dbus::Error> {
        for member in ["ActionInvoked", "NotificationClosed"] {
            bus.add_match_no_cb(&format!("type='signal',sender='{SERVICE}',interface='{SERVICE}',path='{PATH}',member='{member}'"))?;
        }
        Ok(Self { bus, live: VecDeque::new() })
    }

    fn access(&self) -> Result<Access, dbus::Error> {
        let proxy = self.bus.with_proxy(SERVICE, PATH, TIMEOUT);
        let _: (Vec<String>,) = proxy.method_call(SERVICE, "GetCapabilities", ())?;
        let inhibited: Result<(Variant<bool>,), _> = proxy.method_call("org.freedesktop.DBus.Properties", "Get", (SERVICE, "Inhibited"));
        Ok(if matches!(inhibited, Ok((Variant(true),))) { Access::Quiet } else { Access::Available })
    }

    fn show(&mut self, alert: Alert) -> Result<(), dbus::Error> {
        let mut hints = PropMap::new();
        hints.insert("desktop-entry".into(), Variant(Box::new("syntra".to_owned())));
        if alert.sound {
            hints.insert("sound-name".into(), Variant(Box::new("message-new-instant".to_owned())));
        } else {
            hints.insert("suppress-sound".into(), Variant(Box::new(true)));
        }
        let message = Message::new_method_call(SERVICE, PATH, SERVICE, "Notify").map_err(|_| dbus::Error::new_failed("Invalid route"))?.append3("Syntra", 0u32, "syntra").append3(alert.title, escape(&alert.body), vec!["default", "Syntra"]).append2(hints, -1i32);
        let response = self.bus.channel().send_with_reply_and_block(message, TIMEOUT)?;
        let owner = response.sender().ok_or_else(|| dbus::Error::new_failed("Unknown notification owner"))?.to_string();
        let id = response.read1::<u32>()?;
        self.live.retain(|(old, n, _)| old != &owner || id != *n);
        if self.live.len() >= 64 {
            self.live.pop_front();
        }
        self.live.push_back((owner, id, alert.destination));
        Ok(())
    }

    fn receive(&mut self, sink: &Sink) -> bool {
        let channel = self.bus.channel();
        if !channel.is_connected() || channel.read_write(Some(Duration::ZERO)).is_err() {
            return false;
        }
        for _ in 0..64 {
            let Some(msg) = channel.pop_message() else { break };
            if msg.msg_type() != MessageType::Signal || !msg.interface().is_some_and(|s| &*s == SERVICE) || !msg.path().is_some_and(|s| &*s == PATH) {
                continue;
            }
            let (Some(owner), Some(member), Ok(id)) = (msg.sender(), msg.member(), msg.read1::<u32>()) else { continue };
            let Some(index) = self.live.iter().position(|(old, n, _)| old == &*owner && id == *n) else { continue };
            match &*member {
                "ActionInvoked" if matches!(msg.read2::<u32, &str>(), Ok((_, "default"))) => {
                    if let Some((_, _, dest)) = self.live.remove(index) {
                        sink.activate(dest);
                    }
                }
                "NotificationClosed" => {
                    self.live.remove(index);
                }
                _ => {}
            }
        }
        true
    }
}

fn settings() -> bool {
    use std::process::{Command, Stdio};
    let kde = std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|s| s.contains("KDE"));
    let (binary, module) = if kde { ("systemsettings", "kcm_notifications") } else { ("gnome-control-center", "notifications") };
    let Ok(mut child) = Command::new(binary).arg(module).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() else { return false };
    std::thread::Builder::new()
        .name("syntra-notification-settings".into())
        .spawn(move || {
            let _ = child.wait();
        })
        .is_ok()
}

pub(super) fn run(rx: Receiver<Request>, sink: Sink) {
    let mut session: Option<Session> = None;
    loop {
        if let Some(s) = &mut session {
            if !s.receive(&sink) {
                session = None;
                sink.access(Access::Unavailable);
            }
        }
        let request = if session.as_ref().is_some_and(|s| !s.live.is_empty()) {
            match rx.recv_timeout(Duration::from_millis(120)) {
                Ok(request) => request,
                Err(crossbeam_channel::RecvTimeoutError::Disconnected) => return,
                Err(crossbeam_channel::RecvTimeoutError::Timeout) => continue,
            }
        } else if let Ok(request) = rx.recv() {
            request
        } else {
            return;
        };
        if matches!(request, Request::Settings) {
            if !settings() {
                sink.access(Access::Unavailable);
            }
            continue;
        }
        if session.is_none() {
            session = Session::new().ok();
        }
        let Some(s) = &mut session else {
            sink.access(Access::Unavailable);
            continue;
        };
        let mut state = s.access().unwrap_or(Access::Unavailable);
        if let Request::Show(alert) = request {
            if (state == Access::Available || (state == Access::Quiet && !alert.quiet)) && s.show(alert).is_err() {
                state = Access::Unavailable;
            }
        }
        sink.access(state);
    }
}

#[cfg(test)]
#[path = "linux/tests.rs"]
mod tests;
