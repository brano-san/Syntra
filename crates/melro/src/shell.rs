use crate::boot::{Boot, Outlets, begin};
use crate::desktop::{Ask, save_copy};
use crate::hosts::Hosts;
use crate::locale;
use crate::runtime::Runtime;
use crossbeam_channel::{Receiver, bounded};
use crate::runtime::ports::Error;
use std::time::Instant;
use melro_core::ids::SessionId;
use melro_core::target::{Target, TargetPath};
use melro_gfx::a11y::Tree;
use melro_gfx::input::{Event, HitArea};
use melro_gfx::shell::{Application, FrameInfo, FrameOutcome, Waker, WindowCx};
use melro_gfx::text::{Gfx, TextBackend};
use melro_ui::app::App;
use melro_ui::effect::{Effect, Update};
use melro_ui::model::HostStatus;
use std::collections::{HashSet, VecDeque};
use std::path::Path;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

const SAVE_TOKEN: u64 = u64::MAX;
const RETRY: Duration = Duration::from_millis(4);
const SHOW_WITHIN: Duration = Duration::from_millis(500);
const ASK_PROVIDERS_AFTER: Duration = Duration::from_millis(1200);

fn attention_preference(save: Option<bool>) -> std::io::Result<bool> {
    use std::io::{Error, ErrorKind, Read};
    let path = crate::boot::data_folder().ok_or(ErrorKind::NotFound)?.join("window-attention");
    if let Some(enabled) = save {
        std::fs::write(path, [u8::from(enabled)])?;
        return Ok(enabled);
    }
    let mut byte = [0];
    match std::fs::File::open(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(true),
        file => file?.read_exact(&mut byte)?,
    }
    match byte[0] {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(Error::from(ErrorKind::InvalidData)),
    }
}

pub struct Shell {
    app: App,
    runtime: Option<Runtime>,
    hosts: Option<Hosts>,
    updates: Option<Receiver<Update>>,
    finished: Option<Receiver<Option<u32>>>,
    loaded: bool,
    initial_reads: usize,
    ready_to_show: bool,
    began: Instant,
    asked: HashSet<Target>,
    local_due: Option<Instant>,
    initialized: bool,
    russian_system: bool,
    russian: bool,
    asks: Option<Receiver<Ask>>,
    boot: Option<Receiver<Boot>>,
    waiting: VecDeque<Effect>,
    saving: Option<TargetPath>,
    copying: Option<thread::JoinHandle<()>>,
    visible: (bool, HashSet<SessionId>),
    shown: bool,
    hidden: bool,
    waker: Option<Arc<dyn Waker>>,
    preference: Option<Receiver<std::io::Result<bool>>>,
    attention_enabled: bool,
}

impl Shell {
    pub fn new(russian_system: bool) -> Self {
        Self {
            app: App::new(russian_system),
            runtime: None,
            hosts: None,
            updates: None,
            finished: None,
            loaded: false,
            initial_reads: 0,
            ready_to_show: !cfg!(windows),
            began: Instant::now(),
            asked: HashSet::new(),
            local_due: None,
            initialized: false,
            russian_system,
            russian: russian_system,
            asks: None,
            boot: None,
            waiting: VecDeque::new(),
            saving: None,
            copying: None,
            visible: Default::default(),
            shown: true,
            hidden: false,
            waker: None,
            preference: None,
            attention_enabled: true,
        }
    }

    pub fn ready_to_show(&self) -> bool {
        self.ready_to_show
    }

    fn sync_attention(&mut self, save: Option<bool>) {
        let Some(waker) = self.waker.clone() else { return };
        let (tx, rx) = bounded(1);
        let job = thread::Builder::new().name("window-preference".into()).spawn(move || {
            if tx.send(attention_preference(save)).is_ok() {
                waker.wake();
            }
        });
        if job.is_ok() {
            self.preference = Some(rx);
        } else {
            self.app.attention_setting_error();
        }
    }

