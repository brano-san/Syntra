use crossbeam_channel::{Receiver, Sender, bounded};
use std::collections::VecDeque;
use std::sync::Arc;
use syntra_gfx::shell::{Waker, WindowCx};
use syntra_ui::app::{
    App,
    notifications::{Access, Alert, Destination, Request},
};

#[cfg_attr(windows, path = "notifications/windows.rs")]
#[cfg_attr(target_os = "linux", path = "notifications/linux.rs")]
#[cfg_attr(target_os = "macos", path = "notifications/macos.rs")]
mod platform;

#[cfg(windows)]
pub use platform::identity;

pub enum Response {
    Access(Access),
    Activate(Option<Destination>),
    ActivateWith(Option<Destination>, String),
}

#[derive(Clone)]
struct Sink {
    tx: Sender<Response>,
    waker: Arc<dyn Waker>,
}

impl Sink {
    fn send(&self, message: Response) {
        if self.tx.try_send(message).is_ok() {
            self.waker.wake();
        }
    }

    fn access(&self, access: Access) {
        self.send(Response::Access(access));
    }

    fn activate(&self, dest: Option<Destination>) {
        self.send(Response::Activate(dest));
    }
}

struct Service {
    requests: Sender<Request>,
    responses: Receiver<Response>,
}

#[derive(Default)]
pub(super) struct Desktop(Option<Service>);

impl Desktop {
    pub(super) fn connected(requests: Sender<Request>, responses: Receiver<Response>) -> Self {
        Self(Some(Service { requests, responses }))
    }

    pub(super) fn post(&mut self, app: &mut App, waker: Option<&Arc<dyn Waker>>) {
        let Some(waker) = waker else { return };
        while let Some(request) = app.next_notification() {
            if self.0.is_none() {
                let (requests, rx) = bounded(64);
                let (tx, responses) = bounded(128);
                let sink = Sink { tx, waker: waker.clone() };
                if std::thread::Builder::new().name("syntra-notifications".into()).spawn(move || platform::run(rx, sink)).is_err() {
                    app.notification_access(Access::Unavailable);
                    return;
                }
                self.0 = Some(Service { requests, responses });
            }
            if let Some(service) = &self.0 {
                if service.requests.try_send(request).is_err() {
                    app.notification_access(Access::Unavailable);
                }
            }
        }
    }

    pub(super) fn receive(&self, app: &mut App, cx: &mut dyn WindowCx) {
        let Some(service) = &self.0 else { return };
        for response in service.responses.try_iter() {
            match response {
                Response::Access(access) => app.notification_access(access),
                Response::Activate(_) | Response::ActivateWith(..) if app.should_hide() => {}
                Response::Activate(dest) => {
                    cx.activate();
                    if let Some(dest) = dest {
                        app.activate_notification(dest, cx);
                    }
                }
                Response::ActivateWith(dest, token) => {
                    cx.activate_with(&token);
                    if let Some(dest) = dest {
                        app.activate_notification(dest, cx);
                    }
                }
            }
            cx.request_frame();
        }
    }
}

#[cfg(any(windows, target_os = "linux"))]
fn escape(input: &str) -> String {
    input.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace(['\u{fffe}', '\u{ffff}'], " ")
}

#[cfg(test)]
mod tests;
