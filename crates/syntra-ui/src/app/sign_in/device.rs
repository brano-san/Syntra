use super::*;
use syntra_core::maintenance::ProviderAccess;

pub(in crate::app) const USAGE_PAGES: [(&str, &str); 2] = [("kimi.com", "https://www.kimi.com/code/console"), ("kimi.ai", "https://www.kimi.ai/code/console")];

const CODE_LIMIT: usize = 64;

pub(super) struct Code {
    url: Option<String>,
    code: String,
}

#[derive(Default)]
struct Access {
    asked: bool,
    known: Option<Option<ProviderAccess>>,
}

struct Switch {
    scope: QuotaScope,
    ready: bool,
}

#[derive(Default)]
pub(super) struct Device {
    codes: HashMap<u64, Code>,
    checked: HashSet<(ProviderKind, Target)>,
    access: HashMap<(ProviderKind, Target), Access>,
    departing: HashMap<u64, (QuotaScope, bool)>,
    switching: Option<Switch>,
}

impl Device {
    pub(super) fn forget(&mut self, request: u64) {
        self.codes.remove(&request);
    }

    pub(super) fn recheck(&mut self, scope: &QuotaScope) {
        if let Some(access) = self.access.get_mut(&(scope.provider, scope.target.clone())) {
            access.asked = false;
        }
    }

    pub(super) fn observe(&mut self, scope: &QuotaScope, setup: &ProviderSetup) {
        let key = (scope.provider, scope.target.clone());
        match setup {
            ProviderSetup::Checking => self.recheck(scope),
            ProviderSetup::Ready { .. } => {}
            _ => {
                self.access.remove(&key);
            }
        }
        if !matches!(setup, ProviderSetup::Checking | ProviderSetup::Unknown) {
            self.checked.remove(&key);
            if let Some(switch) = self.switching.as_mut().filter(|switch| switch.scope == *scope) {
                switch.ready = true;
            }
        }
    }
}

impl State {
    pub(in crate::app) fn code(&mut self, request: u64, url: String, code: String) {
        let code = code.trim();
        if !self.pending.values().any(|id| *id == request) || code.is_empty() || code.len() > CODE_LIMIT || code.chars().any(|c| c.is_control() || c.is_whitespace()) {
            return;
        }
        self.device.codes.insert(request, Code { url: crate::effect::web_link(&url).then_some(url), code: code.to_owned() });
    }

    pub(in crate::app) fn page(&self, request: u64) -> Option<&str> {
        self.device.codes.get(&request)?.url.as_deref()
    }

    pub(in crate::app) fn provider_access(&mut self, provider: ProviderKind, target: Target, access: Option<ProviderAccess>) {
        if let Some(entry) = self.device.access.get_mut(&(provider, target)) {
            entry.known = Some(access);
        }
    }

    pub(in crate::app) fn access(&self, provider: ProviderKind, target: &Target) -> Option<&ProviderAccess> {
        self.device.access.get(&(provider, target.clone()))?.known.as_ref()?.as_ref()
    }

    fn departing(&self, scope: &QuotaScope) -> bool {
        self.device.departing.values().any(|(leaving, _)| leaving == scope)
    }
}

impl App {
    pub(in crate::app) fn tend_providers(&mut self) {
        self.cancel_hidden_logins();
        self.continue_switch();
        self.check_on_demand();
        self.inspect_access();
    }

    fn login_visible(&self, scope: &QuotaScope) -> bool {
        self.popup.iter().chain(self.preferences.suspended.as_deref()).any(|popup| match &popup.kind {
            Panel::Settings => true,
            Panel::Login(shown) => shown == scope,
            Panel::Setup(id) => self.chats.get(id).is_some_and(|chat| chat.meta.quota_scope() == *scope),
            _ => false,
        })
    }

    fn cancel_hidden_logins(&mut self) {
        let hidden = self
            .sign_in
            .pending
            .iter()
            .filter(|(scope, request)| !self.sign_in.terminals.contains(request) && !(self.login_visible(scope) && self.settings.enabled(scope.provider) && self.targets.contains(&scope.target)))
            .map(|(_, request)| *request)
            .collect::<Vec<_>>();
        for request in hidden {
            self.cancel_authentication(request);
        }
    }

    fn continue_switch(&mut self) {
        let Some(switch) = &self.sign_in.device.switching else { return };
        if !self.login_visible(&switch.scope) || !self.settings.enabled(switch.scope.provider) {
            self.sign_in.device.switching = None;
            return;
        }
        if !switch.ready {
            return;
        }
        if let Some(switch) = self.sign_in.device.switching.take() {
            self.begin_authentication(switch.scope, AuthMethod::Device);
        }
    }

