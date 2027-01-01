use super::*;
mod prompts;
mod copies;

pub(super) fn label(provider: ProviderKind, name: &str) -> Option<L> {
    let claude = provider == ProviderKind::Claude;
    Some(match name {
        "exit" | "quit" => L::UtilityExit,
        "feedback" => L::UtilityReport,
        "logout" => L::UtilityLogout,
        "fork" => L::ForkChat,
        "share" | "bug" if claude => L::UtilityReport,
        "bg" | "background" if claude => L::BackgroundChat,
        "branch" if claude => L::BranchChat,
        "restart" | "update" if claude => L::RestartChat,
        "stop" if claude => L::Stop,
        "access" | "passes" | "rate-limit-options" | "rc" | "remote-control" | "sandbox" | "schedule" | "routines" | "ship" | "auto-mode-setup" | "upgrade" | "usage-credits" if claude => claude_extra::label(name),
        _ if claude => return None,
        "worktree" => L::UtilityTree,
        "prompts:<name>" => L::UtilityPrompt,
        "cloud" => L::UtilityCloud,
        "cloud-environment" => L::UtilityEnvironment,
        "daemon" => L::UtilityDaemon,
        "pet" | "pets" | "statusline" | "title" | "tui" | "vim" | "voice" | "ide" | "ide-context" | "presets" | "persistent" | "approve" | "app" | "chat" | "init" => codex_extra::label(name),
        _ => return None,
    })
}

#[derive(Default)]
pub(super) struct State {
    pending: HashMap<u64, Arc<Dialog>>,
    environments: HashMap<SessionId, (TargetPath, QuotaProfile, String)>,
    results: VecDeque<Arc<Dialog>>,
}

#[derive(Clone, PartialEq)]
pub(super) struct Dialog {
    pub(super) title: L,
    pub(super) input: bool,
    id: SessionId,
    project: ProjectId,
    provider: ProviderKind,
    profile: QuotaProfile,
    root: TargetPath,
    revision: u64,
    operation: Utility,
    args: String,
    output: Option<Arc<str>>,
    running: Option<(u64, bool)>,
    source: copies::Source,
    left: Option<Arc<str>>,
}

impl std::fmt::Debug for Dialog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Dialog").field("title", &self.title).finish_non_exhaustive()
    }
}

fn profile(app: &App, c: &Chat) -> QuotaProfile {
    app.quota.profile(&QuotaScope { login: c.meta.history.login, provider: c.meta.provider, target: c.meta.root.target.clone() })
}

fn registered_workspace(app: &App, c: &Chat) -> bool {
    app.projects.iter().any(|p| !p.archived && p.id == c.meta.project && p.workspaces.iter().any(|w| w.id == c.meta.workspace && w.root == c.meta.root))
}

impl Dialog {
    fn same_source(&self, app: &App) -> bool {
        app.chats.get(&self.id).is_some_and(|c| {
            (!self.operation.creates_copy() || registered_workspace(app, c))
                && c.meta.project == self.project
                && c.meta.provider == self.provider
                && self.root == c.meta.root
                && (!self.operation.account_bound() || self.profile == profile(app, c))
                && app.settings.enabled(self.provider)
        })
    }
    fn unchanged(&self, app: &App) -> bool {
        if matches!(self.operation, Utility::WorktreeBranch(_)) {
            return self.same_source(app) && app.chats.get(&self.id).is_some_and(|c| app.can_copy(c));
        }
        self.same_source(app) && app.chats.get(&self.id).is_some_and(|c| c.scope == Scope::Foreground && c.editor.draft.revision == self.revision && c.attaching == 0 && c.editor.draft.attachments.is_empty() && c.editor.preedit.text.is_empty())
    }
}

pub(super) fn input_error(c: &Chat, args: &str) -> Option<L> {
    if c.attaching > 0 {
        Some(L::WaitAttachments)
    } else if !c.editor.draft.attachments.is_empty() {
        Some(L::SlashAttachments)
    } else if !c.editor.preedit.text.is_empty() {
        Some(L::SlashInput)
    } else if args.contains(['\0', '\u{1e}', '\u{1f}']) {
        Some(L::SlashCharacters)
    } else {
        None
    }
}

