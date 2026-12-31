use super::*;

impl App {
    pub(in crate::app) fn settings_entries(&self, p: &Popup) -> Vec<Item> {
        let query = self.preferences.font_search.as_ref().map_or(&p.editor, |s| &s.editor).draft.text.trim().to_lowercase();
        if !matches!(self.preferences.route, Route::Root) || self.preferences.page == Page::Accounts {
            let mut rows = self.options(self.preferences.page);
            if !query.is_empty() && !matches!(self.preferences.route, Route::Confirm(_)) {
                rows.retain(|i| matches!(i.action, A::Setting(Setting::Return)) || format!("{} {} {}", i.name, i.detail, i.value.as_deref().unwrap_or_default()).to_lowercase().contains(&query));
                if rows.iter().all(|i| matches!(i.action, A::Setting(Setting::Return))) {
                    rows.push(Item::new(self.lang().t(L::Empty), A::Disabled));
                }
            }
            return rows;
        }
        if query.is_empty() && self.preferences.page == Page::Import {
            return Vec::new();
        }
        if query.is_empty() {
            return self.options(self.preferences.page);
        }
        let mut items = Vec::new();
        let l = self.lang();
        let mut pages = Page::ALL.to_vec();
        pages.sort_by_key(|page| page.label(l).to_lowercase() != query);
        for page in pages {
            let category = page.label(l);
            let start = items.len();
            for item in self.options(page) {
                let text = match item.action {
                    _ if page == Page::Hosts => format!("{category} local and wsl локально и wsl {}", item.name),
                    A::Setting(Setting::Details(_)) => format!("{category} {}", item.value.as_deref().unwrap_or_default()),
                    A::Setting(Setting::Provider(_)) | A::Connect(_) | A::Check(_) => format!("{category} {}", item.name),
                    _ => format!("{category} {} {} {}", item.name, item.detail, item.value.as_deref().unwrap_or_default()),
                }
                .to_lowercase();
                if query.split_whitespace().all(|word| text.contains(word)) {
                    if items.len() == start {
                        items.push(Item::new(category, A::Disabled).decor(Decor::Heading));
                    }
                    items.push(item)
                }
            }
        }
        if items.is_empty() {
            items.push(Item::new(l.t(L::Empty), A::Disabled))
        }
        items
    }
    fn options(&self, page: Page) -> Vec<Item> {
        let mut rows = self.page_rows(page);
        for row in &mut rows {
            if let A::Setting(s) = row.action {
                if matches!(s, Setting::Countdown | Setting::Menu(Select::RefreshInterval | Select::WorkLimit)) {
                    row.indent = 1;
                }
                if let Some(reason) = self.inactive_reason(s) {
                    row.detail = reason.into();
                    row.action = A::Disabled;
                    row.indent = 1;
                }
            }
        }
        rows
    }
    fn page_rows(&self, page: Page) -> Vec<Item> {
        let l = self.lang();
        let t = |k| l.t(k);
        let say = |en: &'static str, ru: &'static str| if l.0 { ru } else { en };
        let v = &self.settings;
        let look = &v.appearance;
        let switch = |name: &str, hint: &str, on: bool, s: Setting| {
            let mut item = Item::new(name, A::Setting(s)).help(hint).value(t(if on { L::On } else { L::Off }));
            item.checked = Some(on);
            item
        };
        let menu = |name: &str, hint: &str, kind: Select| Item::new(name, A::Setting(Setting::Menu(kind))).help(hint).value(kind.options(l)[kind.index(v, page)]);
        let range = |name: &str, hint: &str, kind: RangeKind| {
            let value = if kind == RangeKind::Width { v.reading_width.to_string() } else { format!("{}%", kind.read(v)) };
            Item::new(name, A::Setting(Setting::Slider(kind))).help(hint).value(&value)
        };
        match page {
            Page::General => vec![
                menu(t(L::Language), say("Menus, actions and status messages", "Меню, команды и сообщения о состоянии"), Select::Language),
                switch(
                    say("Restore workspace", "Восстанавливать рабочее пространство"),
                    say("Reopen tabs and splits. Drafts without a folder are always kept.", "Открывать вкладки и панели при запуске. Черновики без папки сохраняются всегда."),
                    v.restore_workspace,
                    Setting::Restore,
                ),
                switch(
                    say("Continue running chats after closing Syntra", "Продолжать работу чатов после закрытия Syntra"),
                    say("Reopen Syntra to return to active chats. Work stops at sign-out or shutdown.", "Откройте Syntra снова, чтобы вернуться к активным чатам. При выходе из системы или выключении работа прекращается."),
                    v.continue_in_background,
                    Setting::ContinueInBackground,
                ),
                Item::new(say("Stop all and quit…", "Остановить всё и выйти…"), A::Setting(Setting::QuitAll)).value(say("Confirm…", "Подтвердить…")),
                Item::new(t(L::Phone), A::Open(Panel::Phone)).value(self.phone_label()).help(say("Read-only status on Android over a private network", "Только чтение статусов на Android по локальной сети")),
                Item::new(Page::Shortcuts.label(l), A::Setting(Setting::Page(Page::Shortcuts))).value(say("Customize", "Настроить")).help(say("Change key bindings or restore the defaults", "Изменить сочетания или вернуть исходные")),
                switch(
                    say("Keep computer awake during turns", "Не давать компьютеру уснуть во время хода"),
                    say("Prevent automatic sleep while an agent is working. Uses more battery.", "Пока агент работает, отключать автоматический переход в сон. Батарея будет разряжаться быстрее."),
                    v.keep_awake,
                    Setting::KeepAwake,
                ),
            ],
            Page::Appearance => {
                let mut rows = vec![
                    menu(t(L::Theme), say("Apply a light or dark palette", "Светлая, тёмная или как в системе"), Select::Theme),
                    menu(say("Accent color", "Цвет акцента"), say("Primary actions and switches", "Основные действия и переключатели"), Select::Accent),
                    range(t(L::TextSize), say("Scale controls and messages", "Размер текста интерфейса и сообщений"), RangeKind::Text),
                    switch(say("Compact sidebar", "Компактная боковая панель"), say("Reduce spacing between chats", "Уменьшить расстояние между чатами"), look.compact, Setting::Compact),
                    switch(t(L::ProcessUsage), say("Show CPU and RAM for Syntra and its agents in the title bar", "Показывать нагрузку на процессор и память Syntra и агентов в заголовке окна"), v.show_process_usage, Setting::ProcessUsage),
                    switch(t(L::Motion), say("Disable motion throughout the interface", "Отключить анимацию в интерфейсе"), v.reduce_motion, Setting::Motion),
                    switch(say("Running chat highlight", "Подсветка активных чатов"), say("Move a soft highlight across the title", "Плавный блик на названии во время работы"), look.shimmer, Setting::Shimmer),
                ];
                if self.preferences.transparent {
                    rows.push(switch(say("Transparent backgrounds", "Прозрачный фон"), say("Keep controls, images and text opaque", "Текст, изображения и элементы управления останутся непрозрачными"), look.transparent, Setting::Transparent));
                    if look.transparent {
                        for (label, hint, kind, blur_label, surface) in [
                            (say("Window opacity", "Непрозрачность окна"), say("Title bar and tab strip", "Заголовок и полоса вкладок"), RangeKind::Window, say("Window blur", "Размытие окна"), BlurSurface::Window),
                            (say("Sidebar opacity", "Непрозрачность панели"), say("Projects and chat list", "Список проектов и чатов"), RangeKind::Sidebar, say("Sidebar blur", "Размытие панели"), BlurSurface::Sidebar),
                            (say("Chat opacity", "Непрозрачность чата"), say("Conversation background", "Фон переписки"), RangeKind::Chat, say("Chat blur", "Размытие чата"), BlurSurface::Chat),
                        ] {
                            rows.push(range(label, hint, kind));
                            if self.preferences.regional_blur {
                                rows.push(range(blur_label, say("0% turns off blur for this area", "0% отключает размытие в этой области"), RangeKind::Blur(surface)));
                            }
                        }
                        let blur = say("Backdrop blur", "Размытие фона");
                        if self.preferences.regional_blur {
                            rows.push(Item::new(say("Reset blur", "Сбросить размытие"), A::Setting(Setting::ResetBlur)).help(say("Turn off blur in all three areas", "Отключить размытие во всех трёх областях")));
                        } else if self.preferences.blur {
                            let hint = if cfg!(target_os = "linux") {
                                say("Request blur behind transparent areas. The effect depends on your compositor", "Запрашивает размытие за прозрачными областями окна. Эффект зависит от поддержки в оконной системе")
                            } else {
                                say("Only whole-window blur is available on this system", "Система поддерживает только общее размытие окна")
                            };
                            rows.push(switch(blur, hint, look.blur, Setting::Blur));
                        } else {
                            let hint = if self.preferences.system_effects_disabled {
                                say("For blur, turn on Transparency effects in Windows Settings → Personalization → Colors", "Для размытия включите «Эффекты прозрачности» в параметрах Windows → Персонализация → Цвета")
                            } else {
                                say("The compositor does not support blur. Background opacity is still adjustable.", "Композитор не поддерживает размытие. Непрозрачность фона можно настраивать.")
                            };
                            rows.push(Item::new(blur, A::Disabled).help(hint));
                        }
                    }
                } else {
                    let hint = if self.preferences.contrast_mode {
                        say(
                            "A Windows contrast theme is active. Switch to a standard theme under Accessibility → Contrast themes to use transparency.",
                            "Включена контрастная тема Windows. Чтобы использовать прозрачность, выберите обычную тему в разделе «Специальные возможности» → «Контрастные темы».",
                        )
                    } else if cfg!(windows) {
                        say("DirectComposition is unavailable. Check your display driver and restart Syntra in a local desktop session.", "DirectComposition недоступен. Проверьте драйвер видеокарты и перезапустите Syntra в локальном сеансе Windows.")
                    } else {
                        say("Enable compositing and an alpha-capable display visual, then restart Syntra.", "Включите композитный менеджер и поддержку альфа-канала, затем перезапустите Syntra.")
                    };
                    rows.push(Item::new(say("Transparent backgrounds", "Прозрачный фон"), A::Disabled).help(hint))
                }
                rows.push(self.font_button(Select::InterfaceFont));
                let footer = v.footer;
                rows.extend([
                    Item::new(say("Below the composer", "Под полем ввода"), A::Disabled).decor(Decor::Heading),
                    switch(t(L::Project), say("Choose a project here or through Chat actions → Chat settings", "Выбор проекта здесь или через Действия с чатом → Параметры чата"), footer.project, Setting::FooterProject),
                    switch(say("Execution environment", "Среда выполнения"), say("Local or a specific WSL distribution", "Локально или конкретный дистрибутив WSL"), footer.target, Setting::FooterTarget),
                    switch(say("Agents and tasks", "Агенты и задачи"), say("Show the count when this chat has workers", "Счётчик задач и агентов текущего чата"), footer.workers, Setting::FooterWorkers),
                    switch(t(L::Model), say("Provider and model name", "Провайдер и название модели"), footer.model, Setting::FooterModel),
                    switch(t(L::Effort), say("Reasoning level for the next turn", "Уровень рассуждения для следующего хода"), footer.effort, Setting::FooterEffort),
                    switch(say("Remaining context", "Свободный контекст"), say("Ring and percentage. A dash means no estimate is available", "Кольцо и процент. Прочерк означает, что нет данных"), footer.context, Setting::FooterContext),
                    switch(t(L::Permissions), say("Permission mode for this chat", "Режим разрешений текущего чата"), footer.permissions, Setting::FooterPermissions),
                    switch(say("Codex status line", "Строка состояния Codex"), say("Extra details selected with /statusline", "Дополнительные сведения, выбранные через /statusline"), footer.status, Setting::FooterStatus),
                    switch(say("Codex pet", "Питомец Codex"), say("Show the pet selected with /pet", "Показывать питомца, выбранного через /pet"), footer.pet, Setting::FooterPet),
                ]);
                rows
            }
            Page::Chat => vec![
                menu(t(L::Enter), if v.enter_sends { say("Shift + Enter inserts a line break", "Shift + Enter переносит строку") } else { say("Enter inserts a line break", "Enter переносит строку") }, Select::Send),
                switch(
                    say("Generate titles with Codex", "Названия чатов через Codex"),
                    say("One extra model request after the first turn if there is no provider title. Uses quota.", "Один дополнительный запрос к модели после первого хода, если нет названия от провайдера. Расходует лимит."),
                    v.model_titles,
                    Setting::ModelTitles,
                ),
                switch(
                    say("Generate titles with Claude Code", "Названия чатов через Claude Code"),
                    say("Uses quota for one extra request with an excerpt of the first prompt. No tools or attachments.", "Один дополнительный запрос с фрагментом первого сообщения расходует лимит. Без инструментов и вложений."),
                    v.claude_model_titles,
                    Setting::ClaudeModelTitles,
                ),
                switch(
                    say("Prompt suggestions", "Подсказки следующего сообщения"),
                    say("Background requests to Claude or Codex may count toward your usage limits. Tab inserts a suggestion, Esc dismisses it.", "Фоновые запросы к Claude или Codex могут расходовать лимит. Tab вставляет подсказку, Esc скрывает её."),
                    v.prompt_suggestions,
                    Setting::PromptSuggestions,
                ),
                self.font_button(Select::Font),
                self.font_button(Select::CodeFont),
                menu(say("Line height", "Высота строки"), say("At 100% text size", "При размере текста 100%"), Select::Line),
                menu(say("Default table zoom", "Масштаб таблиц по умолчанию"), say("Applied each time the full-screen viewer opens", "При каждом открытии таблицы на весь экран"), Select::TableZoom),
                menu(say("Activity detail", "Детализация активности"), say("Group commands, files and images in the conversation", "Группировка команд, файлов и изображений в переписке"), Select::Activity),
                switch(say("Collapse long user messages", "Сворачивать длинные сообщения"), say("Show the beginning of prompts longer than 10 lines", "Показывать начало ваших сообщений длиннее 10 строк"), v.appearance.collapse_prompts, Setting::CollapsePrompts),
                range(say("Conversation width", "Ширина переписки"), say("Maximum width in logical pixels, default 760", "Максимальная ширина в логических пикселях, по умолчанию 760"), RangeKind::Width),
            ],
            Page::Workspace => vec![
                switch(say("Project icons", "Значки проектов"), say("Use custom icons in the sidebar and tabs", "Значки проектов на панели и вкладках"), v.project_icons, Setting::Icons),
                switch(say("Keep close buttons visible", "Всегда показывать кнопку закрытия"), say("Show a close button on every tab", "Кнопка закрытия на каждой вкладке"), v.always_close, Setting::AlwaysClose),
                switch(say("Working", "В работе"), say("Show active chats and unread results below projects", "Показывать активные чаты и непросмотренные результаты под списком проектов"), v.working, Setting::Working),
                menu(say("Visible chats in the Working section", "Количество чатов в разделе «В работе»"), say("Maximum number of active chats shown in the sidebar", "Максимальное количество одновременно отображаемых чатов в боковой панели"), Select::WorkLimit),
                switch(say("Recent chats", "Недавние чаты"), say("Show recently opened conversations in the sidebar", "Показать недавно открытые чаты в боковой панели"), v.sidebar.recent, Setting::Recent),
            ],
            Page::Providers => self.provider_rows(),
            Page::Import => vec![Item::new(say("Import conversations", "Импорт чатов"), A::OpenImport(None)).value(Page::Import.label(l))],
            Page::Accounts => self.account_settings(),
            Page::Permissions => vec![self.access_item()],
            Page::Hosts => self.environments(),
            Page::Usage => vec![
                menu(
                    say("When a usage limit is reached", "При достижении лимита"),
                    say(
                        "Automatic mode continues interrupted chats, including background chats, once after a verified reset. If you continued a chat outside Syntra, its new messages are shown and nothing is sent. You can cancel in the chat.",
                        "После проверки сброса автоматический режим один раз продолжит даже фоновые чаты. Если вы продолжили чат вне Syntra, она покажет новые сообщения и ничего не отправит. Отменить можно в чате.",
                    ),
                    Select::LimitPolicy,
                ),
                switch(say("Usage limits", "Лимиты провайдеров"), say("Show available limits for the current environment", "Показывать доступные лимиты текущей среды"), v.show_limits, Setting::Limits),
                switch(say("Show reset time", "Показывать время сброса"), say("Show when the allowance resets", "Показывать, когда обновится лимит"), v.reset_times, Setting::Countdown),
                switch(
                    say("Automatic refresh", "Автообновление лимитов"),
                    say("Update account data and reminders even when the toolbar is hidden. Uses active connections in visible windows.", "Обновлять данные аккаунтов и напоминания даже без индикатора. Только при видимом окне и активном подключении."),
                    v.auto_refresh,
                    Setting::AutoRefresh,
                ),
                menu(say("Refresh interval", "Интервал обновления"), say("New readings from the provider postpone the next check", "Новые данные провайдера откладывают следующую проверку"), Select::RefreshInterval),
            ],
            Page::Git => vec![
                switch(say("Project changes", "Изменения проектов"), say("Lines added and removed since HEAD in the active worktree", "Добавленные и удалённые строки относительно HEAD в текущей рабочей копии"), v.git_stats, Setting::Stats),
                switch(
                    say("Include untracked files", "Учитывать неотслеживаемые файлы"),
                    say("Applies to the changes list and project counts. Git exclusions still apply.", "Для списка изменений и счётчиков проектов. Исключения Git сохраняются."),
                    v.git_untracked,
                    Setting::Untracked,
                ),
                switch(
                    say("Create working copies", "Создание рабочих копий"),
                    say("Offer a Git working copy with its own branch in the project menu of a new chat", "Предлагать рабочую копию Git с отдельной веткой в меню проекта нового чата"),
                    v.chat_copies,
                    Setting::ChatCopies,
                ),
                switch(
                    say("Changes since a turn (experimental)", "Изменения с начала хода (эксперимент)"),
                    say("Read HEAD before sending a message. Compare tracked files from a message menu.", "Читать HEAD перед отправкой сообщения. Сравнение отслеживаемых файлов доступно в меню сообщения."),
                    v.git_turns,
                    Setting::GitTurns,
                ),
            ],
            Page::Alerts => vec![
                switch(say("Desktop notifications", "Системные уведомления"), say("Notify about events in live conversations", "Только о новых событиях в чатах"), v.notifications.desktop, Setting::NotifyDesktop),
                switch(t(L::WindowAttention), say("Only when Syntra is in the background. Chat indicators stay visible.", "Только когда Syntra в фоне. Метки в чатах остаются видны."), v.window_attention, Setting::WindowAttention),
                self.notification_status_item(),
                Item::new(say("Send test notification", "Отправить тестовое уведомление"), A::Setting(Setting::NotifyTest)).value(say("Send", "Отправить")).help(say("Try delivery even if disabled above", "Проверка доставки даже при отключённых уведомлениях")),
                switch(say("Only in the background", "Только в фоновом режиме"), say("When the window is minimized or out of focus", "Когда окно свёрнуто или не в фокусе"), v.notifications.background_only, Setting::NotifyBackground),
                switch(say("Other chats", "Другие чаты"), say("When Syntra is focused and the chat is hidden, unless background only", "Если Syntra в фокусе и чат скрыт, кроме режима «Только в фоне»"), v.notifications.other_chats, Setting::NotifyOthers),
                switch(say("Sounds", "Звуки"), say("Use the system notification sound", "Системный звук уведомления"), v.notifications.sounds, Setting::NotifySounds),
                switch(
                    say("Chat titles", "Названия чатов"),
                    say("System notifications show the title. Until renamed, it may repeat your first message.", "Название видно в уведомлениях ОС. До переименования оно может повторять первый запрос."),
                    v.notifications.show_titles(),
                    Setting::NotifyTitles,
                ),
                switch(
                    say("Details and duration", "Подробности и время работы"),
                    say("Explain the event or show the duration, never agent replies or commands", "Пояснение к событию или время работы без ответов агента и команд"),
                    v.notifications.previews,
                    Setting::NotifyPreviews,
                ),
                switch(say("Respect Do Not Disturb", "Учитывать режим «Не беспокоить»"), say("Skip delivery if detectable. System restrictions always apply.", "Пропускать при обнаружении. Ограничения ОС действуют всегда."), v.notifications.quiet, Setting::NotifyQuiet),
                switch(say("Reply finished", "Ответ готов"), say("The main conversation has finished a turn", "Завершён ход в основном чате"), v.notifications.replies, Setting::NotifyReplies),
                switch(say("Errors", "Ошибки"), say("Failed replies, delivery issues and lost connections", "Сбой ответа, отправки или соединения"), v.notifications.errors, Setting::NotifyErrors),
                switch(say("Answer required", "Нужен ответ"), say("The agent asked a question", "Агент задал вопрос"), v.notifications.questions, Setting::NotifyQuestions),
                switch(say("Permission required", "Нужно разрешение"), say("The agent requests permission", "Агент запросил разрешение"), v.notifications.approvals, Setting::NotifyApprovals),
                switch(say("Subagent finished", "Подагент завершил работу"), say("When the provider confirms completion", "Когда провайдер подтвердит завершение"), v.notifications.agents, Setting::NotifyWorker(WorkerKind::Agent)),
                switch(say("Background task finished", "Фоновая задача завершена"), say("When a running task completes successfully", "При успешном завершении запущенной задачи"), v.notifications.tasks, Setting::NotifyWorker(WorkerKind::Task)),
            ],
            Page::Shortcuts => self.shortcut_items(),
            Page::Diagnostics => {
                use syntra_gfx::diagnostics::{self, Command, Status};
                let active = diagnostics::active();
                let action = |cmd| A::Setting(Setting::Diagnostics(cmd));
                let check_folder = say("Check log folder", "Проверьте папку журналов");
                let journal = if diagnostics::journal_failed() { check_folder } else { say("Local only", "Только здесь") };
                let mut export = Item::new(say("Export recent trace", "Экспортировать трассировку"), action(Command::Export))
                    .help(say("Export the latest capture, even after stopping. Keeps five reports.", "Последнюю запись можно сохранить и после остановки. Хранятся пять отчётов."));
                export.value = match diagnostics::status() {
                    Status::Idle => None,
                    Status::Saving => Some(say("Saving…", "Запись…").into()),
                    Status::Saved => Some(say("Saved", "Сохранено").into()),
                    Status::Error => Some(check_folder.into()),
                };
                let mut rows = vec![
                    Item::new(say("Application log", "Журнал приложения"), A::Disabled).help(say("Up to five 10 MB files. No messages, paths or account data.", "До пяти файлов по 10 МБ. Без сообщений, путей и данных учётных записей.")).value(journal),
                    switch(
                        say("Performance trace", "Трассировка производительности"),
                        if active { say("Stop capture", "Остановить запись") } else { say("Start capture · keep up to 15 seconds in memory", "Начать запись · до 15 секунд в памяти") },
                        active,
                        Setting::Diagnostics(if active { Command::Stop } else { Command::Start }),
                    ),
                    Item::new(say("Mark incident", "Отметить сбой"), action(Command::Incident)).help(say("Save recent events and the next 3 seconds.", "Сохранить предыдущие события и следующие 3 секунды.")),
                    export,
                    Item::new(say("Open log folder", "Открыть папку журналов"), action(Command::Folder)).help(format!("{} {}", say("Dropped events", "Пропущено событий"), diagnostics::dropped())).value(if diagnostics::folder_failed() {
                        check_folder
                    } else {
                        l.t(L::Open)
                    }),
                ];
                if !self.history_backups.is_empty() {
                    rows.push(Item::new(say("History files at startup", "Файлы истории при запуске"), A::Disabled).decor(Decor::Heading));
                    rows.push(
                        Item::new(say("Backups are kept until you delete them", "Копии хранятся до удаления вручную"), A::Disabled)
                            .help(say("Keep a copy for rollback. Remove older copies in the file manager.", "Оставьте копию для отката. Старые можно удалить в папке.")),
                    );
                    for (index, copy) in self.history_backups.iter().enumerate() {
                        let mut date = String::new();
                        l.date(self.zone.local(copy.modified_ms), true, &mut date);
                        let size = if copy.size < 1 << 20 { format!("{} {}", copy.size.div_ceil(1024), say("KiB", "КиБ")) } else { format!("{} {}", l.decimal(copy.size as f64 / 1048576.), say("MiB", "МиБ")) };
                        let name = std::path::Path::new(&copy.path).file_name().and_then(|s| s.to_str()).unwrap_or_default();
                        let kind = if copy.damaged { say("Damaged database", "Повреждённая база") } else { say("Backup", "Резервная копия") };
                        rows.push(Item::new(name, A::Setting(Setting::RevealBackup(index))).help(format!("{kind} · {date} · {size}")).value(l.t(L::Reveal)));
                    }
                }
                rows
            }
            Page::About => {
                let mut rows = vec![Item::new("Syntra", A::Disabled).value(env!("CARGO_PKG_VERSION")).help(say("A native workspace for coding agents", "Нативное рабочее пространство для ИИ-агентов"))];
                rows.extend(self.update_rows());
                rows.extend([
                    Item::new(say("Application details", "Сведения о приложении"), A::Disabled).decor(Decor::Heading),
                    Item::new(say("Graphics", "Графика"), A::Disabled).value(self.preferences.renderer).help(if self.preferences.transparent {
                        say("Native background composition available", "Доступен прозрачный фон")
                    } else {
                        say("Opaque window", "Непрозрачное окно")
                    }),
                    Item::new(say("Session privacy", "Конфиденциальность сессий"), A::Disabled)
                        .help(say("Each environment uses its own CLI sign-in. Syntra never transfers credentials.", "Каждая среда использует вход через свой CLI. Syntra не переносит учётные данные.")),
                ]);
                rows
            }
        }
    }

