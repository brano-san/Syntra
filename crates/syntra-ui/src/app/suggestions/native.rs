use super::slash::Command;
use super::*;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::app) enum Report {
    Directory,
    Local,
    Context,
    Recap,
    Warnings,
    Configuration,
    Agents,
}

impl Report {
    pub(in crate::app) fn label(self) -> L {
        match self {
            Self::Directory => L::SlashDirectory,
            Self::Local => L::SlashLocal,
            Self::Context => L::SlashContext,
            Self::Recap => L::SlashRecap,
            Self::Warnings => L::SlashWarnings,
            Self::Configuration => L::SlashConfiguration,
            Self::Agents => L::SlashAgents,
        }
    }

    pub(in crate::app) fn open(self, id: SessionId) -> Action {
        Action::Open(Panel::Commands(id, Listing::Native(self)))
    }
}

fn can_move(c: &Chat) -> bool {
    !c.started && c.pending.is_none() && c.queued.is_none() && c.attaching == 0 && c.scope == Scope::Foreground
}

pub(super) fn extend(chat: &Chat, _pane: PaneId, l: Lang, query: &str, list: &mut Vec<Command>) {
    let id = chat.meta.id;
    let codex = chat.meta.provider == ProviderKind::Codex;
    let matches = |name: &str, label: L| name.starts_with(query) || l.t(label).to_lowercase().contains(query);
    let mut add = |name: &'static str, label: L, action: Action| {
        if matches(name, label) {
            list.push(Command::Local(name, label, action));
        }
    };
    if can_move(chat) {
        add("cd", L::SlashDirectory, Report::Directory.open(id));
        if codex {
            add("local", L::SlashLocal, Report::Local.open(id));
        } else {
            add("project", L::Project, Action::Open(Panel::Select(id, Selector::Project)));
        }
    }
    add("context", L::SlashContext, Report::Context.open(id));
    add("recap", L::SlashRecap, Report::Recap.open(id));
    add("debug-config", L::SlashConfiguration, Report::Configuration.open(id));
    if chat.persisted {
        add("export", L::SlashExport, Action::Disabled);
        if codex {
            add("raw", L::SlashRaw, Action::Disabled);
        }
    }
    if codex {
        add("agents", L::SlashAgents, Report::Agents.open(id));
        add("warnings", L::SlashWarnings, Report::Warnings.open(id));
        let stop = matches("stop", L::SlashStopTerminals) || matches("clean", L::SlashStopTerminals);
        if let Some(connection) = chat.status.connection.filter(|_| stop && chat.scope == Scope::Foreground && chat.status.link == Link::Ready && chat.status.ready.as_ref().is_some_and(|r| r.capabilities.stop_worker)) {
            let runs: Vec<_> = chat.workers.running(WorkerKind::Task).filter(|w| w.can_stop && w.parent.is_none()).map(|w| WorkerRun { id: w.id.clone(), run: w.run }).collect();
            if !runs.is_empty() {
                let confirm = Action::Open(Panel::Confirm(id, connection, WorkerKind::Task, runs));
                add("stop", L::SlashStopTerminals, confirm.clone());
                add("clean", L::SlashStopTerminals, confirm);
            }
        }
    } else if chat.meta.provider.device_login() {
        add("login", L::SlashLogin, Action::Setting(Setting::Inspect(chat.meta.provider)));
        add("logout", L::UtilityLogout, Action::Disabled);
    } else {
        add("login", L::SlashLogin, Action::Open(Panel::Setup(id)));
    }
}

fn folders<'a>(app: &'a App, target: &'a Target) -> impl Iterator<Item = (&'a Project, &'a Workspace)> {
    app.projects.iter().filter(|p| !p.archived).flat_map(move |p| p.workspaces.iter().filter(move |w| w.root.target == *target && !w.root.path.is_empty()).map(move |w| (p, w)))
}

impl App {
    pub(super) fn export_chat(&mut self, id: SessionId, command: &str, args: &str, cx: &mut dyn WindowCx) {
        let l = self.lang();
        let Some(chat) = self.chats.get(&id) else { return };
        if command == "export" && args.trim() == "file" {
            self.show(Panel::Export(id), Rect::default());
            return;
        }
        if !args.trim().is_empty() {
            self.error(if command == "export" {
                if l.0 {
                    "Введите /export для копирования или /export file для сохранения в файл."
                } else {
                    "Use /export to copy or /export file to save to a file."
                }
            } else {
                l.t(L::SlashNoArgs)
            });
            return;
        }
        let text = match markdown(chat, l, command == "raw") {
            Ok(text) => text,
            Err(reason) => {
                self.error(l.t(reason));
                return;
            }
        };
        if text.contains('\0') {
            self.error(l.t(L::ClipboardNull));
            return;
        }
        if !cx.set_clipboard_text(&text) {
            self.error(l.t(L::Clipboard));
            return;
        }
        self.copy = None;
        self.clipboard = None;
        self.copy_anchor = None;
        self.copy_source = None;
        self.copied = self.surface.hits.iter().find(|h| self.surface.actions[h.action].1 == Action::Field(Field::Composer(id))).map(|h| (h.area, Instant::now()));
        cx.announce(l.t(L::Copied), false);
        if let Some(chat) = self.chats.get_mut(&id) {
            chat.editor.select_all();
            chat.editor.insert("", false);
        }
    }