    fn drain_updates(&mut self) -> bool {
        let (Some(runtime), Some(updates)) = (&self.runtime, &self.updates) else { return false };
        runtime.begin_drain();
        let start = Instant::now();
        let mut received = false;
        while self.app.accepts_updates() && start.elapsed() < Duration::from_millis(2) {
            let Ok(mut update) = updates.try_recv() else { break };
            if let Update::Loaded(snapshot) = &update {
                self.loaded = true;
                self.app.hold(None);
                self.local_due = Some(Instant::now() + ASK_PROVIDERS_AFTER);
                self.russian = language(snapshot.settings.language, self.russian_system);
            }
            if matches!(update, Update::Index { .. } | Update::Blocks { .. } | Update::Failure { .. }) {
                self.initial_reads = self.initial_reads.saturating_sub(1);
            }
            if let Update::Host { target, status: HostStatus::Ready(_) } = &update {
                if !target.is_local() && self.asked.insert(target.clone()) {
                    self.waiting.push_back(Effect::RefreshSetup { target: target.clone() });
                }
            }
            translate(&mut update, self.russian);
            self.app.update(update);
            received = true;
        }
        received || !updates.is_empty()
    }

    fn startup_event(&self, event: &Event) -> bool {
        match event {
            Event::MouseDown { x, y, .. } | Event::MouseUp { x, y, .. } => matches!(self.app.hit_area(*x, *y), HitArea::Close | HitArea::Minimize | HitArea::Maximize),
            Event::CloseRequested | Event::SessionEnding | Event::Visible(_) | Event::ThemeChanged { .. } | Event::ScaleChanged(_) | Event::Resized { .. } | Event::Contrast(_) | Event::ReducedMotion(_) | Event::Focus(_) => true,
            _ => false,
        }
    }

    fn follow_clock(&mut self) {
        let seconds = locale::utc_offset_seconds();
        self.app.set_utc_offset(Duration::from_secs(seconds.unsigned_abs()), seconds < 0);
    }

