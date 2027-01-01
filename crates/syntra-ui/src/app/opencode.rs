use super::*;
use syntra_core::opencode::{Control, Failure, Inventory, Instruction, Model, Report, Server, Task, local_model, valid_name};

#[derive(Default)]
pub(super) struct State {
    hosts: HashMap<Target, Host>,
    performance: HashMap<SessionId, Timing>,
}

#[derive(Default)]
struct Host {
    pending: Option<(u64, Task)>,
    server_pending: Option<u64>,
    server: Option<(ConnectionId, Server)>,
    failed: bool,
    inventory: Option<Inventory>,
    error: Option<Failure>,
    checked: Option<Instant>,
    apply: Vec<String>,
}

#[derive(Default)]
struct Timing {
    start: i64,
    first: Option<i64>,
    rate: Option<f64>,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Page {
    target: Target,
    session: Option<SessionId>,
    screen: Screen,
}
#[derive(Clone, Debug, PartialEq)]
enum Screen {
    Home,
    Server,
    Models,
    Model(String),
    Port,
    Pull,
    Instruction(String),
    Confirm(Command),
}
#[derive(Clone, Debug, PartialEq)]
enum Command {
    Local(Task),
    Server(Option<ConnectionId>, Control),
    Time(Option<u16>),
    Port(u16),
    Instruction(String, String),
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Operation {
    target: Target,
    session: Option<SessionId>,
    command: Command,
}

impl Page {
    pub(super) fn editable(&self) -> bool {
        matches!(self.screen, Screen::Pull | Screen::Port | Screen::Instruction(_))
    }
    pub(super) fn title(&self) -> L {
        match self.screen {
            Screen::Pull => L::OpenCodePull,
            Screen::Port => L::OpenCodePort,
            Screen::Instruction(_) => L::OpenCodeAgent,
            _ => L::OpenCodeTools,
        }
    }
    fn go(&self, screen: Screen) -> Action {
        Action::Open(Panel::OpenCode(Arc::new(Self { screen, ..self.clone() })))
    }
    fn run(&self, command: Command) -> Action {
        Action::OpenCode(Arc::new(Operation { target: self.target.clone(), session: self.session, command }))
    }
}

fn gib(l: Lang, bytes: u64) -> String {
    let size = format!("{:.2}", bytes as f64 / 1073741824.);
    if l.0 {
        format!("{} ГиБ", size.replace('.', ","))
    } else {
        format!("{size} GiB")
    }
}
fn normalize(name: &str) -> String {
    if name.contains(':') {
        name.into()
    } else {
        format!("{name}:latest")
    }
}
fn selected(c: &Chat) -> Option<String> {
    if !c.meta.provider.is_opencode() {
        return None;
    }
    let id = c.meta.settings.model.as_deref()?;
    local_model(id).map(normalize)
}

fn error(l: Lang, f: Failure) -> &'static str {
    let (en, ru) = match f {
        Failure::Offline => ("Ollama is offline. Check the port or start Ollama.", "Нет связи с Ollama. Проверьте порт или запустите Ollama."),
        Failure::Busy => ("Finish active chats and pending operations first.", "Сначала завершите активные чаты и операции."),
        Failure::Foreign => ("Only local Ollama is supported. Set a loopback port.", "Поддерживается только локальная Ollama. Укажите локальный порт."),
        Failure::Invalid => ("Check the model name, port and Ollama API.", "Проверьте имя модели, порт и API Ollama."),
        Failure::Unavailable => ("Check the environment and Ollama installation.", "Проверьте среду и установку Ollama."),
        Failure::Changed => ("The model list changed. Refresh before continuing.", "Список моделей изменился. Обновите его."),
        Failure::Failed => ("Ollama rejected the request. Check model, disk space and available memory.", "Ollama отклонила запрос. Проверьте модель, место на диске и свободную память."),
        Failure::TooLarge => ("The model list exceeds the display limit.", "Список моделей превышает допустимый размер."),
        Failure::Unknown => ("Result unconfirmed. Refresh before repeating the operation.", "Результат не подтверждён. Обновите список перед повтором."),
    };
    if l.0 {
        ru
    } else {
        en
    }
}

impl App {
    pub(super) fn open_control_item(&self, target: &Target, chat: Option<&Chat>) -> Item {
        let page = Page { target: target.clone(), session: chat.map(|c| c.meta.id), screen: Screen::Home };
        let l = self.lang();
        let info = if chat.is_some_and(|c| selected(c).is_none()) { "MCP · HTTP · SSE" } else { "Ollama · MCP" };
        Item::new(l.t(L::OpenCodeTools), Action::Open(Panel::OpenCode(Arc::new(page)))).value(info)
    }

