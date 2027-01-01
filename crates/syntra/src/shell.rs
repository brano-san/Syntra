use crate::boot::{Boot, Outlets, prepare};
use crate::desktop::{Ask, save_copy};
use crate::hosts::Hosts;
use crate::hosts::monitor::Monitor;
pub use crate::notifications::Response as NotificationResponse;
use crate::notifications::Desktop;
use syntra_ui::app::notifications::Request as NotificationRequest;
use crate::locale;
use crate::runtime::Runtime;
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, bounded};
use crate::runtime::ports::Error;
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use syntra_core::ids::SessionId;
use syntra_core::phrase;
use syntra_core::target::Target;
use syntra_core::update::{Failure, Phase, Request, Status};
use syntra_gfx::a11y::Tree;
use syntra_gfx::input::{Event, HitArea};
use syntra_gfx::shell::{Application, FrameInfo, FrameOutcome, Waker, WindowCx};
use syntra_gfx::text::{Gfx, TextBackend};
use syntra_ui::app::App;
use syntra_ui::effect::{Effect, Update};
use syntra_ui::model::HostStatus;
use syntra_ui::zone::Zone;
use std::collections::{HashSet, VecDeque};
use std::path::Path;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

const SAVE_TOKEN: u64 = u64::MAX;
const RETRY: Duration = Duration::from_millis(4);
const SHOW_WITHIN: Duration = Duration::from_millis(500);
const ASK_PROVIDERS_AFTER: Duration = Duration::from_millis(1200);
const ZONE_LIFETIME_MS: u64 = 86_400_000;
const ALARM_STEP_MS: i64 = 60_000;

fn wall_clock() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_millis() as i64)
}

struct Alarm {
    deadline: i64,
    _cancel: Sender<()>,
}

impl Alarm {
    fn set(deadline: i64, waker: Arc<dyn Waker>) -> std::io::Result<Self> {
        let (cancel, cancelled) = bounded(0);
        thread::Builder::new().name("reset-reminder".into()).spawn(move || loop {
            let left = deadline.saturating_sub(wall_clock());
            if left <= 0 {
                waker.wake();
                return;
            }
            if cancelled.recv_timeout(Duration::from_millis(left.min(ALARM_STEP_MS) as u64)) != Err(RecvTimeoutError::Timeout) {
                return;
            }
        })?;
        Ok(Self { deadline, _cancel: cancel })
    }
}

#[derive(Debug, PartialEq)]
enum Closing {
    Quit,
    Unreachable,
    Detach,
    Keep,
    Confirm,
}

fn closing(working: bool, can_reopen: bool, reachable: bool, kept: bool) -> Closing {
    match (working, can_reopen) {
        (false, _) => Closing::Quit,
        (true, true) if reachable => Closing::Detach,
        (true, true) => Closing::Unreachable,
        (true, false) if kept => Closing::Confirm,
        (true, false) => Closing::Keep,
    }
}

pub struct Shell {
    app: App,
    desktop: Option<Desktop>,
    updater: Option<crate::update::Port>,
    update_failure: Failure,
    runtime: Option<Runtime>,
    hosts: Option<Hosts>,
    monitor: Option<Monitor>,
    monitoring: bool,
    updates: Option<Receiver<Update>>,
    finished: Option<Receiver<Option<u32>>>,
    loaded: bool,
    initial_reads: usize,
    ready_to_show: bool,
    pending_window: Option<syntra_gfx::shell::Placement>,
    began: Instant,
    asked: HashSet<Target>,
    local_due: Option<Instant>,
    zone: Option<(i64, Zone)>,
    alarm: Option<Alarm>,
    initialized: bool,
    russian_system: bool,
    russian: bool,
    asks: Option<Receiver<Ask>>,
    loader: Option<std::io::Result<Sender<Outlets>>>,
    boot: Option<Receiver<Boot>>,
    waiting: VecDeque<Effect>,
    saving: Option<crate::desktop::SaveSource>,
    copying: Option<thread::JoinHandle<()>>,
    visible: (bool, HashSet<SessionId>),
    next_visible: HashSet<SessionId>,
    shown: bool,
    hidden: bool,
    detached: bool,
    kept: bool,
    close_pending: bool,
    owner: Option<crate::owner::Owner>,
    standalone: bool,
    waker: Option<Arc<dyn Waker>>,
}