    fn wanted_providers(&self) -> Vec<(ProviderKind, Target)> {
        let mut wanted = self.opened_providers();
        wanted.extend(self.visible_session_ids().filter_map(|id| self.chats.get(&id)).map(|chat| (chat.meta.provider, chat.meta.root.target.clone())));
        wanted.retain(|(provider, _)| provider.starts_on_demand());
        wanted
    }

    fn opened_providers(&self) -> Vec<(ProviderKind, Target)> {
        let chat = |id: &SessionId| self.chats.get(id).map(|chat| (chat.meta.provider, chat.meta.root.target.clone()));
        let mut wanted = Vec::new();
        match self.popup.as_ref().map(|popup| &popup.kind) {
            Some(Panel::Select(id, Selector::Model | Selector::Effort) | Panel::Setup(id)) => wanted.extend(chat(id)),
            Some(Panel::ProviderList(id)) => {
                let target = id.as_ref().and_then(chat).map_or(Target::Local, |(_, target)| target);
                wanted.extend(self.settings.enabled_providers().map(|provider| (provider, target.clone())));
            }
            Some(Panel::Settings) => {
                wanted.extend(self.settings_provider().map(|provider| (provider, self.settings_target())));
                wanted.extend(self.settings_login().map(|scope| (scope.provider, scope.target.clone())));
            }
            Some(Panel::Login(scope)) => wanted.push((scope.provider, scope.target.clone())),
            _ => {}
        }
        wanted
    }

    fn check_on_demand(&mut self) {
        for key in self.wanted_providers() {
            let (provider, target) = &key;
            let online = match self.hosts.get(target) {
                Some(status) => matches!(status, HostStatus::Ready(_)),
                None => target.is_local(),
            };
            if !online {
                self.sign_in.device.checked.remove(&key);
                continue;
            }
            let scope = QuotaScope { provider: *provider, target: target.clone(), login: None };
            let known = !matches!(self.setup.get(&(*provider, target.clone(), None)), None | Some(ProviderSetup::Unknown));
            if known || !self.settings.enabled(*provider) || !self.targets.contains(target) || self.maintenance.provider_busy(*provider) || self.sign_in.running(&scope) || self.sign_in.departing(&scope) {
                continue;
            }
            if self.sign_in.device.checked.insert(key) {
                self.effects.push(Effect::CheckProfile(scope));
            }
        }
    }

    fn inspect_access(&mut self) {
        let mut ready = self.opened_providers();
        ready.retain(|(provider, target)| provider.device_login() && self.settings.enabled(*provider) && matches!(self.setup.get(&(*provider, target.clone(), None)), Some(ProviderSetup::Ready { .. })));
        for (provider, target) in ready {
            let entry = self.sign_in.device.access.entry((provider, target.clone())).or_default();
            if !std::mem::replace(&mut entry.asked, true) {
                self.effects.push(Effect::InspectAccess { provider, target });
            }
        }
    }

    pub(in crate::app) fn forget_on_demand(&mut self, provider: ProviderKind) {
        self.sign_in.device.checked.retain(|(checked, _)| *checked != provider);
        self.sign_in.device.access.retain(|(known, _), _| *known != provider);
    }

    pub(super) fn code_rows(&self, request: u64, rows: &mut Vec<Item>) {
        let ru = self.lang().0;
        let say = |en, ru_text| if ru { ru_text } else { en };
        let Some(code) = self.sign_in.device.codes.get(&request) else { return };
        rows.push(
            Item::new(code.code.as_str(), Action::CopyCommand(code.code.clone()))
                .value(say("Copy code", "Копировать код"))
                .help(say("One-time code. Confirm that the browser shows the same one.", "Одноразовый код. В браузере должен быть такой же."))
                .decor(Decor::SignInCode),
        );
        if code.url.is_some() {
            rows.push(Item::new(say("Browser did not open?", "Браузер не открылся?"), Action::OpenSignIn(request)).value(say("Open sign-in page", "Открыть страницу входа")));
        }
    }

