use super::*;

type AgentMethods = (String, Vec<(String, String)>);

#[derive(Default)]
pub(super) struct State {
    pending: HashMap<QuotaScope, u64>,
    no_login: HashSet<QuotaScope>,
    failures: HashMap<QuotaScope, AuthResult>,
    methods: HashMap<QuotaScope, AgentMethods>,
    health: HashMap<QuotaScope, syntra_core::maintenance::AntigravityHealth>,
    changing: HashSet<QuotaScope>,
}

impl State {
    pub(super) fn busy(&self) -> bool {
        !self.pending.is_empty()
    }

    pub(super) fn running(&self, scope: &QuotaScope) -> bool {
        self.pending.contains_key(scope)
    }

    pub(super) fn provider_busy(&self, provider: ProviderKind) -> bool {
        self.pending.keys().any(|scope| scope.provider == provider)
    }

    pub(super) fn methods(&mut self, scope: QuotaScope, executable: String, mut methods: Vec<(String, String)>) {
        if scope.provider == ProviderKind::ANTIGRAVITY {
            methods.sort_by_key(|(id, _)| id != "oauth-personal");
        }
        if self.methods.len() >= 128 {
            self.methods.clear();
        }
        self.methods.insert(scope, (executable, methods));
    }

    pub(super) fn requirement(&mut self, scope: QuotaScope, required: bool) {
        if required {
            self.no_login.remove(&scope);
        } else if self.no_login.len() < 128 {
            self.no_login.insert(scope);
        }
    }

    pub(super) fn not_required(&self, scope: &QuotaScope) -> bool {
        self.no_login.contains(scope)
    }

    pub(super) fn observe(&mut self, scope: &QuotaScope, setup: &ProviderSetup) {
        if !matches!(setup, ProviderSetup::Ready { .. } | ProviderSetup::Checking) {
            self.changing.remove(scope);
        }
        if !matches!(setup, ProviderSetup::Ready { .. }) {
            self.no_login.remove(scope);
            self.health.remove(scope);
        }
        if matches!(setup, ProviderSetup::Ready { .. }) {
            self.failures.remove(scope);
        }
        if !matches!(setup, ProviderSetup::SignedOut { .. } | ProviderSetup::Ready { .. }) {
            self.methods.remove(scope);
        }
    }

    pub(super) fn toggle_change(&mut self, scope: QuotaScope) {
        if !self.changing.remove(&scope) && self.changing.len() < 128 {
            self.changing.insert(scope);
        }
    }

    fn lapsed(&self, scope: &QuotaScope) -> bool {
        use syntra_core::maintenance::AntigravityHealth as Health;
        matches!(self.health.get(scope), Some(Health::SignedOut | Health::Expired)) || self.failures.get(scope) == Some(&AuthResult::Expired)
    }

    pub(super) fn finish(&mut self, request: u64, result: AuthResult) {
        let Some(scope) = self.pending.iter().find_map(|(scope, id)| (*id == request).then(|| scope.clone())) else { return };
        self.pending.remove(&scope);
        if result != AuthResult::Recheck {
            if self.failures.len() >= 128 {
                self.failures.clear();
            }
            self.failures.insert(scope, result);
        }
    }

    pub(super) fn antigravity(&mut self, scope: QuotaScope, health: syntra_core::maintenance::AntigravityHealth) {
        if self.health.len() >= 128 {
            self.health.clear();
        }
        self.health.insert(scope, health);
    }

