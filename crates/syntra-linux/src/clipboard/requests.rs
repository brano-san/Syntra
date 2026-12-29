use crate::{atspi, uri};
use super::{valid_png, Payload, PNG, MAX_BYTES};
use syntra_gfx::input::{ClipboardContent, Event};
use std::sync::{Arc, Weak};
use std::time::{Instant, Duration};
use winit::data_transfer::{TypeHint, TypedData};
use winit::event_loop::{ActiveEventLoop, AsyncRequestSerial, EventLoopProxy};

#[derive(Clone)]
struct Replies {
    proxy: EventLoopProxy,
    sender: crossbeam_channel::Sender<Event>,
}
impl Replies {
    fn post(&self, event: Event) {
        match self.sender.try_send(event) {
            Ok(()) => self.proxy.wake_up(),
            Err(crossbeam_channel::TrySendError::Full(_)) => eprintln!("Desktop reply queue is full"),
            Err(crossbeam_channel::TrySendError::Disconnected(_)) => {}
        }
    }

    fn task(&self, name: &str, slot: &mut Weak<()>, empty: Event, work: impl FnOnce() -> Event + Send + 'static) {
        if slot.strong_count() != 0 {
            self.post(empty);
            return;
        }
        let busy = Arc::new(());
        *slot = Arc::downgrade(&busy);
        let replies = self.clone();
        let launch = std::thread::Builder::new().name(name.into()).spawn(move || {
            let event = work();
            drop(busy);
            replies.post(event);
        });
        if let Err(e) = launch {
            eprintln!("{name}: {e}");
            self.post(empty);
        }
    }
}

struct Pending {
    token: u64,
    expires: Instant,
    waiting: Vec<(AsyncRequestSerial, TypeHint)>,
    parts: Vec<(TypeHint, Arc<dyn TypedData>)>,
}
pub struct Requests {
    replies: Replies,
    pending: Option<Pending>,
    converting: Weak<()>,
    chooser: Weak<()>,
}

fn empty_clipboard(token: u64) -> Event {
    Event::Clipboard { token, content: ClipboardContent::default() }
}

impl Requests {
    pub fn new(el: &dyn ActiveEventLoop, sender: crossbeam_channel::Sender<Event>) -> Self {
        Self { replies: Replies { proxy: el.create_proxy(), sender }, pending: None, converting: Weak::new(), chooser: Weak::new() }
    }

    pub fn pick(&mut self, token: u64, parent: &str, title: &str, folders: bool, name: Option<&str>, extensions: &'static [&'static str]) {
        let (parent, title, name) = (parent.to_owned(), title.to_owned(), name.map(str::to_owned));
        self.replies.task("syntra-chooser", &mut self.chooser, Event::Picked { token, paths: Vec::new() }, move || {
            let Some(mut paths) = atspi::pick(&parent, &title, folders, name.as_deref(), extensions) else { return Event::PickFailed { token } };
            if name.is_some() || !extensions.is_empty() {
                paths.truncate(1);
            }
            Event::Picked { token, paths }
        });
    }

    pub fn request(&mut self, token: u64, el: &dyn ActiveEventLoop, clipboard: &super::Clipboard) {
        if self.pending.is_some() || self.converting.strong_count() != 0 {
            self.replies.post(empty_clipboard(token));
            return;
        }
        if let Some(data) = clipboard.owned.upgrade() {
            self.replies.task("syntra-clipboard", &mut self.converting, empty_clipboard(token), move || {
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
            return;
        }
        let Ok(Some(id)) = el.clipboard() else {
            self.replies.post(empty_clipboard(token));
            return;
        };
        let waiting: Vec<_> = [TypeHint::UriList, PNG, TypeHint::Plaintext].into_iter().filter_map(|kind| el.fetch_data_transfer(id, &kind).ok().map(|s| (s, kind))).collect();
        if waiting.is_empty() {
            self.replies.post(empty_clipboard(token));
            return;
        }
        self.pending = Some(Pending { token, expires: Instant::now() + Duration::from_secs(3), waiting, parts: Vec::new() });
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
        let Some(Pending { token, parts, .. }) = self.pending.take() else {
            return;
        };
        self.replies.task("syntra-clipboard", &mut self.converting, empty_clipboard(token), move || {
            let mut content = ClipboardContent::default();
            for (kind, data) in parts {
                match kind {
                    PNG => content.png = data.try_as_bytes().ok().filter(|b| valid_png(b)),
                    TypeHint::Plaintext => content.text = data.try_as_string().ok().filter(|s| s.len() <= MAX_BYTES),
                    TypeHint::UriList => content.files = data.try_as_uris().unwrap_or_default().iter().filter_map(|u| uri::local_path(u)).collect(),
                    _ => {}
                }
            }
            Event::Clipboard { token, content }
        });
    }
}