    pub(super) fn provider_summary(&self, target: &Target, provider: ProviderKind) -> (String, Option<String>) {
        let l = self.lang();
        let t = |k| l.t(k);
        if let Some(pending) = self.installation.get(&(provider, target.clone())) {
            return (
                if pending.is_some() {
                    t(L::Checking)
                } else if l.0 {
                    "Время проверки истекло"
                } else {
                    "Check timed out"
                }
                .into(),
                None,
            );
        }
        match self.hosts.get(target) {
            Some(HostStatus::Lost { .. } | HostStatus::Idle) => return (t(L::HostUnavailable).into(), None),
            Some(HostStatus::Connecting) => return (t(L::Connecting).into(), None),
            _ => {}
        }
        match self.setup.get(&(provider, target.clone(), None)) {
            Some(ProviderSetup::Ready { version, executable, .. }) => (version.as_ref().map_or_else(|| t(L::Ready).into(), |v| format!("{} · {v}", t(L::Ready))), Some(executable.clone())),
            Some(ProviderSetup::SignedOut { executable, .. }) => (t(L::SignedOut).into(), Some(executable.clone())),
            Some(ProviderSetup::Desktop { reason }) => (t(L::DesktopDetected).into(), Some(l.pick(reason).into_owned())),
            Some(ProviderSetup::Incompatible { reason }) => (t(L::IncompatibleCli).into(), Some(l.pick(reason).into_owned())),
            Some(ProviderSetup::Missing { searched, .. }) => (t(L::Missing).into(), Some(l.pick(searched).into_owned())),
            Some(ProviderSetup::Foreign { found, .. }) => (t(L::Foreign).into(), Some(l.pick(found).into_owned())),
            Some(ProviderSetup::Failed { reason }) => (t(L::CheckFailed).into(), Some(l.pick(reason).into_owned())),
            Some(ProviderSetup::Checking) => (t(L::Checking).into(), None),
            _ => (t(L::NoData).into(), None),
        }
    }

