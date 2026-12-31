use super::*;
use syntra_core::git::{GitData, GitQuery, ReviewTargets};

const COMMAND: &str = "/review ";

pub(super) enum Targets {
    Reading(u64),
    Listed(Box<ReviewTargets>),
    Failed(String),
}

pub(super) struct Review {
    targets: Targets,
    arguments: Vec<String>,
}

impl Review {
    pub(super) fn status(&self, l: Lang) -> String {
        match &self.targets {
            Targets::Reading(_) => (if l.0 { "Чтение веток и коммитов…" } else { "Reading branches and commits…" }).into(),
            Targets::Failed(reason) => l.pick(reason).into_owned(),
            Targets::Listed(targets) if targets.partial => (if l.0 { "Показаны последние ветки · Можно ввести свои указания" } else { "Recent branches only · You can type instructions" }).into(),
            Targets::Listed(_) => (if l.0 { "↑ ↓  Выбор    Tab ↵  Вставить    Или введите указания" } else { "↑ ↓  Select    Tab ↵  Insert    Or type instructions" }).into(),
        }
    }

    pub(super) fn failed(&self) -> bool {
        matches!(self.targets, Targets::Failed(_))
    }

    fn rows(&mut self, l: Lang, query: &str) -> Vec<String> {
        let mut found = vec![(String::new(), (if l.0 { "Незакоммиченные изменения" } else { "Uncommitted changes" }).to_owned())];
        if let Targets::Listed(targets) = &self.targets {
            let branch = if l.0 { "Ветка" } else { "Branch" };
            let commit = if l.0 { "Коммит" } else { "Commit" };
            found.extend(targets.branches.iter().map(|name| (format!("--base {name}"), format!("{branch} · {name}"))).filter(|(argument, _)| syntra_core::command::review_target(argument)));
            found.extend(targets.commits.iter().map(|c| (format!("--commit {}", c.sha), format!("{commit} · {} {}", c.sha.get(..8).unwrap_or(&c.sha), c.title))));
        }
        let query = query.trim_start().to_lowercase();
        found.retain(|(argument, row)| query.is_empty() || argument.contains(&query) || row.to_lowercase().contains(&query) || argument.to_lowercase().contains(&query));
        let (arguments, rows) = found.into_iter().unzip();
        self.arguments = arguments;
        rows
    }
}

impl App {
    pub(super) fn suggest_review(&mut self, session: SessionId, inserted: usize, previous: &mut Option<Suggestions>) -> bool {
        let Some(chat) = self.chats.get(&session) else { return false };
        let draft = &chat.editor.draft;
        let query = draft.text.get(..COMMAND.len()).filter(|name| name.eq_ignore_ascii_case(COMMAND)).map(|_| &draft.text[COMMAND.len()..]);
        let Some(query) = query.filter(|text| chat.meta.provider == ProviderKind::Codex && chat.scope == Scope::Foreground && !chat.meta.root.path.is_empty() && draft.cursor == draft.text.len() && text.len() <= 256 && !text.contains(['\n', '\r'])) else {
            return false;
        };
        let kept = previous.take().and_then(|p| p.review);
        if kept.is_none() && !query.is_empty() && inserted < draft.cursor {
            return true;
        }
        let mut review = kept.unwrap_or_else(|| {
            let request = token();
            self.effects.push(Effect::ReadGit { request, root: chat.meta.root.clone(), query: GitQuery::ReviewTargets });
            Review { targets: Targets::Reading(request), arguments: Vec::new() }
        });
        let mut menu = Suggestions::new(session, chat, 0);
        menu.query = query.to_owned();
        menu.rows = review.rows(self.lang(), query);
        if !menu.rows.is_empty() || matches!(review.targets, Targets::Reading(_)) {
            menu.review = Some(review);
            self.suggestions = Some(menu);
        }
        true
    }

    pub(in crate::app) fn review_targets(&mut self, request: u64, data: Result<GitData, String>) -> Option<Result<GitData, String>> {
        let l = self.lang();
        let Some(menu) = self.suggestions.as_mut() else { return Some(data) };
        let Some(review) = menu.review.as_mut().filter(|review| matches!(review.targets, Targets::Reading(id) if id == request)) else { return Some(data) };
        review.targets = match data {
            Ok(GitData::ReviewTargets(targets)) => Targets::Listed(targets),
            Ok(_) => Targets::Failed(l.t(L::MentionFailed).into()),
            Err(reason) => Targets::Failed(reason),
        };
        let chosen = review.arguments.get(menu.selected).cloned();
        menu.rows = review.rows(l, &menu.query);
        menu.request = token();
        menu.selected = review.arguments.iter().position(|argument| Some(argument) == chosen.as_ref()).unwrap_or(0);
        if menu.rows.is_empty() {
            self.suggestions = None;
        }
        self.validate_suggestions();
        None
    }

    pub(super) fn complete_review(&mut self, session: SessionId, review: &Review, row: usize) -> bool {
        let (Some(argument), Some(chat)) = (review.arguments.get(row), self.chats.get_mut(&session)) else { return false };
        chat.editor.complete(0, format!("{COMMAND}{argument}").trim_end());
        true
    }
}
