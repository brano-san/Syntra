use crate::{atspi, uri};
use super::{failed_read, valid_png, Payload, ANSWER_LIMIT, PNG, MAX_BYTES};
use syntra_gfx::input::{ClipboardContent, Event};
use std::sync::{Arc, Weak};
use std::time::Instant;
use winit::data_transfer::{TypeHint, TypedData};
use winit::error::FetchError;
use winit::event_loop::{ActiveEventLoop, AsyncRequestSerial, EventLoopProxy};

#[derive(Clone)]
struct Replies {
    proxy: EventLoopProxy,
    sender: crossbeam_channel::Sender<Event>,
}
impl Replies {
    fn task(&self, name: &str, slot: &mut Weak<()>, work: impl FnOnce() -> Event + Send + 'static) -> bool {
        if slot.strong_count() != 0 {
            return false;
        }
        let busy = Arc::new(());
        *slot = Arc::downgrade(&busy);
        let replies = self.clone();
        let launch = std::thread::Builder::new().name(name.into()).spawn(move || {
            let event = work();
            drop(busy);
            if replies.sender.send(event).is_ok() {
                replies.proxy.wake_up();
            }
        });
        launch.inspect_err(|e| eprintln!("{name}: {e}")).is_ok()
    }
}

struct Pending {
    token: u64,
    expires: Instant,
    waiting: Vec<(AsyncRequestSerial, TypeHint)>,
    parts: Vec<(TypeHint, Arc<dyn TypedData>)>,
    broken: bool,
}
pub struct Requests {
    replies: Replies,
    pending: Option<Pending>,
    converting: Weak<()>,
    chooser: Weak<()>,
    unanswered: Vec<Event>,
}

fn nothing(token: u64) -> Event {
    Event::Clipboard { token, content: ClipboardContent::default() }
}

impl Requests {
    pub fn new(el: &dyn ActiveEventLoop, sender: crossbeam_channel::Sender<Event>) -> Self {
        Self { replies: Replies { proxy: el.create_proxy(), sender }, pending: None, converting: Weak::new(), chooser: Weak::new(), unanswered: Vec::new() }
    }

    fn answer(&mut self, event: Event) {
        self.unanswered.push(event);
        self.replies.proxy.wake_up();
    }

    pub fn answers(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.unanswered)
    }

    pub fn pick(&mut self, token: u64, parent: &str, title: &str, folders: bool, name: Option<&str>, extensions: &'static [&'static str]) {
        let (parent, title, name) = (parent.to_owned(), title.to_owned(), name.map(str::to_owned));
        let started = self.replies.task("syntra-chooser", &mut self.chooser, move || {
            let Some(mut paths) = atspi::pick(&parent, &title, folders, name.as_deref(), extensions) else { return Event::PickFailed { token } };
            if name.is_some() || !extensions.is_empty() {
                paths.truncate(1);
            }
            Event::Picked { token, paths }
        });
        if !started {
            self.answer(Event::Picked { token, paths: Vec::new() });
        }
    }

    pub fn request(&mut self, token: u64, el: &dyn ActiveEventLoop, clipboard: &super::Clipboard) {
        if self.pending.is_some() || self.converting.strong_count() != 0 {
            self.answer(failed_read(token));
            return;
        }
        if let Some(data) = clipboard.owned.upgrade() {
            let started = self.replies.task("syntra-clipboard", &mut self.converting, move || {
                let Payload { kind, bytes } = &*data;
                let mut content = ClipboardContent::default();
                if *kind == PNG && valid_png(bytes) {
                    content.png = Some(bytes.clone());
                }
                if *kind == TypeHint::Plaintext {
                    content.text = String::from_utf8(bytes.clone()).ok();
                }
                Event::Clipboard { token, content }
            });
            if !started {
                self.answer(failed_read(token));
            }
            return;
        }
        let id = match el.clipboard() {
            Ok(Some(id)) => id,
            Ok(None) => return self.answer(nothing(token)),
            Err(_) => return self.answer(failed_read(token)),
        };
        let started = [TypeHint::UriList, PNG, TypeHint::Plaintext].map(|kind| (el.fetch_data_transfer(id, &kind), kind));
        self.wait(token, started, Instant::now());
    }

    fn wait(&mut self, token: u64, started: impl IntoIterator<Item = (Result<AsyncRequestSerial, FetchError>, TypeHint)>, now: Instant) {
        let (mut waiting, mut broken) = (Vec::new(), false);
        for (result, kind) in started {
            match result {
                Ok(serial) => waiting.push((serial, kind)),
                Err(error) => broken |= !matches!(error, FetchError::TransferType),
            }
        }
        if waiting.is_empty() {
            self.answer(if broken { failed_read(token) } else { nothing(token) });
            return;
        }
        self.pending = Some(Pending { token, expires: now + ANSWER_LIMIT, waiting, parts: Vec::new(), broken });
    }

    pub fn deadline(&self) -> Option<Instant> {
        self.pending.as_ref().map(|p| p.expires)
    }
    pub fn receive(&mut self, serial: AsyncRequestSerial, data: &Arc<dyn TypedData>) -> bool {
        let Some(p) = &mut self.pending else {
            return false;
        };
        let Some(index) = p.waiting.iter().position(|(s, _)| *s == serial) else {
            return false;
        };
        let (_, kind) = p.waiting.swap_remove(index);
        p.parts.push((kind, data.clone()));
        if p.waiting.is_empty() {
            self.finish();
        }
        true
    }
    pub fn finish(&mut self) {
        let Some(Pending { token, parts, waiting, broken, .. }) = self.pending.take() else {
            return;
        };
        let mut failed = broken || !waiting.is_empty();
        let started = self.replies.task("syntra-clipboard", &mut self.converting, move || {
            let mut content = ClipboardContent::default();
            for (kind, data) in parts {
                match kind {
                    PNG => {
                        content.png = data.try_as_bytes().ok().filter(|b| valid_png(b));
                        failed |= content.png.is_none();
                    }
                    TypeHint::Plaintext => {
                        content.text = data.try_as_string().ok().filter(|s| s.len() <= MAX_BYTES);
                        failed |= content.text.is_none();
                    }
                    TypeHint::UriList => match data.try_as_uris() {
                        Ok(uris) => content.files = uris.iter().filter_map(|u| uri::local_path(u)).collect(),
                        Err(_) => failed = true,
                    },
                    _ => {}
                }
            }
            content.failed = failed && content.png.is_none() && content.files.is_empty() && content.text.is_none();
            Event::Clipboard { token, content }
        });
        if !started {
            self.answer(failed_read(token));
        }
    }
}

#[cfg(test)]
mod tests;
