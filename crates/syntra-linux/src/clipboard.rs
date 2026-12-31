use crate::uri;
use syntra_gfx::input::{ClipboardContent, Event, DropPhase};
mod handoff;
mod requests;
use handoff::Copied;
pub(crate) use handoff::Handoff;
pub use requests::Requests;
use std::ffi::c_ulong;
use std::sync::{Arc, Weak};
use std::time::Instant;
use winit::data_transfer::{DataTransferId, DataTransferSendBuilder, TypeHint, TypedData};
use winit::event_loop::{ActiveEventLoop, AsyncRequestSerial, DndAction};

const PNG: TypeHint = TypeHint::Image { extension_hint: Some("png") };
mod png;
use png::{valid_png, MAX_BYTES};
struct Payload {
    kind: TypeHint,
    bytes: Vec<u8>,
}
#[derive(Default)]
pub struct Clipboard {
    owned: Weak<Payload>,
    copied: Option<Instant>,
    primary: Option<(AsyncRequestSerial, u64)>,
    drop: Option<(AsyncRequestSerial, (f32, f32))>,
}

impl Clipboard {
    pub fn write(&mut self, el: &dyn ActiveEventLoop, kind: TypeHint, bytes: &[u8]) -> bool {
        if bytes.len() > MAX_BYTES || kind == PNG && !valid_png(bytes) {
            return false;
        }
        let data = Arc::new(Payload { kind, bytes: bytes.to_vec() });
        let send = DataTransferSendBuilder::new(data.clone()).with_type(kind, |p: &Arc<Payload>, _| Some(p.bytes.clone())).build();
        let copied = Instant::now();
        if el.set_clipboard(send).is_err() {
            return false;
        }
        self.owned = Arc::downgrade(&data);
        self.copied = Some(copied);
        true
    }
    pub fn hand_over(&self, el: &dyn ActiveEventLoop, window: c_ulong) -> Option<Handoff> {
        Handoff::start(el.create_proxy(), Copied { payload: self.owned.upgrade()?, at: self.copied?, window })
    }
    pub fn cancel(&mut self) {
        self.primary = None;
    }
    pub fn primary(&mut self, el: &dyn ActiveEventLoop, token: u64) -> bool {
        self.primary = el.primary_selection_ext().and_then(|ext| ext.primary_selection().ok().flatten()).and_then(|id| el.fetch_data_transfer(id, &TypeHint::Plaintext).ok()).map(|serial| (serial, token));
        self.primary.is_some()
    }
    pub fn accepts(el: &dyn ActiveEventLoop, id: DataTransferId) -> bool {
        el.data_transfer(id).is_ok_and(|d| d.has_type(&TypeHint::UriList)) && el.set_valid_dnd_actions(id, &[DndAction::Copy]).is_ok()
    }
    pub fn dropped(&mut self, el: &dyn ActiveEventLoop, id: DataTransferId, pos: (f32, f32)) -> bool {
        self.drop = el.fetch_data_transfer(id, &TypeHint::UriList).ok().map(|s| (s, pos));
        self.drop.is_some()
    }
    pub fn received(&mut self, serial: AsyncRequestSerial, value: &dyn TypedData) -> [Option<Event>; 2] {
        let mut events = [None, None];
        if let Some((_, token)) = self.primary.filter(|(s, _)| *s == serial) {
            self.primary = None;
            let text = value.try_as_string().ok().filter(|s| s.len() <= MAX_BYTES);
            events[0] = Some(Event::Clipboard { token, content: ClipboardContent { text, ..Default::default() } });
        } else if let Some((_, (x, y))) = self.drop.filter(|(s, _)| *s == serial) {
            self.drop = None;
            let paths: Vec<_> = value.try_as_uris().unwrap_or_default().iter().filter_map(|uri| uri::local_path(uri)).collect();
            let phase = if paths.is_empty() { DropPhase::Leave } else { DropPhase::Drop };
            events[0] = Some(Event::Files { x, y, phase, paths });
        }
        events
    }
}

impl std::fmt::Debug for Payload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Payload").field("kind", &self.kind).field("size", &self.bytes.len()).finish()
    }
}