pub(super) fn lines(rows: &mut Vec<Item>, text: &str) {
    for part in text.lines() {
        let mut tail = part;
        while !tail.is_empty() && rows.len() < 160 {
            let end = tail.char_indices().nth(52).map_or(tail.len(), |(i, _)| i);
            let stop = if end < tail.len() { tail[..end].rfind(' ').filter(|i| *i > end / 2).unwrap_or(end) } else { end };
            rows.push(Item::new(&tail[..stop], Action::Disabled).tip(part.chars().take(400).collect::<String>()));
            tail = tail[stop..].trim_start();
        }
        if rows.len() >= 160 {
            break;
        }
    }
}
impl State {
    pub(super) fn blocks_restart(&self) -> bool {
        !self.pending.is_empty()
    }
}

impl App {
    pub(super) fn select_prompt(&mut self, key: u64, name: &str) {
        let Some(p) = self.popup.as_ref().filter(|p| p.field == key) else { return };
        let Panel::Utility(d) = &p.kind else { return };
        if !matches!(&d.operation,Utility::Prompt(n) if n.is_empty()) || !d.unchanged(self) || self.current() != Some(d.id) || !d.output.as_ref().is_some_and(|s| s.lines().any(|l| l == name)) {
            return;
        }
        let id = d.id;
        self.popup = None;
        self.set_utility_draft(id, &format!("/prompts:{name} "));
        self.focus_field(Field::Composer(id));
    }
    fn set_utility_draft(&mut self, id: SessionId, text: &str) {
        if let Some(c) = self.chats.get_mut(&id) {
            c.editor.select_all();
            c.editor.insert(text, false)
        }
    }
    pub(super) fn dispatch_extra(&mut self, id: SessionId, name: &str, word: &str, args: &str, cx: &mut dyn WindowCx) {
        self.suggestions = None;
        let l = self.lang();
        let Some(c) = self.chats.get(&id) else { return };
        let provider = c.meta.provider;
        let Some(title) = label(provider, name) else { return };
        if self.closing || self.current() != Some(id) {
            self.error(l.t(L::SlashExpired));
            return;
        }
        if let Some(reason) = input_error(c, args).filter(|_| name != "stop") {
            self.error(l.t(reason));
            return;
        }
        let args = args.trim();
        match name {
            "exit" | "quit" => {
                if !args.is_empty() {
                    self.error(l.t(L::SlashNoArgs));
                    return;
                }
                if let Some(tab) = self.active() {
                    self.set_utility_draft(id, "");
                    self.run(Action::Close(tab), Rect::default(), cx)
                }
                return;
            }
            "fork" | "branch" | "bg" | "background" | "stop" | "restart" | "update" => return self.run_fork_command(id, if name == "update" { "restart" } else { name }, args),
            _ => {}
        }
        if c.meta.history.login.is_some() {
            self.account_detail(c.meta.quota_scope());
            return;
        }
        let profile = profile(self, c);
        let root = c.meta.root.clone();
        let environment = self.utilities.environments.get(&id).filter(|(r, p, _)| r == &root && p == &profile).map(|(_, _, s)| s.clone()).unwrap_or_default();
        if name == "cloud" && environment.is_empty() && self.utilities.environments.contains_key(&id) {
            self.error(if l.0 { "Профиль или проект изменился. Выберите среду заново через /cloud-environment." } else { "Profile or project changed. Select the environment again with /cloud-environment." });
            return;
        }
        let input = args.is_empty() && matches!(name, "cloud" | "cloud-environment" | "bug" | "feedback" | "share");
        let operation = match name {
            "daemon" => Utility::Daemon(if args.is_empty() { "version".to_owned() } else { args.to_owned() }),
            "cloud" | "cloud-environment" => Utility::Cloud { environment, prompt: args.to_owned() },
            "logout" if args.is_empty() => Utility::Logout(provider),
            "logout" => {
                self.error(l.t(L::SlashNoArgs));
                return;
            }
            "worktree" if !registered_workspace(self, c) => {
                self.error(if l.0 {
                    "Рабочая папка чата не входит в этот проект. Откройте рабочие копии Git в меню исходного проекта."
                } else {
                    "This working folder does not belong to the selected project. Open Git worktrees from the original project menu."
                });
                return;
            }
            "worktree" if self.creating_copy() => {
                self.show_running_copy();
                return;
            }
            "worktree" => Utility::Worktree(if args.is_empty() { format!("syntra-{}", SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis()) } else { args.to_owned() }),
            "feedback" | "share" | "bug" => Utility::Report { provider, description: args.into() },
            "prompts:<name>" => Utility::Prompt(word.split_once(':').map_or("", |(_, n)| if n == "<name>" { "" } else { n }).to_owned()),
            _ if provider == ProviderKind::Claude => return self.run_claude_extra(id, name, args, cx),
            _ => return self.run_codex_extra(id, name, args, cx),
        };
        if let Some(index) = self.utilities.results.iter().position(|d| d.id == id && d.title == title && d.same_source(self)) {
            if let Some(d) = self.utilities.results.remove(index) {
                self.show(Panel::Utility(d), Rect::default());
                return;
            }
        }
        let mut dialog = Arc::new(Dialog { title, id, project: c.meta.project, root, profile, provider, operation, input, revision: c.editor.draft.revision, args: args.into(), output: None, running: None, source: Default::default(), left: None });
        if dialog.operation.creates_copy() {
            self.find_source(Arc::make_mut(&mut dialog));
        }
        if matches!(dialog.operation, Utility::Prompt(_)) || matches!(&dialog.operation,Utility::Daemon(a) if a=="version") {
            self.start_utility(dialog)
        } else {
            self.show(Panel::Utility(dialog), Rect::default())
        }
    }