    pub(super) fn status(&self, scope: &QuotaScope, l: Lang) -> Option<&'static str> {
        let say = |en, ru| if l.0 { ru } else { en };
        if self.running(scope) {
            return Some(say("Waiting for sign-in", "Ожидание входа"));
        }
        use syntra_core::maintenance::AntigravityHealth as Health;
        if !self.failures.contains_key(scope) {
            match self.health.get(scope) {
                Some(Health::AccountChanged) => return Some(say("CLI account changed. Check again before continuing.", "Аккаунт CLI изменился. Перед продолжением проверьте его снова.")),
                Some(Health::SignedOut) => return Some(l.t(L::LoginRequired)),
                Some(Health::Expired) => return Some(say("Google sign-in expired", "Срок входа Google истёк")),
                Some(Health::Offline) => return Some(say("Offline. Check the CLI connection.", "Нет сети. Проверьте подключение CLI.")),
                Some(Health::AccessDenied) => return Some(say("Access denied. Check account eligibility and region.", "Доступ запрещён. Проверьте аккаунт и регион.")),
                Some(Health::QuotaExhausted) => return Some(say("Quota exhausted", "Лимит исчерпан")),
                _ => {}
            }
        }
        if self.not_required(scope) {
            return Some(say("No sign-in required", "Вход не требуется"));
        }
        use AuthResult::*;
        Some(match self.failures.get(scope)? {
            Recheck => l.t(L::Checking),
            Busy => say("Finish active work before signing in.", "Дождитесь завершения активных задач."),
            Cancelled => say("Sign-in cancelled", "Вход отменён"),
            Denied => say("Access denied. Check account permissions.", "Доступ запрещён. Проверьте права аккаунта."),
            Offline => say("Offline. Reconnect and check again.", "Нет сети. Подключитесь и повторите проверку."),
            Changed => say("CLI or profile changed. Check again.", "CLI или профиль изменился. Проверьте снова."),
            TimedOut => say("Sign-in timed out. Check again.", "Время входа истекло. Проверьте снова."),
            Unsupported if scope.provider == ProviderKind::ZCode => say("Sign-in needs ZCode Desktop installed on this computer.", "Для входа нужен ZCode Desktop, установленный на этом компьютере."),
            BrowserFailed if scope.provider == ProviderKind::ZCode => say("The browser did not open. Try again.", "Браузер не открылся. Повторите попытку."),
            Unsupported => say("Login method unavailable. Check for CLI updates.", "Способ входа недоступен. Проверьте обновления CLI."),
            BrowserFailed => say("Browser unavailable. Try device sign-in.", "Браузер недоступен. Войдите по коду устройства."),
            Expired => say("Authorization expired.", "Срок авторизации истёк."),
            Failed => say("Sign-in unconfirmed. Check the terminal or retry.", "Вход не подтверждён. Проверьте терминал или повторите попытку."),
        })
    }
}

impl App {
    pub(super) fn authenticate(&mut self, scope: QuotaScope, method: AuthMethod) {
        if !self.sign_in_rows(&scope).iter().any(|i| i.action == Action::Authenticate(Box::new(scope.clone()), method.clone()))
            || !self.settings.enabled(scope.provider)
            || !self.settings.accepts_login(&scope)
            || self.settings.hidden_logins.contains(&scope)
            || !self.targets.contains(&scope.target)
        {
            return;
        }
        let Some(ProviderSetup::SignedOut { executable, .. } | ProviderSetup::Ready { executable, .. }) = self.setup.get(&(scope.provider, scope.target.clone(), scope.login)) else { return };
        let request = token();
        self.sign_in.pending.insert(scope.clone(), request);
        self.sign_in.failures.remove(&scope);
        self.sign_in.changing.remove(&scope);
        self.effects.push(Effect::Authenticate { request, scope, method, executable: executable.clone() });
    }

    pub(super) fn cancel_authentication(&mut self, request: u64) {
        if self.sign_in.pending.values().any(|r| *r == request) {
            self.effects.push(Effect::CancelAuthentication { request });
            self.sign_in.finish(request, AuthResult::Cancelled);
        }
    }

    pub(super) fn sign_in_title(&self, id: SessionId) -> Option<String> {
        let scope = self.chats.get(&id)?.meta.quota_scope();
        let signed_out = scope.provider != ProviderKind::ZCode && matches!(self.setup.get(&(scope.provider, scope.target, scope.login)), Some(ProviderSetup::SignedOut { .. }));
        signed_out.then(|| format!("{} {}", if self.lang().0 { "Вход в" } else { "Sign in to" }, scope.provider.display_name()))
    }