impl Shell {
    pub fn new(russian_system: bool) -> Self {
        Self {
            app: App::new(russian_system),
            desktop: None,
            updater: None,
            update_failure: Failure::Io,
            runtime: None,
            hosts: None,
            monitor: None,
            monitoring: false,
            updates: None,
            finished: None,
            loaded: false,
            initial_reads: 0,
            ready_to_show: !cfg!(windows),
            pending_window: None,
            began: Instant::now(),
            asked: HashSet::new(),
            local_due: None,
            zone: None,
            alarm: None,
            initialized: false,
            russian_system,
            russian: false,
            asks: None,
            loader: None,
            boot: None,
            waiting: VecDeque::new(),
            saving: None,
            copying: None,
            visible: Default::default(),
            next_visible: HashSet::new(),
            shown: true,
            hidden: false,
            detached: false,
            kept: false,
            close_pending: false,
            owner: None,
            standalone: false,
            waker: None,
        }
    }

    pub fn with_owner(mut self, owner: Option<crate::owner::Owner>) -> Self {
        self.owner = owner;
        self.standalone = true;
        self
    }

    fn reattach(&mut self, token: &str, cx: &mut dyn WindowCx) {
        if self.hidden || self.app.should_hide() {
            return;
        }
        if self.detached {
            self.detached = false;
            self.shown = true;
            cx.background_indicator(None);
            self.app.event(Event::Visible(true), cx);
        }
        if token.is_empty() {
            cx.activate();
        } else {
            cx.activate_with(token);
        }
        cx.request_frame();
    }

    fn close_window(&mut self, cx: &mut dyn WindowCx) {
        if self.detached {
            return;
        }
        if cfg!(windows) && self.standalone && !self.initialized && (self.boot.is_some() || self.runtime.is_some()) {
            self.close_pending = true;
            cx.request_frame();
            return;
        }
        let keeps_running = self.standalone && !self.hidden && self.initialized && self.app.background_enabled() && (cfg!(windows) && cx.can_reopen() || self.app.has_managed_work());
        let reachable = self.runtime.is_some() && self.owner.as_ref().is_some_and(crate::owner::Owner::ready);
        match closing(keeps_running, cx.can_reopen(), reachable, self.kept) {
            Closing::Quit => self.app.event(Event::CloseRequested, cx),
            Closing::Unreachable => {
                self.app.background_unavailable();
                cx.request_frame();
            }
            Closing::Detach => {
                if !cx.background_indicator(Some(if self.russian { "Syntra · Открыть Syntra" } else { "Syntra · Open Syntra" })) {
                    self.app.tray_unavailable();
                    cx.request_frame();
                    return;
                }
                if self.owner.as_ref().and_then(crate::owner::Owner::activated).is_some() {
                    syntra_gfx::diagnostics::event("window.stale_ipc", 0);
                }
                self.detached = true;
                self.shown = false;
                self.app.event(Event::Visible(false), cx);
                self.app.detach_window(cx);
                cx.hide();
            }
            Closing::Keep => {
                self.kept = true;
                self.app.keep_window();
                cx.request_frame();
                cx.minimize();
            }
            Closing::Confirm => {
                self.app.confirm_close();
                cx.request_frame();
                cx.attention();
            }
        }
    }

    pub fn with_notifications(mut self) -> Self {
        self.desktop = Some(Desktop::default());
        self
    }

    pub fn connect_notifications(&mut self, requests: Sender<NotificationRequest>, responses: Receiver<NotificationResponse>) {
        self.desktop = Some(Desktop::connected(requests, responses));
    }

    pub fn with_updates(mut self, port: crate::update::Port) -> Self {
        if std::env::var_os("SYNTRA_RESTARTED_FROM").is_some() {
            self.app.restore_after_update();
        }
        self.updater = Some(port);
        self
    }

    pub fn without_updates(mut self, error: Failure) -> Self {
        self.update_failure = error;
        self.app.update_status(Status { phase: Phase::Failed(error), ..Status::default() });
        self
    }

    pub fn preload(mut self) -> Self {
        self.loader = Some(prepare());
        self
    }

    pub fn ready_to_show(&self) -> bool {
        self.ready_to_show && self.pending_window.is_none() && !self.close_pending
    }

