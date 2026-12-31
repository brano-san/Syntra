use super::*;
use syntra_core::update::{Failure, Obstacle, Phase, Request as UpdateRequest, Status};

impl Chat {
    fn running(&self) -> bool {
        self.status.activity() != Activity::Quiet
            || self.status.link == Link::Connecting
            || self.workers.active() != Default::default()
            || self.pending.is_some()
            || self.queued.is_some()
            || self.outbox.state.busy
            || (self.outbox.state.pause.is_none() && !self.outbox.state.items.is_empty())
            || self.outbox.adding.is_some()
            || self.outbox.taking.is_some()
            || self.outbox.awaiting_slash
            || self.interrupt.is_some()
            || self.fork_revision.is_some()
            || self.attaching > 0
            || self.saving_settings > 0
            || !self.waiting.is_empty()
            || (self.status.link == Link::Ready && (self.command_result.as_ref().is_some_and(|r| r.waiting(self.status.connection)) || self.remote_command.as_ref().is_some_and(|r| r.waiting(self.status.connection) || r.connected(self.status.connection))))
            || self.status.connection.is_some() && self.status.wakeup_ms.is_some()
    }
    fn unsaved(&self) -> bool {
        let draft = &self.editor.draft;
        let missing_save = if self.meta.root.path.is_empty() { self.persisted && !self.detached_copy() } else { !self.persisted && self.editor.due.is_none() };
        !self.editor.preedit.text.is_empty() || self.streams.values().any(|s| s.view.takes_text()) || (missing_save && (!draft.text.is_empty() || !draft.attachments.is_empty()))
    }
}

impl App {
    pub fn restore_after_update(&mut self) {
        self.restore_after_update = true;
    }

    pub fn update_status(&mut self, status: Status) {
        if self.updates.release != status.release {
            self.preferences.notes = 0;
            self.update_notice.release_changed(status.release.as_ref());
        }
        if status.phase != self.updates.phase {
            self.pause_update_timer();
            self.preferences.restart_stops = None;
        }
        self.updates = status;
    }

    pub(in crate::app) fn update_available(&self) -> bool {
        matches!(self.updates.phase, Phase::Available | Phase::Ready | Phase::RolledBack | Phase::Deferred | Phase::Scheduled | Phase::Retry(..)) || self.updates.save_failed()
    }

    pub fn auto_updates(&self) -> bool {
        !self.updates.managed && self.settings.auto_updates
    }

    pub fn has_managed_work(&self) -> bool {
        self.chats.values().any(Chat::running) || self.sides.values().chain(self.parked.values()).any(side::Thread::pending) || self.queue.iter().any(|u| matches!(u, Update::Session(_) | Update::Queue { .. }))
    }

    pub fn update_busy(&self) -> bool {
        self.restart_blocker().is_some()
    }

