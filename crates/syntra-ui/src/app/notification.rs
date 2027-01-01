use super::*;
use crate::theme::NotificationTheme;
use std::hash::{DefaultHasher, Hash, Hasher};

mod card;
mod stack;
#[cfg(test)]
mod tests;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum Source {
    Syntra,
    Provider(ProviderKind, Target),
    System,
    Chat(SessionId),
    Quota,
    Workspace,
    #[cfg(test)]
    Sample(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum Id {
    Update(Source, String),
    Message(u64),
    Quota(u64),
    Copy(u64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Category {
    Update,
    Message,
    Reminder,
    Operation,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(super) enum Level {
    #[default]
    Info,
    Success,
    Warning,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Icon {
    Update,
    Provider(ProviderKind),
    Syntra,
    Info,
    Success,
    Warning,
    Error,
}

#[derive(Clone, Debug)]
pub(super) struct Metadata {
    pub current: Option<String>,
    pub latest: Option<String>,
    pub environment: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Progress {
    Indeterminate,
    Fraction(f32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tone {
    Link,
    Quiet,
    Primary,
}

#[derive(Clone, Debug)]
pub(super) struct Button {
    pub label: String,
    pub action: Action,
    pub tone: Tone,
    pub enabled: bool,
}

impl Button {
    pub fn new(label: impl Into<String>, action: Action, tone: Tone) -> Self {
        Self { label: label.into(), action, tone, enabled: true }
    }
}

#[derive(Clone, Debug)]
pub(super) enum Dismiss {
    Action(Action),
    Timed(Instant),
    Locked,
}

impl Dismiss {
    fn action(&self, id: &Id) -> Option<Action> {
        match self {
            Self::Action(a) => Some(a.clone()),
            Self::Timed(_) => Some(Action::CloseNotification(id.clone())),
            Self::Locked => None,
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct Card {
    pub id: Id,
    pub category: Category,
    pub severity: Level,
    pub source: Source,
    pub title: String,
    pub body: Option<String>,
    pub icon: Icon,
    pub metadata: Option<Metadata>,
    pub progress: Option<Progress>,
    pub actions: Vec<Button>,
    pub dismiss: Dismiss,
}

pub(super) fn identity(value: impl Hash) -> u64 {
    let mut hash = DefaultHasher::new();
    value.hash(&mut hash);
    hash.finish()
}

impl Card {
    pub fn message(source: Source, severity: Level, title: String, until: Instant) -> Self {
        let icon = match severity {
            Level::Success => Icon::Success,
            Level::Warning => Icon::Warning,
            Level::Error => Icon::Error,
            Level::Info => Icon::Info,
        };
        Self { id: Id::Message(identity((&source, severity, &title))), source, category: Category::Message, severity, title, icon, body: None, metadata: None, progress: None, actions: vec![], dismiss: Dismiss::Timed(until) }
    }

    fn accepts(&self, action: &Action) -> bool {
        self.dismiss.action(&self.id).as_ref() == Some(action) || self.actions.iter().any(|b| b.enabled && &b.action == action)
    }

    pub fn desktop(&self, destination: Option<notifications::Destination>, sound: bool, quiet: bool) -> notifications::Request {
        notifications::Request::Show(notifications::Alert { title: self.title.clone(), body: self.body.clone().unwrap_or_default(), destination, sound, quiet })
    }
}

#[derive(Default)]
pub(super) struct Host {
    pub toast: Option<(String, Instant)>,
    pub failures: VecDeque<(Option<SessionId>, String, Instant)>,
    pub label: Option<L>,
    level: Level,
    running: Option<u64>,
    stack: stack::Stack,
    pub theme: NotificationTheme,
    #[cfg(test)]
    pub samples: Vec<Card>,
}

impl Host {
    pub fn expire(&mut self, now: Instant) {
        if self.toast.as_ref().is_some_and(|(_, until)| *until <= now) {
            self.toast = None;
        }
        self.failures.retain(|(.., until)| *until > now);
    }

    pub fn finish_operation(&mut self, request: u64) {
        if self.running == Some(request) {
            self.running = None;
            self.toast = None;
        }
    }

    fn transient(&self) -> Vec<Card> {
        let mut cards = Vec::new();
        if let Some((title, until)) = &self.toast {
            if !self.failures.iter().any(|(_, text, end)| title == text && end == until) {
                let mut card = Card::message(Source::System, self.level, title.clone(), *until);
                if let Some(request) = self.running {
                    card.source = Source::Workspace;
                    card.id = Id::Message(request);
                    card.category = Category::Operation;
                    card.progress = Some(Progress::Indeterminate);
                }
                cards.push(card);
            }
        }
        for (session, text, until) in self.failures.iter().rev() {
            cards.push(Card::message(session.map_or(Source::System, Source::Chat), Level::Error, text.clone(), *until));
        }
        cards
    }
}

impl App {
    pub(super) fn inform(&mut self, message: impl Into<String>) {
        self.message(Level::Info, message);
    }

    pub(super) fn success(&mut self, message: impl Into<String>) {
        self.message(Level::Success, message);
    }

    pub(super) fn warn(&mut self, message: impl Into<String>) {
        self.message(Level::Warning, message);
    }

    pub(super) fn error(&mut self, message: impl Into<String>) {
        self.message(Level::Error, message);
    }

    fn message(&mut self, level: Level, message: impl Into<String>) {
        let message = message.into();
        let message = match self.lang().pick(&message) {
            std::borrow::Cow::Owned(text) => text,
            std::borrow::Cow::Borrowed(_) => message,
        };
        let seconds = if message.chars().nth(90).is_some() { 10 } else { 6 };
        let host = &mut self.notification_host;
        host.label = None;
        host.level = level;
        host.running = None;
        host.toast = Some((message, Instant::now() + Duration::from_secs(seconds)));
    }

    pub(super) fn hint(&mut self, label: L) {
        self.inform(self.lang().t(label));
        self.notification_host.label = Some(label);
    }

    pub(super) fn operation(&mut self, request: u64, message: impl Into<String>) {
        self.inform(message);
        self.notification_host.running = Some(request);
    }

    pub(super) fn session_error(&mut self, session: Option<SessionId>, message: String) {
        let l = self.lang();
        let background = session.filter(|&id| self.current() != Some(id)).and_then(|id| self.chats.get(&id));
        let message = match background {
            Some(c) => {
                let title = l.pick(&c.meta.title);
                let title = if title.trim().is_empty() { l.t(L::New).to_owned() } else { title.chars().take(60).collect() };
                format!("{title}: {}", l.pick(&message))
            }
            None => message,
        };
        self.error(message);
        let host = &mut self.notification_host;
        if let Some((message, until)) = host.toast.clone() {
            host.failures.retain(|(id, text, _)| *id != session || *text != message);
            if host.failures.len() >= 3 {
                host.failures.pop_front();
            }
            host.failures.push_back((session, message, until));
        }
    }
}