    pub(super) fn utility_rows(&self, d: &Dialog, p: &Popup) -> Vec<Item> {
        let l = self.lang();
        let say = |en: &'static str, ru: &'static str| if l.0 { ru } else { en };
        let mut rows = vec![Item::new(format!("{} · {}", d.provider.label(), l.target(&d.root.target)), Action::Disabled)];
        if d.running.is_some() || d.left.is_some() || matches!(d.operation, Utility::WorktreeBranch(_)) {
            self.copy_rows(d, p, &mut rows);
            return rows;
        }
        if matches!(d.operation, Utility::Worktree(_)) && d.same_source(self) && self.current() == Some(d.id) {
            rows.push(Item::new(l.t(L::ExistingTree), Action::Worktree(p.field, worktrees::Step::Browse(d.project, d.root.clone()))));
        }
        if let Some(text) = &d.output {
            if !d.same_source(self) && !matches!(d.operation, Utility::Logout(_)) {
                return vec![Item::new(l.t(L::SlashExpired), Action::Dismiss)];
            }
            if matches!(d.operation, Utility::Prompt(_)) {
                if text.is_empty() {
                    rows.push(Item::new(l.t(L::Empty), Action::Disabled))
                }
                for name in text.lines().take(128) {
                    rows.push(Item::new(format!("/prompts:{name}"), Action::SelectPrompt(p.field, name.into())))
                }
                rows.push(Item::new(l.t(L::Cancel), Action::Dismiss));
                return rows;
            }
            let complete = if matches!(d.operation, Utility::Worktree(_)) {
                let connected = self.projects.iter().find(|pr| pr.id == d.project).is_some_and(|pr| pr.workspaces.iter().any(|w| w.root.target == d.root.target && w.root.path.as_ref() == text.as_ref()));
                if connected {
                    say("Worktree connected", "Рабочая копия подключена")
                } else if self.folders.iter().any(|f| f.project == Some(d.project) && f.root.target == d.root.target && f.root.path.as_ref() == text.as_ref()) {
                    say("Created. Waiting for registration", "Создана. Ожидание регистрации")
                } else {
                    say("Created. Connect the existing worktree.", "Копия создана. Подключите её вручную.")
                }
            } else {
                say("Done", "Готово")
            };
            rows.push(Item::new(complete, Action::Dismiss));
            if !text.is_empty() {
                rows.push(Item::new(l.t(L::Copy), Action::CopyCommand(text.to_string())));
                lines(&mut rows, text);
            }
            return rows;
        }
        let (detail, action) = match &d.operation {
            Utility::Logout(provider) if provider.device_login() => (sign_in::device::shared_account(l), say("Sign out", "Выйти из аккаунта")),
            Utility::Logout(_) => (say("Sign out for all chats of this provider on this host. Idle sessions will disconnect.", "Выйти из аккаунта во всех чатах провайдера в этой среде. Свободные подключения закроются."), say("Sign out", "Выйти из аккаунта")),
            Utility::Report { .. } => (
                say("Save a Markdown report in your home folder. Only the description, version, OS and provider are included. Nothing is uploaded.", "Сохранить Markdown в домашнюю папку. Только описание, версия, ОС и провайдер. Отправки по сети нет."),
                say("Save report", "Сохранить отчёт"),
            ),
            Utility::Cloud { environment, .. } => {
                rows.push(Item::new(format!("{} · {}", say("Environment", "Среда"), if environment.is_empty() { "default" } else { environment }), Action::Disabled));
                if d.title == L::UtilityEnvironment {
                    (say("Saved environment ID for this tab, or default to reset.", "ID сохранённой среды для этой вкладки или default для сброса."), say("Set environment", "Выбрать среду"))
                } else {
                    (
                        say("Send this task to Codex Cloud in a separate session. Cloud permissions apply. It can change files and consume quota.", "Отправить задачу в отдельный сеанс Codex Cloud с правами облачной среды. Возможны изменения файлов и расход лимита."),
                        say("Run in cloud", "Запустить в облаке"),
                    )
                }
            }
            Utility::Daemon(op) if matches!(op.as_str(), "start" | "restart") => {
                lines(&mut rows, say("Run this in the environment’s terminal so the daemon stays running.", "Выполните команду в терминале этой среды, чтобы служба продолжала работать."));
                let command = format!("codex app-server daemon {op}");
                rows.push(Item::new(&command, Action::CopyCommand(command.clone())).value(l.t(L::Copy)).decor(Decor::Command));
                return rows;
            }
            Utility::Daemon(_) => (say("Stopping the Codex daemon can interrupt other clients.", "Остановка службы Codex может прервать работу других клиентов."), say("Stop", "Остановить")),
            Utility::Worktree(name) => {
                rows.push(Item::new(d.root.path.as_ref(), Action::Disabled));
                if !self.copy_place(d, name, &mut rows) {
                    return rows;
                }
                (
                    say("Create a sibling Git worktree at HEAD (detached) and register it in this project. Checkout can run repository hooks.", "Создать соседнюю рабочую копию Git на HEAD без ветки и добавить в проект. Возможен запуск хуков Git."),
                    say("Create worktree", "Создать рабочую копию"),
                )
            }
            Utility::Prompt(_) | Utility::WorktreeBranch(_) => return rows,
        };
        lines(&mut rows, detail);
        if !d.input && !d.args.is_empty() {
            rows.push(Item::new(d.args.chars().take(200).collect::<String>(), Action::Disabled).tip(d.args.chars().take(1024).collect::<String>()));
        }
        rows.push(Item::new(l.t(L::Cancel), Action::Dismiss));
        rows.push(Item::new(action, Action::RunUtility(p.field)));
        rows
    }

