use super::*;
mod opencode;
pub(super) mod device;

type AgentMethods = (String, Vec<(String, String)>);

struct Inventory {
    tools: Option<Vec<String>>,
    skills: Option<Vec<String>>,
    mcp: Option<Vec<(String, String)>>,
}

#[derive(Default)]
pub(super) struct State {
    qwen: HashMap<QuotaScope, syntra_core::records::QwenInventory>,
    inventory: HashMap<QuotaScope, Inventory>,
    pending: HashMap<QuotaScope, u64>,
    terminals: HashSet<u64>,
    no_login: HashSet<QuotaScope>,
    failures: HashMap<QuotaScope, AuthResult>,
    methods: HashMap<QuotaScope, AgentMethods>,
    agents: HashMap<QuotaScope, Vec<String>>,
    health: HashMap<QuotaScope, syntra_core::maintenance::AntigravityHealth>,
    device: device::Device,
    changing: HashSet<QuotaScope>,
}

impl State {
    pub(super) fn qwen_inventory(&mut self, scope: QuotaScope, inventory: syntra_core::records::QwenInventory) {
        if self.qwen.len() >= 128 {
            self.qwen.clear();
        }
        self.qwen.insert(scope, inventory);
    }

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
        if scope.provider == ProviderKind::Antigravity {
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

    pub(super) fn invalidate_opencode(&mut self, target: &Target) {
        let scope = QuotaScope { provider: ProviderKind::Acp(AcpAgent::OpenCode), target: target.clone(), login: None };
        self.observe(&scope, &ProviderSetup::Unknown);
    }

    pub(super) fn opencode_inventory(&mut self, scope: QuotaScope, tools: Option<Vec<String>>, skills: Option<Vec<String>>, mcp: Option<Vec<(String, String)>>) {
        if self.inventory.len() >= 128 {
            self.inventory.clear();
        }
        self.inventory.insert(scope, Inventory { tools, skills, mcp });
    }

    pub(super) fn opencode_agents(&mut self, scope: QuotaScope, agents: Vec<String>) {
        if self.agents.len() >= 128 {
            self.agents.clear();
        }
        self.agents.insert(scope, agents);
    }

    pub(super) fn chat_agents<'a>(&'a self, chat: &'a Chat) -> &'a [String] {
        if chat.status.connection.is_some() {
            return if chat.status.link == Link::Ready { &chat.status.opencode_agents } else { &[] };
        }
        if chat.started {
            return &[];
        }
        self.agents.get(&chat.meta.quota_scope()).map_or(&[], Vec::as_slice)
    }

    pub(super) fn observe(&mut self, scope: &QuotaScope, setup: &ProviderSetup) {
        self.device.observe(scope, setup);
        if !matches!(setup, ProviderSetup::Ready { .. } | ProviderSetup::Checking) {
            self.changing.remove(scope);
        }
        if !matches!(setup, ProviderSetup::Ready { .. }) {
            self.agents.remove(scope);
            self.inventory.remove(scope);
            self.qwen.remove(scope);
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
        self.terminals.remove(&request);
        self.device.forget(request);
        self.device.recheck(&scope);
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
        if self.not_required(scope) && !scope.provider.is_opencode() {
            return Some(say("No sign-in required", "Вход не требуется"));
        }
        use AuthResult::*;
        let device = scope.provider.device_login();
        Some(match self.failures.get(scope)? {
            Denied if device => say("Sign-in was declined.", "Вход отклонён."),
            Expired if device => say("The code expired. Sign in again for a new one.", "Код истёк. Войдите снова, чтобы получить новый."),
            TimedOut if device => say("Sign-in timed out. Try again.", "Время входа истекло. Повторите попытку."),
            Offline if device => say("No connection to Kimi. Check the network and try again.", "Нет связи с Kimi. Проверьте сеть и повторите попытку."),
            Unsupported | BrowserFailed if device => say("Update Kimi Code to sign in here.", "Обновите Kimi Code, чтобы войти здесь."),
            Failed if device => say("Sign-in failed. Try again.", "Не удалось войти. Повторите попытку."),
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
    pub(super) fn qwen_inventory_rows(&self, scope: &QuotaScope) -> Vec<Item> {
        let Some(data) = self.sign_in.qwen.get(scope) else { return Vec::new() };
        if !matches!(self.setup.get(&(scope.provider, scope.target.clone(), scope.login)), Some(ProviderSetup::Ready { .. })) {
            return Vec::new();
        }
        let ru = self.lang().0;
        let say = |en, ru_text| if ru { ru_text } else { en };
        let mut rows = vec![Item::new(say("Qwen Code in the home folder", "Qwen Code в домашней папке"), Action::Disabled)
            .help(say("Project settings can differ. Manage tools, hooks and extensions in Qwen Code.", "Настройки проектов могут отличаться. Управляйте инструментами, хуками и расширениями в Qwen Code."))
            .decor(Decor::Footnote)];
        rows.extend(self.qwen_workspace_rows(data).into_iter().map(|mut row| {
            row.value = None;
            row.decor(Decor::Footnote)
        }));
        rows
    }

    pub(super) fn qwen_workspace_rows(&self, data: &syntra_core::records::QwenInventory) -> Vec<Item> {
        let ru = self.lang().0;
        let say = |en, ru_text| if ru { ru_text } else { en };
        let mut rows = Vec::new();
        for (label, names) in [(say("Tools", "Инструменты"), &data.tools), (say("Skills", "Навыки"), &data.skills), (say("MCP servers", "Серверы MCP"), &data.mcp), (say("Agents", "Агенты"), &data.agents), (say("Extensions", "Расширения"), &data.extensions)]
        {
            let detail = match names.as_deref() {
                None => say("Unavailable", "Недоступно").to_owned(),
                Some([]) => say("None found", "Не найдены").to_owned(),
                Some(names) => names.join(" · "),
            };
            rows.push(Item::new(label, Action::Disabled).value(&detail).help(detail));
        }
        for (label, count) in [(say("Hooks", "Хуки"), data.hooks), (say("Instruction files", "Файлы инструкций"), data.instruction_files)] {
            let detail = count.map_or_else(|| say("Unavailable", "Недоступно").to_owned(), |count| count.to_string());
            rows.push(Item::new(label, Action::Disabled).value(&detail).help(detail));
        }
        rows
    }

    pub(super) fn authenticate(&mut self, scope: QuotaScope, method: AuthMethod) {
        let rows = if scope.provider.is_opencode() && matches!(method, AuthMethod::OpenCode(_)) { self.opencode_account_rows(&scope) } else { self.sign_in_rows(&scope) };
        if !rows.iter().any(|i| i.action == Action::Authenticate(Box::new(scope.clone()), method.clone()))
            || !self.settings.enabled(scope.provider)
            || !self.settings.accepts_login(&scope)
            || self.settings.hidden_logins.contains(&scope)
            || !self.targets.contains(&scope.target)
        {
            return;
        }
        self.begin_authentication(scope, method);
    }

    fn begin_authentication(&mut self, scope: QuotaScope, method: AuthMethod) {
        let Some(ProviderSetup::SignedOut { executable, .. } | ProviderSetup::Ready { executable, .. }) = self.setup.get(&(scope.provider, scope.target.clone(), scope.login)) else { return };
        let request = token();
        self.sign_in.pending.insert(scope.clone(), request);
        if matches!(method, AuthMethod::Terminal | AuthMethod::OpenCode(_)) || method == AuthMethod::Device && !scope.provider.device_login() {
            self.sign_in.terminals.insert(request);
        }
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
        if self.settings.hidden_logins.contains(scope) || self.sign_in.not_required(scope) && !scope.provider.is_opencode() && scope.provider != ProviderKind::Qwen && !scope.provider.device_login() {
            return rows;
        }
        if let Some(status) = self.sign_in.status(scope, l) {
            if let Some(request) = self.sign_in.pending.get(scope) {
                let hint = if scope.provider.device_login() {
                    say("Confirm the code in your browser.", "Подтвердите код в браузере.")
                } else {
                    say("Finish in the provider’s browser or terminal.", "Завершите вход в браузере или терминале провайдера.")
                };
                rows.push(Item::new(status, Action::CancelAuthentication(*request)).help(hint).value(l.t(L::Cancel)));
                self.code_rows(*request, &mut rows);
                return rows;
            }
            rows.push(Item::new(status, Action::Disabled).decor(Decor::Footnote));
        }
        let setup = self.setup.get(&(scope.provider, scope.target.clone(), scope.login));
        let (executable, signed_in) = match setup {
            _ if scope.provider == ProviderKind::ZCode && !scope.target.is_local() => return rows,
            Some(ProviderSetup::SignedOut { executable, .. }) => (executable, false),
            Some(ProviderSetup::Ready { executable, .. }) if scope.provider == ProviderKind::ZCode => (executable, self.zcode_account(scope)),
            Some(ProviderSetup::Ready { executable, .. }) if scope.provider.uses_acp() => (executable, !self.sign_in.lapsed(scope)),
            Some(ProviderSetup::Ready { executable, .. }) if scope.provider.uses_cli_policy() => (executable, false),
            _ => return rows,
        };
        if signed_in {
            let changing = self.sign_in.changing.contains(scope);
            let name = if matches!(scope.provider, ProviderKind::ZCode | ProviderKind::Antigravity) { say("Signed in", "Вход выполнен") } else { say("ACP connected", "ACP подключён") };
            let value = if changing { say("Hide", "Скрыть") } else { say("Change sign-in…", "Сменить вход…") };
            rows.push(Item::new(name, Action::Account(accounts::Edit::ChangeSignIn(scope.clone()))).value(value));
            if !changing {
                return rows;
            }
        }
        let busy = self.chats.values().any(|c| c.meta.quota_scope() == *scope && c.using_resources());
        if scope.provider.is_opencode() {
            if busy {
                rows.push(Item::new(say("Finish active chats and tasks before changing model access.", "Завершите активные чаты и задачи перед сменой доступа к моделям."), Action::Disabled).decor(Decor::Footnote));
                return rows;
            }
            if self.opencode_unavailable(scope) || self.maintenance.provider_busy(scope.provider) {
                return rows;
            }
        }
        if scope.provider.device_login() {
            rows.extend(self.device_rows(scope, busy));
            return rows;
        }
        let action = |m| if busy { Action::Disabled } else { Action::Authenticate(Box::new(scope.clone()), m) };
        let title = |name: &str| if self.sign_in.failures.get(scope) == Some(&AuthResult::Expired) { say("Reauthenticate", "Войти повторно").to_owned() } else { name.to_owned() };
        let terminal = say("Continue in the official CLI. Close it to verify.", "Продолжите в официальном CLI. Закройте его для проверки.");
        match scope.provider {
            ProviderKind::Claude => rows.push(Item::new(title(say("Sign in to Claude", "Войти в Claude")), action(AuthMethod::Terminal)).help(terminal)),
            p if p.is_opencode() => {
                let hint = say("Choose a provider in opencode auth login. Close the CLI to recheck.", "Выберите поставщика в opencode auth login. Закройте CLI для проверки.");
                rows.push(Item::new(title(say("Sign in to a model provider", "Войти у поставщика модели")), action(AuthMethod::Terminal)).help(hint));
            }
            ProviderKind::Qwen => {
                if self.sign_in.qwen.get(scope).is_some_and(|data| data.browser) && self.settings.qwen_daemon != syntra_core::records::QwenDaemonMode::Existing {
                    rows.push(Item::new(title(say("Sign in to Qwen", "Войти в Qwen")), action(AuthMethod::Browser)).help(say("Continue in your browser. Qwen Code manages the sign-in.", "Продолжите в браузере. Входом управляет Qwen Code.")));
                }
                rows.push(Item::new(say("Set up model access", "Доступ к модели"), action(AuthMethod::Terminal)).help(say("Run /auth in Qwen Code, then exit to recheck.", "Выполните /auth в Qwen Code и выйдите для проверки.")));
            }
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
            ProviderKind::Antigravity | ProviderKind::Acp(_) => {
                if let Some((_, methods)) = self.sign_in.methods.get(scope).filter(|(path, _)| path == executable) {
                    for (id, name) in methods {
                        let (name, help) = if scope.provider == ProviderKind::Antigravity {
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
                let fallback = match scope.provider {
                    ProviderKind::Acp(AcpAgent::DeepSeek) => Item::new(say("Configure a model provider", "Настроить поставщика модели"), Action::AuthGuide("https://github.com/deepseek-ai/deepseek-harness/blob/master/docs/user/guide/providers.md"))
                        .help(say("Configure credentials in DSH for the acp profile, then check again.", "Укажите данные в DSH для профиля acp и повторите проверку.")),
                    ProviderKind::Acp(AcpAgent::Vibe) => Item::new(say("Vibe authentication guide", "Инструкция по входу в Vibe"), Action::AuthGuide("https://docs.mistral.ai/vibe/code/use-vibe-in-other-ides")),
                    _ => {
                        let hint = match scope.provider {
                            ProviderKind::Acp(AcpAgent::Muse) => "/login",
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
