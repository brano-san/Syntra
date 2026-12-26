# Протоколы Claude Code 2.1.347 и Codex 0.177.4

## Как читать доказательства

- **Запись** — обмен работающего CLI на Windows. Номера строк с единицы в локальном наборе `proto`. В обёртке `dir=out` означает к CLI, `in` от CLI. На проводе только `m`, без времени и направления. Аргументы запуска взяты из сопутствующих сценариев. Сами журналы не публикуются.
- **Схема** — сгенерированные типы Codex 0.177.4 из `ts`, **схема Э** — из `ts-exp`. Имена типов ниже соответствуют файлам генерации. Возможность в типах ещё не доказывает успешный запрос.
- **Код** — реализация или тест в [Codex main](https://github.com/openai/codex/tree/2c3aa99b28a441c46d5ccff3deb0e794d7cef93b). **Документ** — описание из [Claude Code main](https://github.com/anthropics/claude-code/tree/12922d7e5f82e34763a16a680690f654dc9ac214). Это отдельные срезы. В открытом дереве Claude нет полного ядра CLI. Условия исходных материалов указаны в [лицензии Claude Code](https://github.com/anthropics/claude-code/blob/12922d7e5f82e34763a16a680690f654dc9ac214/LICENSE.md), [лицензии Codex](https://github.com/openai/codex/blob/2c3aa99b28a441c46d5ccff3deb0e794d7cef93b/LICENSE) и [NOTICE](https://github.com/openai/codex/blob/2c3aa99b28a441c46d5ccff3deb0e794d7cef93b/NOTICE). Код main не выдаётся за исходники установленных бинарников.
- **Syntra** — решение для [адаптера и runtime](../architecture/architecture.md). Переносим формы сообщений и правила обработки. Исходники провайдеров, генерацию и необработанные записи в проект не включаем.

| Метка записи | Файл в наборе | Кадры | Граница проверки |
| --- | --- | ---: | --- |
| R | `claude/run1.jsonl` | 204 | Два ввода, инструменты, агент, Bash, два дополнительных результата, запросы квот |
| A | `claude/p2-approve.jsonl` | 80 | Разрешён Edit |
| D | `claude/p2-deny.jsonl` | 39 | Отказ и последующий ответ |
| I | `claude/p2-interrupt.jsonl` | 29 | Прерывание текста |
| S | `claude/p2-stop.jsonl` | 87 | Две фоновые команды, остановка одной |
| X | `codex/run1.jsonl` | 66 | До третьего запроса разрешения включительно |

## Claude Code 2.1.347

**Записи R/A/D/I/S.** В 439 строках сопоставлены 29 потоковых блоков с итоговыми снимками и 10 пар tool_use → tool_result по ID. Дочернее сообщение без дельт учитывается отдельно.

### Процесс и начало сеанса

**Запись R, A, D, I, S (сценарии запуска, строки 1–4).** Общая часть команды для двунаправленного обмена JSON по строкам stdin/stdout приведена ниже.

```text
claude -p --input-format stream-json --output-format stream-json --verbose --include-partial-messages --permission-prompt-tool stdio
```

**Запись R** добавляет `--forward-subagent-text --permission-mode default`. **Записи A/D/I/S** задают `--permission-mode manual --setting-sources ""`, но возвращённые `current_permission_mode` и `permissionMode` во всех пяти записях равны `default`. Везде переданы `--model` и `--no-session-persistence`. **Документ** [CHANGELOG](https://github.com/anthropics/claude-code/blob/12922d7e5f82e34763a16a680690f654dc9ac214/CHANGELOG.md#L9185) описывает передачу текста и размышлений дочерних агентов. Это не гарантия потоковых дельт ребёнка.

**Запись R 1–5.** Клиент посылает первую строку, ждёт вторую, затем может отправить третью. Ниже условные ID и сокращённое тело ответа.

```jsonl
{"type":"control_request","request_id":"r1","request":{"subtype":"initialize"}}
{"type":"control_response","response":{"subtype":"success","request_id":"r1","response":{"claude_code_version":"2.1.347"}}}
{"type":"user","message":{"role":"user","content":"Текст"},"parent_tool_use_id":null,"session_id":""}
```

**Запись R 2–5, 87–90, 157–159, 189–191.** Вложенный ответ содержит версию, команды, модели, агентов, режим и `capabilities`. Первый `system/init` с фактическим `session_id`, инструментами и моделью пришёл после ввода. Он повторяется с тем же ID. Второй ввод тоже передал пустой ID. `system/status`, `commands_changed` и `thinking_tokens` перемежаются с контентом (R 5–11, 37–42).

**Syntra.** Процесс на сессию. Ждать ответа на initialize, разрешать первую отправку до system/init. Уникальный `request_id` на каждый исходящий запрос. Из сведений о входе брать только статус. Сырое тело ответа не сохранять.

### Поток, блоки, результаты

- **Запись R 6–32.** В `stream_event` приходят `uuid`, `session_id`, `parent_tool_use_id`, `api_message_id` и `event`. У `message_start` есть `event.message.id`. За ним идут `content_block_start` с `index` и `content_block`, ноль или больше `content_block_delta` с индексом и `delta`, затем `content_block_stop`. Встречаются `thinking_delta.thinking`, `signature_delta.signature`, `text_delta.text`, `input_json_delta.partial_json`.
- **Запись R 13–14, 20–21, 29–30.** Три внешних `assistant` с одинаковыми `message.id` и `request_id`, разными UUID и одним блоком каждый. Каждый снимок пришёл **до** своего stop. Сам `assistant` не содержит индекса. В R 125 отдельный дочерний текст пришёл вообще без дельт.
- **Запись R 29–36, 63–69, 82–86.** `tool_use` несёт `id/name/input`. В `message_delta` есть usage и `delta.stop_reason` (например, `tool_use` или `end_turn`). После `message_stop` возможен входящий `user.message.content[]` с `type=tool_result`, `tool_use_id`, `content`, иногда `is_error`. Рядом бывает `tool_use_result`. Затем начинается следующее сообщение модели.
- **Запись R 86, 155, 182, 203.** Внешний `result` завершает цикл. Наблюдаемые `result_index` идут от 0 до 3. Есть `begun_message_ids`, `num_turns`, `usage`, `modelUsage`, `total_cost_usd`, `duration_ms`, `is_error`, `terminal_reason`. Текст результата может повторять уже показанный ответ.
- **Syntra.** Отсекать повтор доставки по UUID. Дельты добавлять по сессии, родительскому вызову, ID сообщения и индексу. Снимок сопоставить с открытым блоком, для инструмента проверить ID вызова. Полный текст заменяет накопленный. Снимок без начала создаёт блок. Не добавлять ещё одну реплику из result или служебного user.

### Разрешения и остановка

**Запись A 45–60, D 15–22.** Входящий `control_request` с `request.subtype=can_use_tool` может прийти между stop блока и `message_delta`. Снаружи `request_id`, внутри `tool_name`, `display_name`, `input`, `description`, `permission_suggestions`, `tool_use_id`. В A у Edit нормализованный input включает `replace_all=false`, которого нет в исходных фрагментах. `wire_tool_inputs` индексируется ID инструмента.

**Запись A 57, D 18.** Обе формы ответа имеют внешний успех. В A в `updatedInput` переданы аргументы Edit. Ниже вымышленные значения с теми же полями.

```jsonl
{"type":"control_response","response":{"subtype":"success","request_id":"a1","response":{"behavior":"allow","updatedInput":{"file_path":"note.txt","old_string":"a","new_string":"b","replace_all":false}}}}
{"type":"control_response","response":{"subtype":"success","request_id":"a2","response":{"behavior":"deny","message":"Отказ"}}}
```

**Запись A 60, D 22 и 39.** Разрешённая правка вернула `tool_use_result.structuredPatch`. Отказ дал ошибку инструмента и в итоге успешный result. Долговременное изменение политики не проверялось.

**Запись I 22–29.** Клиентский `control_request` с `request: {"subtype":"interrupt"}` без ID хода. Сначала success и пустой `still_queued`, потом `assistant.aborted=true`, служебный user, stop блока, delta, `message_stop` с внешним `abandoned_blocks.{api_message_id,from_block_index}` и `result/error_during_execution` с `is_error=true`, `terminal_reason=aborted_streaming`.

**Syntra.** Проверить текущий локальный ход до записи interrupt, оставить видимым уже полученный фрагмент. Подтверждение управляющего запроса не завершает ход. Адресного steer с проверкой ID как у Codex в этих записях нет.

### Фон, продолжение и ветка

- **Запись R 104–123.** В одном сообщении Agent и Bash с `run_in_background=true`. В процессе получения аргументов второго вызова уже пришёл результат первого. `system/background_tasks_changed.tasks[]` опередил `system/task_started` в обоих случаях. Длины списков в R 107, 119, 128, 188 равны 1, 2, 1, 0.
- **Запись R 107–121.** В списке есть `task_id`, `run_id`, `task_type`, описание и `start_time` в миллисекундах Unix. `task_started` добавляет `tool_use_id`, `is_backgrounded`, для агента также `subagent_type`, `spawn_depth`, `accepts_messages`. У `local_agent` результат запуска содержит `status=async_launched` и `agentId`, у `local_bash` — `backgroundTaskId`. Оба ID совпали со своими task_id.
- **Запись R 125–128, 186–191.** Дочерний assistant несёт `agent_id` и `parent_tool_use_id` вызова Agent. Затем `system/task_updated` с `patch.status=completed`, `patch.end_time` в мс, `system/task_notification` со статусом, сводкой и ID вызова, обновлённый список. После result возможен ещё один цикл init → ответ → result без ввода пользователя (R 155–182, 188–203). **Документ** [декларация события](https://github.com/anthropics/claude-code/blob/12922d7e5f82e34763a16a680690f654dc9ac214/mods/types/claude-code.d.ts#L14067-L14070) допускает уведомление и внутри хода, и при простое.
- **Запись S 30–48, 82–87.** После result послан `control_request` с `request: {"subtype":"stop_task","task_id":"t1"}`. До success пришли patch со статусом `killed`, уведомление `stopped` и список с одной оставшейся задачей. Подтверждена адресная остановка Bash, остановка агента в этих данных не проверена.
- **Документ** [продолжение](https://github.com/anthropics/claude-code/blob/12922d7e5f82e34763a16a680690f654dc9ac214/CHANGELOG.md#L5891), [ветвление](https://github.com/anthropics/claude-code/blob/12922d7e5f82e34763a16a680690f654dc9ac214/CHANGELOG.md#L13033). `--resume <session-id>` открывает сохранённый диалог, `--continue` выбирает предыдущий. `--fork-session` совместно с resume или continue создаёт ветку, допустим собственный `--session-id`. Живого resume/fork нет.
- **Syntra.** Для сохраняемых чатов убрать пробный флаг отключения записи истории. Продолжать по точному ID на исходной цели. Различать запуск и окончание задачи, хранить связь с вызовом и поколением запуска. Считать список наблюдением активных задач. Пропажа без итога означает потерю наблюдения, старый список не воскрешает законченную работу.

## Codex 0.177.4

### Соединение и порядок

**Запись X 1–9, сценарий запуска** и **код** [stdio](https://github.com/openai/codex/blob/2c3aa99b28a441c46d5ccff3deb0e794d7cef93b/codex-rs/app-server-transport/src/transport/stdio.rs#L59-L67), [RPC](https://github.com/openai/codex/blob/2c3aa99b28a441c46d5ccff3deb0e794d7cef93b/codex-rs/app-server-protocol/src/rpc.rs#L1-L18). Команда `codex app-server`, stdin/stdout, JSON по строкам без поля `jsonrpc`. Запрос содержит `method`, `id` и при необходимости `params`. Ответ содержит тот же ID и `result` либо `error`. У уведомления нет ID запроса. ID — строка или целое i64. Встречные запросы имеют собственную нумерацию, включая ноль.

**Запись X 1–8.** Ниже только исходящие строки с условными значениями. После первой дождаться ответа initialize, после третьей взять `result.thread.id` из ответа thread/start. В пробе также задавались cwd, модель и effort.

```jsonl
{"id":1,"method":"initialize","params":{"clientInfo":{"name":"syntra","title":"Syntra","version":"0.1.0"}}}
{"method":"initialized"}
{"id":2,"method":"thread/start","params":{"approvalPolicy":"untrusted","sandbox":"read-only","ephemeral":true}}
{"id":3,"method":"turn/start","params":{"threadId":"t","input":[{"type":"text","text":"Текст","text_elements":[]}]}}
```

- **Запись X 2–23.** Ответ initialize даёт `userAgent` и платформу. В X 7 `thread.cliVersion=0.177.4`, `historyMode=paginated`. X 8 уже отправлен до `thread/started` в X 9. Ответ с `result.turn` пришёл в X 19 до `turn/started` в X 21. В обоих случаях `itemsView=notLoaded`. Между ними и вокруг них идут служебные уведомления.
- **Схема** `InitializeParams`, `InitializeCapabilities`. В X поле capabilities опущено. Для экспериментального канала в `params.capabilities` задать `experimentalApi:true` и `requestAttestation:false`, если аттестация не поддерживается. **Код** [проверка сервера](https://github.com/openai/codex/blob/2c3aa99b28a441c46d5ccff3deb0e794d7cef93b/codex-rs/app-server/src/message_processor.rs#L1062-L1068) отклоняет экспериментальные запросы без согласования.
- **Схема** `Thread`, `ThreadStatus`, `ThreadActiveFlag`. Для адресации используется `thread.id`. Общий `sessionId` связывает дерево, `parentThreadId` — родителя субагента, `forkedFromId` — источник ветки. Статусы потока — `notLoaded`, `idle`, `systemError`, `active`. Флаги активного потока включают `waitingOnApproval` и `waitingOnUserInput`.
- **Syntra.** Один процесс на цель. Хранить раздельные таблицы запросов в обе стороны. Ключ элемента — соединение, поток, ход, ID элемента. Ответ RPC и уведомление о том же старте обновляют одну запись. Для постоянных чатов не включать ephemeral.

### Текст, команды и завершение

- **Запись X 24–42.** `item/started` и `item/completed` для `userMessage`, затем `agentMessage` с фазой `commentary`. Все 15 строк `item/agentMessage/delta` несут `threadId, turnId, itemId, delta`. Склейка совпадает с `item.text` на завершении.
- **Запись X 43–51.** У `commandExecution` сначала `source=agent`, `status=inProgress`, `processId=null`. После разрешения две `item/commandExecution/outputDelta`, затем тот же `item.id` с `source=unifiedExecStartup`, заполненным processId и `status=completed`. Здесь `aggregatedOutput` совпал со склейкой обеих дельт. **Схема** `ThreadItem` допускает null.
- **Запись X 54–61.** У `fileChange` есть `changes[]` с `path, kind, diff`. После завершения пришёл отдельный `turn/diff/updated` с общим diff хода. Не учитывать его как ещё одно изменение файла.
- **Схема** `ServerNotification`, `ThreadItem`, `MessagePhase`. Текст может иметь фазу `commentary`, `partial_answer`, `final_answer` или null. Отдельны `item/plan/delta`, `turn/plan/updated`, `item/reasoning/summaryTextDelta`, `item/reasoning/textDelta`, `item/mcpToolCall/progress`, `item/fileChange/outputDelta`, `item/fileChange/patchUpdated`, `item/commandExecution/terminalInteraction`.
- **Схема** `Turn`, `TurnStatus`, `ThreadItemEntry`. У хода `startedAt/completedAt` в секундах Unix, `durationMs` в мс. У элемента `startedAtMs/completedAtMs` в мс Unix. Из `inProgress` ход заканчивается как `completed`, `failed` либо `interrupted`. В `turn/completed` проверять `threadId`, `turn.id`, `turn.status` и `turn.error`.
- **Код** [завершение](https://github.com/openai/codex/blob/2c3aa99b28a441c46d5ccff3deb0e794d7cef93b/codex-rs/app-server/src/bespoke_event_handling.rs#L1606-L1658), [повтор при подключении](https://github.com/openai/codex/blob/2c3aa99b28a441c46d5ccff3deb0e794d7cef93b/codex-rs/app-server-protocol/src/protocol/live_thread_projection.rs#L1-L21). Возможен только последний ответ с `itemsView=summary` или пустой `notLoaded`. Команды переживают конец хода. После переподключения возможны дельты и completed без started, воспроизводимый вывод ограничен 20 000 символов. **Запись X** обрывается до завершения хода.
- **Syntra.** У дельты X 27 нет UUID доставки. Две равные строки могут обе быть нужны. Полный текст при завершении замещает накопленный, отсутствующий или усечённый вывод его не стирает. Финальная сводка не заменяет весь ход.

### Встречные запросы

**Запись X 43–48, 54–59, 64–66.** После старта элемента возникает `activeFlags=["waitingOnApproval"]`. Встречные `item/commandExecution/requestApproval` и `item/fileChange/requestApproval` получили ответы `{"id":0,"result":{"decision":"accept"}}` и аналогичный с ID 1. Далее `serverRequest/resolved` несёт `threadId` и `requestId`. Последняя строка — новый запрос команды с ID 2 без записанного ответа. Числа 1 и 2 уже использовались клиентом.

- **Схема** `CommandExecutionRequestApprovalParams`, `FileChangeRequestApprovalParams`. Кроме внешнего ID, внутри есть `threadId, turnId, itemId, startedAtMs`. Для команды возможен отдельный `approvalId`, есть `kind` (`command`, `humanCommand`, `writeStdin`), могут присутствовать команда, cwd, причина, сетевой контекст и предложения правил. У файла возможны `reason` и `grantRoot`.
- **Схема** `CommandExecutionApprovalDecision`, `FileChangeApprovalDecision`. Решения — `accept`, `acceptForSession`, `decline` (отказ), `cancel` (отмена). Только у команды есть объекты `acceptWithExecpolicyAmendment` с полем `execpolicy_amendment` и `applyNetworkPolicyAmendment` с `network_policy_amendment`.
- **Запись X 45, схема Э** `CommandExecutionRequestApprovalParams`. В обычном типе нет `availableDecisions`, но в записи без явного включения расширений пришли только accept, предложение изменения политики запуска и cancel. Нельзя строить меню из всех вариантов перечисления.
- **Схема** `ServerRequest`, `PermissionsRequestApprovalResponse`, `ToolRequestUserInputResponse`. Для `item/permissions/requestApproval` вернуть `result.permissions` и `scope` (`turn` или `session`). Для `item/tool/requestUserInput` — `result.answers` по ID вопроса, каждое значение вида `{"answers":["…"]}`. У вопроса есть `isSecret`. Отдельны `mcpServer/elicitation/request` и `item/tool/call`.
- **Syntra.** Сохранить исходный тип ID и варианты ответа в адаптере. Завершать карточку один раз, снимать её также по resolved и разрыву связи. Секретные ответы не журналировать и не сохранять. На неизвестный встречный метод вернуть ошибку RPC. Незнакомое уведомление учитывать в диагностике.

### Прерывание, продолжение и история

- **Схема** `TurnSteerParams`, `TurnSteerResponse`, `TurnInterruptParams`. У `turn/steer` обязательны `threadId, input, expectedTurnId`, ответ содержит `turnId`. У `turn/interrupt` обязательны `threadId, turnId`. **Код** [начало или дополнение хода](https://github.com/openai/codex/blob/2c3aa99b28a441c46d5ccff3deb0e794d7cef93b/codex-rs/app-server/src/request_processors/turn_processor.rs#L847-L890), [отмена](https://github.com/openai/codex/blob/2c3aa99b28a441c46d5ccff3deb0e794d7cef93b/codex-rs/app-server/src/request_processors/turn_processor.rs#L1755-L1824). Сервер может направить ввод turn/start в текущий ход. Для адресной отмены ждёт завершения или прерывания, пустой ID отдельно обрабатывается при запуске.
- **Схема** `ThreadReadParams`, `ThreadResumeParams`, `ThreadForkParams`. `thread/read` с `includeTurns:false` читает метаданные. Для `thread/resume` и `thread/fork` передать `threadId`, `excludeTurns:true` оставляет историю за пределами ответа. Fork создаёт новый поток. Необязательный `lastTurnId` включается, незавершённый ход указывать нельзя.
- **Схема** `ThreadResumeResponse`, `ThreadTurnsListResponse`, `ThreadItemsListResponse`. Для дозагрузки есть `thread/turns/list` и `thread/items/list`. Передавать курсор до `nextCursor=null`. После resume `turnsBackwardsCursor` и `itemsBackwardsCursor` применяются с `sortDirection:"desc"` и включают якорь. У страницы ходов `backwardsCursor` разворачивает направление с повтором якоря. Учитывать `itemsView` (`notLoaded`, `summary`, `full`).
- **Syntra.** Продолжать с excludeTurns, восстанавливать вид из SQLite. При пропуске обозначить разрыв. Прерывание и уточнение привязать к увиденному ходу. При расхождении ID отклонить команду. **Запись X** не содержит вызовов steer, interrupt, resume или fork.

### Дети и процессы

- **Схема** `ThreadItem`, `CollabAgentState`, `CollabAgentStatus`. В `collabAgentToolCall` есть `tool`, `senderThreadId`, `receiverThreadIds[]`, `agentsStates` по ID со статусом и сообщением. Статусы ребёнка — `pendingInit`, `running`, `interrupted`, `completed`, `errored`, `shutdown`, `notFound`. Статус вызова spawnAgent относится к запуску.
- **Схема** `SubAgentActivityKind` и **код** [теста другого режима](https://github.com/openai/codex/blob/2c3aa99b28a441c46d5ccff3deb0e794d7cef93b/codex-rs/app-server/tests/suite/v2/turn_start.rs#L4839-L4899). `item/completed` с `subAgentActivity`, `kind=started` и `agentThreadId` возможен без collab-вызова. Также есть `interacted`, `interrupted`, `completed`. Ходы родителя и ребёнка завершаются независимо. **Схема Э** добавляет nullable `Thread.canAcceptDirectInput`.
- **Схема Э** `ClientRequest`, `ThreadBackgroundTerminal`. В обычной генерации нет `thread/backgroundTerminals/*` и `thread/items/read`. В экспериментальной они есть. **Код** [объявления](https://github.com/openai/codex/blob/2c3aa99b28a441c46d5ccff3deb0e794d7cef93b/codex-rs/app-server-protocol/src/protocol/common.rs#L831-L849) и [обработчики](https://github.com/openai/codex/blob/2c3aa99b28a441c46d5ccff3deb0e794d7cef93b/codex-rs/app-server/src/request_processors/thread_processor.rs#L2835-L2897) подтверждают экспериментальный режим терминалов. В X нет ни работы с детьми, ни списка терминалов.
- **Схема Э** `thread/backgroundTerminals/list` принимает `threadId`, необязательные `cursor, limit`. В `data[]` — `itemId, processId, command, cwd`, возможны `osPid, cpuPercent, rssKb`, в [коде обработчика](https://github.com/openai/codex/blob/2c3aa99b28a441c46d5ccff3deb0e794d7cef93b/codex-rs/app-server/src/request_processors/thread_processor.rs#L2862-L2879) эти три поля пусты. Обход до `nextCursor=null`. `thread/backgroundTerminals/terminate` принимает `threadId` и строковый `processId`, возвращает `terminated:boolean`. `thread/backgroundTerminals/clean` принимает только `threadId`, ответ пустой.
- **Syntra.** Обе формы агента свести по ID дочернего потока. Для команды сохранить связь с item и процессом, не считать её вторично. Неполная страница не доказывает исчезновение. При отказе расширения показать недоступность. Для подтверждённого набора останавливать только перечисленные процессы, общий clean может захватить новую работу.

## Квоты и единицы

| Источник и доказательство | Что считать расходом | Время сброса | Область |
| --- | --- | --- | --- |
| Claude, **запись R 33, A 11, D 21, I 8, S 11** | `rate_limit_event.rate_limit_info.unifiedWindows[окно].utilization` — доля, умножить на 100 | `resetsAt`, секунды Unix | В R есть `five_hour` и `seven_day`. Внешние `status`, `rateLimitType` и сведения о перерасходе самостоятельны |
| Claude, **запись R 184–185** | `response.response.rate_limits[окно].utilization` и `utilization_precise` уже в процентах | `resets_at`, строка ISO 8601 | Отделять от стоимости и токенов в `session`. Проверять `rate_limits_available` |
| Claude, **запись R 184** | `rate_limits.limits[].percent` и `percent_precise` тоже проценты | `resets_at`, ISO 8601 | `kind` — `session`, `weekly_all`, `weekly_scoped`. Учитывать группу, scope и `is_active`, не складывать с именованными окнами |
| Codex, **схема** `RateLimitSnapshot`, `RateLimitWindow`, **код** [единиц](https://github.com/openai/codex/blob/2c3aa99b28a441c46d5ccff3deb0e794d7cef93b/codex-rs/tui/src/status/rate_limits.rs#L69-L103) | `primary.usedPercent` и `secondary.usedPercent` уже в процентах | `resetsAt`, секунды Unix либо null | `windowDurationMins` — минуты либо null. Название и длительность нельзя вывести из порядка окон |

**Запись R 2, 4, 156, 183–185, 204.** Объявлено `get_usage_detached_v1`. Клиент отправил `control_request` с `request: {"subtype":"get_usage"}`. Два ответа пришли после второго запроса, один ID использован повторно. Нельзя доказать соответствие по порядку. На третьем запросе запись заканчивается. В A и I событие квоты пришло прямо во время текста или работы инструмента.

**Схема** `GetAccountRateLimitsParams/Response` и **код** [выбора провайдера](https://github.com/openai/codex/blob/2c3aa99b28a441c46d5ccff3deb0e794d7cef93b/codex-rs/app-server/src/request_processors/account_processor.rs#L1217-L1278). `account/rateLimits/read` допускает отсутствие params. С `threadId` берётся провайдер загруженного потока, иначе провайдер по умолчанию. В ответе `rateLimits` и nullable `rateLimitsByLimitId`. При наличии карты учитывать её ключи, не добавлять второй экземпляр того же окна из одиночного снимка.

**Запись X 52–53, 62–63.** После двух `thread/tokenUsage/updated` пришли одинаковые `account/rateLimits/updated` с `params.rateLimits` без threadId. В X нет вызова read. **Схема** `AccountRateLimitsUpdatedNotification` и **код** [частичного обновления](https://github.com/openai/codex/blob/2c3aa99b28a441c46d5ccff3deb0e794d7cef93b/codex-rs/app-server-protocol/src/protocol/v2/account.rs#L874-L899) предписывают объединять доступные значения с последним чтением или получать новый снимок. Пустые метаданные не отменяют известные ограничения.

**Syntra.** Показывать использованный процент и время до сброса. Единицы выбирает путь поля. В тесте синтетическое `1` означает 100% в событии Claude и 1% в get_usage или Codex. В ядре хранить Unix-миллисекунды. Статус без доли, неизвестное окно, отсутствие входа, просроченные данные и измеренный ноль различать. Контекст, кредиты и стоимость не заменяют квоту.

**Syntra.** Один кэш на провайдера и цель с одним профилем. При смене профиля очистить числа и отклонить запоздавшие ответы старого поколения. Учитывать группу лимитов, окно и время наблюдения. Старое чтение не затирает более новое событие. Одно чтение одновременно, фоновые обновления только при видимом окне и живом соединении, не чаще раза в пять минут. Не запускать CLI ради процентов.

## Различия, которые должен сохранить адаптер

| Решение Syntra | Claude | Codex |
| --- | --- | --- |
| Чем адресовать действие | Процесс сессии, локальный ход, request_id управления | Общий процесс цели, threadId, turnId, отдельный RPC ID |
| Что заменяет дельты | Снимок блока, часто раньше stop | Снимок элемента, сводка хода может быть неполной |
| Что означает отказ | Успех control_response с behavior=deny | Решение конкретного RPC, различать отказ, отмену и объём прав |
| Как продолжить | Новый процесс с точным ID | Resume потока на сервере |
| Что переживает ход | Задача может вызвать ещё один цикл ответа | Дочерние потоки и процессы продолжаются независимо |

**Syntra.** На обрыве снять разрешения, отметить потерю наблюдения за работниками, оставить неподтверждённую отправку пользователю. Новое соединение не наследует адреса команд. Автоматических повторов нет. Для Linux и WSL в данном наборе нет отдельных записей.