    pub(super) fn run_utility(&mut self, key: u64) {
        let Some(p) = self.popup.as_ref().filter(|p| p.field == key) else { return };
        let Panel::Utility(d) = &p.kind else { return };
        if d.output.is_some() {
            return;
        }
        let mut d = d.clone();
        if d.input {
            let value = p.editor.draft.text.trim();
            if value.is_empty() {
                let l = self.lang();
                let reason = match d.title {
                    L::CopyBranch => l.t(L::BranchName),
                    L::UtilityEnvironment => {
                        if l.0 {
                            "Введите ID среды или default для сброса."
                        } else {
                            "Enter an environment ID or default to reset it."
                        }
                    }
                    L::UtilityCloud => {
                        if l.0 {
                            "Введите описание задачи для Codex Cloud."
                        } else {
                            "Enter a task description for Codex Cloud."
                        }
                    }
                    _ => {
                        if l.0 {
                            "Введите описание для локального отчёта."
                        } else {
                            "Enter a description for the local report."
                        }
                    }
                };
                self.error(reason);
                return;
            }
            let edit = Arc::make_mut(&mut d);
            edit.args = value.into();
            match &mut edit.operation {
                Utility::Report { description, .. } => *description = value.into(),
                Utility::Cloud { prompt, .. } => *prompt = value.into(),
                Utility::WorktreeBranch(name) => *name = value.into(),
                _ => return,
            }
        }
        self.start_utility(d);
    }
    pub(super) fn sign_out_blocked(&self, provider: ProviderKind, target: &Target) -> Option<&'static str> {
        let active = self.chats.values().any(|c| c.meta.provider == provider && c.meta.root.target == *target && (c.status.turn.is_some() || c.pending.is_some() || !c.outbox.state.items.is_empty() || c.workers.active() != Default::default()));
        let reason = if self.lang().0 {
            "Перед выходом завершите задачи и обработайте очередь во всех чатах этого провайдера в этой среде."
        } else {
            "Before signing out, finish tasks and process queued messages for this provider in this environment."
        };
        active.then_some(reason)
    }

    fn start_utility(&mut self, d: Arc<Dialog>) {
        let l = self.lang();
        if self.current() != Some(d.id) || !d.unchanged(self) {
            self.error(l.t(L::SlashExpired));
            return;
        }
        if self.utilities.pending.len() >= 8 {
            self.error(if l.0 { "Уже выполняются 8 команд. Дождитесь завершения одной из них." } else { "8 commands are running. Wait for one to finish." });
            return;
        }
        if self.utilities.pending.values().any(|q| q.id == d.id || q.provider == d.provider && q.root.target == d.root.target && (matches!(q.operation, Utility::Logout(_)) || matches!(d.operation, Utility::Logout(_)))) {
            self.error(if l.0 { "Дождитесь завершения команды." } else { "Wait for the running command." });
            return;
        }
        let valid = |s: &str| !s.is_empty() && s.len() <= 128 && !s.starts_with(['.', '-']) && !s.ends_with('.') && s.chars().all(|c| c.is_alphanumeric() || matches!(c, '.' | '-' | '_'));
        let say = |en: &'static str, ru: &'static str| if l.0 { ru } else { en };
        let reason = match &d.operation {
            Utility::Daemon(a) if !matches!(a.as_str(), "version" | "stop") => Some(say("Use /daemon version or /daemon stop. Start or restart in the terminal.", "Используйте /daemon version или /daemon stop. Запуск и перезапуск доступны в терминале.")),
            Utility::Report { description, .. } if description.is_empty() || description.len() > 8192 => Some(say("Enter a report description of up to 8 KiB.", "Введите описание отчёта объёмом до 8 КиБ.")),
            Utility::Cloud { prompt, .. } if d.title == L::UtilityEnvironment => (!valid(prompt)).then_some(l.t(L::InvalidUtilityName)),
            Utility::Cloud { prompt, .. } if prompt.is_empty() || prompt.len() > 16384 => Some(say("Enter a Codex Cloud task of up to 16 KiB.", "Введите задачу для Codex Cloud объёмом до 16 КиБ.")),
            Utility::Logout(_) => self.sign_out_blocked(d.provider, &d.root.target),
            operation if operation.creates_copy() && self.creating_copy() => Some(l.t(L::CopyBusy)),
            Utility::WorktreeBranch(name) if !syntra_core::git::valid_branch(name) => Some(l.t(L::BranchName)),
            Utility::Worktree(_) if d.root.path.is_empty() => Some(l.t(L::Choose)),
            Utility::Worktree(name) if !valid(name) => Some(l.t(L::InvalidUtilityName)),
            Utility::Worktree(_) | Utility::WorktreeBranch(_) if self.folders.len() >= 64 => Some(l.t(L::FolderBusy)),
            Utility::Worktree(name) | Utility::WorktreeBranch(name) if self.new_copy_path(&d, name).is_none() => Some(say("The folder for the copy is not known yet.", "Папка для копии ещё не определена.")),
            Utility::Prompt(name) if !name.is_empty() && !valid(name) => Some(l.t(L::InvalidUtilityName)),
            _ => None,
        };
        if let Some(reason) = reason {
            self.error(reason);
            return;
        }
        self.popup = None;
        if d.title == L::UtilityEnvironment {
            self.utilities.environments.retain(|id, _| self.chats.contains_key(id));
            if d.args == "default" {
                self.utilities.environments.remove(&d.id);
            } else {
                self.utilities.environments.insert(d.id, (d.root.clone(), d.profile, d.args.clone()));
            }
            self.set_utility_draft(d.id, "");
            self.error(format!("Codex Cloud · {}", d.args));
            return;
        }
        let request = token();
        self.effects.push(Effect::Utility { request, root: d.root.clone(), provider: d.provider, profile: d.profile, operation: d.operation.clone() });
        if d.operation.creates_copy() {
            self.track_copy(request, d);
            return;
        }
        self.utilities.pending.insert(request, d);
        self.operation(request, if l.0 { "Команда выполняется…" } else { "Running command…" });
    }
    pub(super) fn utility_result(&mut self, request: u64, result: Result<Arc<str>, String>) {
        let Some(mut d) = self.utilities.pending.remove(&request) else { return };
        self.notification_host.finish_operation(request);
        if matches!(self.popup.as_ref().map(|p| &p.kind), Some(Panel::Utility(open)) if open.running.is_some_and(|(id, _)| id == request)) {
            self.popup = None;
        }
        let l = self.lang();
        let text = match result {
            Ok(text) => text,
            Err(detail) if syntra_core::git::settled(&detail) => {
                self.copy_refused(d, &detail);
                return;
            }
            Err(detail) => {
                let say = |en: &'static str, ru: &'static str| if l.0 { ru } else { en };
                let reason = match &d.operation {
                    Utility::Worktree(_) | Utility::WorktreeBranch(_) => say("Git did not confirm creation. Check Git worktrees in the project menu before retrying.", "Создание не подтверждено. Перед повтором проверьте «Рабочие копии Git» в меню проекта."),
                    Utility::Logout(_) => say("Sign-out not confirmed. Check the account in provider settings.", "Выход из аккаунта не подтверждён. Проверьте аккаунт в настройках провайдера."),
                    Utility::Report { .. } => say("Report save not confirmed. Check your home folder and write permissions.", "Сохранение отчёта не подтверждено. Проверьте домашнюю папку и права на запись."),
                    Utility::Cloud { .. } => say("Cloud submission not confirmed. Check Codex Cloud tasks before resubmitting.", "Отправка не подтверждена. Перед повторной отправкой проверьте задачи в Codex Cloud."),
                    Utility::Daemon(op) if op == "version" => say("Could not read the daemon version. Check the Codex installation.", "Не удалось узнать версию службы. Проверьте установку Codex."),
                    Utility::Daemon(_) => say("Daemon change not confirmed. Check the Codex service before retrying.", "Изменение не подтверждено. Перед повтором проверьте состояние службы Codex."),
                    Utility::Prompt(name) if name.is_empty() => say("Could not list prompts. Check access to the prompts folder.", "Не удалось получить список шаблонов. Проверьте доступ к папке шаблонов."),
                    Utility::Prompt(_) => say("Could not load the prompt. Check the name and read permissions.", "Не удалось загрузить шаблон. Проверьте его имя и права на чтение."),
                };
                let detail = l.pick(&detail);
                let detail = detail.trim();
                if detail.is_empty() || reason.contains(detail) {
                    self.error(reason);
                } else {
                    self.error(format!("{detail} {reason}"));
                }
                return;
            }
        };
        if d.running.is_some() {
            self.copy_created(d, text);
            return;
        }
        let logout = matches!(d.operation, Utility::Logout(_));
        if logout {
            self.left_account(&QuotaScope { provider: d.provider, target: d.root.target.clone(), login: None });
        }
        if !logout && !d.same_source(self) {
            self.error(l.t(L::SlashExpired));
            return;
        }
        if matches!(&d.operation,Utility::Prompt(n) if !n.is_empty()) {
            if !d.unchanged(self) {
                self.error(if l.0 { "Черновик изменился. Шаблон не вставлен. Откройте его заново." } else { "The draft changed. Reopen the prompt to insert it." });
                return;
            }
            let prompt = match prompts::expand(&text, &d.args) {
                Ok(prompt) => prompt,
                Err(reason) => {
                    self.error(l.t(reason));
                    return;
                }
            };
            self.set_utility_draft(d.id, &prompt);
            return;
        }
        if !matches!(d.operation, Utility::Prompt(_)) && d.unchanged(self) {
            self.set_utility_draft(d.id, "")
        }
        if text.is_empty() && !matches!(d.operation, Utility::Prompt(_)) {
            self.success(if l.0 { "Команда выполнена" } else { "Command completed" });
            return;
        }
        let edit = Arc::make_mut(&mut d);
        edit.output = Some(text);
        edit.input = false;
        self.offer_result(d);
    }

    fn offer_result(&mut self, d: Arc<Dialog>) {
        let l = self.lang();
        if self.current() == Some(d.id) && self.popup.is_none() {
            self.show(Panel::Utility(d), Rect::default())
        } else {
            if self.utilities.results.len() >= 16 {
                self.utilities.results.pop_front();
            }
            self.utilities.results.push_back(d);
            self.inform(if l.0 { "Результат готов. Повторно откройте команду для просмотра." } else { "Result ready. Reopen the command to view it." });
        }
    }
}