    pub(super) fn device_rows(&self, scope: &QuotaScope, busy: bool) -> Vec<Item> {
        let ru = self.lang().0;
        let say = |en, ru_text| if ru { ru_text } else { en };
        if self.sign_in.departing(scope) {
            return vec![Item::new(say("Signing out…", "Выход из аккаунта…"), Action::Disabled).decor(Decor::Footnote)];
        }
        let signed_in = matches!(self.setup.get(&(scope.provider, scope.target.clone(), None)), Some(ProviderSetup::Ready { .. }));
        if signed_in && self.sign_in.access(scope.provider, &scope.target).is_none_or(|access| access.subscription) {
            let leave = |switch| if busy { Action::Disabled } else { Action::SignOut(Box::new(scope.clone()), switch, false) };
            return vec![
                Item::new(say("Switch account…", "Сменить аккаунт…"), leave(true)).help(say("Signs out first, then asks for a new sign-in.", "Сначала выход, затем новый вход.")),
                Item::new(say("Sign out…", "Выйти из аккаунта…"), leave(false)).help(say("Applies to every Kimi app that uses this CLI.", "Действует на все приложения Kimi с этим CLI.")),
            ];
        }
        let action = if busy { Action::Disabled } else { Action::Authenticate(Box::new(scope.clone()), AuthMethod::Device) };
        vec![Item::new(say("Sign in to Kimi", "Войти в Kimi"), action).help(say("The Kimi page opens in your browser with a one-time code.", "В браузере откроется страница Kimi с одноразовым кодом."))]
    }

    pub(in crate::app) fn access_rows(&self, provider: ProviderKind, target: &Target) -> Vec<Item> {
        let ru = self.lang().0;
        let say = |en, ru_text| if ru { ru_text } else { en };
        if !provider.device_login() || !matches!(self.setup.get(&(provider, target.clone(), None)), Some(ProviderSetup::Ready { .. })) {
            return Vec::new();
        }
        let note = |title: &str, detail: String| Item::new(title, Action::Disabled).help(detail).decor(Decor::Footnote);
        let mut rows = vec![Item::new(say("Payment and limits", "Оплата и лимиты"), Action::Disabled).decor(Decor::Heading)];
        let known = self.sign_in.device.access.get(&(provider, target.clone())).and_then(|access| access.known.as_ref());
        match known {
            None => rows.push(note(say("Checking the payment source…", "Проверяем источник оплаты…"), String::new())),
            Some(None) => rows.push(note(say("Payment source unknown", "Источник оплаты неизвестен"), say("Check the accounts and providers in Kimi Code before sending.", "Перед отправкой проверьте аккаунт и поставщиков в Kimi Code.").into())),
            Some(Some(access)) => {
                if access.subscription {
                    rows.push(note(say("Kimi account", "Аккаунт Kimi"), say("Kimi models use the plan of this account. The CLI does not report whether the plan is active.", "Модели Kimi расходуют тариф этого аккаунта. CLI не сообщает, активен ли он.").into()));
                }
                if !access.others.is_empty() {
                    let names = access.others.join(", ");
                    rows.push(note(say("Other providers in the CLI", "Другие поставщики в CLI"), if ru { format!("{names}. Их модели могут оплачиваться отдельно.") } else { format!("{names}. Their models may be charged separately.") }));
                }
                if !access.subscription && access.others.is_empty() {
                    rows.push(note(say("Payment source unknown", "Источник оплаты неизвестен"), say("The CLI reports neither a Kimi account nor another provider.", "CLI не сообщил ни об аккаунте Kimi, ни о другом поставщике.").into()));
                }
                if !access.overrides.is_empty() {
                    let names = access.overrides.join(", ");
                    rows.push(
                        Item::new(say("Warning: requests may go elsewhere", "Внимание: запросы могут идти в другое место"), Action::Disabled)
                            .help(if ru {
                                format!("Переменные окружения меняют адрес или ключ CLI: {names}. Оплата может отличаться.")
                            } else {
                                format!("Environment variables change the CLI address or key: {names}. Charges may differ.")
                            })
                            .decor(Decor::Warning),
                    );
                }
            }
        }
        rows.push(note(say("Syntra never switches to a paid source by itself", "Syntra сама не переходит на платный источник"), String::new()));
        rows.extend(self.unmetered_rows());
        rows
    }

