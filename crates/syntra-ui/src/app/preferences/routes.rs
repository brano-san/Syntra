use super::*;
use super::super::accounts::Edit;

#[derive(Default, PartialEq)]
pub(super) enum Route {
    #[default]
    Root,
    Catalog,
    Provider(ProviderKind),
    Accounts(Option<SessionId>),
    Login(QuotaScope),
    Confirm(QuotaScope),
    SignOut(QuotaScope, bool),
}

#[derive(Default)]
pub(super) struct History {
    pub(super) back: Vec<Visit>,
    pub(super) forward: Vec<Visit>,
}

impl History {
    fn visits(&mut self) -> impl Iterator<Item = &mut Visit> {
        self.back.iter_mut().chain(&mut self.forward)
    }
}

pub(super) struct Visit {
    page: Page,
    route: Route,
    editor: Editor,
    focus: Option<Action>,
    selected: usize,
    scroll: Scroller,
    query: bool,
    environment: Option<Target>,
    detail: Option<usize>,
    notes: usize,
}

impl Visit {
    fn new(page: Page, route: Route, environment: Option<Target>) -> Self {
        Self { query: matches!(route, Route::Catalog), page, route, environment, editor: Editor::from_draft(Draft::default()), focus: None, selected: 0, scroll: Scroller::default(), detail: None, notes: 0 }
    }

    fn exchange(mut self, state: &mut State, p: &mut Popup) -> Self {
        use std::mem::swap;
        self.focus = p.entries.get(p.selected).map(|row| row.action.clone());
        swap(&mut self.page, &mut state.page);
        swap(&mut self.route, &mut state.route);
        swap(&mut self.editor, &mut p.editor);
        swap(&mut self.selected, &mut p.selected);
        swap(&mut self.scroll, &mut p.scroll);
        p.scroll.halt();
        swap(&mut self.query, &mut state.query);
        swap(&mut self.environment, &mut state.environment);
        swap(&mut self.detail, &mut state.detail);
        swap(&mut self.notes, &mut state.notes);
        state.menu = None;
        state.keys = shortcuts::Capture::default();
        p.reveal = false;
        p.follow_check = false;
        self
    }
}

impl State {
    pub(in crate::app) fn covered_editor(&mut self, editor: EditorId) -> Option<&mut Editor> {
        self.font_search.iter_mut().map(|s| &mut s.editor).chain(self.history.visits().map(|p| &mut p.editor)).find(|e| e.id == editor)
    }

    #[cfg(test)]
    pub(in crate::app) fn covered(&self) -> impl Iterator<Item = &Editor> {
        self.history.back.iter().chain(&self.history.forward).map(|p| &p.editor)
    }

    pub(in crate::app) fn search_covered(&mut self, editor: EditorId) -> bool {
        let parent = self.history.visits().find(|p| p.editor.id == editor);
        parent.map(|p| p.query = true).is_some()
    }
}

impl App {
    pub(in crate::app) fn start_category(&mut self, page: Page) {
        self.settings_route(page, Route::Root);
        self.preferences.history = History::default();
    }

    pub(in crate::app) fn category(&mut self, page: Page) {
        self.settings_route(page, Route::Root);
    }

    pub(super) fn settings_route(&mut self, page: Page, route: Route) {
        if !self.popup.as_ref().is_some_and(|p| p.kind == Panel::Settings) {
            self.show(Panel::Settings, Rect::default());
            self.start_category(page);
        }
        self.close_fonts();
        let state = &mut self.preferences;
        let Some(p) = self.popup.as_mut() else { return };
        if state.page == page && state.route == route && p.editor.draft.text.trim().is_empty() {
            return;
        }
        if page == Page::Providers && route == Route::Root {
            self.maintenance.expire();
        }
        if page == Page::Alerts {
            self.desktop.push(notifications::Request::Probe);
        }
        let previous = Visit::new(page, route, state.environment.clone()).exchange(state, p);
        if state.history.back.len() >= 48 {
            state.history.back.remove(0);
        }
        state.history.back.push(previous);
        state.history.forward.clear();
        self.enter_import();
        self.refresh_choices();
    }

    pub(super) fn settings_back(&mut self) -> bool {
        self.settings_history(true)
    }

    pub(in crate::app) fn settings_history(&mut self, back: bool) -> bool {
        let Some(p) = self.popup.as_mut().filter(|p| p.kind == Panel::Settings) else { return false };
        let state = &mut self.preferences;
        if state.menu.is_some() || state.font_search.is_some() {
            return false;
        }
        let next = if back { state.history.back.pop() } else { state.history.forward.pop() };
        let Some(mut next) = next else { return false };
        let focus = next.focus.take();
        let previous = next.exchange(state, p);
        if back {
            state.history.forward.push(previous);
        } else {
            state.history.back.push(previous);
        }
        self.enter_import();
        self.refresh_choices();
        if let (Some(p), Some(focus)) = (&mut self.popup, focus) {
            if let Some(index) = p.entries.iter().position(|row| row.action == focus && focus != A::Disabled) {
                p.selected = index;
            }
        }
        true
    }

