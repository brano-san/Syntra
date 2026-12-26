# Что стоит перенять у 18 продуктов

Статический разбор зафиксированных ревизий. Сильные стороны и ограничения оценены для одновременной работы с Claude Code и Codex на Windows и в WSL. Продукты здесь не запускались. Условия ниже взяты из файлов проектов. В каждой карточке после описания механизма идут его ограничение и решение для Syntra. В Syntra переносим идеи, код и ресурсы не заимствуем. Для библиотек, значков и товарных знаков условия могут отличаться.

## CodexMonitor

- [Dimillian/CodexMonitor](https://github.com/Dimillian/CodexMonitor/tree/dd61b9abd37de5ded86e82b9fe8a83fd49d46fa5) · `main` · `dd61b9abd37de5ded86e82b9fe8a83fd49d46fa5`
- [MIT](https://github.com/Dimillian/CodexMonitor/blob/dd61b9abd37de5ded86e82b9fe8a83fd49d46fa5/LICENSE). В копиях и существенных фрагментах сохранять авторское уведомление и разрешение.
- Tauri 2, Rust, React. Читает окна Codex через RPC и принимает обновления без запроса.
- Рядом с чатом открывается diff. Второй живой чат и Claude в этом режиме недоступны.
- Сочетать чтение с событиями. Не переносить привязку квоты к проекту.
- [src-tauri/src/shared/codex_core.rs](https://github.com/Dimillian/CodexMonitor/blob/dd61b9abd37de5ded86e82b9fe8a83fd49d46fa5/src-tauri/src/shared/codex_core.rs#L617-L625) · [src/features/app/hooks/useAppServerEvents.ts](https://github.com/Dimillian/CodexMonitor/blob/dd61b9abd37de5ded86e82b9fe8a83fd49d46fa5/src/features/app/hooks/useAppServerEvents.ts#L429-L446)

## CloudCLI UI (claudecodeui)

- [siteboon/claudecodeui](https://github.com/siteboon/claudecodeui/tree/fc003ea6ec45882a59e49ed26a718f36f9f186ab) · `main` · `fc003ea6ec45882a59e49ed26a718f36f9f186ab`
- [AGPL-3.0-or-later](https://github.com/siteboon/claudecodeui/blob/fc003ea6ec45882a59e49ed26a718f36f9f186ab/LICENSE). При передаче производной работы сохранить уведомления и AGPL, предоставить соответствующие исходники. При сетевом взаимодействии с изменённой версией предложить их пользователям бесплатно (§13). §7 требует заметного указания CloudCLI UI со ссылкой и маркировки изменений.
- Node.js, Express, React, SQLite. Поиск отдаёт заголовки до окончания обработки содержимого, отсекает старый поток по номеру.
- При переходе к далёкому совпадению клиент может запросить историю целиком.
- Сразу показывать совпадения в заголовках. Не переносить SSE-контроллер и компоненты.
- [src/modules/sidebar/hooks/useSidebarController.ts](https://github.com/siteboon/claudecodeui/blob/fc003ea6ec45882a59e49ed26a718f36f9f186ab/src/modules/sidebar/hooks/useSidebarController.ts#L471-L520)

## 1Code

- [21st-dev/1code](https://github.com/21st-dev/1code/tree/9f1bc76fa4372c18c565b5a4f8daf38ae3595f0e) · `main` · `9f1bc76fa4372c18c565b5a4f8daf38ae3595f0e`
- [Apache-2.0](https://github.com/21st-dev/1code/blob/9f1bc76fa4372c18c565b5a4f8daf38ae3595f0e/LICENSE). При передаче приложить лицензию, пометить изменённые файлы, сохранить применимые уведомления и атрибуцию NOTICE при наличии.
- Electron, React, tRPC, SQLite. Черновик имеет составной ключ области и диалога.
- После сбоя создания worktree возможен переход в основной каталог.
- Восстанавливать ввод по сессии даже после переноса. Исключить подстановку каталога из обработчика создания.
- [src/renderer/features/agents/lib/drafts.ts](https://github.com/21st-dev/1code/blob/9f1bc76fa4372c18c565b5a4f8daf38ae3595f0e/src/renderer/features/agents/lib/drafts.ts#L82-L101) · [src/main/lib/trpc/routers/chats.ts](https://github.com/21st-dev/1code/blob/9f1bc76fa4372c18c565b5a4f8daf38ae3595f0e/src/main/lib/trpc/routers/chats.ts#L413-L448)

## Vibe Kanban

- [BloopAI/vibe-kanban](https://github.com/BloopAI/vibe-kanban/tree/09576b3e6589abe3ee11d090fc1abd506bc39272) · `main` · `09576b3e6589abe3ee11d090fc1abd506bc39272`
- [Apache-2.0](https://github.com/BloopAI/vibe-kanban/blob/09576b3e6589abe3ee11d090fc1abd506bc39272/LICENSE). При передаче приложить лицензию, пометить изменённые файлы, сохранить применимые уведомления и атрибуцию NOTICE при наличии.
- Rust, Axum, Git, React. Переход к строке ждёт позиционирования файла и сверяет последний запрос.
- Даже запрос статистики сначала строит полные различия.
- Проверять адрес перед прокруткой. Не переносить расчёт всех diff для получения списка.
- [packages/web-core/src/pages/workspaces/ChangesPanelContainer.tsx](https://github.com/BloopAI/vibe-kanban/blob/09576b3e6589abe3ee11d090fc1abd506bc39272/packages/web-core/src/pages/workspaces/ChangesPanelContainer.tsx#L806-L841) · [crates/services/src/services/diff_stream.rs](https://github.com/BloopAI/vibe-kanban/blob/09576b3e6589abe3ee11d090fc1abd506bc39272/crates/services/src/services/diff_stream.rs#L360-L376)

## Crush

- [charmbracelet/crush](https://github.com/charmbracelet/crush/tree/04b3db339972b36d9362ae939139acea80457111) · `main` · `04b3db339972b36d9362ae939139acea80457111`
- [FSL-1.1-MIT](https://github.com/charmbracelet/crush/blob/04b3db339972b36d9362ae939139acea80457111/LICENSE.md). Запрещено Competing Use. Сохранять уведомления, передавать условия или ссылку. MIT для версии вступает в силу через два года после её публикации.
- Go, Bubble Tea, SQLite. Диалог разрешения защищён от случайного подтверждения, если он открылся во время набора текста.
- При быстром повторном открытии диалога того же типа защита пропускается.
- Требовать нового нажатия после открытия. Не копировать код диалогов или отрисовки.
- [internal/ui/dialog/dialog.go](https://github.com/charmbracelet/crush/blob/04b3db339972b36d9362ae939139acea80457111/internal/ui/dialog/dialog.go#L97-L106) · [internal/ui/model/ui.go](https://github.com/charmbracelet/crush/blob/04b3db339972b36d9362ae939139acea80457111/internal/ui/model/ui.go#L6863-L6871)

## CC Switch

- [farion1231/cc-switch](https://github.com/farion1231/cc-switch/tree/e8049ce95e3f1914b379d4e35cbae56c08d0f77a) · `main` · `e8049ce95e3f1914b379d4e35cbae56c08d0f77a`
- [MIT](https://github.com/farion1231/cc-switch/blob/e8049ce95e3f1914b379d4e35cbae56c08d0f77a/LICENSE). В копиях и существенных фрагментах сохранять авторское уведомление и разрешение.
- Tauri 2, Rust, React, SQLite. В истории сводка объединяет только успешные серии, ошибка остаётся отдельной.
- Чтение журнала и команда продолжения не дают нескольких живых чатов.
- Выносить ошибку за границу свёртки. Исключить код чтения авторизации и опроса частных API.
- [src/components/sessions/reader/toolSummary.ts](https://github.com/farion1231/cc-switch/blob/e8049ce95e3f1914b379d4e35cbae56c08d0f77a/src/components/sessions/reader/toolSummary.ts#L37-L94)

## Wave Terminal

- [wavetermdev/waveterm](https://github.com/wavetermdev/waveterm/tree/2c128dd47baf4cf2a38153da4d2504c3720832bd) · `main` · `2c128dd47baf4cf2a38153da4d2504c3720832bd`
- [Apache-2.0](https://github.com/wavetermdev/waveterm/blob/2c128dd47baf4cf2a38153da4d2504c3720832bd/LICENSE). При передаче приложить лицензию, пометить изменённые файлы, сохранить применимые уведомления и атрибуцию NOTICE при наличии.
- Electron, TypeScript, Go. Адрес файла хранит среду, включая WSL. При смене подключения панель сбрасывает каталог.
- Среду блока можно поменять на месте, что опасно для продолжающегося диалога.
- Связать путь с целью. Не переносить смену подключения в уже начатую сессию.
- [pkg/remote/connparse/connparse.go](https://github.com/wavetermdev/waveterm/blob/2c128dd47baf4cf2a38153da4d2504c3720832bd/pkg/remote/connparse/connparse.go#L123-L160) · [frontend/app/modals/conntypeahead.tsx](https://github.com/wavetermdev/waveterm/blob/2c128dd47baf4cf2a38153da4d2504c3720832bd/frontend/app/modals/conntypeahead.tsx#L336-L373)

## Emdash

- [generalaction/emdash](https://github.com/generalaction/emdash/tree/218bdccd4529188a653aab04f74d67310fcf7ed1) · `main` · `218bdccd4529188a653aab04f74d67310fcf7ed1`
- [Apache-2.0](https://github.com/generalaction/emdash/blob/218bdccd4529188a653aab04f74d67310fcf7ed1/LICENSE.md). При передаче приложить лицензию, пометить изменённые файлы, сохранить применимые уведомления и атрибуцию NOTICE при наличии.
- Electron, React, Solid, SQLite. Один выбор хоста определяет клиенты файлов, Git, терминала и ACP. Недоступный хост даёт ошибку.
- Профиль терминала WSL не даёт отдельного хоста для чата.
- Проверять цель перед каждой операцией. Не переносить SSH-транспорт и сценарии настройки.
- [apps/emdash-desktop/src/main/gateway/runtime-broker.ts](https://github.com/generalaction/emdash/blob/218bdccd4529188a653aab04f74d67310fcf7ed1/apps/emdash-desktop/src/main/gateway/runtime-broker.ts#L31-L88)

## Termany

- [thinkany-ai/termany](https://github.com/thinkany-ai/termany/tree/2e58de44081b129791317475d03b8b7bf452bed3) · `dev` · `2e58de44081b129791317475d03b8b7bf452bed3`
- [AGPL-3.0](https://github.com/thinkany-ai/termany/blob/2e58de44081b129791317475d03b8b7bf452bed3/LICENSE). При передаче производной работы сохранить уведомления и AGPL, предоставить соответствующие исходники. При сетевом взаимодействии с изменённой версией предложить их пользователям бесплатно (§13).
- Tauri, React, xterm.js, Node.js. При продолжении сессии из истории переводит фокус в уже открытую панель.
- Если рабочий каталог исчез, Termany может выбрать корень проекта.
- Искать открытую сессию также по цели. Не копировать сборку команд и выбор запасного каталога.
- [apps/web/src/components/AgentHistory.tsx](https://github.com/thinkany-ai/termany/blob/2e58de44081b129791317475d03b8b7bf452bed3/apps/web/src/components/AgentHistory.tsx#L321-L347)

## OpenCode

- [anomalyco/opencode](https://github.com/anomalyco/opencode/tree/48471e4970c477bcf9774dc006764efb05b7bf47) · `dev` · `48471e4970c477bcf9774dc006764efb05b7bf47`
- [MIT](https://github.com/anomalyco/opencode/blob/48471e4970c477bcf9774dc006764efb05b7bf47/LICENSE). В копиях и существенных фрагментах сохранять авторское уведомление и разрешение.
- Bun, TypeScript, SQLite, Rust/Rune. Одна панель даёт доступ к дочернему чату и управлению фоновой работой с клавиатуры.
- На десктопе обычные открытые вкладки не подпадают под полную фоновую выгрузку.
- Открывать детали одной кнопкой, разделить виды работ. Не переносить правила удержания вкладок.
- [packages/desktop/features/subagents/src/panel/mod.rs](https://github.com/anomalyco/opencode/blob/48471e4970c477bcf9774dc006764efb05b7bf47/packages/desktop/features/subagents/src/panel/mod.rs#L41-L68) · [packages/desktop/crates/opencode-runtime/src/machines/tab_hibernate.rs](https://github.com/anomalyco/opencode/blob/48471e4970c477bcf9774dc006764efb05b7bf47/packages/desktop/crates/opencode-runtime/src/machines/tab_hibernate.rs#L1-L9)

## Agent of Empires

- [agent-of-empires/agent-of-empires](https://github.com/agent-of-empires/agent-of-empires/tree/4302f1902f6799e1da57b70da8a52351e4396abe) · `main` · `4302f1902f6799e1da57b70da8a52351e4396abe`
- [MIT](https://github.com/agent-of-empires/agent-of-empires/blob/4302f1902f6799e1da57b70da8a52351e4396abe/LICENSE). В копиях и существенных фрагментах сохранять авторское уведомление и разрешение.
- Rust, Ratatui, Axum, tmux, ACP. Перед остановкой простаивающего исполнителя сохраняет состояние сна, при ошибке снимает отметку.
- В Windows требуется WSL 2 из-за зависимости от tmux и POSIX.
- Проверять занятость до освобождения процесса. Исключить автоматический запуск сохранённой очереди.
- [src/server/acp_reconciler/idle.rs](https://github.com/agent-of-empires/agent-of-empires/blob/4302f1902f6799e1da57b70da8a52351e4396abe/src/server/acp_reconciler/idle.rs#L245-L279)

## Paradev (Superset)

- [ParadevAI/Paradev](https://github.com/ParadevAI/Paradev/tree/81222ecefeb1a89bd54f0d28a065836abf6d21bc) · `main` · `81222ecefeb1a89bd54f0d28a065836abf6d21bc`
- [MIT](https://github.com/ParadevAI/Paradev/blob/81222ecefeb1a89bd54f0d28a065836abf6d21bc/LICENSE.md). В копиях и существенных фрагментах сохранять авторское уведомление и разрешение.
- Electron, React, TypeScript, tRPC. Сводка различает команды и чтения, считает известные изменённые пути однократно.
- Рабочие деревья не изолируют процессы и порты.
- Считать файлы по пути внутри цели. Не переносить управление профилями и автоматическое продолжение.
- [apps/desktop/src/renderer/routes/_authenticated/_dashboard/workspace/$workspaceId/hooks/usePaneRegistry/components/ChatSession/components/Transcript/utils/stepCounts/stepCounts.ts](https://github.com/ParadevAI/Paradev/blob/81222ecefeb1a89bd54f0d28a065836abf6d21bc/apps/desktop/src/renderer/routes/_authenticated/_dashboard/workspace/$workspaceId/hooks/usePaneRegistry/components/ChatSession/components/Transcript/utils/stepCounts/stepCounts.ts#L23-L64)

## SicTerm

- [SicTerm/sicterm](https://github.com/SicTerm/sicterm/tree/4092cbfd926964d314ddcb06a65409fb0affd0f9) · `main` · `4092cbfd926964d314ddcb06a65409fb0affd0f9`
- [MIT](https://github.com/SicTerm/sicterm/blob/4092cbfd926964d314ddcb06a65409fb0affd0f9/LICENSE). В копиях и существенных фрагментах сохранять авторское уведомление и разрешение.
- WinUI 3, C#, ConPTY, WebView2, SQLite. Имена, заданные вручную, получают приоритет в поиске, затем работает сортировка по свежести.
- Панели показывают терминал Windows. История не заменяет структурированный поток операций.
- Ранжировать по имени и отменять устаревшие запросы. Не переносить способы извлечения квот из журналов.
- [src/Sic.Core/Sessions/ConversationCatalog.cs](https://github.com/SicTerm/sicterm/blob/4092cbfd926964d314ddcb06a65409fb0affd0f9/src/Sic.Core/Sessions/ConversationCatalog.cs#L356-L427) · [src/Sic.App/MainWindow.Catalog.cs](https://github.com/SicTerm/sicterm/blob/4092cbfd926964d314ddcb06a65409fb0affd0f9/src/Sic.App/MainWindow.Catalog.cs#L862-L916)

## Maestro

- [RunMaestro/Maestro](https://github.com/RunMaestro/Maestro/tree/558d690d457dcf473f7a84f0c8961e4df452c4a0) · `main` · `558d690d457dcf473f7a84f0c8961e4df452c4a0`
- [AGPL-3.0](https://github.com/RunMaestro/Maestro/blob/558d690d457dcf473f7a84f0c8961e4df452c4a0/LICENSE). При передаче производной работы сохранить уведомления и AGPL, предоставить соответствующие исходники. При сетевом взаимодействии с изменённой версией предложить их пользователям бесплатно (§13).
- Electron, React, node-pty. Закрытую вкладку можно вернуть, пока продолжается работа.
- Прерывание способно затронуть несколько занятых вкладок агента.
- Возвращать вид по ID сессии. Не копировать рассылку остановки и механизм автопродолжения.
- [src/renderer/utils/tabHelpers/index.ts](https://github.com/RunMaestro/Maestro/blob/558d690d457dcf473f7a84f0c8961e4df452c4a0/src/renderer/utils/tabHelpers/index.ts#L1454-L1477) · [src/renderer/hooks/agent/useInterruptHandler.ts](https://github.com/RunMaestro/Maestro/blob/558d690d457dcf473f7a84f0c8961e4df452c4a0/src/renderer/hooks/agent/useInterruptHandler.ts#L85-L110)

## Alethe

- [Kc1t/alethe-agents](https://github.com/Kc1t/alethe-agents/tree/c1d11b6bd1da6347532864d1b628cdfd946a466b) · `main` · `c1d11b6bd1da6347532864d1b628cdfd946a466b`
- [AGPL-3.0-or-later](https://github.com/Kc1t/alethe-agents/blob/c1d11b6bd1da6347532864d1b628cdfd946a466b/LICENSE). При передаче производной работы сохранить уведомления и AGPL, предоставить соответствующие исходники. При сетевом взаимодействии с изменённой версией предложить их пользователям бесплатно (§13). Бренд исключён из лицензии по [NOTICE](https://github.com/Kc1t/alethe-agents/blob/c1d11b6bd1da6347532864d1b628cdfd946a466b/NOTICE).
- Tauri 2, Rust, React, Zustand, PTY. Раскладка отбрасывает исчезнувшие панели, история исключает открытые рядом диалоги. Выгрузка сверяет сохранённую версию сообщений.
- Чат запускает Windows CLI. Выбор WSL у терминала действует только для PTY.
- Восстанавливать дерево по ID и выгружать подтверждённые версии. Не переносить хранилища, запускатели и оформление.
- [src/lib/workspace/workspaceNavigation.ts](https://github.com/Kc1t/alethe-agents/blob/c1d11b6bd1da6347532864d1b628cdfd946a466b/src/lib/workspace/workspaceNavigation.ts#L30-L86) · [src/components/ChatView/ChatHistoryMenu.tsx](https://github.com/Kc1t/alethe-agents/blob/c1d11b6bd1da6347532864d1b628cdfd946a466b/src/components/ChatView/ChatHistoryMenu.tsx#L58-L80) · [src/stores/chatStore.persistence.ts](https://github.com/Kc1t/alethe-agents/blob/c1d11b6bd1da6347532864d1b628cdfd946a466b/src/stores/chatStore.persistence.ts#L145-L171) · [src-tauri/src/chat/mod.rs](https://github.com/Kc1t/alethe-agents/blob/c1d11b6bd1da6347532864d1b628cdfd946a466b/src-tauri/src/chat/mod.rs#L203-L230)

## Nimbalyst

- [nimbalyst/nimbalyst](https://github.com/nimbalyst/nimbalyst/tree/2ce2db3d6ecf8aeadaaac82f45658c8a5c4997a1) · `main` · `2ce2db3d6ecf8aeadaaac82f45658c8a5c4997a1`
- [MIT](https://github.com/nimbalyst/nimbalyst/blob/2ce2db3d6ecf8aeadaaac82f45658c8a5c4997a1/LICENSE). В копиях и существенных фрагментах сохранять авторское уведомление и разрешение.
- Electron, React, Jotai, SQLite. При смене просмотра проверяет область diff, версию источника и актуальность запроса.
- Кэш восьми недавних сессий ограничивает число чатов, но не объём текста в байтах.
- Отбрасывать старый diff. Не копировать стратегию кэша по числу чатов и набор графики.
- [packages/electron/src/renderer/components/AgentMode/AgentReviewPanel.tsx](https://github.com/nimbalyst/nimbalyst/blob/2ce2db3d6ecf8aeadaaac82f45658c8a5c4997a1/packages/electron/src/renderer/components/AgentMode/AgentReviewPanel.tsx#L359-L391) · [packages/electron/src/renderer/store/sessionViewRetention.ts](https://github.com/nimbalyst/nimbalyst/blob/2ce2db3d6ecf8aeadaaac82f45658c8a5c4997a1/packages/electron/src/renderer/store/sessionViewRetention.ts#L17-L66)

## cmux

- [manaflow-ai/cmux](https://github.com/manaflow-ai/cmux/tree/ce6e8c2bec877b0e6d8de4d3ed5575976b115596) · `main` · `ce6e8c2bec877b0e6d8de4d3ed5575976b115596`
- [GPL-3.0-or-later](https://github.com/manaflow-ai/cmux/blob/ce6e8c2bec877b0e6d8de4d3ed5575976b115596/LICENSE). При передаче производной работы соблюдать GPL, сохранить уведомления, обеспечить доступ к соответствующим исходникам. Серверные каталоги под BUSL-1.1, для промышленного использования до смены лицензии нужны отдельные права. См. [условия web](https://github.com/manaflow-ai/cmux/blob/ce6e8c2bec877b0e6d8de4d3ed5575976b115596/web/LICENSE#L21-L26)
- Swift, AppKit, SwiftUI, libghostty. Центр принимает вкладку, края делят панель. При отпускании проверяются владелец, источник и план переноса.
- Минимум 80 пунктов на край может лишить узкую панель центральной зоны.
- Показывать результат до отпускания, сохранить центр на малой ширине. Не копировать маршрутизатор и сервер.
- [Sources/PaneDropRoutingSupport.swift](https://github.com/manaflow-ai/cmux/blob/ce6e8c2bec877b0e6d8de4d3ed5575976b115596/Sources/PaneDropRoutingSupport.swift#L131-L165) · [Sources/PaneTransferDropRouter.swift](https://github.com/manaflow-ai/cmux/blob/ce6e8c2bec877b0e6d8de4d3ed5575976b115596/Sources/PaneTransferDropRouter.swift#L85-L123)

## Happy

- [slopus/happy](https://github.com/slopus/happy/tree/0e1bdca5eb840dab0d707ebfbfe8a2c7aba6c226) · `main` · `0e1bdca5eb840dab0d707ebfbfe8a2c7aba6c226`
- [MIT](https://github.com/slopus/happy/blob/0e1bdca5eb840dab0d707ebfbfe8a2c7aba6c226/LICENSE). В копиях и существенных фрагментах сохранять авторское уведомление и разрешение.
- TypeScript, Node.js, Socket.IO, Swift, Kotlin. Запрос разрешения различает агентов с одинаковым ID вызова, неоднозначное совпадение отклоняется.
- По одному ID вызова карточка клиента не всегда различает запросы двух субагентов.
- Хранить полную привязку ответа. Не переносить сопоставление по суффиксу и облачный транспорт.
- [packages/happy-cli/src/claude/utils/permissionHandler.ts](https://github.com/slopus/happy/blob/0e1bdca5eb840dab0d707ebfbfe8a2c7aba6c226/packages/happy-cli/src/claude/utils/permissionHandler.ts#L211-L223)