    pub(in crate::app) fn unmetered_rows(&self) -> Vec<Item> {
        let ru = self.lang().0;
        let say = |en, ru_text| if ru { ru_text } else { en };
        let mut rows = vec![Item::new(say("Limits are not provided by the CLI", "CLI не сообщает лимиты"), Action::Disabled)
            .tip(say(
                "Plans have a 5-hour window and a monthly total shared with the Kimi membership. Extra Usage, if you enabled it, is charged automatically.",
                "В тарифе есть окно в 5 часов и общий месячный лимит с подпиской Kimi. Extra Usage, если вы его включили, списывается автоматически.",
            ))
            .decor(Decor::Footnote)];
        rows.extend(USAGE_PAGES.map(|(site, url)| Item::new(if ru { format!("Расход на {site}") } else { format!("Usage on {site}") }, Action::AuthGuide(url)).value(say("Open", "Открыть"))));
        rows
    }

    pub(in crate::app) fn sign_out_rows(&self, scope: &QuotaScope, switch: bool) -> Vec<Item> {
        let l = self.lang();
        let say = |en, ru| if l.0 { ru } else { en };
        let confirm = if switch { say("Sign out and switch", "Выйти и сменить аккаунт") } else { say("Sign out", "Выйти из аккаунта") };
        vec![
            Item::new(format!("{} · {}", scope.provider.display_name(), l.target(&scope.target)), Action::Disabled).help(shared_account(l)).decor(Decor::Footnote),
            Item::new(l.t(L::Cancel), Action::Setting(Setting::Return)),
            Item::new(confirm, Action::SignOut(Box::new(scope.clone()), switch, true)),
        ]
    }

    pub(in crate::app) fn sign_out(&mut self, scope: QuotaScope, switch: bool, confirmed: bool) {
        let action = Action::SignOut(Box::new(scope.clone()), switch, confirmed);
        if !scope.provider.device_login() || !self.popup.as_ref().is_some_and(|popup| popup.entries.iter().any(|item| item.action == action)) {
            return;
        }
        if !confirmed {
            self.confirm_sign_out(scope, switch);
            return;
        }
        if self.sign_in.departing(&scope) || self.sign_in.running(&scope) {
            return;
        }
        if let Some(reason) = self.sign_out_blocked(scope.provider, &scope.target) {
            self.error(reason);
            return;
        }
        let request = token();
        let root = TargetPath { target: scope.target.clone(), path: "".into() };
        self.effects.push(Effect::Utility { request, root, provider: scope.provider, profile: self.quota.profile(&scope), operation: Utility::Logout(scope.provider) });
        self.sign_in.failures.remove(&scope);
        self.sign_in.device.departing.insert(request, (scope, switch));
        self.leave_sign_out();
    }

    pub(in crate::app) fn signed_out(&mut self, request: u64, result: &Result<Arc<str>, String>) -> bool {
        let Some((scope, switch)) = self.sign_in.device.departing.remove(&request) else { return false };
        let l = self.lang();
        if let Err(detail) = result {
            let reason = if l.0 { "Выход не подтверждён. Проверьте аккаунт в настройках провайдера." } else { "Sign-out not confirmed. Check the account in provider settings." };
            let detail = l.pick(detail).trim().to_owned();
            self.error(if detail.is_empty() { reason.to_owned() } else { format!("{detail} {reason}") });
            return true;
        }
        self.left_account(&scope);
        if switch {
            let ready = matches!(self.setup.get(&(scope.provider, scope.target.clone(), None)), Some(ProviderSetup::SignedOut { .. }));
            self.sign_in.device.switching = Some(Switch { scope, ready });
        } else {
            self.success(if l.0 { "Вы вышли из аккаунта" } else { "Signed out" });
        }
        true
    }

    pub(in crate::app) fn left_account(&mut self, scope: &QuotaScope) {
        if !scope.provider.device_login() {
            return;
        }
        self.sign_in.device.access.remove(&(scope.provider, scope.target.clone()));
        if !matches!(self.setup.get(&(scope.provider, scope.target.clone(), None)), Some(ProviderSetup::SignedOut { .. } | ProviderSetup::Checking)) {
            self.effects.push(Effect::CheckProfile(scope.clone()));
        }
    }

    pub(in crate::app) fn open_sign_in(&mut self, request: u64) {
        if let Some(url) = self.sign_in.page(request) {
            self.effects.push(Effect::OpenUrl { url: url.to_owned() });
        }
    }
}

pub(in crate::app) fn shared_account(l: Lang) -> &'static str {
    if l.0 {
        "Выход затронет все приложения Kimi с этим CLI в этой среде, включая терминал и Kimi Desktop. Свободные чаты отключатся, история сохранится."
    } else {
        "This signs out every Kimi app that uses this CLI on this host, including the terminal and Kimi Desktop. Idle chats disconnect. History stays."
    }
}