    pub(in crate::app) fn settings_focus(&self) -> Option<Action> {
        if self.import_active() && !self.preferences.query {
            return self.import_focus();
        }
        if self.preferences.font_search.as_ref().is_some_and(|s| s.matches.is_empty()) {
            return None;
        }
        self.preferences.menu.map(|(kind, index)| A::Setting(Setting::Pick(kind, index)))
    }

    pub(in crate::app) fn resume_settings(&mut self) -> bool {
        let Some(p) = self.preferences.suspended.take() else { return false };
        self.popup = Some(*p);
        self.refresh_choices();
        true
    }

    pub(in crate::app) fn settings_action(&mut self, a: &Action) -> bool {
        if matches!(a, A::Dismiss) && self.resume_settings() {
            return true;
        }
        if let Some(p) = self.popup.as_mut().filter(|p| p.kind == Panel::Settings) {
            if let Some(i) = p.entries.iter().position(|row| row.action == *a) {
                if matches!(a, A::Open(_) | A::Account(_)) {
                    p.selected = i;
                }
            }
        }
        match a {
            A::Open(Panel::Accounts(id)) => {
                if id.is_none() && !self.popup.as_ref().is_some_and(|p| p.kind == Panel::Settings) {
                    self.show(Panel::Settings, Rect::default());
                    self.start_category(Page::Accounts);
                } else {
                    self.settings_route(Page::Accounts, id.map_or(Route::Root, |id| Route::Accounts(Some(id))));
                }
            }
            A::Open(Panel::Login(scope)) => self.settings_route(Page::Accounts, Route::Login(scope.clone())),
            A::Account(edit) => {
                if self.popup.as_ref().is_some_and(|p| p.kind == Panel::Settings && p.entries.iter().any(|i| i.action == *a)) {
                    self.edit_account(edit.clone());
                }
            }
            A::Open(Panel::RenameLogin(_) | Panel::Phone | Panel::WslProgram(..)) if self.popup.as_ref().is_some_and(|p| p.kind == Panel::Settings) => {
                self.preferences.suspended = self.popup.take().map(Box::new);
                return false;
            }
            _ => return false,
        }
        true
    }

    pub(in crate::app) fn account_detail(&mut self, scope: QuotaScope) {
        if !self.resume_settings() {
            self.settings_route(Page::Accounts, Route::Login(scope));
        }
        self.refresh_choices();
    }

    pub(in crate::app) fn confirm_remove(&mut self, scope: QuotaScope) {
        self.settings_route(Page::Accounts, Route::Confirm(scope));
    }

    pub(in crate::app) fn confirm_sign_out(&mut self, scope: QuotaScope, switch: bool) {
        self.settings_route(Page::Providers, Route::SignOut(scope, switch));
    }

    pub(in crate::app) fn leave_sign_out(&mut self) {
        while matches!(self.preferences.route, Route::SignOut(..)) && self.settings_back() {}
        self.preferences.history.forward.clear();
        self.refresh_choices();
    }

    pub(in crate::app) fn settings_provider(&self) -> Option<ProviderKind> {
        match self.preferences.route {
            Route::Provider(provider) => Some(provider),
            _ => None,
        }
    }

    pub(in crate::app) fn settings_login(&self) -> Option<&QuotaScope> {
        match &self.preferences.route {
            Route::Login(scope) => Some(scope),
            _ => None,
        }
    }

    pub(in crate::app) fn removal_allowed(&self, scope: &QuotaScope) -> bool {
        matches!(&self.preferences.route, Route::Confirm(current) if current == scope) && self.popup.as_ref().is_some_and(|p| p.kind == Panel::Settings)
    }

    pub(in crate::app) fn return_to_accounts(&mut self) {
        while matches!(self.preferences.route, Route::Confirm(_) | Route::Login(_)) && self.settings_back() {}
        self.preferences.history.forward.clear();
        self.refresh_choices();
    }

    pub(super) fn account_settings(&self) -> Vec<Item> {
        let l = self.lang();
        let say = |en, ru| if l.0 { ru } else { en };
        match &self.preferences.route {
            Route::Confirm(scope) => {
                let info = say(
                    "Only removes this profile from Syntra’s list and unpins its limits. CLI credentials, remote accounts, existing chat bindings, history and running work are unchanged. Restore it in Accounts.",
                    "Профиль исчезнет из списка Syntra, лимиты открепятся. Вход CLI, удалённый аккаунт, привязки чатов, история и текущая работа сохранятся. Профиль можно вернуть в разделе «Аккаунты».",
                );
                vec![
                    Item::new(format!("{} · {} · {}", scope.provider.label(), self.login_name(scope), l.target(&scope.target)), A::Disabled).help(info).decor(Decor::Footnote),
                    Item::new(l.t(L::Cancel), A::Setting(Setting::Return)),
                    Item::new(say("Remove from list", "Убрать из списка"), A::Account(Edit::Remove(scope.clone()))),
                ]
            }
            Route::Login(scope) => self.login_rows(scope),
            Route::Accounts(id) => self.account_rows(*id),
            _ => self.account_rows(None),
        }
    }
}