    fn receive(&mut self, cx: &mut dyn WindowCx) {
        if let Some(result) = self.preference.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.preference = None;
            match result {
                Ok(enabled) if self.attention_enabled == self.app.window_attention() => {
                    self.attention_enabled = enabled;
                    self.app.set_window_attention(enabled);
                }
                Ok(_) => {}
                Err(_) => {
                    self.app.attention_setting_error();
                    cx.request_frame();
                }
            }
        }
        match self.boot.as_ref().and_then(|boot| boot.try_recv().ok()) {
            Some(Boot::Running(runtime, hosts)) => {
                self.runtime = Some(runtime);
                self.hosts = Some(hosts);
                self.boot = None;
            }
            #[cfg(windows)]
            Some(Boot::Activated) => {
                self.boot = None;
                cx.quit();
                return;
            }
            Some(Boot::Failed(message)) => {
                let message = melro_core::phrase::pick(&message, self.russian).into_owned();
                self.app.hold(Some(message));
                self.boot = None;
                cx.request_frame();
            }
            None => {}
        }
        if let Some(left_running) = self.finished.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.app.update(Update::ShutdownComplete { left_running });
            return;
        }
        if self.drain_updates() {
            cx.request_frame();
        }
        while let Some(ask) = self.asks.as_ref().and_then(|asks| asks.try_recv().ok()) {
            match ask {
                Ask::CopyPng(png) => {
                    cx.set_clipboard_png(&png);
                }
                Ask::SaveAs { source, name } => {
                    if self.saving.is_some() || self.copying.as_ref().is_some_and(|job| !job.is_finished()) {
                        self.app.update(Update::Failure { session: None, message: melro_core::phrase::pick(&Error::Busy.to_string(), self.russian).into_owned() });
                        cx.request_frame();
                        continue;
                    }
                    self.saving = Some(source);
                    cx.pick_save(SAVE_TOKEN, "Melro", &name);
                }
            }
        }
    }

    fn save(&mut self, destination: &Path) {
        let (Some(source), Some(hosts), Some(runtime)) = (self.saving.take(), self.hosts.clone(), &self.runtime) else { return };
        let publish = runtime.publisher();
        let destination = destination.to_owned();
        let report = publish.clone();
        let started = thread::Builder::new().name("save-copy".into()).spawn(move || {
            if let Err(error) = save_copy(&hosts, &source, &destination) {
                report(Update::Failure { session: None, message: error.to_string() });
            }
        });
        match started {
            Ok(job) => self.copying = Some(job),
            Err(error) => self.app.update(Update::Failure { session: None, message: melro_core::phrase::pick(&Error::from(error).to_string(), self.russian).into_owned() }),
        }
    }

    fn deliver(&mut self) {
        let effects = self.app.take_effects();
        if self.hidden {
            return;
        }
        let closing = self.app.should_hide();
        for effect in effects {
            if let Effect::SaveSettings(settings) = &effect {
                self.russian = language(settings.language, self.russian_system);
            }
            if matches!(effect, Effect::Shutdown) || (!self.initialized && matches!(effect, Effect::SaveLayout(_))) {
                continue;
            }
            if self.waiting.len() >= 256 && !closing {
                let message = melro_core::phrase::pick(&Error::Busy.to_string(), self.russian).into_owned();
                let session = match &effect {
                    Effect::Submit(sub) => Some(sub.session),
                    Effect::Agent(cmd) => Some(cmd.session),
                    Effect::AttachFiles { session, .. } | Effect::StorePastedImage { session, .. } => {
                        self.app.update(Update::Attached { session: *session, attachments: Vec::new() });
                        None
                    }
                    Effect::DecodeImage { key, .. } => {
                        self.app.update(Update::Image { key: *key, image: Err(message.clone()) });
                        None
                    }
                    Effect::OpenResource { action: melro_ui::effect::OpenAction::Preview(key), .. } => {
                        self.app.update(Update::Preview { key: *key, text: "".into(), truncated: false });
                        None
                    }
                    _ => None,
                };
                self.app.update(Update::Failure { session, message });
                continue;
            }
            if !self.ready_to_show && matches!(effect, Effect::LoadIndex { .. } | Effect::LoadBlocks { .. }) {
                self.initial_reads += 1;
            }
            self.waiting.push_back(effect);
        }
        if closing {
            self.asks = None;
            self.boot = None;
            let result = self.runtime.as_ref().map(|runtime| runtime.finish(std::mem::take(&mut self.waiting)));
            self.updates = None;
            if !matches!(result, Some(Ok(()))) {
                self.app.update(Update::ShutdownComplete { left_running: if result.is_none() { Some(0) } else { None } });
            }
            return;
        }
        let Some(runtime) = &self.runtime else {
            if self.boot.is_none() {
                self.waiting.clear();
            }
            return;
        };
        if runtime.ended() {
            self.waiting.clear();
            self.runtime = None;
            self.app.update(Update::Failure { session: None, message: melro_core::phrase::pick(&Error::Closed.to_string(), self.russian).into_owned() });
            return;
        }
        while let Some(effect) = self.waiting.pop_front() {
            if let Some(refused) = runtime.offer(effect) {
                self.waiting.push_front(refused);
                break;
            }
        }
        let visible = (self.shown && !self.hidden, self.app.visible_sessions());
        if visible != self.visible && runtime.visible(visible.0, visible.1.clone()).is_ok() {
            self.visible = visible;
        }
    }

    fn settle(&mut self, cx: &mut dyn WindowCx) {
        if self.preference.is_none() && self.attention_enabled != self.app.window_attention() {
            self.attention_enabled = self.app.window_attention();
            self.sync_attention(Some(self.attention_enabled));
        }
        if self.app.drain_background() || !self.shown && self.updates.as_ref().is_some_and(|rx| !rx.is_empty()) {
            if let Some(waker) = &self.waker {
                waker.wake();
            }
        }
        self.deliver();
        if self.app.should_hide() && !self.hidden {
            self.hidden = true;
            cx.hide();
        }
        self.app.flush_window(cx);
    }
}

impl Application for Shell {
    fn start(&mut self, waker: Arc<dyn Waker>, _cx: &mut dyn WindowCx) {
        self.waker = Some(waker.clone());
        self.sync_attention(None);
        let (updates, updates_rx) = bounded(4);
        let (asks, asks_rx) = bounded(2);
        let (boot, boot_rx) = bounded(1);
        let (finished, finished_rx) = bounded(1);
        self.finished = Some(finished_rx);
        self.updates = Some(updates_rx);
        self.asks = Some(asks_rx);
        self.follow_clock();
        self.began = Instant::now();
        self.app.hold(Some(String::new()));
        match begin(Outlets { updates, finished, asks, boot, waker, russian_system: self.russian_system }) {
            Ok(()) => self.boot = Some(boot_rx),
            Err(error) => self.app.hold(Some(melro_core::phrase::pick(&Error::from(error).to_string(), self.russian).into_owned())),
        }
    }

