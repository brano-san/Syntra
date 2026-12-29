use super::*;
use dbus::arg::{PropMap, Variant};
use dbus::blocking::Connection;
use dbus::channel::{BusType, Channel};
use dbus::{Message, MessageType};
use std::io::{PipeReader, Read, Write};
use std::os::fd::{AsRawFd, RawFd};
use std::time::Duration;

const SERVICE: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";
const TIMEOUT: Duration = Duration::from_secs(2);

struct Shown {
    owner: String,
    id: u32,
    destination: Option<Destination>,
    token: Option<String>,
}

struct Session {
    bus: Connection,
    live: VecDeque<Shown>,
}

impl Session {
    fn new() -> Result<Self, dbus::Error> {
        Self::listen(Channel::get_private(BusType::Session)?)
    }

    fn listen(mut channel: Channel) -> Result<Self, dbus::Error> {
        channel.set_watch_enabled(true);
        let bus = Connection::from(channel);
        for member in ["ActivationToken", "ActionInvoked", "NotificationClosed"] {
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
        self.live.retain(|shown| shown.owner != owner || shown.id != id);
        if self.live.len() >= 64 {
            self.live.pop_front();
        }
        self.live.push_back(Shown { owner, id, destination: alert.destination, token: None });
        Ok(())
    }

    fn receive(&mut self, sink: &Sink) -> bool {
        let channel = self.bus.channel();
        if !channel.is_connected() || channel.read_write(Some(Duration::ZERO)).is_err() {
            return false;
        }
        while let Some(msg) = channel.pop_message() {
            if msg.msg_type() != MessageType::Signal || !msg.interface().is_some_and(|s| &*s == SERVICE) || !msg.path().is_some_and(|s| &*s == PATH) {
                continue;
            }
            let (Some(owner), Some(member), Ok(id)) = (msg.sender(), msg.member(), msg.read1::<u32>()) else { continue };
            let Some(index) = self.live.iter().position(|shown| shown.owner == *owner && shown.id == id) else { continue };
            match &*member {
                "ActivationToken" => self.live[index].token = msg.read2::<u32, String>().ok().map(|(_, token)| token).filter(|token| !token.is_empty()),
                "ActionInvoked" if matches!(msg.read2::<u32, &str>(), Ok((_, "default"))) => match self.live.remove(index) {
                    Some(Shown { destination, token: Some(token), .. }) => sink.send(Response::ActivateWith(destination, token)),
                    Some(Shown { destination, .. }) => sink.activate(destination),
                    None => {}
                },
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

struct Inbox {
    requests: Receiver<Request>,
    ready: PipeReader,
}

impl Inbox {
    fn new(source: Receiver<Request>) -> std::io::Result<Self> {
        let (ready, mut signal) = std::io::pipe()?;
        let (tx, requests) = bounded(64);
        std::thread::Builder::new().name("syntra-notification-queue".into()).spawn(move || {
            for request in source {
                if tx.send(request).is_err() || signal.write_all(&[1]).is_err() {
                    return;
                }
            }
        })?;
        Ok(Self { requests, ready })
    }

    fn wait(&mut self, bus: Option<RawFd>) -> Wait {
        let watched = |fd| libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
        let mut fds = [watched(self.ready.as_raw_fd()), watched(bus.unwrap_or(-1))];
        // SAFETY: The array outlives the call and poll skips negative descriptors.
        if unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, -1) } <= 0 || fds[0].revents == 0 {
            return Wait::Bus;
        }
        match self.ready.read(&mut [0]) {
            Ok(1) => self.requests.recv().map_or(Wait::Closed, Wait::Request),
            _ => Wait::Closed,
        }
    }
}

enum Wait {
    Request(Request),
    Bus,
    Closed,
}

pub(super) fn run(rx: Receiver<Request>, sink: Sink) {
    serve(rx, &sink, Session::new);
}

fn serve(rx: Receiver<Request>, sink: &Sink, connect: impl Fn() -> Result<Session, dbus::Error>) {
    let Ok(mut inbox) = Inbox::new(rx) else {
        sink.access(Access::Unavailable);
        return;
    };
    let mut session: Option<Session> = None;
    loop {
        if let Some(s) = &mut session {
            if !s.receive(sink) {
                session = None;
                sink.access(Access::Unavailable);
            }
        }
        let bus = session.as_ref().filter(|s| !s.live.is_empty()).map(|s| s.bus.channel().watch().fd);
        let request = match inbox.wait(bus) {
            Wait::Request(request) => request,
            Wait::Bus => continue,
            Wait::Closed => return,
        };
        if matches!(request, Request::Settings) {
            if !settings() {
                sink.access(Access::Unavailable);
            }
            continue;
        }
        if session.is_none() {
            session = connect().ok();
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