    pub(super) fn local_indicator(&self, c: &Chat) -> Option<&'static str> {
        let name = selected(c)?;
        let Some(host) = self.opencode.hosts.get(&c.meta.root.target) else { return Some("…") };
        if host.pending.as_ref().is_some_and(|(_, task)| !matches!(task, Task::Scan)) {
            return Some("…");
        }
        if host.error.is_some() {
            return Some("⚠");
        }
        let Some(inventory) = host.inventory.as_ref() else { return Some("…") };
        if inventory.version.is_none() {
            return Some("×");
        }
        Some(if inventory.models.iter().any(|m| m.name == name && m.memory.is_some()) { "●" } else { "○" })
    }

    pub(super) fn control_text(&self, page: &Page) -> Option<String> {
        match &page.screen {
            Screen::Port => Some(self.settings.opencode.endpoint(&page.target).port.to_string()),
            Screen::Instruction(agent) => self.settings.opencode.instruction(&page.target, Some(agent)).map(str::to_owned),
            _ => None,
        }
    }

    fn local_task(&mut self, target: &Target, task: Task) {
        if !self.targets.contains(target) || !self.settings.enabled(ProviderKind::Acp(AcpAgent::OpenCode)) {
            return;
        }
        let host = self.opencode.hosts.entry(target.clone()).or_default();
        if host.pending.is_some() {
            return;
        }
        let request = token();
        let port = self.settings.opencode.endpoint(target).port;
        host.pending = Some((request, task.clone()));
        host.error = None;
        self.effects.push(Effect::LocalModels { request, target: target.clone(), port, task });
    }

    fn server_task(&mut self, target: &Target, expected: Option<ConnectionId>, action: Control) {
        if !self.targets.contains(target) || !self.settings.enabled(ProviderKind::Acp(AcpAgent::OpenCode)) {
            return;
        }
        let host = self.opencode.hosts.entry(target.clone()).or_default();
        if host.server_pending.is_some() {
            return;
        }
        let request = token();
        host.server_pending = Some(request);
        host.failed = false;
        self.effects.push(Effect::OpenCodeControl { request, target: target.clone(), expected, action });
    }

    pub(super) fn open_controls(&mut self, page: &Page) {
        let t = &page.target;
        let h = self.opencode.hosts.get(t);
        if matches!(page.screen, Screen::Server) && h.is_none_or(|h| h.server.is_none() && !h.failed) {
            self.server_task(t, None, Control::Inspect)
        } else if (matches!(page.screen, Screen::Models) || matches!(page.screen, Screen::Home) && page.session.and_then(|id| self.chats.get(&id)).is_none_or(|c| selected(c).is_some())) && h.and_then(|h| h.checked).is_none_or(|at| at.elapsed() > Duration::from_secs(3))
        {
            self.local_task(t, Task::Scan);
        }
    }

    pub(super) fn local_result(&mut self, request: u64, result: Report) {
        let Some((_, host)) = self.opencode.hosts.iter_mut().find(|(_, h)| h.pending.as_ref().is_some_and(|r| r.0 == request)) else { return };
        host.pending = None;
        host.checked = Some(Instant::now());
        match result {
            Ok(data) => {
                host.inventory = Some(data);
                host.error = None
            }
            Err(err) => {
                host.error = Some(err);
                host.inventory = None
            }
        }
        if matches!(self.popup.as_ref().map(|p| &p.kind), Some(Panel::OpenCode(_) | Panel::Select(_, Selector::Model | Selector::Effort))) {
            self.refresh_choices()
        }
    }

    pub(super) fn server_result(&mut self, request: u64, result: Option<(ConnectionId, Server)>) {
        let Some(host) = self.opencode.hosts.values_mut().find(|h| h.server_pending == Some(request)) else { return };
        host.server_pending = None;
        host.failed = result.is_none();
        host.server = result;
        if matches!(self.popup.as_ref().map(|p| &p.kind), Some(Panel::OpenCode(_))) {
            self.refresh_choices()
        }
    }

