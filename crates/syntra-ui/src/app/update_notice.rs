use super::*;
use notification::{Button, Card, Category, Dismiss, Icon, Id, Level, Metadata, Progress, Source, Tone};
use syntra_core::update::{Phase, Request, Status};

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub(super) enum Subject {
    Syntra(String),
    Provider(u64),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub(super) enum Op {
    Close,
    Later,
    Notes,
    Run(Request),
    Review,
    Install,
    Retry,
    Cancel(u64),
}

#[derive(Default)]
pub(super) struct Notice {
    dismissed: bool,
    submitted: Option<Request>,
    manual: bool,
    pub countdown: Option<u128>,
}

impl Notice {
    pub fn observe(&mut self, before: &Status, status: &Status) {
        if before.checked != status.checked || before.release.as_ref().map(|r| &r.version) != status.release.as_ref().map(|r| &r.version) {
            self.dismissed = false;
            self.manual = false;
        }
        if before != status || self.submitted == Some(Request::Restart) || matches!(status.phase, Phase::Retry(..) | Phase::Failed(_)) {
            self.submitted = None;
        }
    }

    pub fn submitted(&mut self, request: Request) {
        self.submitted = Some(request);
        if matches!(request, Request::Install | Request::Download | Request::WhenSafe) {
            self.dismissed = false;
            self.manual = true;
        }
    }
}

pub(super) enum State {
    Available { install: Option<Op>, required: Option<String> },
    Running { detail: String, progress: Progress, cancel: Option<Op> },
    Ready { detail: String, restart: Op },
    Failed { detail: String, retry: Op },
    Success,
}

pub(super) struct Template {
    pub subject: Subject,
    pub source: Source,
    pub name: String,
    pub icon: Option<Icon>,
    pub current: Option<String>,
    pub latest: Option<String>,
    pub environment: Option<String>,
    pub release: Option<String>,
    pub state: State,
}

impl Template {
    pub fn card(self, lang: Lang) -> Card {
        let say = |en: &'static str, ru: &'static str| if lang.0 { ru } else { en };
        let name = &self.name;
        let action = |op| Action::UpdateNotice(self.subject.clone(), op);
        let mut actions = Vec::new();
        let mut button = |label: &str, op, tone| actions.push(Button::new(label, action(op), tone));
        let mut progress = None;
        let mut severity = Level::Info;
        let (title, body) = match self.state {
            State::Available { install, required } => {
                if self.release.is_some() {
                    button(say("What’s new", "Что нового"), Op::Notes, Tone::Link);
                }
                button(say("Later", "Позже"), Op::Later, Tone::Quiet);
                if let Some(op) = install {
                    button(say("Update", "Обновить"), op, Tone::Primary);
                } else {
                    button(say("Open settings", "Открыть настройки"), Op::Review, Tone::Primary);
                }
                let title = if required.is_some() {
                    severity = Level::Warning;
                    if lang.0 {
                        format!("Обновите {name}")
                    } else {
                        format!("Update {name}")
                    }
                } else if lang.0 {
                    format!("Доступно обновление {name}")
                } else {
                    format!("{name} update available")
                };
                (title, required)
            }
            State::Running { detail, progress: stage, cancel } => {
                progress = Some(stage);
                if let Some(op) = cancel {
                    let label = if op == Op::Run(Request::CancelPlan) { say("Cancel restart", "Отменить перезапуск") } else { say("Cancel", "Отменить") };
                    button(label, op, Tone::Quiet);
                }
                (if lang.0 { format!("Обновление {name}") } else { format!("Updating {name}") }, Some(detail))
            }
            State::Ready { detail, restart } => {
                button(say("Later", "Позже"), Op::Later, Tone::Quiet);
                let label = if restart == Op::Run(Request::WhenSafe) { say("When tasks finish", "После завершения задач") } else { say("Restart", "Перезапустить") };
                button(label, restart, Tone::Primary);
                (if lang.0 { format!("Обновление {name} готово") } else { format!("{name} update ready") }, Some(detail))
            }
            State::Failed { detail, retry } => {
                severity = Level::Error;
                button(say("Details", "Подробнее"), Op::Review, Tone::Link);
                button(say("Retry", "Повторить"), retry, Tone::Primary);
                (if lang.0 { format!("Не удалось обновить {name}") } else { format!("Could not update {name}") }, Some(detail))
            }
            State::Success => {
                severity = Level::Success;
                (if lang.0 { format!("Обновление {name} установлено") } else { format!("{name} updated") }, None)
            }
        };
        Card {
            id: Id::Update(self.source.clone(), self.latest.clone().unwrap_or_default()),
            category: Category::Update,
            severity,
            source: self.source,
            title,
            body,
            icon: self.icon.unwrap_or(Icon::Update),
            metadata: Some(Metadata { current: self.current, latest: self.latest, environment: self.environment }),
            progress,
            actions,
            dismiss: Dismiss::Action(action(Op::Close)),
        }
    }
}

fn release_link(version: &str) -> Option<String> {
    syntra_core::maintenance::version(version)?;
    Some(format!("{}/releases/tag/v{version}", env!("CARGO_PKG_REPOSITORY")))
}

impl App {
    pub(super) fn restart_countdown_active(&self) -> bool {
        self.update_notice.countdown.is_some()
    }

    fn syntra_template(&self) -> Option<Template> {
        let countdown = self.update_notice.countdown;
        let status = &self.updates;
        if countdown.is_none() && (self.update_notice.dismissed || !self.auto_updates() && !self.update_notice.manual) {
            return None;
        }
        let lang = self.lang();
        let say = |en: &'static str, ru: &'static str| if lang.0 { ru } else { en };
        let version = status.release.as_ref().map(|r| r.version.clone());
        if version.is_none() && countdown.is_none() {
            return None;
        }
        let primary = || self.update_action().1.map(Op::Run);
        let running = |detail, cancel| State::Running { detail, progress: Progress::Indeterminate, cancel };
        let state = match status.phase {
            Phase::Idle | Phase::Current | Phase::Checking => return None,
            Phase::Available => State::Available { install: status.obstacle.is_none().then_some(Op::Run(Request::Install)), required: None },
            Phase::Downloading { received, total } => {
                let progress = if total > 0 { Progress::Fraction(received.min(total) as f32 / total as f32) } else { Progress::Indeterminate };
                let detail = say("Downloading…", "Загрузка…").into();
                State::Running { detail, progress, cancel: Some(Op::Run(Request::Cancel)) }
            }
            Phase::Verifying => running(say("Verifying signature…", "Проверка подписи…").into(), None),
            Phase::Preparing => running(say("Preparing update…", "Подготовка обновления…").into(), None),
            Phase::Scheduled => {
                let detail = match countdown {
                    Some(seconds) if lang.0 => format!("Перезапуск через {seconds} с · Esc для отмены"),
                    Some(seconds) => format!("Restarting in {seconds}s · Esc to cancel"),
                    None => say("Syntra will restart 10 seconds after your tasks finish.", "Syntra перезапустится через 10 секунд после завершения задач.").into(),
                };
                running(detail, Some(Op::Run(Request::CancelPlan)))
            }
            Phase::Retry(_, error) | Phase::Failed(error) => {
                let detail = format!("{} · {}", preferences::update_failure(error, lang), preferences::update_recovery(error, lang));
                State::Failed { detail, retry: primary()? }
            }
            Phase::RolledBack => State::Failed { detail: say("The previous version was restored.", "Восстановлена предыдущая версия.").into(), retry: primary()? },
            Phase::Ready | Phase::Deferred => {
                let restart = primary()?;
                let detail = if restart == Op::Run(Request::WhenSafe) {
                    say("Syntra will wait until all tasks finish.", "Syntra дождётся завершения задач.")
                } else {
                    say("Syntra will reopen your tabs after restarting.", "После перезапуска Syntra восстановит вкладки.")
                };
                State::Ready { detail: detail.into(), restart }
            }
        };
        Some(Template {
            subject: Subject::Syntra(version.clone().unwrap_or_default()),
            source: Source::Syntra,
            name: "Syntra".into(),
            icon: Some(Icon::Syntra),
            current: Some(env!("CARGO_PKG_VERSION").into()),
            release: version.as_deref().and_then(release_link),
            latest: version,
            environment: None,
            state,
        })
    }

    pub(super) fn update_cards(&self) -> Vec<Card> {
        let mut cards = Vec::new();
        if let Some(template) = self.syntra_template() {
            let mut card = template.card(self.lang());
            if self.restart_countdown_active() {
                card.dismiss = Dismiss::Locked;
            }
            cards.push(card);
        }
        cards.extend(self.provider_templates().into_iter().map(|template| template.card(self.lang())));
        cards
    }

    pub(super) fn notice_action(&mut self, subject: &Subject, op: Op) {
        if self.closing || self.done || !self.notification_host.owns(&Action::UpdateNotice(subject.clone(), op)) {
            return;
        }
        let template = match subject {
            Subject::Syntra(_) => self.syntra_template(),
            Subject::Provider(_) => self.provider_templates().into_iter().find(|t| t.subject == *subject),
        };
        let Some(template) = template.filter(|t| t.subject == *subject) else { return };
        let release = template.release.clone();
        let card = template.card(self.lang());
        if op != Op::Close && !card.actions.iter().any(|b| b.enabled && b.action == Action::UpdateNotice(subject.clone(), op)) {
            return;
        }
        match (subject, op) {
            (_, Op::Notes) => {
                if let Some(url) = release {
                    self.effects.push(Effect::OpenUrl { url });
                }
            }
            (Subject::Provider(id), _) => self.resolve_provider_offer(*id, op),
            (Subject::Syntra(_), Op::Later | Op::Close) if !self.restart_countdown_active() => self.update_notice.dismissed = true,
            (Subject::Syntra(_), Op::Review) => {
                self.show(Panel::Settings, Rect::default());
                self.start_category(preferences::Page::About);
            }
            (Subject::Syntra(_), Op::Run(request)) if self.update_notice.submitted.is_none() && !self.effects.iter().any(|e| matches!(e, Effect::Update(_))) => {
                self.execute_update(request);
            }
            _ => {}
        }
    }
}
