use super::*;
use syntra_core::git::{EditAction, EditDecision, EditResult, EditVersion};

#[derive(Clone, Debug, PartialEq)]
enum Page {
    Files,
    Pending(u64, String, Option<EditDecision>),
    Patch { path: String, version: EditVersion, lines: Arc<[String]>, confirm: bool },
    Done(String, EditResult),
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct View {
    connection: ConnectionId,
    turn: NativeId,
    number: u32,
    page: Page,
}

impl App {
    pub(in crate::app) fn wrap_edit_rows<B: TextBackend>(&self, ui: &mut Ui<'_, B>, popup: &mut Popup, width: f32) {
        let selected = popup.entries.get(popup.selected).map(|row| row.action.clone());
        let available = (width - 40. * ui.scale).max(1.);
        let mut rows = Vec::new();
        for item in self.entries(popup) {
            let code = matches!(item.decor, Decor::DiffLine);
            if !code && !matches!(item.decor, Decor::Footnote) {
                rows.push(item);
                continue;
            }
            let mut rest = item.name.as_str();
            let style = if code { Style::Code } else { Style::Caption };
            let continuation = if code { format!("{}↳ ", rest.chars().next().unwrap_or(' ')) } else { String::new() };
            let mut prefix = "";
            while !rest.is_empty() {
                let part = &rest[..rest.floor_char_boundary(192.min(rest.len()))];
                let space = available - ui.measure(prefix, style);
                let (head, _) = paint::wrap_line(ui, part, space, style);
                if head.is_empty() {
                    break;
                }
                rows.push(Item::new(format!("{prefix}{head}"), Action::Disabled).decor(item.decor.clone()));
                rest = &rest[head.len()..];
                if !code {
                    rest = rest.trim_start();
                }
                prefix = &continuation;
            }
        }
        popup.selected = rows.iter().position(|row| Some(&row.action) == selected.as_ref()).unwrap_or_default();
        popup.entries = rows;
    }

    pub(in crate::app) fn edit_review_item(&self, id: SessionId, field: u64) -> Option<Item> {
        let chat = self.chats.get(&id)?;
        View::new(chat)?;
        let l = self.lang();
        let count = chat.status.turn_files.as_ref()?.files.len();
        Some(Item::new(l.t(L::ReviewEdits), Action::Diff(field, Step::Edits(id))).value(&if l.0 { format!("Последний ход · {count}") } else { format!("Last turn · {count}") }))
    }
}

impl View {
    pub(super) fn new(chat: &Chat) -> Option<Self> {
        let status = &chat.status;
        if status.turn.is_some() || status.last_outcome != Some(TurnOutcome::Completed) || status.turn_files.as_ref()?.files.is_empty() {
            return None;
        }
        Some(Self { connection: status.connection?, turn: status.last_finished_turn.clone()?, number: status.finished_turns, page: Page::Files })
    }

    pub(super) fn valid(&self, chat: &Chat) -> bool {
        let status = &chat.status;
        status.connection == Some(self.connection) && status.turn.is_none() && status.last_finished_turn.as_ref() == Some(&self.turn) && status.finished_turns == self.number && status.turn_files.is_some()
    }