    pub(super) fn opencode_metrics(&mut self, b: &Batch) {
        let Some(c) = self.chats.get(&b.session).filter(|c| c.meta.provider.is_opencode()) else { return };
        if self.opencode.performance.len() >= 256 && !self.opencode.performance.contains_key(&b.session) {
            self.opencode.performance.retain(|id, _| self.chats.contains_key(id));
            if self.opencode.performance.len() >= 256 {
                self.opencode.performance.clear()
            }
        }
        let timing = self.opencode.performance.entry(b.session).or_default();
        let now = now_ms();
        let mut finished = false;
        for change in b.changes.iter() {
            match change {
                Change::Status(s) => {
                    if let Some(turn) = &s.turn {
                        if turn.started_ms != timing.start {
                            *timing = Timing { start: turn.started_ms, ..Default::default() }
                        }
                    }
                }
                Change::Block { stream: Scope::Foreground, patch } => match patch {
                    Patch::Put { block, .. } if matches!(&block.body, Body::User { .. }) => *timing = Timing { start: now, ..Default::default() },
                    Patch::Put { block, .. } if matches!(&block.body,Body::Assistant{text,..} if !text.is_empty()) => {
                        timing.first.get_or_insert(now);
                    }
                    Patch::AppendText { text, .. } if !text.is_empty() => {
                        timing.first.get_or_insert(now);
                    }
                    Patch::FinishReply { summary, .. } => {
                        if timing.start <= 0 {
                            timing.start = summary.started_ms
                        }
                        let elapsed = summary.ended_ms.saturating_sub(summary.started_ms);
                        timing.rate = summary.usage.as_ref().and_then(|u| u.output).filter(|n| *n > 0 && elapsed > 0).map(|n| n as f64 * 1000. / elapsed as f64);
                        finished = true;
                    }
                    _ => {}
                },
                Change::Turn(turn) if turn.user_prompt != Some(false) => {
                    if let Some(summary) = &turn.summary {
                        let elapsed = summary.ended_ms.saturating_sub(summary.started_ms);
                        let tokens = turn.usage.or(summary.usage).and_then(|u| u.output);
                        timing.rate = tokens.filter(|n| *n > 0 && elapsed > 0).map(|n| n as f64 * 1000. / elapsed as f64);
                        if timing.start <= 0 {
                            timing.start = summary.started_ms
                        }
                    }
                    finished = true;
                }
                _ => {}
            }
        }
        if finished {
            let target = &c.meta.root.target;
            let name = c.applied().model.as_deref().and_then(local_model).map(normalize).or_else(|| selected(c));
            if let Some(name) = name {
                let host = self.opencode.hosts.entry(target.clone()).or_default();
                host.checked = None;
                if self.settings.opencode.endpoint(target).minutes.is_some() && host.apply.len() < 32 && !host.apply.contains(&name) {
                    host.apply.push(name)
                }
            }
        }
    }

    pub(super) fn control_tick(&mut self, now: Instant) -> Option<Duration> {
        if !self.settings.enabled(ProviderKind::Acp(AcpAgent::OpenCode)) {
            self.opencode.hosts.clear();
            return None;
        }
        self.opencode.hosts.retain(|t, _| self.targets.contains(t));
        let current = self.current().and_then(|id| self.chats.get(&id)).filter(|c| selected(c).is_some()).map(|c| c.meta.root.target.clone());
        let target = self.opencode.hosts.iter().find(|(_, h)| h.pending.is_none() && !h.apply.is_empty()).map(|(t, _)| t.clone()).or(current)?;
        let host = self.opencode.hosts.entry(target.clone()).or_default();
        if host.pending.is_some() {
            return None;
        }
        if let Some(name) = host.apply.pop() {
            let time = self.settings.opencode.endpoint(&target).minutes;
            self.local_task(&target, Task::Keep(name, time));
            return Some(Duration::from_secs(1));
        }
        let since = host.checked.map_or(Duration::MAX, |at| now.saturating_duration_since(at));
        let delay = Duration::from_secs(15).saturating_sub(since);
        if delay.is_zero() {
            self.local_task(&target, Task::Scan);
            Some(Duration::from_secs(15))
        } else {
            Some(delay)
        }
    }