    pub(super) fn change_directory(&mut self, id: SessionId, args: &str, cx: &mut dyn WindowCx) {
        let l = self.lang();
        let Some(chat) = self.chats.get(&id).filter(|c| can_move(c) && self.current() == Some(id)) else {
            self.error(if l.0 { "Откройте новый чат и смените папку через /cd до отправки первого сообщения." } else { "Open a new chat and use /cd to change folders before sending the first message." });
            return;
        };
        let input = args.trim();
        let path = ['"', '\''].into_iter().find_map(|q| input.strip_prefix(q)?.strip_suffix(q)).unwrap_or(input);
        let target = &chat.meta.root.target;
        let windows = target.path_style() == syntra_core::target::PathStyle::Windows;
        let separator = |b| if windows && b == b'/' { b'\\' } else { b };
        let selected = {
            let mut candidates = folders(self, target).filter(|(_, w)| w.root.path.bytes().map(separator).eq(path.bytes().map(separator)));
            candidates.next().filter(|_| candidates.next().is_none()).map(|(p, w)| (p.id, w.id))
        };
        let Some((project, workspace)) = selected else {
            self.error(l.t(L::SlashUnknownFolder));
            return;
        };
        self.run(Action::Pick(id, Choice::Workspace(project, workspace)), Rect::default(), cx);
        if let Some(chat) = self.current().and_then(|next| self.chats.get_mut(&next)).filter(|c| c.meta.project == project && c.meta.workspace == workspace) {
            chat.editor.select_all();
            chat.editor.insert("", false);
        }
    }
}

fn markdown(chat: &Chat, l: Lang, raw: bool) -> Result<std::borrow::Cow<'_, str>, L> {
    let stream = chat.streams.get(&Scope::Foreground).filter(|s| !s.loading && s.document.len() == chat.blocks as usize).ok_or(L::SlashNotLoaded)?;
    let doc = &stream.document;
    if raw {
        let index = doc.metas().iter().rposition(|meta| meta.kind == syntra_core::transcript::BlockKind::Assistant).ok_or(L::SlashNothingToCopy)?;
        return match &doc.block(BlockId(index as u32)).ok_or(L::SlashNotLoaded)?.body {
            Body::Assistant { text, complete: true, .. } if !text.is_empty() => Ok(if chat.meta.provider == ProviderKind::Codex { syntra_core::directives::readable(text) } else { text.as_str().into() }),
            Body::Assistant { complete: false, .. } => Err(L::SlashNotFinished),
            _ => Err(L::SlashNothingToCopy),
        };
    }
    let mut out = String::new();
    for index in 0..chat.blocks {
        let visible;
        let (author, text, omit) = match &doc.block(BlockId(index)).ok_or(L::SlashNotLoaded)?.body {
            Body::User { text, attachments, .. } => (l.t(L::SlashYou), text.as_ref(), !attachments.is_empty()),
            Body::Assistant { text, complete: true, .. } => {
                visible = if chat.meta.provider == ProviderKind::Codex { syntra_core::directives::markdown(text) } else { text.as_str().into() };
                (chat.meta.provider.label(), visible.as_ref(), false)
            }
            Body::Assistant { complete: false, .. } => return Err(L::SlashNotFinished),
            _ => continue,
        };
        let note = if omit { l.t(L::SlashOmittedFiles) } else { "" };
        if out.len() + text.len() + author.len() + note.len() + 16 > BODY_LIMIT {
            return Err(L::SlashTooLarge);
        }
        out.push_str("## ");
        out.push_str(author);
        out.push_str("\n\n");
        out.push_str(text);
        if omit {
            out.push_str("\n\n*");
            out.push_str(note);
            out.push('*');
        }
        out.push_str("\n\n");
    }
    if out.is_empty() {
        return Err(L::SlashNothingToCopy);
    }
    Ok(out.into())
}

