# Как клиенты подключают агентов

Проверка 28 декабря 2026 года по деревьям Git, включая исходники запуска и обработки событий. Конкурирующие клиенты не запускались. Из их кода и ресурсов ничего не перенесено. Перечни указывают на наличие реализации в указанной ревизии. Для оценки работы конкретных CLI см. [матрицу Syntra](agent-matrix.md).

## Alethe Agents · 9ed3ad110f7b7a306ed5cb781ddfa610e94a822c · AGPL-3.0

В [реестре](https://github.com/Kc1t/alethe-agents/blob/9ed3ad110f7b7a306ed5cb781ddfa610e94a822c/src/lib/agents/agentRuntimeAdapter.ts) доступны shell, WSL, Claude, Codex, Cursor, OpenCode, Freebuff, MiMo, Kiro, Kimi, Grok и CodeWhale через PTY/ConPTY. Отдельные Codex App Server и Claude Agent SDK помечены экспериментальными и недоступными. В [pty/session.rs](https://github.com/Kc1t/alethe-agents/blob/9ed3ad110f7b7a306ed5cb781ddfa610e94a822c/src-tauri/src/pty/session.rs) у приложения есть дескриптор дочернего процесса portable_pty и PID. Соседние stream, wait и teardown ведут вывод и завершение. Диалог разрешений принадлежит CLI. Для истории есть отдельные читатели в src-tauri/src/sessions для Claude, Codex, OpenCode, Cursor и Antigravity. Наличие читателя истории само по себе не доказывает полноценной интеграции.

[system/stats.rs](https://github.com/Kc1t/alethe-agents/blob/9ed3ad110f7b7a306ed5cb781ddfa610e94a822c/src-tauri/src/system/stats.rs) обновляет через sysinfo сведения о памяти процессов, обходит потомков в ширину, исключает потоки и уже учтённые PID, выделяет WebView2 по имени. Для Syntra важна однократная атрибуция, с привязкой к запуску конкретного агента, временем рождения процесса и учётом удалённой среды.

## Monocode · 3229d3c01af6a5a52f21292c87719edf8e869c25 · MIT

[Обёртка JSON-RPC](https://github.com/hardbeat920/monocode/blob/3229d3c01af6a5a52f21292c87719edf8e869c25/src/integrations/harness/core/acp.ts) разделяет уведомления и запросы. Специфика агентов вынесена в src/integrations/harness/providers/{devin,antigravity,grok}. Полный путь запроса виден в [Rust-адаптере](https://github.com/hardbeat920/monocode/blob/3229d3c01af6a5a52f21292c87719edf8e869c25/crates/monocode-core/src/provider/acp.rs).

| Агент | Запуск и продолжение |
|---|---|
| Devin | Управляемый дочерний процесс с supervised_args и acp. Для старой сессии session/load. |
| Antigravity | agy acp, отдельная обработка uid под Linux. Продолжение через session/resume с cwd и mcpServers. |
| Grok Build | У семейства есть параметры --no-auto-update, agent --no-leader и stdio, переопределение модели и усилия. При продолжении передаётся идентификатор. Кроме session/update распознаётся _x.ai/session_notification. |

По stdio сначала идёт initialize, затем выбор сессии, изменение параметров и session/prompt. Обработчик session/request_permission около строки 650, инкрементальные уведомления около 749, итоговый stopReason около 898. Транспорт закрывает дочерний процесс при сбое. Режимы --always-approve и yoloMode небезопасно выводить из разрешений другого CLI. В Syntra автоматический выбор разрешения для ACP исключён.

## T3 Code · 853f1001f70b2ca7c85bb28f51b736d894a3a79a · MIT

[Регистрация драйверов](https://github.com/pingdotgg/t3code/blob/853f1001f70b2ca7c85bb28f51b736d894a3a79a/apps/server/src/provider/builtInDrivers.ts) включает Claude, Codex, Cursor, Fx, OpenCode, Antigravity, Copilot, Muse, Pi, Kiro и реестр ACP. Наличие собственного драйвера позволяет уточнять поведение для конкретного агента. Общая реализация в [AcpSessionRuntime.ts](https://github.com/pingdotgg/t3code/blob/853f1001f70b2ca7c85bb28f51b736d894a3a79a/packages/provider-acp/src/server/AcpSessionRuntime.ts) поднимает процесс, обрабатывает поток уведомлений, различает loadSession и resume и отдельно разрешает отмену запроса пользователя. В том же каталоге capabilities.ts, clientPolicy.ts, clientTerminals.ts, mcpOverAcpBridge.ts и posixProcessTree.ts разделяют согласование версий, полномочия хоста и владение деревом. Syntra оставляет специализированные адаптеры Codex и Claude. Дополнительные терминальные и файловые права клиента ACP не объявлены.

## Vibe Kanban · 09576b3e6589abe3ee11d090fc1abd506bc39272 · Apache-2.0

В crates/executors/src/executors есть отдельные реализации Amp, Claude, Codex, Copilot, Cursor, Droid, Gemini, OpenCode, Qwen и общий ACP. [harness.rs](https://github.com/BloopAI/vibe-kanban/blob/09576b3e6589abe3ee11d090fc1abd506bc39272/crates/executors/src/executors/acp/harness.rs) использует группу процессов без окна с kill_on_drop, забирает stdio, различает отображаемый и рабочий идентификаторы сессии и передаёт целевой ID при остановке. В [normalize_logs.rs](https://github.com/BloopAI/vibe-kanban/blob/09576b3e6589abe3ee11d090fc1abd506bc39272/crates/executors/src/executors/acp/normalize_logs.rs) частичные обновления инструмента собираются по ключу, запрос разрешения и выполнение представлены различными событиями, затем определяется тип действия. В permissions.rs предусмотрен auto_approve вплоть до AllowAlways. В Syntra безопасное решение относится к конкретному запросу и отзывается при подмене его параметров.

Дальнейшие кандидаты, выгода, зрелость протоколов и стоимость сопровождения приведены [отдельно](agent-matrix.md#следующие-кандидаты-после-запрошенных).