    pub(super) fn control_action(&mut self, op: &Operation) {
        let target = &op.target;
        let screen;
        if !self.targets.contains(target) || !self.settings.enabled(ProviderKind::Acp(AcpAgent::OpenCode)) {
            return;
        }
        match &op.command {
            Command::Local(task) => {
                screen = match task {
                    Task::Load(n, _) | Task::Unload(n) => Screen::Model(n.clone()),
                    _ => Screen::Models,
                };
                self.local_task(target, task.clone());
            }
            Command::Server(conn, action) => {
                self.server_task(target, *conn, action.clone());
                screen = Screen::Server;
            }
            Command::Time(_) | Command::Port(_) => {
                let host = self.opencode.hosts.entry(target.clone()).or_default();
                if host.pending.is_some() {
                    return;
                }
                let mut endpoint = self.settings.opencode.endpoint(target);
                if let Command::Port(port) = op.command {
                    if port != 0 && port < 1024 {
                        return;
                    }
                    endpoint.port = port;
                    host.inventory = None;
                    host.checked = None;
                    host.apply.clear();
                } else if let Command::Time(time) = op.command {
                    endpoint.minutes = time;
                    let names = host
                        .inventory
                        .as_ref()
                        .into_iter()
                        .flat_map(|i| i.models.iter())
                        .filter(|m| m.memory.is_some() && self.chats.values().any(|c| &c.meta.root.target == target && selected(c).as_ref() == Some(&m.name)))
                        .take(32)
                        .map(|m| m.name.clone())
                        .collect::<Vec<_>>();
                    host.apply = names;
                }
                self.settings.opencode.local.retain(|x| &x.target != target);
                self.settings.opencode.local.push(endpoint);
                self.save_settings();
                screen = Screen::Models;
            }
            Command::Instruction(agent, text) => {
                let list = &mut self.settings.opencode.instructions;
                list.retain(|x| &x.target != target || &x.agent != agent);
                if !text.trim().is_empty() {
                    if list.len() >= 64 || text.len() > 4096 {
                        self.error(if self.lang().0 { "Достигнут лимит инструкций." } else { "Instruction limit reached." });
                        return;
                    }
                    list.push(Instruction { target: target.clone(), agent: agent.clone(), text: text.trim().into() })
                }
                self.save_settings();
                screen = Screen::Server;
            }
        }
        self.show(Panel::OpenCode(Arc::new(Page { target: target.clone(), session: op.session, screen })), Rect::default());
    }

