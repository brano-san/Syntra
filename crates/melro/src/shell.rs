use crate::boot::{Boot, Outlets, begin};
use crate::desktop::{Ask, save_copy};
use crate::hosts::Hosts;
use crate::locale;
use crate::runtime::Runtime;
use crossbeam_channel::{Receiver, unbounded};
use melro_core::ids::SessionId;
use melro_core::target::TargetPath;
use melro_gfx::a11y::Tree;
use melro_gfx::input::{Event, HitArea};
use melro_gfx::shell::{Application, FrameInfo, FrameOutcome, Waker, WindowCx};
use melro_gfx::text::{Gfx, TextBackend};
use melro_ui::app::App;
use melro_ui::effect::{Effect, Update};
use std::collections::{HashSet, VecDeque};
use std::path::Path;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

const SAVE_TOKEN: u64 = u64::MAX;
const RETRY: Duration = Duration::from_millis(4);

pub struct Shell {
    app: App,
    runtime: Option<Runtime>,
    hosts: Option<Hosts>,
    updates: Option<Receiver<Update>>,
    asks: Option<Receiver<Ask>>,
    boot: Option<Receiver<Boot>>,
    waiting: VecDeque<Effect>,
    saving: Option<TargetPath>,
    visible: (bool, HashSet<SessionId>),
    shown: bool,
    hidden: bool,
}

impl Shell {
    pub fn new(russian_system: bool) -> Self {
        Self { app: App::new(russian_system), runtime: None, hosts: None, updates: None, asks: None, boot: None, waiting: VecDeque::new(), saving: None, visible: Default::default(), shown: true, hidden: false }
    }

    fn follow_clock(&mut self) {
        let seconds = locale::utc_offset_seconds();
        self.app.set_utc_offset(Duration::from_secs(seconds.unsigned_abs()), seconds < 0);
    }

    fn receive(&mut self, cx: &mut dyn WindowCx) {
        match self.boot.as_ref().and_then(|boot| boot.try_recv().ok()) {
            Some(Boot::Running(runtime, hosts)) => {
                self.runtime = Some(runtime);
                self.hosts = Some(hosts);
                self.boot = None;
            }
            Some(Boot::Failed(message)) => {
                self.app.update(Update::Failure { session: None, message });
                self.boot = None;
                cx.request_frame();
            }
            None => {}
        }
        if let Some(runtime) = &self.runtime {
            runtime.begin_drain();
        }
        if let Some(updates) = &self.updates {
            while self.app.accepts_updates() {
                let Ok(update) = updates.try_recv() else { break };
                self.app.update(update);
                cx.request_frame();
            }
        }
        while let Some(ask) = self.asks.as_ref().and_then(|asks| asks.try_recv().ok()) {
            match ask {
                Ask::CopyPng(png) => {
                    cx.set_clipboard_png(&png);
                }
                Ask::SaveAs { source, name } => {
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
        if let Err(error) = started {
            self.app.update(Update::Failure { session: None, message: error.to_string() });
        }
    }

    fn deliver(&mut self) {
        self.waiting.extend(self.app.take_effects());
        let Some(runtime) = &self.runtime else {
            if self.boot.is_none() && self.waiting.iter().any(|effect| matches!(effect, Effect::Shutdown)) {
                self.waiting.clear();
                self.app.update(Update::ShutdownComplete { left_running: Some(0) });
            }
            return;
        };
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
        let (updates, updates_rx) = unbounded();
        let (asks, asks_rx) = unbounded();
        let (boot, boot_rx) = unbounded();
        self.updates = Some(updates_rx);
        self.asks = Some(asks_rx);
        self.follow_clock();
        match begin(Outlets { updates, asks, boot, waker }) {
            Ok(()) => self.boot = Some(boot_rx),
            Err(error) => self.app.update(Update::Failure { session: None, message: error.to_string() }),
        }
    }

    fn event(&mut self, event: Event, cx: &mut dyn WindowCx) {
        match event {
            Event::Picked { token: SAVE_TOKEN, paths } => match paths.first() {
                Some(path) => self.save(path),
                None => self.saving = None,
            },
            Event::Wake => self.receive(cx),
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
        let mut outcome = self.app.frame(gfx, info);
        self.deliver();
        if !self.waiting.is_empty() && self.runtime.is_some() {
            outcome.next = Some(outcome.next.map_or(RETRY, |next| next.min(RETRY)));
        }
        outcome
    }

    fn accessibility(&mut self) -> Option<Tree> {
        self.app.accessibility()
    }

    fn stop(&mut self) {
        if let Some(runtime) = &self.runtime {
            let _ = runtime.effect(Effect::Shutdown);
        }
    }
}
