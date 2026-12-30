use super::{Shared, Wake, Apartment};
use crate::{context, clipboard::Snapshot};
use syntra_gfx::{
    input::{Event, ClipboardContent},
    shell::Waker,
};
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    sync::{
        Arc,
        mpsc::{sync_channel, SyncSender, Receiver},
        atomic::{AtomicBool, Ordering},
    },
    thread::{Builder, JoinHandle},
};
use windows::Win32::{
    Foundation::*,
    System::{Ole::OleInitialize, Threading::GetThreadId},
    UI::WindowsAndMessaging::*,
};
use windows_core::Result;

#[derive(Clone)]
struct Replies {
    sender: SyncSender<Reply>,
    signal: Arc<Wake>,
}
impl Replies {
    fn send(&self, event: Event) {
        self.post(Reply::Event(event));
    }
    fn post(&self, reply: Reply) {
        if self.sender.send(reply).is_ok() {
            self.signal.wake();
        }
    }
}

enum Reply {
    Event(Event),
    Deferred(u64),
}

fn failed_read(token: u64) -> Event {
    Event::Clipboard { token, content: ClipboardContent { failed: true, ..Default::default() } }
}

fn reader(replies: Replies, read: impl Fn(HWND, u64, &Replies) -> Option<ClipboardContent> + Send + 'static) -> std::io::Result<SyncSender<u64>> {
    let (tx, rx) = sync_channel(1);
    Builder::new().name("syntra-clipboard".into()).spawn(move || {
        // SAFETY: The worker owns this message-only window for the duration of all clipboard reads.
        let window = unsafe { CreateWindowExW(Default::default(), windows::core::w!("STATIC"), None, WS_CHILD, 0, 0, 0, 0, Some(HWND_MESSAGE), None, None, None) };
        while let Ok(token) = rx.recv() {
            let content = window.as_ref().ok().and_then(|&hwnd| read(hwnd, token, &replies));
            replies.send(content.map_or_else(|| failed_read(token), |content| Event::Clipboard { token, content }));
        }
        if let Ok(hwnd) = window {
            // SAFETY: The worker is the owner and has finished using the handle.
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
        }
    })?;
    Ok(tx)
}

pub(crate) enum Pick {
    Open { folders: bool, extensions: &'static [&'static str] },
    Save { name: String },
}

struct Request {
    token: u64,
    title: String,
    pick: Pick,
}

struct Dialogs {
    requests: SyncSender<Request>,
    thread: JoinHandle<()>,
    closing: Arc<AtomicBool>,
}

impl Dialogs {
    fn start(hwnd: HWND, replies: Replies) -> std::io::Result<Self> {
        let (requests, rx) = sync_channel::<Request>(1);
        let closing = Arc::new(AtomicBool::new(false));
        let cancelled = closing.clone();
        let owner = hwnd.0 as isize;
        let thread = Builder::new().name("syntra-dialogs".into()).spawn(move || {
            while let Ok(request) = rx.recv() {
                if cancelled.load(Ordering::Acquire) {
                    break;
                }
                let paths = Self::show(HWND(owner as _), request.pick, &request.title, &cancelled).unwrap_or_default();
                replies.send(Event::Picked { token: request.token, paths });
            }
        })?;
        Ok(Self { requests, thread, closing })
    }

    fn show(hwnd: HWND, pick: Pick, title: &str, closing: &AtomicBool) -> Result<Vec<std::path::PathBuf>> {
        // SAFETY: Each request owns an STA until the modal COM objects have been released.
        unsafe {
            OleInitialize(None)?;
        }
        let _apartment = Apartment;
        match pick {
            Pick::Open { folders, extensions } => context::open(hwnd, title, folders, extensions, closing),
            Pick::Save { name } => context::save(hwnd, title, &name, closing).map(|p| vec![p]),
        }
    }
}

impl Drop for Dialogs {
    fn drop(&mut self) {
        use std::os::windows::io::AsRawHandle;
        self.closing.store(true, Ordering::Release);
        // SAFETY: The live join handle identifies only the dedicated dialog thread.
        unsafe {
            let id = GetThreadId(HANDLE(self.thread.as_raw_handle()));
            if id != 0 {
                let _ = EnumThreadWindows(id, Some(close_dialog), LPARAM(0));
            }
        }
    }
}

unsafe extern "system" fn close_dialog(hwnd: HWND, _: LPARAM) -> windows_core::BOOL {
    if IsWindowVisible(hwnd).as_bool() {
        let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
    }
    true.into()
}

pub(super) struct Jobs {
    replies: Replies,
    results: Receiver<Reply>,
    dialogs: RefCell<Option<Dialogs>>,
    picking: Cell<bool>,
    reads: RefCell<VecDeque<u64>>,
    reader: RefCell<Option<SyncSender<u64>>>,
    ordered: Cell<Option<std::time::Instant>>,
    expired: Cell<bool>,
    dictation: RefCell<Option<windows::Media::SpeechRecognition::SpeechRecognizer>>,
}

impl Jobs {
    pub fn new() -> Result<Self> {
        let (sender, results) = sync_channel(2);
        let replies = Replies { sender, signal: Wake::new()? };
        Ok(Self { replies, results, dialogs: RefCell::default(), picking: Cell::default(), reads: RefCell::default(), reader: RefCell::default(), ordered: Cell::default(), expired: Cell::default(), dictation: RefCell::default() })
    }

    pub fn close(&self) {
        self.dialogs.take();
        if let Some(speech) = self.dictation.take() {
            let _ = speech.Close();
        }
    }
    pub fn handle(&self) -> HANDLE {
        *self.replies.signal.0
    }