    pub(super) fn control_rows(&self, page: &Page, input: &str) -> Vec<Item> {
        let l = self.lang();
        let say = |en, ru| if l.0 { ru } else { en };
        let t = &page.target;
        let empty = Host::default();
        let h = self.opencode.hosts.get(t).unwrap_or(&empty);
        let busy = h.pending.is_some();
        let endpoint = self.settings.opencode.endpoint(t);
        let scope = QuotaScope { provider: ProviderKind::Acp(AcpAgent::OpenCode), target: t.clone(), login: None };
        let mut rows = Vec::new();
        let note = |s: String| Item::new(s, Action::Disabled).decor(Decor::Footnote);
        let header = |s: String| Item::new(s, Action::Disabled).decor(Decor::Heading);
        let back = || Item::new(say("Back", "Назад"), page.go(Screen::Home));
        if !self.targets.contains(t) || !self.settings.enabled(scope.provider) {
            return vec![note(l.t(L::HostUnavailable).into())];
        }
        let chat = page.session.and_then(|id| self.chats.get(&id)).filter(|c| c.meta.provider.is_opencode() && &c.meta.root.target == t);
        let name = chat.and_then(selected);
        let active = self.chats.values().any(|c| c.meta.provider.is_opencode() && &c.meta.root.target == t && (c.status.turn.is_some() || c.status.compacting || !c.status.approvals.is_empty() || c.workers.has_running_agents()));
        let action = |cmd: Command| if busy || active && matches!(&cmd,Command::Local(task) if task.exclusive()) { Action::Disabled } else { page.run(cmd) };
        let confirm = |cmd: Command| if active || busy { Action::Disabled } else { page.go(Screen::Confirm(cmd)) };
        let info = h.inventory.as_ref();
        let status = |n: &str| info.and_then(|i| i.models.iter().find(|m| m.name == n));
        let operation = || match h.pending.as_ref().map(|(_, task)| task) {
            Some(Task::Load(..)) => say("Loading model…", "Загрузка модели…"),
            Some(Task::Unload(_)) => say("Unloading model…", "Выгрузка модели…"),
            Some(Task::Start) => say("Starting Ollama…", "Запуск Ollama…"),
            Some(Task::Pull(_)) => say("Downloading model…", "Скачивание модели…"),
            Some(Task::Remove(..)) => say("Deleting model…", "Удаление модели…"),
            _ => say("Checking Ollama…", "Проверка Ollama…"),
        };
        let details = |model: &Model, rows: &mut Vec<Item>| {
            let n = &model.name;
            if let Some(m) = &model.memory {
                rows.push(Item::new(say("Loaded · VRAM", "В памяти · VRAM"), Action::Disabled).value(&gib(l, m.vram)));
                rows.push(Item::new(say("RAM estimate", "Оценка RAM"), Action::Disabled).value(&gib(l, m.size.saturating_sub(m.vram))));
                rows.push(Item::new(say("Actual context", "Фактический контекст"), Action::Disabled).value(&m.context.map_or_else(|| "—".into(), |v| format!("{v}"))));
                rows.push(Item::new(say("Unload model", "Выгрузить модель"), action(Command::Local(Task::Unload(n.clone())))));
            } else {
                rows.push(Item::new(say("Load model", "Загрузить модель"), action(Command::Local(Task::Load(n.clone(), endpoint.minutes)))).value(say("Unloaded", "Не загружена")));
            }
        };
        let local = matches!(page.screen, Screen::Models | Screen::Model(_)) || matches!(page.screen, Screen::Home) && (name.is_some() || page.session.is_none());
        if local {
            let port = info.map_or(endpoint.port, |i| i.port);
            let host = if port == 0 { "Ollama".into() } else { format!("Ollama · 127.0.0.1:{port}") };
            rows.push(header(format!("{host} · {}", l.target(t))));
            if busy {
                rows.push(note(operation().into()))
            }
            if let Some(f) = h.error {
                rows.push(note(error(l, f).into()))
            }
            if active {
                rows.push(note(say("Model changes are locked during active work.", "Управление моделями заблокировано во время работы.").into()))
            }
            if info.is_some_and(|i| i.version.is_none()) {
                rows.push(Item::new(say("Start Ollama", "Запустить Ollama"), action(Command::Local(Task::Start))).value(say("Not running", "Не запущена")));
            }
        }

        match &page.screen {
            Screen::Home => {
                if let Some(n) = &name {
                    rows.push(header(n.clone()));
                    if let Some(m) = status(n) {
                        details(m, &mut rows)
                    } else if info.is_some_and(|i| i.version.is_some()) {
                        rows.push(note(say("This model is missing from this local server. Check the port.", "На этом локальном сервере нет такой модели. Проверьте порт.").into()))
                    }
                }
                if local {
                    rows.push(Item::new(say("Installed models and memory", "Установленные модели и память"), page.go(Screen::Models)).value(&info.and_then(|i| i.version.clone()).unwrap_or_default()));
                }
                if let Some(timing) = page.session.and_then(|id| self.opencode.performance.get(&id)) {
                    let ttft = timing.first.filter(|ms| timing.start > 0 && *ms >= timing.start).map(|ms| format!("{} {}", ms - timing.start, say("ms", "мс"))).unwrap_or_else(|| "—".into());
                    rows.push(Item::new(say("Time to first text", "До первого текста"), Action::Disabled).value(&ttft));
                    let rate = timing.rate.map_or_else(
                        || "—".into(),
                        |x| {
                            let number = if x < 0.1 { format!("<{}", l.fixed_decimal(0.1)) } else { l.fixed_decimal(x) };
                            format!("{} {}", number, say("tokens/s", "ток/с"))
                        },
                    );
                    rows.push(Item::new(say("Output per second · whole turn", "Скорость ответа за весь ход"), Action::Disabled).value(&rate));
                }
                rows.push(Item::new(say("Server, agents and MCP", "Сервер, агенты и MCP"), page.go(Screen::Server)).value(self.opencode_status(&scope)));
                rows.push(Item::new(say("Connect a provider", "Подключить поставщика"), Action::Open(Panel::Login(scope))).value(say("Accounts", "Аккаунты")));
            }
            Screen::Models => {
                rows.push(Item::new(say("Refresh", "Обновить"), action(Command::Local(Task::Scan))).value(&info.and_then(|i| i.version.clone()).unwrap_or_default()));
                rows.push(Item::new(say("Local Ollama port", "Локальный порт Ollama"), if busy { Action::Disabled } else { page.go(Screen::Port) }).value(&if endpoint.port == 0 { say("Auto", "Авто").into() } else { endpoint.port.to_string() }));
                rows.push(header(say("Unload after inactivity", "Выгружать при бездействии").into()));
                for (choice, title) in [(None, say("Ollama default", "По умолчанию Ollama")), (Some(5), say("5 minutes", "5 минут")), (Some(15), say("15 minutes", "15 минут")), (Some(30), say("30 minutes", "30 минут")), (Some(0), say("Keep loaded", "Не выгружать"))]
                {
                    let mut row = Item::new(title, action(Command::Time(choice)));
                    row.checked = Some(endpoint.minutes == choice);
                    rows.push(row);
                }
                rows.push(note(say("Applies to local models after Syntra turns. Other clients can change the timer.", "Таймер для локальных моделей после ответа в Syntra. Другие клиенты могут изменить его.").into()));
                if let Some(data) = info.filter(|i| i.version.is_some()) {
                    rows.push(Item::new(say("Download model", "Скачать модель"), if busy { Action::Disabled } else { page.go(Screen::Pull) }));
                    rows.push(header(format!("{} · {}", say("Installed", "Установлены"), data.models.len())));
                    for model in &data.models {
                        let state = if model.memory.is_some() { "●" } else { "○" };
                        rows.push(Item::new(format!("{state}  {}", model.name), page.go(Screen::Model(model.name.clone()))).value(&gib(l, model.bytes)));
                    }
                }
                rows.push(back());
            }
            Screen::Model(n) => {
                rows.push(header(n.clone()));
                if let Some(m) = status(n) {
                    details(m, &mut rows);
                    if let Some(c) = chat {
                        if let Some(item) = models::chat_catalogue(&self.setup, c).iter().find(|item| !item.unavailable && local_model(&item.id).is_some_and(|id| normalize(id) == *n)) {
                            rows.push(Item::new(say("Use in chat", "Выбрать для чата"), Action::Pick(c.meta.id, Choice::Model(c.meta.provider, Some(item.id.clone())))));
                        } else {
                            rows.push(note(say("Enable this model in OpenCode to select it in chat.", "Чтобы выбрать эту модель в чате, включите её в OpenCode.").into()));
                        }
                    }
                    if m.memory.is_none() {
                        rows.push(Item::new(say("Update from registry", "Обновить из каталога"), confirm(Command::Local(Task::Pull(n.clone())))));
                        rows.push(Item::new(say("Delete from disk", "Удалить с диска"), confirm(Command::Local(Task::Remove(n.clone(), m.digest.clone())))).value(&gib(l, m.bytes)));
                    }
                }
                rows.push(Item::new(say("All local models", "Все локальные модели"), page.go(Screen::Models)));
                rows.push(back());
            }
            Screen::Server => {
                rows.push(header(format!("OpenCode · {}", l.target(t))));
                let locked = h.server_pending.is_some();
                rows.push(Item::new(say("Run diagnostics", "Проверить подключение"), if locked { Action::Disabled } else { page.run(Command::Server(None, Control::Inspect)) }).value(if locked { l.t(L::Checking) } else { self.opencode_status(&scope) }));
                if h.failed {
                    rows.push(note(say("Operation not confirmed. Wait for active work to finish and run diagnostics again.", "Операция не подтверждена. Дождитесь окончания работы и повторите диагностику.").into()))
                }
                if let Some((conn, s)) = &h.server {
                    rows.push(Item::new(format!("OpenCode {} · HTTP + SSE", s.version), Action::Disabled).value(&format!("{} {} · {} {}", say("Models", "Модели"), s.models, say("Integrations", "Интеграции"), s.integrations)));
                    let command = |cmd| if locked || active { Action::Disabled } else { confirm(Command::Server(Some(*conn), cmd)) };
                    rows.push(Item::new(say("Restart OpenCode", "Перезапустить OpenCode"), command(Control::Restart)));
                    rows.push(header(say("MCP servers · profile", "Серверы MCP · профиль").into()));
                    if s.mcp.is_empty() {
                        rows.push(note(say("No MCP servers configured.", "В профиле нет серверов MCP.").into()))
                    }
                    for (server, state) in &s.mcp {
                        let connect = state != "connected";
                        let label = match state.as_str() {
                            "connected" => say("Disconnect", "Отключить"),
                            "failed" | "disabled" => say("Connect", "Подключить"),
                            "needs_auth" => say("Sign in", "Войти"),
                            _ => say("Pending", "Ожидание"),
                        };
                        let action = if matches!(state.as_str(), "connected" | "failed" | "disabled" | "needs_auth") { command(Control::Mcp { server: server.clone(), connect }) } else { Action::Disabled };
                        let description = match state.as_str() {
                            "connected" => say("Connected", "Подключено"),
                            "failed" => say("Connection failed", "Ошибка подключения"),
                            "disabled" => say("Disconnected", "Нет подключения"),
                            "needs_auth" => say("Authentication required", "Требуется вход"),
                            _ => say("Pending", "Ожидание"),
                        };
                        rows.push(Item::new(format!("{server} · {description}"), action).value(label));
                    }
                    rows.push(header(say("Instructions by agent", "Инструкции по агентам").into()));
                    for agent in std::iter::once("").chain(s.agents.iter().map(String::as_str)) {
                        let title = if agent.is_empty() { say("OpenCode default", "По умолчанию в OpenCode") } else { agent };
                        let value = if self.settings.opencode.instruction(t, Some(agent)).is_some() { say("Edit", "Изменить") } else { say("Add", "Добавить") };
                        rows.push(Item::new(title, page.go(Screen::Instruction(agent.into()))).value(value));
                    }
                }
                rows.push(back());
            }
            Screen::Port => {
                rows.push(note(say("Use the same loopback port as the Ollama provider in OpenCode. Set 0 for OLLAMA_HOST or 11434.", "Укажите локальный порт поставщика Ollama из OpenCode. Значение 0 использует OLLAMA_HOST или 11434.").into()));
                let next = input.trim().parse::<u16>().ok().filter(|n| *n == 0 || *n >= 1024);
                rows.push(Item::new(l.t(L::Save), next.map_or(Action::Disabled, |p| action(Command::Port(p)))));
            }
            Screen::Pull => {
                let name = normalize(input.trim());
                rows.push(note(say("Enter a registry name and tag. Downloading does not enable the model in OpenCode.", "Введите имя и тег из каталога. Скачанную модель нужно отдельно включить в OpenCode.").into()));
                rows.push(Item::new(say("Review download", "Проверить загрузку"), if valid_name(&name) { confirm(Command::Local(Task::Pull(name))) } else { Action::Disabled }));
            }
            Screen::Instruction(agent) => {
                rows.push(note(
                    say(
                        "Syntra prepends this text to each regular message for this agent in this environment. It will be sent to the model. Leave empty to clear. Do not enter secrets.",
                        "Syntra добавит текст в начало каждого обычного сообщения этому агенту в выбранной среде и отправит модели. Для сброса оставьте поле пустым. Не вводите секреты.",
                    )
                    .into(),
                ));
                rows.push(Item::new(l.t(L::Save), if input.len() > 4096 { Action::Disabled } else { page.run(Command::Instruction(agent.clone(), input.into())) }).value(&format!("{} / 4096", input.len())));
            }
            Screen::Confirm(command) => {
                let (title, details) = match command {
                    Command::Local(Task::Remove(n, _)) => (say("Permanently delete model", "Удалить модель с диска безвозвратно"), n.clone()),
                    Command::Local(Task::Pull(n)) => (say("Download or replace model · network and disk usage", "Скачать или заменить модель · расход трафика и места на диске"), n.clone()),
                    Command::Server(_, Control::Restart) => (say("Restart server and disconnect idle chats", "Перезапустить сервер и отключить неактивные чаты"), l.target(t)),
                    Command::Server(_, Control::Mcp { server, connect }) => (if *connect { say("Connect MCP · the configured program may run", "Подключить MCP · возможен запуск настроенной программы") } else { say("Disconnect MCP", "Отключить MCP") }, server.clone()),
                    _ => return vec![back()],
                };
                rows.push(note(format!("{title} · {details} · {}", l.target(t))));
                rows.push(Item::new(say("Cancel", "Отмена"), page.go(if matches!(command, Command::Local(_)) { Screen::Models } else { Screen::Server })));
                rows.push(Item::new(say("Confirm", "Подтвердить"), if active || busy { Action::Disabled } else { page.run(command.clone()) }));
            }
        }
        rows
    }
}