    pub(super) fn rows(&self, app: &App, id: SessionId, field: u64, rows: &mut Vec<Item>) {
        let l = app.lang();
        let say = |en: &'static str, ru: &'static str| if l.0 { ru } else { en };
        let action = |step| Action::Diff(field, step);
        let note = |text| Item::new(text, Action::Disabled).help(text).decor(Decor::Footnote);
        let Some(chat) = app.chats.get(&id) else { return };
        let Some(files) = &chat.status.turn_files else { return };
        match &self.page {
            Page::Files => {
                rows.push(Item::new(say("Last turn", "Последний ход"), Action::Disabled).decor(Decor::Heading));
                if files.review.values().any(Option::is_none) {
                    rows.push(note(say("Select a file to verify the agent’s edits.", "Выберите файл для сверки правок агента.")));
                }
                for (i, path) in files.files.keys().enumerate() {
                    let name = crate::transcript::relative(path, &chat.meta.root.path);
                    let (label, step) = match files.review.get(path) {
                        Some(None) => (say("Show diff", "Показать diff"), action(Step::Edit(i))),
                        Some(Some(EditDecision::Accept)) => (say("Accepted", "Принято"), Action::Disabled),
                        Some(Some(EditDecision::Reject)) => (say("Rejected", "Отклонено"), Action::Disabled),
                        None => (say("Unavailable", "Недоступно"), Action::Disabled),
                    };
                    rows.push(Item::new(name, step).value(label).help(path.as_ref()));
                }
                if files.files.len() > files.review.len() {
                    rows.push(note(say("Requires a Git baseline from before the turn and complete text edits.", "Нужны исходная версия Git до хода и полный текст правок.")));
                }
            }
            Page::Pending(_, path, choice) => {
                rows.push(Item::new(path, Action::Disabled).help(path));
                rows.push(note(l.t(L::Checking)));
                rows.push(Item::new(l.t(if choice.is_none() { L::Cancel } else { L::Close }), Action::Dismiss));
                return;
            }
            Page::Patch { version, lines, confirm, .. } => {
                rows.push(Item::new(l.t(L::Back), action(if *confirm { Step::Back } else { Step::EditList })));
                rows.push(Item::new(format!("{} · HEAD {}", version.path, version.head.get(..10).unwrap_or_default()), Action::Disabled).decor(Decor::Footnote));
                if *confirm {
                    rows.push(note(say("Restore this file to its pre-turn version?", "Вернуть этот файл к версии до хода?")));
                } else {
                    rows.push(note(say("Verified agent edits. Git index stays unchanged.", "Правки агента сверены. Индекс Git не изменится.")));
                }
                for line in lines.iter() {
                    let label = line.replace('\t', "→   ");
                    rows.push(Item::new(&label, Action::Disabled).decor(Decor::DiffLine));
                }
                if *confirm {
                    rows.push(Item::new(say("Confirm rejection", "Подтвердить отклонение"), action(Step::ConfirmReject)));
                } else {
                    rows.push(Item::new(say("Accept edits", "Принять правки"), action(Step::Accept)).value(say("Keep file", "Оставить файл")));
                    rows.push(Item::new(say("Reject edits…", "Отклонить правки…"), action(Step::Reject)).value(say("Restore file", "Вернуть исходный файл")));
                }
            }
            Page::Done(path, outcome) => {
                let name = crate::transcript::relative(path, &chat.meta.root.path);
                rows.push(Item::new(name, Action::Disabled).help(path));
                let (title, detail) = match outcome {
                    EditResult::Decided(EditDecision::Accept) => (say("Edits accepted", "Правки приняты"), say("File and Git index left unchanged.", "Файл и индекс Git оставлены без изменений.")),
                    EditResult::Decided(EditDecision::Reject) => (say("Edits rejected", "Правки отклонены"), say("Restored the original file. Git index unchanged.", "Исходный файл восстановлен. Индекс Git не изменён.")),
                    EditResult::Conflict => (say("Conflict", "Конфликт"), say("Could not isolate the agent’s edits. The file was left unchanged.", "Не удалось отделить правки агента. Файл оставлен без изменений.")),
                    EditResult::Unavailable => (say("Cannot verify this edit", "Не удалось сверить правку"), say("Check file access, Git and host version.", "Проверьте доступ к файлу, Git и версию исполнителя.")),
                    _ => (say("Result unknown", "Результат неизвестен"), say("Check the file before continuing.", "Проверьте файл перед продолжением.")),
                };
                rows.push(Item::new(title, Action::Disabled).decor(Decor::Heading));
                rows.push(note(detail));
                rows.push(Item::new(say("Back to files", "К списку файлов"), action(Step::EditList)));
            }
        }
        rows.push(Item::new(l.t(L::Close), Action::Dismiss));
    }

    pub(super) fn step(&mut self, app: &mut App, session: SessionId, step: Step) -> bool {
        let Some(files) = app.chats.get(&session).and_then(|chat| chat.status.turn_files.as_ref()) else { return false };
        let (path, action, choice) = match (&mut self.page, step) {
            (Page::Files, Step::Edit(i)) => {
                let Some(path) = files.files.keys().nth(i) else { return false };
                (path.to_string(), EditAction::Preview, None)
            }
            (Page::Patch { confirm, .. }, Step::Reject | Step::Back) => {
                *confirm = step == Step::Reject;
                return true;
            }
            (Page::Patch { path, version, confirm, .. }, Step::Accept | Step::ConfirmReject) if *confirm == (step == Step::ConfirmReject) => {
                let choice = if *confirm { EditDecision::Reject } else { EditDecision::Accept };
                (path.clone(), EditAction::Decide(choice, Box::new(version.clone())), Some(choice))
            }
            (_, Step::EditList) => {
                self.page = Page::Files;
                return true;
            }
            _ => return false,
        };
        if files.review.get(path.as_str()) != Some(&None) {
            return false;
        }
        let request = token();
        app.effects.push(Effect::ReviewEdit { request, session, connection: self.connection, turn: self.turn.clone(), path: path.clone(), action });
        self.page = Page::Pending(request, path, choice);
        true
    }

    pub(super) fn result(&self, request: u64, data: Option<GitData>) -> Option<Self> {
        let Page::Pending(expected, path, choice) = &self.page else { return None };
        if request != *expected {
            return None;
        }
        let result = match data {
            Some(GitData::Edit(result)) => *result,
            _ if choice.is_none() => EditResult::Unavailable,
            _ => EditResult::Unknown,
        };
        let page = match result {
            EditResult::Preview { version, lines } if choice.is_none() && !lines.is_empty() => Page::Patch { path: path.clone(), version, lines: lines.into(), confirm: false },
            EditResult::Decided(actual) if Some(actual) != *choice => Page::Done(path.clone(), EditResult::Unknown),
            _ => Page::Done(path.clone(), result),
        };
        Some(Self { page, ..self.clone() })
    }
}