    pub fn receive(&self, state: &Shared) {
        while let Ok(reply) = self.results.try_recv() {
            let event = match reply {
                Reply::Deferred(token) => {
                    if self.reads.borrow().front() == Some(&token) {
                        self.ordered.set(None);
                    }
                    continue;
                }
                Reply::Event(event) => event,
            };
            match event {
                Event::Dictated { .. } => {
                    if let Some(speech) = self.dictation.take() {
                        let _ = speech.Close();
                    }
                }
                Event::Picked { .. } => self.picking.set(false),
                Event::Clipboard { token, .. } => {
                    if self.reads.borrow_mut().pop_front() != Some(token) {
                        continue;
                    }
                    let priority = self.ordered.take().is_some();
                    if !self.expired.replace(false) {
                        if priority {
                            state.queue.borrow_mut().push_front(event);
                        } else {
                            state.send(event);
                        }
                    }
                    while !self.reads.borrow().is_empty() && !self.start_read() {
                        if let Some(token) = self.reads.borrow_mut().pop_front() {
                            state.send(failed_read(token));
                        }
                    }
                    continue;
                }
                _ => {}
            }
            state.send(event);
        }
    }

    fn queue_read(&self, token: u64) -> bool {
        let mut reads = self.reads.borrow_mut();
        if reads.len() >= 16 {
            return false;
        }
        reads.push_back(token);
        let first = reads.len() == 1;
        drop(reads);
        if first && !self.start_read() {
            self.reads.borrow_mut().pop_front();
            return false;
        }
        true
    }

    fn start_read(&self) -> bool {
        let Some(&token) = self.reads.borrow().front() else { return false };
        let mut slot = self.reader.borrow_mut();
        if slot.is_none() {
            *slot = reader(self.replies.clone(), |hwnd, token, replies| Snapshot::read(hwnd, || replies.post(Reply::Deferred(token)))).ok();
        }
        if slot.as_ref().is_none_or(|tx| tx.try_send(token).is_err()) {
            *slot = None;
            return false;
        }
        self.ordered.set(Some(std::time::Instant::now() + std::time::Duration::from_secs(2)));
        true
    }

    pub fn deadline(&self) -> Option<std::time::Instant> {
        self.ordered.get()
    }

    pub fn next_event(&self, queue: &mut VecDeque<Event>) -> Option<Event> {
        if let Some(deadline) = self.deadline() {
            if deadline <= std::time::Instant::now() || queue.len() >= 512 || queue.iter().any(|e| matches!(e, Event::CloseRequested | Event::SessionEnding)) {
                self.ordered.set(None);
                self.expired.set(true);
                return self.reads.borrow().front().copied().map(failed_read);
            }
            let index = queue.iter().position(|event| {
                matches!(event, Event::Wake | Event::Timer | Event::Resized { .. } | Event::ScaleChanged(_) | Event::Visible(_) | Event::ThemeChanged { .. } | Event::Contrast(_) | Event::ReducedMotion(_) | Event::DeviceLost | Event::Clipboard { .. })
            })?;
            return queue.remove(index);
        }
        queue.pop_front()
    }
}

impl Shared {
    pub(crate) fn start_dictation(&self, token: u64) -> bool {
        use windows::Media::SpeechRecognition::{SpeechRecognizer, SpeechRecognitionResultStatus};
        if self.jobs.dictation.borrow().is_some() {
            return false;
        }
        let Ok(speech) = SpeechRecognizer::new() else { return false };
        let Ok(compile) = speech.CompileConstraintsAsync() else { return false };
        let replies = self.jobs.replies.clone();
        let recorder = speech.clone();
        let start = Builder::new().name("syntra-dictation".into()).spawn(move || {
            let recognize = || -> Option<String> {
                // SAFETY: This worker owns a fresh COM apartment for the lifetime of the recognition operation.
                unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED).ok().ok()? };
                let _apartment = context::Apartment;
                if compile.join().ok()?.Status().ok()? != SpeechRecognitionResultStatus::Success {
                    return None;
                }
                let result = recorder.RecognizeAsync().ok()?.join().ok()?;
                if result.Status().ok()? != SpeechRecognitionResultStatus::Success {
                    return None;
                }
                let text = String::from_utf16_lossy(&result.Text().ok()?);
                (!text.trim().is_empty() && text.len() <= 65536).then_some(text)
            };
            replies.send(Event::Dictated { token, text: recognize() });
        });
        if start.is_err() {
            let _ = speech.Close();
            return false;
        }
        self.jobs.dictation.replace(Some(speech));
        true
    }

    pub(crate) fn stop_dictation(&self) {
        if let Some(speech) = self.jobs.dictation.borrow().as_ref() {
            let _ = speech.Close();
        }
    }

    pub(crate) fn clipboard(&self, token: u64) {
        if !self.jobs.queue_read(token) {
            self.send(failed_read(token));
        }
    }

    pub(crate) fn pick(&self, token: u64, title: &str, pick: Pick) {
        if !self.jobs.picking.get() {
            let mut slot = self.jobs.dialogs.borrow_mut();
            if slot.is_none() {
                *slot = Dialogs::start(self.hwnd, self.jobs.replies.clone()).ok();
            }
            if let Some(worker) = slot.as_ref() {
                if worker.requests.try_send(Request { token, title: title.into(), pick }).is_ok() {
                    self.jobs.picking.set(true);
                    return;
                }
            }
        }
        self.send(Event::Picked { token, paths: Vec::new() });
    }
}

#[cfg(test)]
mod tests;