    fn event(&mut self, event: Event, cx: &mut dyn WindowCx) {
        match event {
            Event::Picked { token: SAVE_TOKEN, paths } => match paths.first() {
                Some(path) => self.save(path),
                None => self.saving = None,
            },
            Event::Wake => self.receive(cx),
            _ if !self.initialized && !self.startup_event(&event) => {}
            other => {
                if matches!(other, Event::Focus(true) | Event::Visible(true)) {
                    self.follow_clock();
                }
                if let Event::Visible(shown) = other {
                    self.shown = shown;
                }
                self.app.event(other, cx);
            }
        }
        self.settle(cx);
    }

    fn hit_area(&self, x: f32, y: f32) -> HitArea {
        self.app.hit_area(x, y)
    }

    fn frame<B: TextBackend>(&mut self, gfx: &mut Gfx<B>, info: FrameInfo) -> FrameOutcome {
        let waiting = SHOW_WITHIN.checked_sub(self.began.elapsed()).filter(|left| !left.is_zero());
        if !self.loaded && (self.boot.is_some() || self.runtime.is_some()) {
            if waiting.is_some() && !self.ready_to_show {
                return FrameOutcome { next: waiting, ..Default::default() };
            }
            if waiting.is_none() {
                self.app.hold(Some(melro_core::phrase::pick(melro_core::phrase!("Opening your chats…", "Открываю ваши чаты…"), self.russian).into_owned()));
            }
        }
        let mut outcome = self.app.frame(gfx, info);
        if let Some(left) = waiting.filter(|_| !self.loaded || !self.ready_to_show) {
            outcome.next = Some(outcome.next.map_or(left, |next| next.min(left)));
        }
        if let Some(due) = self.local_due {
            let left = due.saturating_duration_since(Instant::now());
            if left.is_zero() {
                self.local_due = None;
                self.waiting.push_back(Effect::RefreshSetup { target: Target::Local });
            } else {
                outcome.next = Some(outcome.next.map_or(left, |next| next.min(left)));
            }
        }
        self.initialized |= self.loaded;
        if self.drain_updates() {
            outcome.next = Some(Duration::ZERO);
        }
        if self.app.attention_pending() {
            if let Some(waker) = &self.waker {
                waker.wake();
            }
        }
        self.deliver();
        if !self.waiting.is_empty() && self.runtime.is_some() {
            outcome.next = Some(outcome.next.map_or(RETRY, |next| next.min(RETRY)));
        }
        if self.runtime.is_none() || waiting.is_none() || (self.initial_reads == 0 && outcome.next != Some(Duration::ZERO)) {
            self.ready_to_show = true;
        }
        outcome
    }

    fn accessibility(&mut self) -> Option<Tree> {
        self.app.accessibility()
    }

    fn stop(&mut self) {
        if let Some(runtime) = &self.runtime {
            let _ = runtime.finish(std::mem::take(&mut self.waiting));
            self.updates = None;
        }
    }
}

fn language(value: melro_ui::model::Language, system: bool) -> bool {
    use melro_ui::model::Language;
    match value {
        Language::System => system,
        Language::Russian => true,
        Language::English => false,
    }
}

fn translate(update: &mut Update, russian: bool) {
    use melro_ui::effect::{IconState, ResolvedLink};
    use melro_ui::model::{HostStatus, ProviderSetup};
    let text = match update {
        Update::Failure { message, .. }
        | Update::Host { status: HostStatus::Lost { reason: message }, .. }
        | Update::Setup { setup: ProviderSetup::Failed { reason: message } | ProviderSetup::Missing { searched: message }, .. }
        | Update::ProjectIcon { icon: IconState::Corrupt(message), .. }
        | Update::Link { link: ResolvedLink::Blocked { reason: message }, .. }
        | Update::Image { image: Err(message), .. } => message,
        _ => return,
    };
    if let std::borrow::Cow::Owned(chosen) = melro_core::phrase::pick(text, russian) {
        *text = chosen;
    }
}