    fn drain_updates(&mut self) -> bool {
        let (Some(runtime), Some(updates)) = (&self.runtime, &self.updates) else { return false };
        runtime.begin_drain();
        let start = Instant::now();
        let mut received = false;
        while self.app.accepts_updates() && start.elapsed() < Duration::from_millis(2) {
            let Ok(update) = updates.try_recv() else { break };
            if let Update::Loaded(snapshot) = &update {
                if !self.loaded {
                    syntra_gfx::diagnostics::event("startup.settings", 0);
                    self.pending_window = snapshot.settings.window.map(|w| syntra_gfx::shell::Placement { x: w.x, y: w.y, width: w.width, height: w.height, maximized: w.maximized, monitor: w.monitor, dpi: w.dpi }).filter(|w| w.valid());
                    if self.pending_window.is_some() {
                        if let Some(waker) = &self.waker {
                            waker.wake();
                        }
                    }
                }
                self.loaded = true;
                self.app.hold(None);
                self.local_due = Some(Instant::now() + ASK_PROVIDERS_AFTER);
                self.russian = snapshot.settings.language.russian(self.russian_system);
            }
            if matches!(update, Update::Index { .. } | Update::Blocks { .. } | Update::Failure { .. }) {
                self.initial_reads = self.initial_reads.saturating_sub(1);
            }
            if let Update::Host { target, status: HostStatus::Ready(_) } = &update {
                if !target.is_local() && self.asked.insert(target.clone()) {
                    self.waiting.push_back(Effect::RefreshSetup { target: target.clone() });
                }
            }
            if let Update::RestartChecked(result) = update {
                if let Some(port) = &mut self.updater {
                    let busy = self.app.update_busy() || !self.waiting.is_empty() || self.saving.is_some() || self.copying.as_ref().is_some_and(|job| !job.is_finished());
                    port.checked(result, busy);
                    self.app.update_status(port.status.clone());
                    if let Some(waker) = &self.waker {
                        waker.wake();
                    }
                }
                received = true;
                continue;
            }
            self.app.update(update);
            received = true;
        }
        received || !updates.is_empty()
    }

    fn startup_event(&self, event: &Event) -> bool {
        match event {
            Event::MouseDown { x, y, .. } | Event::MouseUp { x, y, .. } => matches!(self.app.hit_area(*x, *y), HitArea::Close | HitArea::Minimize | HitArea::Maximize),
            Event::CloseRequested | Event::SessionEnding | Event::Visible(_) | Event::ThemeChanged { .. } | Event::ScaleChanged(_) | Event::Resized { .. } | Event::Contrast(_) | Event::ReducedMotion(_) | Event::WheelStep(_) | Event::Focus(_) => true,
            _ => false,
        }
    }

    fn startup_text(&self, message: &str) -> String {
        phrase::pick(message, if self.loaded { self.russian } else { self.russian_system }).into_owned()
    }

    fn follow_clock(&mut self) {
        let now = wall_clock();
        let current = self.zone.as_ref().is_some_and(|(at, zone)| now.abs_diff(*at) < ZONE_LIFETIME_MS && zone.offset(now) == locale::utc_offset_ms(now));
        if !current {
            let zone = Zone::around(now, locale::utc_offset_ms);
            self.app.set_zone(zone.clone());
            self.zone = Some((now, zone));
        }
    }

    fn follow_reminders(&mut self) {
        let deadline = self.app.remind_resets(wall_clock());
        if self.alarm.as_ref().map(|alarm| alarm.deadline) != deadline {
            self.alarm = deadline.zip(self.waker.clone()).and_then(|(deadline, waker)| Alarm::set(deadline, waker).ok());
        }
    }

