use super::*;
use super::super::accounts::Edit;

#[derive(Default, PartialEq)]
pub(super) enum Route {
    #[default]
    Root,
    Catalog,
    Fonts(Select),
    Provider(ProviderKind),
    Accounts(Option<SessionId>),
    Login(QuotaScope),
    Confirm(QuotaScope),
}

pub(super) struct Parent {
    page: Page,
    route: Route,
    editor: Editor,
    selected: usize,
    scroll: f32,
    query: bool,
}

impl State {
    pub(in crate::app) fn covered_editor(&mut self, editor: EditorId) -> Option<&mut Editor> {
        self.parents.iter_mut().map(|p| &mut p.editor).find(|e| e.id == editor)
    }

    #[cfg(test)]
    pub(in crate::app) fn covered(&self) -> impl Iterator<Item = &Editor> {
        self.parents.iter().map(|p| &p.editor)
    }

    pub(in crate::app) fn search_covered(&mut self, editor: EditorId) -> bool {
        let parent = self.parents.iter_mut().find(|p| p.editor.id == editor);
        parent.map(|p| p.query = true).is_some()
    }
}

impl App {
    pub(super) fn settings_route(&mut self, page: Page, route: Route) {
        if !self.popup.as_ref().is_some_and(|p| p.kind == Panel::Settings) {
            self.show(Panel::Settings, Rect::default());
            self.category(page);
        }
        let Some(p) = self.popup.as_mut() else { return };
        let state = &mut self.preferences;
        if state.route == route || state.parents.len() >= 5 {
            return;
        }
        let query = matches!(route, Route::Catalog | Route::Fonts(_));
        state.parents.push(Parent {
            page: std::mem::replace(&mut state.page, page),
            route: std::mem::replace(&mut state.route, route),
            editor: std::mem::replace(&mut p.editor, Editor::from_draft(Draft::default())),
            selected: std::mem::take(&mut p.selected),
            scroll: std::mem::take(&mut p.scroll),
            query: std::mem::replace(&mut state.query, query),
        });
        state.menu = None;
        p.reveal = false;
        self.refresh_choices();
    }

    pub(super) fn settings_back(&mut self) -> bool {
        let Some(p) = self.popup.as_mut().filter(|p| p.kind == Panel::Settings) else { return false };
        let state = &mut self.preferences;
        let Some(parent) = state.parents.pop() else { return false };
        state.page = parent.page;
        state.route = parent.route;
        state.query = parent.query;
        state.menu = None;
        p.editor = parent.editor;
        p.selected = parent.selected;
        p.scroll = parent.scroll;
        p.reveal = false;
        self.refresh_choices();
        true
    }

    pub(in crate::app) fn settings_focus(&self) -> Option<Action> {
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
                if id.is_none() && matches!(self.preferences.route, Route::Login(_)) && self.settings_back() {
                    return true;
                }
                if id.is_none() && !self.popup.as_ref().is_some_and(|p| p.kind == Panel::Settings) {
                    self.show(Panel::Settings, Rect::default());
                    self.category(Page::Accounts);
                } else {
                    self.settings_route(Page::Accounts, Route::Accounts(*id));
                }
            }
            A::Open(Panel::Login(scope)) => self.settings_route(Page::Accounts, Route::Login(scope.clone())),
            A::Reveal(..) if self.popup.as_ref().is_some_and(|p| p.kind == Panel::Import) => {
                self.preferences.suspended = None;
                return false;
            }
            A::Account(edit) => {
                if self.popup.as_ref().is_some_and(|p| p.kind == Panel::Settings && p.entries.iter().any(|i| i.action == *a)) {
                    self.edit_account(edit.clone());
                }
            }
            A::Open(Panel::RenameLogin(_) | Panel::Phone) | A::OpenImport(_) if self.popup.as_ref().is_some_and(|p| p.kind == Panel::Settings) => {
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

    pub(in crate::app) fn removal_allowed(&self, scope: &QuotaScope) -> bool {
        matches!(&self.preferences.route, Route::Confirm(current) if current == scope) && self.popup.as_ref().is_some_and(|p| p.kind == Panel::Settings)
    }

    pub(in crate::app) fn return_to_accounts(&mut self) {
        while matches!(self.preferences.route, Route::Confirm(_) | Route::Login(_)) && self.settings_back() {}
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
            Route::Accounts(id) => {
                let mut rows = self.account_rows(*id);
                rows.insert(0, Item::new(l.t(L::Back), A::Setting(Setting::Return)));
                rows
            }
            _ => self.account_rows(None),
        }
    }
}
