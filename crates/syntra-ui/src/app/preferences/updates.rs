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
        }
        self.updates = status;
    }

    pub(in crate::app) fn update_available(&self) -> bool {
        matches!(self.updates.phase, Phase::Available | Phase::Ready | Phase::Deferred) || self.updates.save_failed()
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

    pub(super) fn request_update(&mut self, request: UpdateRequest) {
        if self.closing || self.done || !self.popup.as_ref().is_some_and(|p| p.kind == Panel::Settings) || self.effects.iter().any(|e| matches!(e, Effect::Update(_))) || !self.update_rows().iter().any(|i| i.action == A::Setting(Setting::Update(request))) {
            return;
        }
        if request == UpdateRequest::Restart {
            if self.updates.save_failed() {
                for c in self.chats.values_mut().filter(|c| c.persisted && c.editor.draft.revision > 0 && c.pending.is_none()) {
                    c.editor.due = Some(Instant::now());
                }
            }
            self.save_due(Instant::now(), true);
            self.save_layout();
            self.save_settings();
        }
        self.effects.push(Effect::Update(request));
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
                .help(say("Check daily. Downloads start only on request.", "Проверять раз в день. Скачивать только по запросу."))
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
        let check = request(UpdateRequest::Check);
        let button = say("Check now", "Проверить");
        let row = match status.phase {
            Phase::Checking => Item::new(say("Checking for updates…", "Поиск обновлений…"), A::Disabled),
            Phase::Current => Item::new(say("Syntra is up to date", "Установлена последняя версия"), check).value(button),
            Phase::Failed(err) if !status.save_failed() => Item::new(failure(err, l), check).value(say("Retry", "Повторить")),
            Phase::Idle | Phase::Available => Item::new(say("Check for updates", "Проверка обновлений"), check).value(button),
            _ => Item::new(say("Update check", "Проверка обновлений"), A::Disabled),
        };
        let detail = match status.phase {
            Phase::Failed(err) if !status.save_failed() => format!("{} · {last}", recovery(err, l)),
            _ => last,
        };
        rows.push(row.help(detail));

        if let Some(release) = &status.release {
            let name = format!("Syntra {}", release.version);
            let row = match status.phase {
                Phase::Available if status.managed => Item::new(format!("{} · {name}", say("Available", "Доступно")), A::Disabled),
                Phase::Available => Item::new(format!("{} · {name}", say("Available", "Доступно")), request(UpdateRequest::Download)).value(say("Download", "Скачать")),
                Phase::Downloading { received, total } if !status.managed => Item::new(format!("{} · {name}", say("Downloading", "Загрузка")), request(UpdateRequest::Cancel)).help(progress(received, total, l)).value(say("Cancel", "Отменить")),
                Phase::Verifying if !status.managed => Item::new(format!("{} · {name}", say("Verifying signature", "Проверка подписи")), A::Disabled),
                Phase::Ready | Phase::Deferred | Phase::Failed(Failure::Save) if !status.managed => {
                    let busy = self.restart_blocker();
                    let retry = status.phase == Phase::Failed(Failure::Save);
                    let title = if retry {
                        failure(Failure::Save, l)
                    } else if busy.is_some() || status.phase == Phase::Deferred {
                        say("Restart deferred", "Перезапуск отложен")
                    } else {
                        say("Ready to install", "Готово к установке")
                    };
                    let action = if busy.is_some() { A::Disabled } else { request(UpdateRequest::Restart) };
                    Item::new(format!("{title} · {name}"), action).value(if retry { say("Retry restart", "Повторить перезапуск") } else { say("Restart and install", "Перезапустить") }).help(busy.unwrap_or_else(|| {
                        if retry {
                            recovery(Failure::Save, l)
                        } else {
                            say("Syntra will save drafts and reopen your workspace.", "Syntra сохранит черновики и откроет рабочее пространство после перезапуска.")
                        }
                    }))
                }
                _ => return rows,
            };
            rows.push(row);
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

fn progress(received: u64, total: u64, lang: Lang) -> String {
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

fn recovery(error: Failure, l: Lang) -> &'static str {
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

fn failure(error: Failure, l: Lang) -> &'static str {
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