pub(super) fn entries(app: &App, c: &Chat, l: Lang, report: Report) -> Vec<Item> {
    let id = c.meta.id;
    let t = |label| l.t(label);
    let mut rows = vec![];
    match report {
        Report::Directory | Report::Local => {
            if !can_move(c) {
                return vec![Item::new(t(L::Locked), Action::Disabled)];
            }
            let target = if report == Report::Local { &Target::Local } else { &c.meta.root.target };
            for (p, w) in folders(app, target) {
                let mut row = Item::new(&p.name, Action::Pick(id, Choice::Workspace(p.id, w.id))).value(w.root.path.as_ref()).help(w.root.path.as_ref());
                row.checked = Some((p.id, w.id) == (c.meta.project, c.meta.workspace));
                rows.push(row);
            }
            if rows.is_empty() {
                rows.push(Item::new(t(L::SlashNoFolders), Action::Disabled));
            }
            if report == Report::Directory {
                rows.insert(0, Item::new(l.target(target), Action::Disabled).decor(Decor::Heading));
            }
            if target.is_local() {
                rows.push(Item::new(t(L::AddFolder), Action::Add(None)));
            }
        }
        Report::Context => {
            let usage = c.context_usage(models::catalogue(&app.setup, &c.meta));
            rows.push(context_row(usage, l));
            if let Some((left, percent)) = usage.and_then(ContextUsage::remaining) {
                rows.push(Item::new(t(L::Left), Action::Disabled).value(&format!("{} · {}%", l.token_count(left), l.fixed_decimal(percent))));
            } else {
                rows.push(Item::new(t(L::Refresh), Action::RefreshContext(id, c.status.connection)));
            }
            if usage.and_then(ContextUsage::remaining).is_some() {
                rows.push(Item::new(t(L::SessionInfo), Action::Open(Panel::Commands(id, Listing::Status))));
            }
        }
        Report::Agents => {
            for w in c.workers.all().iter().filter(|w| w.kind == WorkerKind::Agent) {
                let title = if w.title.is_empty() { w.role.as_deref().unwrap_or(w.id.as_str()) } else { &w.title };
                let status = match w.status {
                    WorkerStatus::Running => L::Running,
                    WorkerStatus::Paused => L::WorkerPaused,
                    WorkerStatus::Idle => L::WorkerIdle,
                    WorkerStatus::Failed => L::ChatFailed,
                    WorkerStatus::Stopped => L::Stopped,
                    WorkerStatus::Lost => L::Lost,
                    WorkerStatus::Completed => L::ChatFinished,
                };
                rows.push(Item::new(title, Action::Stream(id, Some(w.id.clone()))).value(t(status)).help(w.summary.as_deref().unwrap_or(title)));
            }
            if rows.is_empty() {
                rows.push(Item::new(t(L::SlashNoAgents), Action::Disabled));
            } else {
                rows.push(Item::new(t(L::Workers), Action::Open(Panel::Workers(id, Some(WorkerKind::Agent)))));
            }
            if let Some(agents) = c.status.qwen_workspace.as_ref().and_then(|data| data.agents.as_ref()).filter(|names| !names.is_empty()) {
                let names = agents.join(" · ");
                rows.push(Item::new(if l.0 { "Доступны в проекте" } else { "Available in this project" }, Action::Disabled).value(&names).help(names));
            }
        }
        Report::Configuration => {
            rows.push(Item::new(t(L::Target), Action::Disabled).value(&l.target(&c.meta.root.target)));
            if let Some(ready) = &c.status.ready {
                rows.push(Item::new(c.meta.provider.label(), Action::Disabled).value(ready.provider_version.as_deref().unwrap_or(t(L::NoData))));
                rows.push(Item::new(t(L::SlashPath), Action::Disabled).value(&ready.cwd).help(&ready.cwd).decor(Decor::Diagnostic));
            }
            let mut settings = |heading: &str, s: &ProviderSettings| {
                rows.push(Item::new(heading, Action::Disabled).decor(Decor::Heading));
                rows.push(Item::new(t(L::Model), Action::Disabled).value(s.model.as_deref().unwrap_or(t(L::ProviderDefault))));
                if !matches!(c.meta.provider, ProviderKind::Qwen | ProviderKind::Kimi) || c.applied().effort.is_some() {
                    rows.push(Item::new(t(L::Effort), Action::Disabled).value(s.effort.as_deref().unwrap_or(t(L::ProviderDefault))));
                }
                if !matches!(c.meta.provider, ProviderKind::ZCode | ProviderKind::Qwen | ProviderKind::Kimi) {
                    rows.push(Item::new("Fast", Action::Disabled).value(t(if s.fast { L::On } else { L::Off })));
                }
                rows.push(Item::new(t(L::Permissions), Action::Disabled).value(l.provider_permission(c.meta.provider, s.permissions)));
            };
            if c.status.applied.is_some() || c.status.ready.is_some() {
                settings(t(L::Applied), c.applied());
            }
            settings(t(L::SlashSavedConfig), &c.meta.settings);
            rows.push(Item::new(if l.0 { "Модель по данным провайдера" } else { "Provider-reported model" }, Action::Disabled).value(c.status.effective_model.as_deref().unwrap_or(t(L::NoData))));
            if let Some(data) = &c.status.qwen_workspace {
                rows.push(Item::new(if l.0 { "Qwen Code в рабочей папке" } else { "Qwen Code in the working folder" }, Action::Disabled).decor(Decor::Heading));
                rows.extend(app.qwen_workspace_rows(data));
            }
        }
        Report::Recap | Report::Warnings => {
            let warnings = report == Report::Warnings;
            if warnings {
                if let Link::Lost { detail, .. } = &c.status.link {
                    rows.push(Item::new(t(L::Lost), Action::Open(Panel::Setup(id))).value(detail).help(detail));
                } else if let Some(label) = c.failure_label(l) {
                    let action = if c.status.failure == Some(syntra_core::failure::FailureKind::Quota) { Action::Open(Panel::Quota) } else { Action::Latest(id) };
                    let detail = match &c.status.last_outcome {
                        Some(TurnOutcome::Failed { message }) if c.status.last_finished_turn.is_some() => message,
                        _ => &label,
                    };
                    rows.push(Item::new(t(L::ChatFailed), action).value(&label).help(detail));
                }
            } else {
                let activity = c.pending_label().unwrap_or(match (&c.status.turn, &c.status.last_outcome) {
                    _ if c.status.failure.is_some() => L::ChatFailed,
                    _ if c.work_activity() == Activity::Running => L::Running,
                    (Some(_), _) => L::Running,
                    (_, Some(TurnOutcome::Completed)) => L::ChatFinished,
                    (_, Some(TurnOutcome::Failed { .. })) => L::ChatFailed,
                    (_, Some(TurnOutcome::Interrupted)) => L::Stopped,
                    _ => L::WorkerIdle,
                });
                rows.push(Item::new(t(L::Latest), Action::Latest(id)).value(t(activity)));
                let active = c.workers.active();
                if active.indicator().is_some() {
                    let summary = format!("{} · {}", l.count(WorkerKind::Agent, active.agents), l.count(WorkerKind::Task, active.tasks));
                    rows.push(Item::new(summary, Action::Open(Panel::Workers(id, None))));
                }
            }
            if let Some(s) = c.streams.get(&Scope::Foreground) {
                let messages = (0..s.document.len()).rev().take(256).filter_map(|index| {
                    let block = s.document.block(BlockId(index as u32))?;
                    let (label, text) = match &block.body {
                        Body::User { text, .. } if !warnings => (t(L::SlashYou), text.as_ref()),
                        Body::Assistant { text, complete: true, .. } if !warnings => (c.meta.provider.label(), text.as_str()),
                        Body::Notice { text, severity: Severity::Warning | Severity::Error, .. } | Body::Cybersecurity { text, severity: Severity::Warning | Severity::Error, .. } if warnings => (t(L::SlashNotice), text.as_str()),
                        _ => return None,
                    };
                    let prefix = &text[..text.floor_char_boundary(text.len().min(8192))];
                    let visible = if c.meta.provider == ProviderKind::Codex && matches!(block.body, Body::Assistant { .. }) { syntra_core::directives::readable(prefix) } else { prefix.into() };
                    let excerpt: String = visible.chars().take(320).collect();
                    let excerpt = l.pick(&excerpt).split_whitespace().collect::<Vec<_>>().join(" ");
                    (!excerpt.is_empty()).then(|| Item::new(&excerpt, Action::Reveal(id, Some(block.id))).value(label).help(excerpt))
                });
                rows.extend(messages.take(if warnings { 24 } else { 6 }));
            }
            if rows.is_empty() {
                rows.push(Item::new(t(L::SlashNoWarnings), Action::Disabled));
            }
        }
    }
    rows
}

pub(super) fn context_row(usage: Option<ContextUsage>, l: Lang) -> Item {
    let item = Item::new(l.t(L::SlashTokens), Action::Disabled);
    match usage {
        Some(ContextUsage { used_tokens, window_tokens: Some(window) }) if window > 0 => item.value(&format!("{} / {}", l.token_count(used_tokens), l.token_count(window))),
        Some(usage) => item.value(&l.token_count(usage.used_tokens)),
        None => item.value(l.t(L::NoData)),
    }
}
