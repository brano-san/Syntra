use super::*;
use crate::app::notification::{Icon, Progress, Source};
use crate::app::update_notice::{Op, State, Subject, Template};
use syntra_core::maintenance::{preview_version, version};

pub(super) struct Offer {
    request: u64,
    installed: String,
    latest: Option<String>,
    required: bool,
    started: bool,
}

impl Offer {
    pub(super) fn from_report(provider: ProviderKind, request: u64, report: &Report) -> Option<Self> {
        let installed = report.installed.as_ref()?;
        if version(installed).is_none() && preview_version(installed).is_none() {
            return None;
        }
        let required = report.requires_update(provider);
        let release = matches!(report.issue, None | Some(Issue::Manual)) && report.available();
        if !required && !release {
            return None;
        }
        let latest = report.latest.as_ref().filter(|v| release && !provider.cli_below_minimum(v)).cloned();
        Some(Self { request, installed: installed.clone(), latest, required, started: false })
    }

    pub(super) fn cancelled(&mut self) {
        self.started = false;
        self.request = token();
    }

    pub(super) fn for_update(request: u64, ticket: &Ticket) -> Self {
        Self { request, installed: ticket.installed.clone(), latest: Some(ticket.latest.clone()), required: ticket.provider.cli_below_minimum(&ticket.installed), started: true }
    }
}

pub(super) const INTERVAL: Duration = Duration::from_secs(24 * 3600);

pub(super) fn installation(setup: &ProviderSetup) -> Option<(&str, Option<&str>)> {
    match setup {
        ProviderSetup::Ready { executable, version, .. } | ProviderSetup::SignedOut { executable, version, .. } => Some((executable, version.as_deref())),
        _ => None,
    }
}

impl Entry {
    fn invalidate(&mut self, effects: &mut Vec<Effect>) {
        if let Some((request, Stage::Download)) = self.pending {
            effects.push(Effect::CancelNpmDownload(request));
            self.pending = None;
            self.cancelling = false;
        }
        self.invalidate_check();
    }

    pub(super) fn invalidate_check(&mut self) {
        if matches!(self.pending, Some((_, Stage::Background))) {
            self.pending = None;
        }
        self.next_check = None;
        self.offer = None;
        if !self.installing() && !self.updating() && !self.verifying && self.failure.is_none() && !self.updated {
            self.report = None;
        }
    }

    pub(super) fn background_result(&mut self, provider: ProviderKind, request: u64, result: Result<Box<Report>, MaintenanceFailure>) {
        self.offer = None;
        self.report = None;
        let Ok(report) = result else { return };
        self.failure = None;
        self.installer = None;
        self.offer = Offer::from_report(provider, request, &report);
        self.updated = false;
        self.report = Some(report);
    }
}

impl Applications {
    pub(in crate::app) fn invalidate_target(&mut self, target: &Target, effects: &mut Vec<Effect>) {
        for ((_, t), entry) in &mut self.0 {
            if t == target {
                entry.invalidate(effects);
            }
        }
    }

    pub(in crate::app) fn invalidate_provider(&mut self, provider: ProviderKind, effects: &mut Vec<Effect>) {
        for ((p, _), entry) in &mut self.0 {
            if *p == provider {
                entry.invalidate(effects);
            }
        }
    }
}

impl App {
    fn provider_host_ready(&self, target: &Target) -> bool {
        matches!(self.hosts.get(target), Some(HostStatus::Ready(facts)) if target.accepts(None, facts).is_ok())
    }

    pub(in crate::app) fn schedule_provider_checks(&mut self) {
        let start = Instant::now() + Duration::from_secs(5);
        self.provider_scan = Some(self.provider_scan.map_or(start, |deadline| deadline.min(start)));
    }