    fn environments(&self) -> Vec<Item> {
        let l = self.lang();
        let t = |k| l.t(k);
        let mut rows = Vec::new();
        for (i, target) in self.targets.iter().enumerate() {
            let host = self.hosts.get(target);
            let open = self.preferences.detail == Some(i);
            let (mut detail, advanced) = match host {
                Some(HostStatus::Ready(f)) => (format!("{} · {}", t(L::Ready), f.os), Some(format!("{} · {} · {}", f.helper_version, f.user, f.home))),
                Some(HostStatus::Lost { reason }) => (t(L::HostUnavailable).into(), Some(l.pick(reason).into_owned())),
                Some(HostStatus::Connecting) => (t(L::Connecting).into(), None),
                _ => (t(L::Idle).into(), None),
            };
            let mut more = Vec::new();
            if let Some(advanced) = advanced.filter(|_| open) {
                more.push(Item::new(if l.0 { "Хост" } else { "Host" }, A::Disabled).help(advanced))
            }
            let mut check = L::Setup;
            for provider in self.settings.enabled_providers() {
                let (summary, diag) = self.provider_summary(target, provider);
                detail.push_str(&format!("   {} · {summary}", provider.label()));
                if let Some(diag) = diag.filter(|_| open) {
                    more.push(Item::new(provider.label(), A::Setting(Setting::InspectHost(provider, i))).help(diag).value(&summary));
                }
                match self.setup.get(&(provider, target.clone(), None)) {
                    Some(ProviderSetup::SignedOut { executable, command }) => {
                        if open {
                            more.push(self.login_item(target, provider, executable, command));
                        }
                        check = L::CheckLogin;
                    }
                    Some(ProviderSetup::Missing { tools, .. } | ProviderSetup::Foreign { tools, .. }) if open => {
                        self.install_rows(&mut more, provider, target, *tools);
                    }
                    Some(ProviderSetup::Desktop { .. }) if open => self.install_rows(&mut more, provider, target, None),
                    _ if open => more.extend(self.npm_recovery(provider, target)),
                    _ => {}
                }
            }
            let name = if matches!(target, Target::Local) { if l.0 { "Локальный компьютер" } else { "Local computer" }.to_owned() } else { l.target(target) };
            rows.push(Item::new(&name, A::Setting(Setting::Details(i))).help(detail).value(match (open, l.0) {
                (true, true) => "Скрыть",
                (true, false) => "Hide details",
                (false, true) if check == L::CheckLogin => "Как войти",
                (false, false) if check == L::CheckLogin => "How to sign in",
                (false, true) => "Подробности",
                (false, false) => "Details",
            }));
            rows.extend(more);
            if !matches!(host, Some(HostStatus::Ready(_) | HostStatus::Connecting)) {
                rows.push(Item::new(t(L::Connect), A::Connect(target.clone())).value(&name));
            }
            if self.checking_install(target) {
                rows.push(Item::new(t(L::Checking), A::Check(target.clone())).value(&name));
            } else if self.settings.enabled_providers().next().is_some() {
                rows.push(Item::new(t(check), A::Check(target.clone())).value(&name));
            }
        }
        rows
    }
}