    pub(super) fn sign_in_rows(&self, scope: &QuotaScope) -> Vec<Item> {
        let l = self.lang();
        let say = |en, ru| if l.0 { ru } else { en };
        let mut rows = Vec::new();
        if self.settings.hidden_logins.contains(scope) || self.sign_in.not_required(scope) {
            return rows;
        }
        if let Some(status) = self.sign_in.status(scope, l) {
            if let Some(request) = self.sign_in.pending.get(scope) {
                rows.push(Item::new(status, Action::CancelAuthentication(*request)).help(say("Finish in the provider’s browser or terminal.", "Завершите вход в браузере или терминале провайдера.")).value(l.t(L::Cancel)));
                return rows;
            }
            rows.push(Item::new(status, Action::Disabled).decor(Decor::Footnote));
        }
        let setup = self.setup.get(&(scope.provider, scope.target.clone(), scope.login));
        let (executable, signed_in) = match setup {
            _ if scope.provider == ProviderKind::ZCode && !scope.target.is_local() => return rows,
            Some(ProviderSetup::SignedOut { executable, .. }) => (executable, false),
            Some(ProviderSetup::Ready { executable, .. }) if scope.provider == ProviderKind::ZCode => (executable, self.zcode_account(scope)),
            Some(ProviderSetup::Ready { executable, .. }) if scope.provider.is_acp() => (executable, !self.sign_in.lapsed(scope)),
            _ => return rows,
        };
        if signed_in {
            let changing = self.sign_in.changing.contains(scope);
            let name = if matches!(scope.provider, ProviderKind::ZCode | ProviderKind::ANTIGRAVITY) { say("Signed in", "Вход выполнен") } else { say("ACP connected", "ACP подключён") };
            let value = if changing { say("Hide", "Скрыть") } else { say("Change sign-in…", "Сменить вход…") };
            rows.push(Item::new(name, Action::Account(accounts::Edit::ChangeSignIn(scope.clone()))).value(value));
            if !changing {
                return rows;
            }
        }
        let busy = self.chats.values().any(|c| c.meta.quota_scope() == *scope && c.using_resources());
        let action = |m| if busy { Action::Disabled } else { Action::Authenticate(Box::new(scope.clone()), m) };
        let title = |name: &str| if self.sign_in.failures.get(scope) == Some(&AuthResult::Expired) { say("Reauthenticate", "Войти повторно").to_owned() } else { name.to_owned() };
        let terminal = say("Continue in the official CLI. Close it to verify.", "Продолжите в официальном CLI. Закройте его для проверки.");
        match scope.provider {
            ProviderKind::Claude => rows.push(Item::new(title(say("Sign in to Claude", "Войти в Claude")), action(AuthMethod::Terminal)).help(terminal)),
            ProviderKind::ZCode => {
                rows.push(
                    Item::new(title(say("Sign in with Z.ai", "Войти через Z.ai")), action(AuthMethod::Browser))
                        .help(say("Start Plan or Coding Plan. Finish in your browser. ZCode Desktop keeps its own sign-in.", "Start Plan или Coding Plan. Завершите вход в браузере. Вход в ZCode Desktop не изменится.")),
                );
                if signed_in && scope.login.is_none() {
                    rows.push(Item::new(say("To sign out, enter /logout in a ZCode chat.", "Чтобы выйти из аккаунта, введите /logout в чате ZCode."), Action::Disabled).decor(Decor::Footnote));
                }
            }
            ProviderKind::Codex => {
                rows.push(Item::new(title(say("Sign in with ChatGPT", "Войти через ChatGPT")), action(AuthMethod::Browser)));
                rows.push(Item::new(say("Sign in with device code", "Войти по коду устройства"), action(AuthMethod::Device)).help(say("Requires device login enabled in the CLI and workspace.", "Вход по коду должен быть разрешён в CLI и рабочей области.")));
            }
            ProviderKind::Acp(agent) => {
                if let Some((_, methods)) = self.sign_in.methods.get(scope).filter(|(path, _)| path == executable) {
                    for (id, name) in methods {
                        let (name, help) = if agent == AcpAgent::Antigravity {
                            match id.as_str() {
                                "oauth-personal" => (say("Continue with Google", "Продолжить с Google"), say("Personal or eligible enterprise account. Complete sign-in in your browser.", "Личный или корпоративный аккаунт. Завершите вход в браузере.")),
                                "gemini-api-key" => {
                                    (say("Use configured Gemini API key", "Использовать настроенный ключ Gemini API"), say("Uses the CLI environment. API charges may apply separately.", "Используется окружение CLI. Запросы к API могут оплачиваться отдельно."))
                                }
                                "agent-platform" => ("Gemini Enterprise Agent Platform", say("Uses Google Cloud credentials and billing configured for the CLI.", "Используются настройки входа и оплаты Google Cloud для CLI.")),
                                _ => continue,
                            }
                        } else {
                            (name.as_str(), "ACP")
                        };
                        rows.push(Item::new(name, action(AuthMethod::Agent(id.clone()))).help(help));
                    }
                }
                let fallback = match agent {
                    AcpAgent::DeepSeek => Item::new(say("Configure a model provider", "Настроить поставщика модели"), Action::AuthGuide("https://github.com/deepseek-ai/deepseek-harness/blob/master/docs/user/guide/providers.md"))
                        .help(say("Configure credentials in DSH for the acp profile, then check again.", "Укажите данные в DSH для профиля acp и повторите проверку.")),
                    AcpAgent::Vibe => Item::new(say("Vibe authentication guide", "Инструкция по входу в Vibe"), Action::AuthGuide("https://docs.mistral.ai/vibe/code/use-vibe-in-other-ides")),
                    _ => {
                        let hint = match agent {
                            AcpAgent::Qwen => "/auth",
                            AcpAgent::Kimi | AcpAgent::Muse => "/login",
                            _ => terminal,
                        };
                        Item::new(say("Sign in via CLI", "Войти через CLI"), action(AuthMethod::Terminal)).help(hint)
                    }
                };
                rows.push(fallback);
            }
        }
        for row in rows.iter_mut().filter(|row| matches!(row.action, Action::Authenticate(..))).skip(usize::from(!signed_in)) {
            row.decor = Decor::Secondary;
        }
        rows
    }
}