    pub(in crate::app) fn provider_update_tick(&mut self, now: Instant) -> Option<Duration> {
        if self.closing || self.done || self.navigation.hidden {
            return None;
        }
        let deadline = self.provider_scan?;
        if now < deadline {
            return Some(deadline - now);
        }
        self.provider_scan = None;
        self.maintenance.0.retain(|(_, target), entry| entry.pending.is_some() || self.targets.contains(target));
        if self.maintenance.0.values().any(|entry| entry.pending.is_some() || entry.verifying) {
            let delay = Duration::from_secs(5);
            self.provider_scan = Some(now + delay);
            return Some(delay);
        }
        let online = self.settings.check_provider_updates();
        for target in &self.targets {
            if !self.provider_host_ready(target) {
                continue;
            }
            for provider in self.settings.enabled_providers() {
                let setup = self.setup.get(&(provider, target.clone(), None));
                let eligible = match setup {
                    Some(ProviderSetup::Ready { .. } | ProviderSetup::SignedOut { .. } | ProviderSetup::Incompatible { .. } | ProviderSetup::Failed { .. }) => true,
                    None | Some(ProviderSetup::Unknown) => online && !provider.managed_cli(),
                    _ => false,
                };
                if !eligible {
                    continue;
                }
                let entry = self.maintenance.0.entry((provider, target.clone())).or_default();
                if entry.expanded || self.settings.npm_repairs.iter().any(|r| r.provider == provider && r.target == *target) {
                    continue;
                }
                if let Some((next, _)) = entry.next_check.filter(|(next, checked_online)| *next > now && (!online || *checked_online)) {
                    self.provider_scan = Some(self.provider_scan.map_or(next, |deadline| deadline.min(next)));
                    continue;
                }
                let request = token();
                entry.next_check = Some((now + INTERVAL, online));
                entry.pending = Some((request, Stage::Background));
                self.effects.push(Effect::Maintain { request, target: target.clone(), provider, install: (!online).then_some(Operation::Version) });
                return None;
            }
        }
        self.provider_scan.map(|deadline| deadline.saturating_duration_since(now))
    }

    fn offer_ticket(&self, provider: ProviderKind, target: &Target) -> Option<&Ticket> {
        let ticket = self.maintenance.ticket(provider, target)?;
        let known = self.setup.get(&(provider, target.clone(), None)).and_then(installation);
        let busy = self.chats.values().any(|chat| chat.meta.provider == provider && chat.meta.root.target == *target && (chat.status.connection.is_some() || chat.pending.is_some() || chat.status.turn.is_some() || chat.workers.active() != Default::default()));
        (!busy && !self.sign_in.running(&QuotaScope { provider, target: target.clone(), login: None }) && known.is_none_or(|(exe, _)| exe == ticket.executable)).then_some(ticket)
    }

    fn provider_stage(&self, provider: ProviderKind, target: &Target, entry: &Entry, offer: &Offer) -> State {
        let ru = self.lang().0;
        let say = |en: &'static str, text: &'static str| if ru { text } else { en };
        if let Some((request, stage)) = entry.pending.filter(|_| !entry.inspecting) {
            let detail = match stage {
                Stage::Download => say("Downloading npm packages…", "Загрузка пакетов npm…"),
                Stage::Install => say("Installing and verifying the CLI…", "Установка и проверка CLI…"),
                Stage::Background | Stage::Check => say("Checking for updates…", "Поиск обновлений…"),
            };
            return State::Running { detail: detail.into(), progress: Progress::Indeterminate, cancel: (stage == Stage::Download).then_some(Op::Cancel(request)) };
        }
        if entry.updated {
            return State::Success;
        }
        if offer.started {
            let issue = entry.report.as_deref().and_then(|r| r.issue.as_ref());
            let detail = match (entry.failure, issue) {
                (Some(MaintenanceFailure::InUse), _) => say("Finish active sessions before retrying.", "Завершите активные сеансы и повторите попытку."),
                (Some(MaintenanceFailure::Busy), _) => say("Another operation is in progress.", "Выполняется другая операция."),
                (Some(MaintenanceFailure::Permission), _) => say("Check installation permissions.", "Проверьте права на установку."),
                (_, Some(Issue::NpmDownload | Issue::Network)) => say("Check your connection and try again.", "Проверьте соединение и повторите попытку."),
                (_, Some(Issue::Changed)) => say("The installation or release changed. Check again.", "Установка или выпуск изменились. Проверьте ещё раз."),
                (_, Some(Issue::NpmTimeout { .. } | Issue::NpmInterrupted { .. })) => say("Open settings for recovery instructions.", "Инструкции по восстановлению доступны в настройках."),
                _ => say("Could not verify the installed version.", "Не удалось подтвердить установленную версию."),
            };
            return State::Failed { detail: detail.into(), retry: Op::Retry };
        }
        let required = offer.required.then(|| {
            let minimum = provider.cli_support().minimum;
            let impact = if matches!(self.setup.get(&(provider, target.clone(), None)), Some(ProviderSetup::Incompatible { .. })) {
                say("The CLI is incompatible. Connection is blocked.", "CLI несовместим. Подключение невозможно.")
            } else {
                say("Some features may be unavailable.", "Часть функций может быть недоступна.")
            };
            if ru {
                format!("Для Syntra нужна версия {minimum} или новее. {impact}")
            } else {
                format!("Syntra requires {minimum} or newer. {impact}")
            }
        });
        State::Available { install: self.offer_ticket(provider, target).map(|_| Op::Install), required }
    }

