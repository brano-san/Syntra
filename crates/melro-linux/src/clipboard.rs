use crate::uri;
use melro_gfx::input::{Event, DropPhase};
#[cfg(melro_async_shell)]
mod requests;
#[cfg(melro_async_shell)]
pub use requests::Requests;
#[cfg(not(melro_async_shell))]
use melro_gfx::input::{Key, Mods};
#[cfg(not(melro_async_shell))]
use std::io::Read;
#[cfg(not(melro_async_shell))]
use std::process::{Command, Stdio};
use std::sync::{Arc, Weak};
#[cfg(not(melro_async_shell))]
use std::time::{Instant, Duration};
use winit::data_transfer::{DataTransferId, DataTransferSendBuilder, TypeHint, TypedData};
use winit::event_loop::{ActiveEventLoop, AsyncRequestSerial, DndAction};

const PNG: TypeHint = TypeHint::Image { extension_hint: Some("png") };
mod png;
use png::{valid_png, MAX_BYTES};
struct Payload {
    kind: TypeHint,
    bytes: Vec<u8>,
}
#[cfg(not(melro_async_shell))]
struct Paste {
    serial: AsyncRequestSerial,
    expires: Instant,
    key: Key,
    mods: Mods,
    release: bool,
    kind: TypeHint,
}
#[derive(Default)]
pub struct Clipboard {
    owned: Weak<Payload>,
    #[cfg(not(melro_async_shell))]
    pending: Option<Paste>,
    #[cfg(not(melro_async_shell))]
    ready: Option<Payload>,
    primary: Option<AsyncRequestSerial>,
    drop: Option<(AsyncRequestSerial, (f32, f32))>,
}

impl Clipboard {
    pub fn write(&mut self, el: &dyn ActiveEventLoop, kind: TypeHint, bytes: &[u8]) -> bool {
        if bytes.len() > MAX_BYTES || kind == PNG && !valid_png(bytes) {
            return false;
        }
        let data = Arc::new(Payload { kind, bytes: bytes.to_vec() });
        let send = DataTransferSendBuilder::new(data.clone()).with_type(kind, |p: &Arc<Payload>, _| Some(p.bytes.clone())).build();
        if el.set_clipboard(send).is_err() {
            return false;
        }
        self.owned = Arc::downgrade(&data);
        true
    }
    #[cfg(not(melro_async_shell))]
    pub fn read(&mut self, wayland: bool, kind: TypeHint) -> Option<Vec<u8>> {
        let bytes = if let Some(p) = &mut self.ready {
            if p.kind != kind {
                return None;
            }
            std::mem::take(&mut p.bytes)
        } else if let Some(p) = self.owned.upgrade() {
            if p.kind != kind {
                return None;
            }
            p.bytes.clone()
        } else {
            helper(wayland, kind)?
        };
        (kind != PNG || valid_png(&bytes)).then_some(bytes)
    }
    #[cfg(not(melro_async_shell))]
    pub fn key(&mut self, el: &dyn ActiveEventLoop, key: Key, mods: Mods, pressed: bool) -> bool {
        if let Some(p) = self.pending.as_mut().filter(|p| p.key == key) {
            if !pressed {
                p.release = true;
            }
            return true;
        }
        let paste = (key == Key::Char('V') && mods.ctrl && !mods.alt) || (key == Key::Insert && mods.shift && !mods.ctrl);
        if !pressed || !paste || self.owned.strong_count() > 0 {
            return false;
        }
        let Ok(Some(id)) = el.clipboard() else {
            return false;
        };
        let kinds = if mods.shift { [TypeHint::Plaintext, PNG] } else { [PNG, TypeHint::Plaintext] };
        for kind in kinds {
            if let Ok(serial) = el.fetch_data_transfer(id, &kind) {
                self.pending = Some(Paste { serial, key, mods, release: false, kind, expires: Instant::now() + Duration::from_secs(3) });
                return true;
            }
        }
        false
    }
    #[cfg(not(melro_async_shell))]
    pub fn deadline(&self) -> Option<Instant> {
        self.pending.as_ref().map(|p| p.expires)
    }
    pub fn cancel(&mut self) {
        #[cfg(not(melro_async_shell))]
        {
            self.pending = None;
        }
        self.primary = None;
    }
    pub fn primary(&mut self, el: &dyn ActiveEventLoop) {
        self.primary = el.primary_selection_ext().and_then(|ext| ext.primary_selection().ok().flatten()).and_then(|id| el.fetch_data_transfer(id, &TypeHint::Plaintext).ok());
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
        if self.primary == Some(serial) {
            self.primary = None;
            events[0] = value.try_as_string().ok().filter(|s| s.len() <= MAX_BYTES).map(Event::Text);
        } else if let Some((_, (x, y))) = self.drop.filter(|(s, _)| *s == serial) {
            self.drop = None;
            let paths: Vec<_> = value.try_as_uris().unwrap_or_default().iter().filter_map(|uri| uri::local_path(uri)).collect();
            let phase = if paths.is_empty() { DropPhase::Leave } else { DropPhase::Drop };
            events[0] = Some(Event::Files { x, y, phase, paths });
        }
        #[cfg(not(melro_async_shell))]
        if self.pending.as_ref().is_some_and(|p| p.serial == serial) {
            if let Some(p) = self.pending.take() {
                let bytes = if p.kind == PNG { value.try_as_bytes() } else { value.try_as_string().map(String::into_bytes) };
                if let Some(bytes) = bytes.ok().filter(|b| b.len() <= MAX_BYTES) {
                    self.ready = Some(Payload { kind: p.kind, bytes });
                    let key = |pressed| Event::Key { key: p.key, mods: p.mods, pressed, repeat: false };
                    events = [Some(key(true)), p.release.then(|| key(false))];
                }
            }
        }
        events
    }
    #[cfg(not(melro_async_shell))]
    pub fn finish_read(&mut self) {
        self.ready = None;
    }
}

#[cfg(not(melro_async_shell))]
fn helper(wayland: bool, kind: TypeHint) -> Option<Vec<u8>> {
    let mut cmd = Command::new("timeout");
    cmd.arg("2");
    if wayland {
        cmd.args(["wl-paste", "--no-newline", "--type", if kind == PNG { "image/png" } else { "text" }]);
    } else {
        cmd.args(["xclip", "-selection", "clipboard", "-out", "-target", if kind == PNG { "image/png" } else { "UTF8_STRING" }]);
    }
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let mut bytes = Vec::new();
    let result = child.stdout.take()?.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes);
    (child.wait().ok()?.success() && result.is_ok() && bytes.len() <= MAX_BYTES).then_some(bytes)
}
impl std::fmt::Debug for Payload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Payload").field("kind", &self.kind).field("size", &self.bytes.len()).finish()
    }
}
