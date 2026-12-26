use super::{Shared, Wake, Apartment};
use crate::{context, clipboard::Snapshot};
use syntra_gfx::{input::Event, shell::Waker};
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
    sender: SyncSender<Event>,
    signal: Arc<Wake>,
}
impl Replies {
    fn send(&self, event: Event) {
        if self.sender.send(event).is_ok() {
            self.signal.wake();
        }
    }
}

pub(crate) enum Pick {
    Open { folders: bool },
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
            Pick::Open { folders } => context::open(hwnd, title, folders, closing),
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
    results: Receiver<Event>,
    dialogs: RefCell<Option<Dialogs>>,
    picking: Cell<bool>,
    reads: RefCell<VecDeque<u64>>,
    snapshot: RefCell<Snapshot>,
    converting: Cell<bool>,
}

impl Jobs {
    pub fn new() -> Result<Self> {
        let (sender, results) = sync_channel(2);
        let replies = Replies { sender, signal: Wake::new()? };
        Ok(Self { replies, results, dialogs: RefCell::default(), picking: Cell::default(), reads: RefCell::default(), snapshot: RefCell::default(), converting: Cell::default() })
    }

    pub fn close(&self) {
        self.dialogs.take();
    }
    pub fn handle(&self) -> HANDLE {
        *self.replies.signal.0
    }

    pub fn receive(&self, state: &Shared) {
        while let Ok(event) = self.results.try_recv() {
            match event {
                Event::Picked { .. } => self.picking.set(false),
                Event::Clipboard { .. } => self.converting.set(false),
                _ => {}
            }
            state.send(event);
        }
    }

    pub fn copying(&self) -> bool {
        !self.converting.get() && !self.reads.borrow().is_empty()
    }

    fn convert(&self, token: u64, snapshot: Snapshot) -> std::io::Result<()> {
        let replies = self.replies.clone();
        Builder::new().name("syntra-clipboard".into()).spawn(move || {
            replies.send(Event::Clipboard { token, content: snapshot.convert() });
        })?;
        Ok(())
    }

    pub fn step(&self, state: &Shared) {
        if !self.copying() {
            return;
        }
        let result = self.snapshot.borrow_mut().step(state.hwnd);
        if result == Some(false) {
            return;
        }
        let Some(token) = self.reads.borrow_mut().pop_front() else { return };
        let snapshot = self.snapshot.take();
        if result.is_some() && self.convert(token, snapshot).is_ok() {
            self.converting.set(true);
        } else {
            state.send(Event::Clipboard { token, content: Default::default() });
        }
    }
}

impl Shared {
    pub(crate) fn clipboard(&self, token: u64) {
        let mut reads = self.jobs.reads.borrow_mut();
        if reads.len() < 16 {
            reads.push_back(token);
        } else {
            self.send(Event::Clipboard { token, content: Default::default() });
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