    fn receive(&mut self, cx: &mut dyn WindowCx) {
        if let Some(token) = self.owner.as_ref().and_then(crate::owner::Owner::activated).filter(|_| !self.close_pending) {
            syntra_gfx::diagnostics::event("window.activate_ipc", 0);
            self.reattach(&token, cx);
        }
        if let Some(reading) = self.monitor.as_ref().and_then(Monitor::receive) {
            self.app.set_process_usage(Some(reading));
            cx.request_frame();
        }
        match self.boot.as_ref().and_then(|boot| boot.try_recv().ok()) {
            Some(Boot::Running(runtime, hosts)) => {
                syntra_gfx::diagnostics::event("startup.runtime", 0);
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
                self.app.hold(Some(self.startup_text(&message)));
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
        if let Some(port) = &mut self.updater {
            if port.receive() {
                self.app.update_status(port.status.clone());
                cx.request_frame();
            }
            if port.restarting && !self.hidden && !self.detached {
                if self.app.update_busy() || self.asks.as_ref().is_some_and(|rx| !rx.is_empty()) || self.updates.as_ref().is_some_and(|rx| !rx.is_empty()) {
                    port.restarting = false;
                    port.status.phase = Phase::Deferred;
                    self.app.update_status(port.status.clone());
                    cx.request_frame();
                } else {
                    self.app.event(Event::CloseRequested, cx);
                    return;
                }
            }
        }
        while let Some(ask) = self.asks.as_ref().and_then(|asks| asks.try_recv().ok()) {
            match ask {
                Ask::Failed(message) => {
                    self.app.update(Update::Failure { session: None, message: message.into() });
                    cx.request_frame();
                }
                Ask::CopyPng(png) => {
                    if !cx.set_clipboard_png(&png) {
                        let message = phrase!("Could not put the image on the clipboard. Close any clipboard dialog and try again.", "Не удалось поместить изображение в буфер обмена. Закройте окно буфера обмена и повторите попытку.");
                        self.app.update(Update::Failure { session: None, message: message.into() });
                        cx.request_frame();
                    }
                }
                Ask::SaveAs { source, name } => {
                    if self.saving.is_some() || self.copying.as_ref().is_some_and(|job| !job.is_finished()) {
                        self.app.update(Update::Failure {
                            session: None, message: phrase!("Another file is being saved. Finish or cancel that save first.", "Уже сохраняется другой файл. Сначала завершите или отмените его сохранение.").into()
                        });
                        cx.request_frame();
                        continue;
                    }
                    self.saving = Some(source);
                    cx.pick_save(SAVE_TOKEN, "Syntra", &name);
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
                report(Update::Failure { session: None, message: error.context(phrase!("Could not save a copy.", "Не удалось сохранить копию.")).to_string() });
            }
        });
        match started {
            Ok(job) => self.copying = Some(job),
            Err(error) => self.app.update(Update::Failure { session: None, message: Error::from(error).context(phrase!("Could not start saving the file.", "Не удалось начать сохранение файла.")).to_string() }),
        }
    }

    fn deliver(&mut self) {
        let effects = self.app.take_effects();
        if self.hidden {
            return;
        }
        if self.initialized {
            if let (Some(port), Some(waker)) = (&mut self.updater, &self.waker) {
                port.configure(self.app.auto_updates(), waker);
            }
        }
        let closing = self.app.should_hide();
        for effect in effects {
            if let Effect::Update(request) = effect {
                let Some(port) = &mut self.updater else {
                    self.app.update_status(Status { phase: Phase::Failed(self.update_failure), ..Status::default() });
                    continue;
                };
                if request != Request::Restart {
                    port.request(request);
                    continue;
                }
                let busy = closing || self.waiting.len() >= 256 || self.runtime.is_none() || self.app.update_busy() || self.saving.is_some() || self.copying.as_ref().is_some_and(|job| !job.is_finished());
                if !port.prepare_restart(busy) {
                    self.app.update_status(port.status.clone());
                    continue;
                }
            }
            if let Effect::SaveSettings(settings) = &effect {
                self.russian = settings.language.russian(self.russian_system);
            }
            if matches!(effect, Effect::Shutdown) || (!self.initialized && matches!(effect, Effect::SaveLayout(_))) {
                continue;
            }
            if self.waiting.len() >= 256 && !closing {
                let message = syntra_core::phrase::pick(&Error::Busy.to_string(), self.russian).into_owned();
                let session = match &effect {
                    Effect::Maintain { request, .. } | Effect::DownloadNpm { request, .. } => {
                        self.app.update(Update::Maintenance { request: *request, result: Err(syntra_ui::effect::MaintenanceFailure::Busy) });
                        None
                    }
                    Effect::Authenticate { request, .. } => {
                        self.app.update(Update::Authentication { request: *request, result: syntra_ui::effect::AuthResult::Busy });
                        None
                    }
                    Effect::CheckAttachments { request, .. } => {
                        self.app.update(Update::AttachmentsChecked { request: *request, available: false });
                        None
                    }
                    Effect::RecheckProvider { target, provider } => {
                        self.app.update(Update::Setup { target: target.clone(), provider: *provider, login: None, setup: syntra_ui::model::ProviderSetup::Failed { reason: message.clone() } });
                        None
                    }
                    Effect::RefreshQuota { request, .. } => {
                        self.app.update(Update::QuotaChecked { request: *request, success: false });
                        None
                    }
                    Effect::Submit(sub) | Effect::ConfirmedSlash { submission: sub, .. } => {
                        self.app.update(Update::SubmissionResult { session: sub.session, message: sub.message.clone(), stored: false });
                        Some(sub.session)
                    }
                    Effect::Enqueue { session, item, .. } => {
                        self.app.update(Update::SubmissionResult { session: *session, message: item.message.clone(), stored: false });
                        Some(*session)
                    }
                    Effect::Queue { session, message, action: syntra_ui::effect::QueueAction::Take(_), .. } => {
                        self.app.update(Update::SubmissionResult { session: *session, message: message.clone(), stored: false });
                        Some(*session)
                    }
                    Effect::Queue { session, message, action: syntra_ui::effect::QueueAction::Finish(_), .. } => {
                        self.app.update(Update::QueueEditFinished { session: *session, message: message.clone(), success: false });
                        Some(*session)
                    }
                    Effect::ClearSession { session, .. } => {
                        self.app.update(Update::ClearResult { session: *session, revision: None, released: false });
                        Some(*session)
                    }
                    Effect::DeleteSession { session } => {
                        self.app.update(Update::DeleteResult { session: *session, deleted: false });
                        Some(*session)
                    }
                    Effect::Agent(cmd) => {
                        match &cmd.command {
                            syntra_core::command::AgentCommand::ResolveApproval { id, .. } => self.app.update(Update::ApprovalNotSent { session: cmd.session, id: *id }),
                            syntra_core::command::AgentCommand::ChangePermission { request, .. } => self.app.update(Update::CommandResult { session: cmd.session, connection: cmd.connection, request: *request, rows: None }),
                            _ => {}
                        }
                        Some(cmd.session)
                    }
                    Effect::AttachFiles { session, .. } | Effect::StorePastedImage { session, .. } => {
                        self.app.update(Update::Attached { session: *session, attachments: Vec::new() });
                        None
                    }
                    Effect::GalleryIndex { request, .. } => {
                        self.app.update(Update::GalleryIndex { request: *request, entries: None });
                        None
                    }
                    Effect::GalleryPage { request, .. } => {
                        self.app.update(Update::GalleryPage { request: *request, pictures: vec![] });
                        None
                    }
                    Effect::DecodeImage { key, .. } => {
                        self.app.update(Update::Image { key: *key, image: Err(message.clone()) });
                        None
                    }
                    Effect::OpenResource { action: syntra_ui::effect::OpenAction::Preview(key), .. } => {
                        self.app.update(Update::Preview { key: *key, preview: syntra_ui::effect::FilePreview::Failed(message.clone()) });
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
            self.app.update(Update::Failure {
                session: None, message: phrase!("Syntra’s background service stopped. Restart Syntra to reconnect.", "Фоновая служба Syntra остановилась. Перезапустите Syntra для восстановления связи.").into()
            });
            return;
        }
        while let Some(effect) = self.waiting.pop_front() {
            if let Some(refused) = runtime.offer(effect) {
                self.waiting.push_front(refused);
                break;
            }
        }
        let shown = self.shown && !self.hidden;
        self.next_visible.clear();
        self.next_visible.extend(self.app.visible_session_ids());
        if (shown != self.visible.0 || self.next_visible != self.visible.1) && runtime.visible_with_drafts(shown, self.next_visible.clone(), self.app.draft_session_ids()).is_ok() {
            self.visible.0 = shown;
            std::mem::swap(&mut self.visible.1, &mut self.next_visible);
        }
    }

    fn sync_monitor(&mut self) {
        let enabled = self.loaded && self.runtime.is_some() && self.shown && !self.hidden && self.app.show_process_usage();
        if self.monitoring == enabled {
            return;
        }
        self.monitoring = enabled;
        self.monitor = None;
        self.app.set_process_usage(None);
        if enabled {
            if let (Some(hosts), Some(waker)) = (&self.hosts, &self.waker) {
                match Monitor::start(hosts.clone(), waker.clone()) {
                    Ok(monitor) => self.monitor = Some(monitor),
                    Err(_) => self.app.set_process_usage(Some(syntra_ui::model::ProcessUsage { partial: true, ..Default::default() })),
                }
            }
        }
    }

    #[cfg(target_os = "linux")]
    fn open_diagnostics(&self, folder: &'static Path, _: &mut dyn WindowCx) {
        let publish = self.runtime.as_ref().map(Runtime::publisher);
        syntra_gfx::diagnostics::folder_opened(true);
        let failed = move || {
            syntra_gfx::diagnostics::folder_opened(false);
            if let Some(publish) = &publish {
                let message = phrase!("The log folder did not open. Check your file manager and install xdg-desktop-portal or xdg-utils.", "Папка журналов не открылась. Проверьте файловый менеджер и установите xdg-desktop-portal или xdg-utils.");
                publish(Update::Failure { session: None, message: message.into() });
            }
        };
        let late = failed.clone();
        let started = thread::Builder::new().name("syntra-open-folder".into()).spawn(move || {
            if !syntra_linux::open_path(folder, late.clone()) {
                late();
            }
        });
        if started.is_err() {
            failed();
        }
    }

    #[cfg(not(target_os = "linux"))]
    fn open_diagnostics(&self, folder: &'static Path, cx: &mut dyn WindowCx) {
        syntra_gfx::diagnostics::folder_opened(cx.open_path(folder));
    }

    fn settle(&mut self, cx: &mut dyn WindowCx) {
        #[cfg(windows)]
        if self.loaded && !self.hidden && syntra_gfx::diagnostics::take_interrupted() {
            let message = phrase!("Syntra closed unexpectedly last time. Check your recent messages and drafts.", "В прошлый раз Syntra завершилась неожиданно. Проверьте последние сообщения и черновики.");
            self.app.update(Update::Failure { session: None, message: message.into() });
            cx.request_frame();
        }
        if self.close_pending && (self.initialized || self.boot.is_none() && self.runtime.is_none()) {
            self.close_pending = false;
            self.close_window(cx);
        }
        if let Some(window) = self.pending_window.take().filter(|_| !self.detached && !self.close_pending) {
            syntra_gfx::diagnostics::event("window.startup_restore", 0);
            cx.restore_placement(window);
            cx.request_frame();
        }
        if let Some(folder) = syntra_gfx::diagnostics::take_folder() {
            self.open_diagnostics(folder, cx);
        }
        if self.app.drain_background() || !self.shown && self.runtime.is_some() && self.updates.as_ref().is_some_and(|rx| !rx.is_empty()) {
            if let Some(waker) = &self.waker {
                waker.wake();
            }
        }
        if !cfg!(windows) && self.detached && !self.app.should_hide() {
            if self.runtime.is_none() || !self.owner.as_ref().is_some_and(crate::owner::Owner::ready) {
                self.reattach("", cx);
            } else if !self.app.has_managed_work() && self.updates.as_ref().is_none_or(Receiver::is_empty) && self.waiting.is_empty() {
                self.app.event(Event::CloseRequested, cx);
            }
        }
        self.deliver();
        if self.app.should_hide() && !self.hidden {
            self.hidden = true;
            if self.detached {
                cx.background_indicator(None);
                self.detached = false;
            }
            self.owner = None;
            cx.hide();
        }
        self.sync_monitor();
        self.follow_reminders();
        if let Some(desktop) = &mut self.desktop {
            desktop.post(&mut self.app, self.waker.as_ref());
            if let Some(token) = desktop.receive(&mut self.app, cx) {
                syntra_gfx::diagnostics::event("window.activate_toast", 0);
                self.reattach(&token, cx);
            }
        }
        self.app.flush_window(cx);
    }
}

impl Application for Shell {
    const MANAGES_FRAME: bool = true;

    fn prefers_hardware(&self) -> bool {
        self.visible.1.iter().any(|&id| self.app.has_history(id))
    }

    fn start(&mut self, waker: Arc<dyn Waker>, _cx: &mut dyn WindowCx) {
        syntra_gfx::diagnostics::wake_with(waker.clone());
        if let Some(owner) = &mut self.owner {
            if owner.listen(waker.clone()).is_err() {
                self.owner = None;
            }
        }
        self.waker = Some(waker.clone());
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
        let outlets = Outlets { updates, finished, asks, boot, waker, russian_system: self.russian_system };
        let loader = self.loader.take().unwrap_or_else(prepare);
        match loader.and_then(|sender| sender.try_send(outlets).map_err(|_| std::io::Error::from(std::io::ErrorKind::BrokenPipe))) {
            Ok(()) => self.boot = Some(boot_rx),
            Err(error) => self.app.hold(Some(self.startup_text(&Error::from(error).context(phrase!("Could not start Syntra’s background service.", "Не удалось запустить фоновую службу Syntra.")).to_string()))),
        }
    }

    fn event(&mut self, event: Event, cx: &mut dyn WindowCx) {
        if !self.hidden
            && matches!(
                event,
                Event::CloseRequested
                    | Event::SessionEnding
                    | Event::MouseDown { .. }
                    | Event::Key { pressed: true, .. }
                    | Event::Text(_)
                    | Event::Preedit(_)
                    | Event::Commit(_)
                    | Event::Clipboard { .. }
                    | Event::Picked { .. }
                    | Event::Files { .. }
                    | Event::Dictated { .. }
                    | Event::A11yInvoke(_)
                    | Event::A11ySetValue { .. }
            )
        {
            if let Some(port) = &mut self.updater {
                port.interrupt_restart();
            }
        }
        match event {
            Event::Picked { token: SAVE_TOKEN, paths } => match paths.first() {
                Some(path) => self.save(path),
                None => self.saving = None,
            },
            Event::PickFailed { token: SAVE_TOKEN } => {
                self.saving = None;
                self.app.dialog_unavailable();
                cx.request_frame();
            }
            Event::Wake => self.receive(cx),
            Event::CloseRequested => self.close_window(cx),
            Event::TrayOpen if self.detached => self.reattach("", cx),
            Event::Visible(true) if !cfg!(windows) && self.detached => self.reattach("", cx),
            Event::Visible(true) if self.detached => syntra_gfx::diagnostics::event("window.ignored_resize", 0),
            _ if !self.initialized && !self.startup_event(&event) => {}
            other => {
                if matches!(other, Event::Focus(true) | Event::Visible(true)) {
                    self.follow_clock();
                }
                if let Event::Visible(shown) = other {
                    self.shown = shown;
                    self.kept &= !shown;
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
                gfx.begin(Default::default());
                return FrameOutcome { next: waiting, ..Default::default() };
            }
            if waiting.is_none() {
                self.app.hold(Some(syntra_core::phrase::pick(syntra_core::phrase!("Opening your chats…", "Открываю ваши чаты…"), self.russian).into_owned()));
            }
        }
        let countdown = self.app.update_countdown(info.now, self.initialized && info.focused && self.shown && !self.hidden && !self.detached);
        let mut outcome = self.app.frame(gfx, info);
        if let Some(left) = countdown {
            outcome.next = Some(outcome.next.map_or(left, |next| next.min(left)));
        }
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
        if self.close_pending && self.initialized {
            if let Some(waker) = &self.waker {
                waker.wake();
            }
        }
        self.sync_monitor();
        if self.drain_updates() {
            outcome.next = Some(Duration::ZERO);
        }
        if let Some(desktop) = &mut self.desktop {
            desktop.post(&mut self.app, self.waker.as_ref());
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
    fn accessibility_if_changed(&mut self, previous: &Tree) -> Option<Tree> {
        self.app.accessibility_if_changed(previous)
    }

    fn stop(&mut self) {
        self.monitor = None;
        if let Some(port) = self.updater.take() {
            if port.restarting && self.app.shutdown_complete() {
                if let Some(runtime) = self.runtime.take() {
                    port.shutdown(runtime);
                }
            }
        }
        if let Some(runtime) = &self.runtime {
            let _ = runtime.finish(std::mem::take(&mut self.waiting));
            self.updates = None;
        }
    }
}

#[cfg(test)]
mod tests;
