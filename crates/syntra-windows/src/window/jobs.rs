use super::{Shared, Wake, Apartment};
use crate::{context, clipboard::Snapshot};
use syntra_gfx::{
    input::{Event, ClipboardContent, Key, MouseButton},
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
    time::{Duration, Instant},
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

struct PendingRead {
    token: u64,
    deadline: Instant,
    deferred: bool,
    result: Option<ClipboardContent>,
}

fn send_key(event: &Event) -> bool {
    matches!(event, Event::Key { key: Key::Enter | Key::Space, pressed: true, .. })
}

fn may_submit(event: &Event) -> bool {
    send_key(event) || matches!(event, Event::MouseDown { button: MouseButton::Left, .. } | Event::A11yInvoke(_))
}

fn bypasses_paste(event: &Event) -> bool {
    matches!(event, Event::Wake | Event::Timer | Event::Resized { .. } | Event::ScaleChanged(_) | Event::Visible(_) | Event::ThemeChanged { .. } | Event::Contrast(_) | Event::ReducedMotion(_) | Event::WheelStep(_) | Event::DeviceLost | Event::Clipboard { .. })
}

pub(super) struct Jobs {
    replies: Replies,
    results: Receiver<Reply>,
    dialogs: RefCell<Option<Dialogs>>,
    picking: Cell<bool>,
    reads: RefCell<VecDeque<PendingRead>>,
    reader: RefCell<Option<SyncSender<u64>>>,
    blocked: Cell<Option<u64>>,
    held_input: Cell<usize>,
    held_after_failure: Cell<bool>,
    woken_at: Cell<Option<usize>>,
    dictation: RefCell<Option<windows::Media::SpeechRecognition::SpeechRecognizer>>,
}

impl Jobs {
    pub fn new() -> Result<Self> {
        let (sender, results) = sync_channel(2);
        let replies = Replies { sender, signal: Wake::new()? };
        Ok(Self {
            replies,
            results,
            dialogs: RefCell::default(),
            picking: Cell::default(),
            reads: RefCell::default(),
            reader: RefCell::default(),
            blocked: Cell::default(),
            held_input: Cell::default(),
            held_after_failure: Cell::default(),
            woken_at: Cell::default(),
            dictation: RefCell::default(),
        })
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
                    self.defer(token);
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
                Event::Clipboard { token, content } => {
                    self.complete(token, content);
                    continue;
                }
                _ => {}
            }
            state.send(event);
        }
    }

    fn queue_read(&self, token: u64) -> bool {
        let mut reads = self.reads.borrow_mut();
        if self.blocked.get().is_some() || reads.len() >= 16 || reads.is_empty() && !self.start_read(token) {
            return false;
        }
        reads.push_back(PendingRead { token, deadline: Instant::now() + Duration::from_secs(2), deferred: false, result: None });
        true
    }

    fn start_read(&self, token: u64) -> bool {
        let mut slot = self.reader.borrow_mut();
        if slot.is_none() {
            *slot = reader(self.replies.clone(), |hwnd, token, replies| Snapshot::read(hwnd, || replies.post(Reply::Deferred(token)))).ok();
        }
        if slot.as_ref().is_none_or(|tx| tx.try_send(token).is_err()) {
            *slot = None;
            return false;
        }
        true
    }

    fn defer(&self, token: u64) {
        if let Some(read) = self.reads.borrow_mut().front_mut().filter(|r| r.token == token && !r.deferred && Instant::now() < r.deadline) {
            read.deferred = true;
            read.deadline += Duration::from_secs(3);
        }
    }

    fn complete(&self, token: u64, content: ClipboardContent) {
        if self.blocked.get() == Some(token) {
            self.blocked.set(None);
        } else if let Some(read) = self.reads.borrow_mut().front_mut().filter(|r| r.token == token) {
            read.result = Some(content);
        }
    }

    pub fn deadline(&self) -> Option<Instant> {
        self.reads.borrow().iter().map(|read| read.deadline).min()
    }

    fn poll_read(&self, queue: &mut VecDeque<Event>) -> Option<Event> {
        let mut reads = self.reads.borrow_mut();
        let first = reads.front()?;
        let now = Instant::now();
        let closing = queue.len() >= 512 || queue.iter().any(|e| matches!(e, Event::CloseRequested | Event::SessionEnding));
        if (closing || first.deadline <= now) && first.result.is_none() {
            self.blocked.set(Some(first.token));
            for read in reads.drain(..).rev() {
                queue.push_front(failed_read(read.token));
            }
            return queue.pop_front();
        }
        if first.result.is_some() {
            let read = reads.pop_front()?;
            while let Some(next) = reads.front() {
                if next.deadline > now && self.start_read(next.token) {
                    break;
                }
                queue.push_front(failed_read(reads.pop_front()?.token));
            }
            if read.deadline <= now {
                return Some(failed_read(read.token));
            }
            return Some(Event::Clipboard { token: read.token, content: read.result? });
        }
        if let Some(index) = reads.iter().position(|read| read.deadline <= now) {
            return Some(failed_read(reads.remove(index)?.token));
        }
        if first.deferred && reads.len() == 1 && !queue.front().is_some_and(send_key) {
            return queue.pop_front();
        }
        let at = queue.iter().position(bypasses_paste)?;
        self.woken_at.set(Some(at));
        queue.remove(at)
    }

    pub fn mark_held(&self, queue: &mut VecDeque<Event>) -> bool {
        let at = self.woken_at.get().or_else(|| queue.iter().position(|event| *event == Event::Wake)).unwrap_or(queue.len()).min(queue.len());
        let held = queue.iter().take(at).any(|event| !bypasses_paste(event));
        if held {
            queue.insert(at, Event::InputCaughtUp);
            self.woken_at.set(self.woken_at.get().map(|_| at + 1));
        }
        held
    }

    pub fn next_event(&self, queue: &mut VecDeque<Event>) -> Option<Event> {
        self.held_after_failure.set(false);
        self.woken_at.set(None);
        let mut event = if self.reads.borrow().is_empty() { queue.pop_front()? } else { self.poll_read(queue)? };
        self.woken_at.set((event == Event::Wake).then(|| self.woken_at.get().unwrap_or(0)));
        if let Event::Clipboard { content, .. } = &mut event {
            let empty = content.png.is_none() && content.files.is_empty() && content.text.as_deref().is_none_or(str::is_empty);
            if content.failed || empty && queue.iter().any(may_submit) {
                content.failed = true;
                self.held_input.set(queue.iter().filter(|e| !bypasses_paste(e)).count());
            }
        } else if self.held_input.get() != 0 && !bypasses_paste(&event) {
            self.held_input.set(self.held_input.get() - 1);
            self.held_after_failure.set(true);
        }
        Some(event)
    }
}

impl Shared {
    pub(crate) fn mark_held_input(&self) -> bool {
        self.jobs.mark_held(&mut self.queue.borrow_mut())
    }

    pub(crate) fn held_after_failed_paste(&self) -> bool {
        self.jobs.held_after_failure.get()
    }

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
            self.queue.borrow_mut().push_front(failed_read(token));
            self.jobs.woken_at.set(self.jobs.woken_at.get().map(|at| at + 1));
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