    fn restart_blocker(&self) -> Option<&'static str> {
        let l = self.lang();
        if self.closing
            || self.done
            || self.maintenance.installing()
            || self.sign_in.busy()
            || self.dictation.is_some()
            || !self.deleting.is_empty()
            || !self.requests.is_empty()
            || !self.waiting_folders.is_empty()
            || !self.folders.is_empty()
            || self.importing.blocks_restart()
            || self.utilities.blocks_restart()
            || self.resend.blocks_restart()
            || self.queue.iter().any(|u| matches!(u, Update::Session(_) | Update::Queue { .. } | Update::Loaded(_)))
            || self.has_managed_work()
        {
            return Some(if l.0 { "Дождитесь завершения работы агентов, команд и других операций." } else { "Wait for agents, commands and other operations to finish." });
        }
        if self.sides.values().chain(self.parked.values()).any(side::Thread::blocks_restart) {
            return Some(if l.0 { "Завершите запросы и сохраните или очистите текст в боковых чатах." } else { "Finish requests and save or clear drafts in side chats." });
        }
        if self.chats.values().any(Chat::unsaved) || self.popup.as_ref().is_some_and(|p| p.kind != Panel::Settings && !p.editor.draft.text.is_empty()) {
            return Some(if l.0 { "Завершите ввод и выберите папку для несохранённых черновиков." } else { "Finish editing and choose a folder for unsaved drafts." });
        }
        None
    }

    pub(in crate::app) fn update_primary(&self) -> Item {
        use syntra_core::update::Step;
        let l = self.lang();
        let say = |en: &'static str, ru: &'static str| if l.0 { ru } else { en };
        let request = |r| A::Setting(Setting::Update(r));
        let status = &self.updates;
        if matches!(status.obstacle, Some(Obstacle::Replaced(_))) {
            return Item::new(say("Check for updates", "Проверить обновления"), A::Disabled);
        }
        match status.phase {
            Phase::Checking => Item::new(say("Checking…", "Проверка…"), A::Disabled),
            Phase::Downloading { .. } => Item::new(say("Downloading…", "Загрузка…"), A::Disabled),
            Phase::Verifying => Item::new(say("Verifying…", "Проверка подписи…"), A::Disabled),
            Phase::Preparing => Item::new(say("Preparing…", "Подготовка…"), A::Disabled),
            Phase::Scheduled => Item::new(say("Cancel restart", "Отменить перезапуск"), request(UpdateRequest::CancelPlan)),
            Phase::Available if !status.managed => Item::new(say("Download update", "Скачать обновление"), request(UpdateRequest::Download)),
            Phase::Retry(step, _) if !status.managed => {
                let name = match step {
                    Step::Download => say("Retry download", "Повторить загрузку"),
                    Step::Verify => say("Retry verification", "Повторить проверку"),
                    Step::Prepare | Step::Ready => say("Retry preparation", "Повторить подготовку"),
                };
                Item::new(name, request(UpdateRequest::Download))
            }
            Phase::Ready | Phase::RolledBack | Phase::Deferred | Phase::Failed(Failure::Save) if !status.managed && (status.phase != Phase::Failed(Failure::Save) || status.save_failed()) => {
                if self.update_busy() {
                    Item::new(say("Update when safe", "Обновить после завершения задач"), request(UpdateRequest::WhenSafe))
                } else {
                    Item::new(say("Restart to update", "Перезапустить и обновить"), request(UpdateRequest::Restart))
                }
            }
            Phase::Failed(_) => Item::new(say("Retry check", "Повторить проверку"), request(UpdateRequest::Check)),
            _ => Item::new(say("Check for updates", "Проверить обновления"), request(UpdateRequest::Check)),
        }
    }

    fn stoppable_work(&self) -> Vec<CommandEnvelope> {
        let mut commands = Vec::new();
        for (&session, chat) in &self.chats {
            let (Some(connection), Some(ready)) = (chat.status.connection, &chat.status.ready) else { continue };
            let mut include = |command| {
                if self.settings.allows_command(chat.meta.provider, &command) {
                    commands.push(CommandEnvelope { session, connection, command });
                }
            };
            for kind in [WorkerKind::Task, WorkerKind::Agent] {
                let confirmed: Vec<_> = chat.workers.running(kind).filter(|w| w.can_stop).map(|w| WorkerRun { id: w.id.clone(), run: w.run }).collect();
                if ready.capabilities.stop_worker && !confirmed.is_empty() {
                    include(AgentCommand::StopWorkers { kind, confirmed });
                }
            }
            if let Some(turn) = chat.status.turn.as_ref().filter(|t| ready.capabilities.interrupt && !t.interrupting && chat.interrupt.is_none() && chat.scope == Scope::Foreground) {
                include(AgentCommand::Interrupt { turn: turn.id.clone() });
            }
        }
        commands.sort_by_key(|cmd| cmd.session.0);
        commands
    }

    fn restart_effects(&mut self) {
        if self.updates.save_failed() {
            for c in self.chats.values_mut().filter(|c| c.persisted && c.editor.draft.revision > 0 && c.pending.is_none()) {
                c.editor.due = Some(Instant::now());
            }
        }
        self.save_due(Instant::now(), true);
        self.save_layout();
        self.save_settings();
        self.effects.push(Effect::Update(UpdateRequest::Restart));
    }

    pub(in crate::app) fn pause_update_timer(&mut self) {
        if let Some(deadline) = self.preferences.restart_deadline.take() {
            if self.toast.as_ref().is_some_and(|(_, expiration)| *expiration == deadline) {
                self.toast = None;
            }
        }
    }

    pub fn update_countdown(&mut self, now: Instant, visible: bool) -> Option<Duration> {
        if self.updates.phase != Phase::Scheduled || !visible || self.update_busy() || self.effects.iter().any(|e| matches!(e, Effect::Update(_))) {
            self.pause_update_timer();
            return None;
        }
        let deadline = *self.preferences.restart_deadline.get_or_insert(now + Duration::from_secs(10));
        let remaining = deadline.saturating_duration_since(now);
        if remaining.is_zero() {
            self.preferences.restart_deadline = None;
            self.toast = None;
            self.updates.phase = Phase::Deferred;
            self.restart_effects();
            return None;
        }
        let seconds = remaining.as_millis().div_ceil(1000);
        let text = if self.lang().0 { format!("Перезапуск для обновления через {seconds} с · Esc — отменить") } else { format!("Restarting to update in {seconds}s · Esc to cancel") };
        self.toast = Some((text, deadline));
        Some(remaining.min(Duration::from_secs(1)))
    }

    pub(in crate::app) fn cancel_update_timer(&mut self) -> bool {
        if self.preferences.restart_deadline.take().is_none() {
            return false;
        }
        self.toast = None;
        self.updates.phase = Phase::Deferred;
        self.effects.push(Effect::Update(UpdateRequest::CancelPlan));
        true
    }

    pub(super) fn request_update(&mut self, request: UpdateRequest) {
        if self.closing
            || self.done
            || !self.popup.as_ref().is_some_and(|p| p.kind == Panel::Settings)
            || self.effects.iter().any(|e| matches!(e, Effect::Update(_)))
            || !std::iter::once(self.update_primary()).chain(self.update_rows()).any(|i| i.action == A::Setting(Setting::Update(request)))
        {
            return;
        }
        self.execute_update(request);
    }

    pub(in crate::app) fn execute_update(&mut self, request: UpdateRequest) {
        match request {
            UpdateRequest::Restart => self.restart_effects(),
            UpdateRequest::StopAndUpdate => self.preferences.restart_stops = Some(self.stoppable_work()),
            UpdateRequest::ConfirmStop => {
                let Some(stops) = self.preferences.restart_stops.take() else { return };
                if stops != self.stoppable_work() {
                    self.error(if self.lang().0 { "Список задач изменился. Проверьте его ещё раз." } else { "The task list changed. Review it again." });
                    return;
                }
                for stop in stops {
                    self.route(Effect::Agent(stop));
                }
                self.effects.push(Effect::Update(UpdateRequest::WhenSafe));
            }
            UpdateRequest::KeepRunning => self.preferences.restart_stops = None,
            UpdateRequest::CancelPlan if self.cancel_update_timer() => {}
            _ => self.effects.push(Effect::Update(request)),
        }
    }

    fn blocker_rows(&self, rows: &mut Vec<Item>) {
        let l = self.lang();
        let say = |en: &'static str, ru: &'static str| if l.0 { ru } else { en };
        let request = |r| A::Setting(Setting::Update(r));
        let stops = self.stoppable_work();
        let scheduled = self.updates.phase == Phase::Scheduled;
        let confirming = self.preferences.restart_stops.is_some() && !scheduled;
        let stop = say("Will stop", "Будет остановлено");
        let waiting = say("Waiting for completion", "Ожидаем завершения");
        let reason = say("Provider process cannot be transferred to a new instance.", "Процесс провайдера нельзя передать новому экземпляру.");
        for (&id, chat) in self.chats.iter().filter(|(_, chat)| chat.running() || chat.unsaved()) {
            let name = chat.title(l);
            let targeted = |test: &dyn Fn(&AgentCommand) -> bool| if confirming && stops.iter().any(|cmd| cmd.session == id && test(&cmd.command)) { stop } else { waiting };
            if let Some(turn) = &chat.status.turn {
                let state = targeted(&|cmd| matches!(cmd, AgentCommand::Interrupt { .. }));
                rows.push(Item::new(format!("{name} · {} · {}", say("Turn", "Ход"), turn.id.as_str()), A::Disabled).help(format!("{state} · {reason}")));
            }
            for worker in chat.workers.all().iter().filter(|w| w.status == WorkerStatus::Running) {
                let state = targeted(&|cmd| matches!(cmd, AgentCommand::StopWorkers { confirmed, .. } if confirmed.iter().any(|run| run.id == worker.id && run.run == worker.run)));
                rows.push(Item::new(format!("{name} · {} · {} #{}", worker.title, worker.id.as_str(), worker.run), A::Disabled).help(format!("{state} · {reason}")));
            }
            if chat.unsaved() || chat.status.turn.is_none() && chat.workers.active() == Default::default() {
                let detail = if chat.unsaved() {
                    say("Save the draft or finish typing.", "Сохраните черновик или завершите ввод.")
                } else if chat.status.link == Link::Connecting {
                    say("Connecting to the provider.", "Подключение к провайдеру.")
                } else if !chat.status.approvals.is_empty() {
                    say("A response is pending.", "Требуется ответ.")
                } else {
                    say("Pending command, queue, or unsaved changes.", "Есть команда, очередь или несохранённые изменения.")
                };
                rows.push(Item::new(name, A::Disabled).help(detail));
            }
        }
        let sides = self.sides.iter().chain(self.parked.iter().map(|((id, _), thread)| (id, thread)));
        for (id, side) in sides.filter(|(_, thread)| thread.blocks_restart()) {
            let name = self.chats.get(id).map_or_else(|| format!("#{}", id.0), |chat| chat.title(l).into_owned());
            let detail = if side.pending() {
                say("Waiting for the side chat request to finish.", "Ожидаем завершения запроса бокового чата.")
            } else {
                say("Save or clear the side chat draft.", "Сохраните или очистите черновик бокового чата.")
            };
            rows.push(Item::new(format!("{name} · {}", say("Side chat", "Боковой чат")), A::Disabled).help(detail));
        }
        if confirming {
            rows.push(Item::new(say("Keep running", "Не останавливать"), request(UpdateRequest::KeepRunning)));
            if self.preferences.restart_stops.as_ref() == Some(&stops) {
                rows.push(
                    Item::new(say("Confirm stop and update", "Подтвердить остановку и обновить"), request(UpdateRequest::ConfirmStop))
                        .help(say("Only the marked work will be interrupted. Other tasks must finish first.", "Будут прерваны только отмеченные задачи. Остальные должны завершиться самостоятельно.")),
                );
            } else {
                rows.push(Item::new(say("The task list changed. Review it again.", "Список задач изменился. Проверьте его ещё раз."), A::Disabled));
            }
        } else if !scheduled && !stops.is_empty() {
            rows.push(Item::new(say("Stop and update…", "Остановить и обновить…"), request(UpdateRequest::StopAndUpdate)).value(say("Review", "Проверить")));
        }
    }

    pub(super) fn update_rows(&self) -> Vec<Item> {
        let l = self.lang();
        let say = |en: &'static str, ru: &'static str| if l.0 { ru } else { en };
        let request = |r| A::Setting(Setting::Update(r));
        let status = &self.updates;
        let mut rows = vec![Item::new(say("Updates", "Обновления"), A::Disabled).decor(Decor::Heading)];
        if let Some(obstacle @ (Obstacle::Permissions(path) | Obstacle::SpecialBits(path) | Obstacle::Owner(path))) = &status.obstacle {
            let title = say("Automatic updates are off", "Автоматические обновления отключены");
            let reason = match obstacle {
                Obstacle::Permissions(_) => say("Other users can change Syntra files. Run this command, then reopen Syntra:", "Файлы Syntra могут изменить другие пользователи. Выполните команду и перезапустите Syntra:"),
                Obstacle::SpecialBits(_) => say("The setuid or setgid bit is set on Syntra files. Run this command, then reopen Syntra:", "У файлов Syntra установлен бит setuid или setgid. Выполните команду и перезапустите Syntra:"),
                _ => say("Another user owns these files. Reinstall Syntra from your account:", "Файлы принадлежат другому пользователю. Переустановите Syntra из своей учётной записи:"),
            };
            let detail = if matches!(obstacle, Obstacle::Owner(_)) { path.clone() } else { format!("chmod go-w,ug-s '{}'", path.replace('\'', "'\\''")) };
            rows.push(Item::new(title, A::Disabled).help(format!("{reason} {detail}")).decor(Decor::Footnote));
        } else if status.managed {
            rows.push(Item::new(say("Managed installation", "Установка через пакетный менеджер"), A::Disabled).help(say("Use your package manager to update Syntra.", "Обновляйте Syntra через пакетный менеджер.")));
        } else {
            let on = self.auto_updates();
            let mut toggle = Item::new(say("Check for updates automatically", "Проверять обновления автоматически"), A::Setting(Setting::AutoUpdates))
                .help(say("Check at startup and daily. Downloads start only on request.", "Проверять при запуске и раз в день. Скачивать только по запросу."))
                .value(l.t(if on { L::On } else { L::Off }));
            toggle.checked = Some(on);
            rows.push(toggle);
        }
        if let Some(Obstacle::Replaced(path)) = &status.obstacle {
            let mut help = format!("{} {path}", say("Syntra was replaced by hand during an update. Finishing keeps this build and removes update leftovers:", "Во время обновления Syntra заменили вручную. Завершение сохранит эту сборку и удалит остатки обновления:"));
            if let Phase::Failed(err) = status.phase {
                help = format!("{}. {} {help}", failure(err, l).trim_end_matches('.'), recovery(err, l));
            }
            rows.push(Item::new(say("Previous update is unfinished", "Прошлое обновление не завершено"), request(UpdateRequest::Settle)).value(say("Finish update", "Завершить")).help(help).decor(Decor::Footnote));
            return rows;
        }
        let last = status.checked.map_or_else(
            || say("Never checked", "Проверок ещё не было").to_owned(),
            |t| {
                let ms = i64::try_from(t.saturating_mul(1000)).unwrap_or(i64::MAX);
                let date = crate::transcript::stamp(ms, self.zone.offset(ms), l.0).1;
                format!("{} · {date}", say("Last checked", "Последняя проверка"))
            },
        );
        let title = match status.phase {
            Phase::Checking => say("Checking for updates…", "Поиск обновлений…"),
            Phase::Current => say("Syntra is up to date", "Установлена последняя версия"),
            Phase::Retry(_, Failure::Busy) => say("Update files are in use", "Файлы обновления заняты"),
            Phase::Failed(err) | Phase::Retry(_, err) => failure(err, l),
            Phase::Available => say("Update available", "Доступно обновление"),
            Phase::Downloading { .. } => say("Downloading", "Загрузка"),
            Phase::Verifying => say("Verifying signature", "Проверка подписи"),
            Phase::Preparing => say("Preparing update", "Подготовка обновления"),
            Phase::Ready if !self.update_busy() => say("Ready to install", "Готово к установке"),
            Phase::RolledBack => say("Installation failed. Previous version restored.", "Установка не удалась. Восстановлена предыдущая версия."),
            Phase::Scheduled => say("Update scheduled", "Обновление запланировано"),
            Phase::Ready | Phase::Deferred => say("Restart deferred", "Перезапуск отложен"),
            Phase::Idle => say("Update status", "Состояние обновлений"),
        };
        let detail = match status.phase {
            Phase::Retry(_, Failure::Busy) => format!("{} · {last}", say("Release the file lock and retry. Verified files will be reused.", "Снимите блокировку файлов и повторите попытку. Проверенные файлы будут использованы повторно.")),
            Phase::Failed(err) | Phase::Retry(_, err) => format!("{} · {last}", recovery(err, l)),
            Phase::Scheduled => format!("{} · {last}", say("Once work finishes, a 10-second countdown starts in the active window. Esc cancels.", "После завершения работы в активном окне начнётся отсчёт 10 секунд. Esc отменяет перезапуск.")),
            _ => last,
        };
        let title = status.release.as_ref().map_or_else(|| title.to_owned(), |release| format!("{title} · Syntra {}", release.version));
        rows.push(Item::new(title, A::Disabled).help(detail));
        if let Phase::Downloading { received, total } = status.phase {
            rows.push(Item::new(say("Download progress", "Ход загрузки"), request(UpdateRequest::Cancel)).help(progress(received, total, l)).value(say("Cancel", "Отменить")));
        }
        if matches!(status.phase, Phase::Ready | Phase::RolledBack | Phase::Scheduled | Phase::Deferred) || status.save_failed() {
            if let Some(reason) = self.restart_blocker() {
                rows.push(Item::new(reason, A::Disabled));
                self.blocker_rows(&mut rows);
            }
        }
        if let Some(release) = &status.release {
            let text = release.notes.trim();
            if !text.is_empty() {
                let start = self.preferences.notes;
                let page = text.get(start..).unwrap_or(text);
                let end = page.char_indices().nth(640).map_or(page.len(), |(i, _)| i);
                let cut = if let Some((line, _)) = page[..end].match_indices('\n').nth(8) {
                    line + 1
                } else if end < page.len() {
                    page[..end].rfind(char::is_whitespace).filter(|i| *i > end / 2).unwrap_or(end)
                } else {
                    end
                };
                let title = say("Release notes", "Что нового");
                let notes = if cut < page.len() {
                    Item::new(title, A::Setting(Setting::Notes(start + cut))).value(say("Next page", "Далее"))
                } else if start > 0 {
                    Item::new(title, A::Setting(Setting::Notes(0))).value(say("First page", "К началу"))
                } else {
                    Item::new(title, A::Disabled)
                };
                rows.push(notes.help(page[..cut].trim()).decor(Decor::Footnote));
            }
        }
        rows
    }
}