    pub(in crate::app) fn provider_templates(&self) -> Vec<Template> {
        let mut offers = self
            .maintenance
            .0
            .iter()
            .filter_map(|((provider, target), entry)| {
                let offer = entry.offer.as_ref()?;
                if !self.settings.enabled(*provider) || !self.targets.contains(target) || !self.provider_host_ready(target) || (!offer.started && !offer.required && !self.settings.check_provider_updates()) {
                    return None;
                }
                Some((*provider, target, entry, offer))
            })
            .collect::<Vec<_>>();
        offers.sort_by_key(|(_, _, _, offer)| (!offer.started, !offer.required, offer.request));
        offers
            .into_iter()
            .map(|(provider, target, entry, offer)| {
                let environment = match target {
                    Target::Local => self.lang().target(target),
                    Target::Wsl(wsl) => format!("WSL · {}", wsl.distro),
                };
                Template {
                    subject: Subject::Provider(offer.request),
                    source: Source::Provider(provider, target.clone()),
                    name: provider.update_name().into(),
                    icon: Some(Icon::Provider(provider)),
                    current: Some(offer.installed.clone()),
                    latest: offer.latest.clone(),
                    environment: Some(environment),
                    release: None,
                    state: self.provider_stage(provider, target, entry, offer),
                }
            })
            .collect()
    }

    pub(in crate::app) fn resolve_provider_offer(&mut self, request: u64, op: Op) {
        let Some(((provider, target), entry)) = self.maintenance.0.iter().find(|(_, e)| e.offer.as_ref().is_some_and(|offer| offer.request == request)) else { return };
        let (provider, target) = (*provider, target.clone());
        match op {
            Op::Install => {
                let Some(ticket) = self.offer_ticket(provider, &target).cloned() else { return };
                self.maintain_provider_at(provider, target, Some(Operation::Update(Box::new(ticket))));
                return;
            }
            Op::Cancel(id) if entry.pending == Some((id, Stage::Download)) => {
                self.cancel_npm_download(id);
                return;
            }
            Op::Retry if entry.pending.is_none() => {
                let mut offer = self.maintenance.0.get_mut(&(provider, target.clone())).and_then(|e| e.offer.take());
                if let Some(ref mut offer) = offer {
                    offer.request = token();
                }
                self.maintain_provider_at(provider, target.clone(), None);
                if let Some(entry) = self.maintenance.0.get_mut(&(provider, target)) {
                    entry.offer = offer;
                }
                return;
            }
            Op::Later | Op::Close | Op::Review => {
                if let Some(entry) = self.maintenance.0.get_mut(&(provider, target.clone())) {
                    entry.offer = None;
                }
            }
            _ => return,
        }
        if op == Op::Review {
            self.show(Panel::Settings, Rect::default());
            self.start_category(Page::Providers);
            self.preferences.environment = Some(target);
            self.settings_route(Page::Providers, Route::Provider(provider));
            if let Some(popup) = self.popup.as_mut() {
                if let Some(index) = popup.entries.iter().position(|row| matches!(row.action, A::Setting(Setting::CheckVersion(p) | Setting::Menu(Select::Provider(FieldKind::Application(p)))) if p == provider)) {
                    popup.selected = index;
                    popup.reveal = true;
                }
            }
        }
    }
}