pub(in crate::app) fn progress(received: u64, total: u64, lang: Lang) -> String {
    let unit = if lang.0 { "МБ" } else { "MB" };
    let mb = |bytes| bytes as f64 / 1_000_000.;
    let value = if total > 0 {
        let pct = (100 * u128::from(received) / u128::from(total)).min(100);
        format!("{pct}% · {:.1} / {:.1} {unit}", mb(received), mb(total))
    } else {
        format!("{:.1} {unit}", mb(received))
    };
    if lang.0 {
        value.replace('.', ",")
    } else {
        value
    }
}

pub(in crate::app) fn recovery(error: Failure, l: Lang) -> &'static str {
    let (en, ru) = match error {
        Failure::Network => ("Check your internet connection and retry.", "Проверьте подключение к интернету и повторите проверку."),
        Failure::Invalid => ("Check again later for valid release data.", "Повторите проверку позже, чтобы получить корректные данные о версии."),
        Failure::Signature => ("Leave this package uninstalled. Check for a new release later.", "Не устанавливайте этот пакет. Проверьте наличие новой версии позже."),
        Failure::Verifier => ("Retry once signature verification is available.", "Повторите попытку, когда проверка подписи станет доступна."),
        Failure::Unsupported => ("Check for a release compatible with this system.", "Проверьте наличие версии для вашей системы."),
        Failure::Io => ("Check free space and write permissions before downloading again.", "Перед повторной загрузкой проверьте свободное место и права на запись."),
        Failure::Busy => ("Finish work in the other window, then retry.", "Завершите работу в другом окне и повторите попытку."),
        Failure::Restart => ("Save your work, reopen Syntra and check for updates.", "Сохраните работу, откройте Syntra заново и проверьте обновления."),
        Failure::Save => ("Keep Syntra open. Check disk space and write permissions, then retry.", "Оставьте Syntra открытой. Проверьте место на диске и права на запись, затем повторите попытку."),
        Failure::Output => ("The update was not installed. Check the latest messages, then check for updates again.", "Обновление не установлено. Проверьте последние сообщения и повторите проверку обновлений."),
        Failure::Processes => ("The update was not installed. Close leftover agent processes, then check for updates again.", "Обновление не установлено. Завершите оставшиеся процессы агентов и проверьте обновления снова."),
    };
    if l.0 {
        ru
    } else {
        en
    }
}

pub(in crate::app) fn failure(error: Failure, l: Lang) -> &'static str {
    let (en, ru) = match error {
        Failure::Network => ("Could not reach the update server", "Нет связи с сервером обновлений"),
        Failure::Invalid => ("Invalid update data", "Некорректные данные обновления"),
        Failure::Signature => ("Signature check failed. Installation blocked.", "Подпись не подтверждена. Установка заблокирована."),
        Failure::Verifier => ("Signature verification unavailable", "Проверка подписи недоступна"),
        Failure::Unsupported => ("Updates unavailable on this system", "Обновления недоступны на этой системе"),
        Failure::Io => ("Could not save update files", "Не удалось записать файлы обновления"),
        Failure::Busy => ("Another Syntra window is busy", "Другое окно Syntra занято"),
        Failure::Restart => ("Could not restart Syntra", "Не удалось перезапустить Syntra"),
        Failure::Save => ("Could not save workspace", "Не удалось сохранить рабочее пространство"),
        Failure::Output => ("Some agent output was lost while closing", "Часть вывода агентов потеряна при закрытии"),
        Failure::Processes => ("Could not confirm that all agents stopped", "Не удалось подтвердить остановку всех агентов"),
    };
    if l.0 {
        ru
    } else {
        en
    }
}
