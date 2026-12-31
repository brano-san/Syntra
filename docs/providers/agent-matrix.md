# Агенты Syntra на 28 декабря 2026 года

**Ни один новый агент пока не прошёл полный сценарий работы над проектом.** В [реестре Syntra](../../crates/syntra-core/src/event/agents.rs) есть одиннадцать экспериментальных профилей ACP. Код для ZCode и Perplexity Computer отсутствует. Выбор GLM в OpenCode не запускает ZCode.

В проверенных `PATH` Windows и WSL исполняемых файлов кандидатов не было. Отдельно в Windows 11 (10.0.26200) проверены две временные распаковки в изолированных профилях. Вход не выполнялся. [Протокол и результаты стенда](acp-protocol.md) описывают точную границу проверки.

* **OpenCode 1.19.6** создал сессию, показал 12 вариантов без пользовательской настройки и восстановил её с тем же ID в новом процессе. В отдельной конфигурации подтвердил смену трёх модельных маршрутов. Стенд перехватил все три `session/prompt` до отправки в stdin. Модель не отвечала.
* **Qwen Code 0.33.1** под Node 24.19.0 согласовал ACP v1, объявил возможности и вернул `-32000` на `session/new`. Syntra показала необходимость входа. Успешное создание сессии, применение разрешений и продолжение не проверены.
* Остальные девять профилей проверялись по документации, исходному коду и общим синтетическим кадрам. На Windows и WSL требуются отдельные прогоны каждого CLI. Тесты совместимости на Linux и macOS с реальными кандидатами здесь не заявлены.

Действующие интеграции остаются отдельными. [Codex app-server](https://developers.openai.com/codex/app-server) сохраняет собственные идентификаторы потоков, ходов, запросов и лимитов. [Claude Code](https://code.claude.com/docs/en/cli-reference) использует двусторонний поток сообщений и управляющие запросы. Прошлые проверки с Codex 0.177.4 и Claude Code 2.1.347 описаны в [статусе проекта](../STATUS.md). Возможности [профилей](accounts.md), [моделей](model-catalog.md) и [обслуживания CLI](../architecture/provider-maintenance.md) нельзя автоматически переносить на ACP.

Syntra requires Claude Code 2.1.211 or later for [`--forward-subagent-text`](https://code.claude.com/docs/en/cli-reference). If startup reports an unknown option, update Claude Code in the selected environment and reconnect.

Claude Code confirms delivery by UUID, including when a background task started the turn. Until the connection echoes a prompt UUID, Syntra can also accept a completed turn that started after the write, provided no earlier prompt remains unconfirmed. This fallback requires a human origin or an absent origin with no pending background notification. A notification alone makes an unlabelled result ambiguous. Syntra marks the delivery unconfirmed immediately and pauses the queue.

After a write or an unrelated background result, Syntra waits up to two minutes of inactivity for a turn. Hook progress and compaction renew that wait. An active turn has no delivery timeout. During the wait, Stop or Esc in the composer ends the wait locally. Claude may still process the message. Expiration and Stop mark delivery unconfirmed and pause the queue. A late matching UUID on the same connection corrects the original message in place. After a timeout, the queue can continue once that turn completes successfully under the usual checks. A manual stop keeps the queue paused. Syntra never resends the original message.

The `experimental-claude-steer` feature of the `syntra` crate is off by default. The probe targets the lab's reported version 2.1.347. It sends a text-only clarification with a fresh UUID and `priority=next` and waits for a matching `isReplay` frame in the same session. A stop before confirmation leaves delivery uncertain. Review the conversation before resending. The queue stays separate.

Before enabling this in normal builds, verify with an isolated real CLI that the replay marks consumption at a tool boundary, preserves the UUID, never interrupts the original turn and also arrives if the clarification reaches the next turn. Check interruption before replay for late delivery. Drop the prototype if the UUID is missing or steering interrupts the turn.

## Как читать результаты

| Код | Значение |
| --- | --- |
| **П** | Проверено с реальным CLI в указанном выше объёме. |
| **Р** | Реализовано в адаптере Syntra, нужна живая проверка. Для необязательного события это условная поддержка его стандартной формы, без гарантии, что конкретный CLI его отправит. |
| **В** | Возможность есть у поставщика. Отдельной реализации или управления в Syntra пока нет. |
| **Д** | В исследованных документированных интерфейсах нет нужного способа взаимодействия. |
| **Н** | Реализация поставщика явно исключает это в указанном режиме. |
| **?** | Данных недостаточно. Проверка описана ниже для группы и соответствующего CLI. |

Значения через косую черту соответствуют частям заголовка в том же порядке. Например, «Р / В» для плана означает, что Syntra умеет показать присланные шаги, а переключатель планирования в этом профиле отсутствует. «В» относится и к функциям исходного приложения, доступным только вручную. Пустое значение в протоколе не означает нулевой расход или бессрочный лимит.

## Запуск, версии и вход

Версии с пометкой «каталог» взяты из [реестра ACP на ревизии 796e50a](https://github.com/agentclientprotocol/registry/tree/796e50a8586f1e03902c282ff2c1ea6ccba98788) по пути `<id>/agent.json`. Они определяют ориентир для следующего теста. Версии пакета загрузчика, CLI в исходниках и установленной программы могут различаться. W, L и M обозначают заявленную поставщиком поддержку Windows, Linux и macOS для программы. WSL указан при явном упоминании. Поддержка CLI на macOS не означает наличия сборки Syntra для неё.

| Агент и поставка | Команда и версия | Вход в той же среде | Решение |
| --- | --- | --- | --- |
| [Google Antigravity](https://antigravity.google/docs/getting-started/?tab=cli) · W L M | [`agy acp`](https://antigravity.google/docs/ide/extensions/acp/) · каталог `antigravity-acp` 1.6.2 | Вход в интерактивном `agy`, в том числе через Google. Кэш общий с CLI. | ACP. Реестр добавляет `--process-per-session`. Syntra сама запускает отдельный процесс на беседу. |
| [Kimi Code](https://www.kimi.com/code/docs/en/kimi-code-cli/guides/getting-started) · W L M | [`kimi acp`](https://www.kimi.com/code/docs/en/kimi-code-cli/reference/kimi-acp) · каталог `kimi-code` 2.11.1 | `/login` в Kimi, OAuth с кодом устройства. | ACP. Исключить путаницу с устаревшим `kimi` 1.52.0 с тем же именем команды. |
| [Devin CLI](https://docs.devin.ai/work-with-devin/devin-cli) · W L M WSL | [`devin acp`](https://docs.devin.ai/cli/reference/commands) · каталог `devin` 3000.18.13 | `devin auth login`. У CLI переменная `WINDSURF_API_KEY` имеет приоритет над сохранённым входом. | Только локальный ACP. Не подключать Devin Cloud и Local Hands. |
| [Grok Build](https://docs.grok.com/build/overview) · W L M WSL | [`grok agent stdio`](https://docs.grok.com/build/cli/headless-scripting) · каталог `grok-build` 1.0.122 | Локальный вход Grok Build, у CLI есть также путь через `XAI_API_KEY`. | ACP. Сверить подкоманду установленного `grok` и условия тарификации. |
| [Mistral Vibe](https://docs.mistral.ai/vibe/code/cli/) · L M, также W | [`vibe-acp`](https://docs.mistral.ai/vibe/code/use-vibe-in-other-ides) · каталог `mistral-vibe` 3.2.8 | Mistral AI Studio, браузер или код устройства через Vibe. | ACP. Вход и выход могут затронуть и другие клиенты Vibe. |
| [Qwen Code](https://github.com/QwenLM/qwen-code/blob/46f44cd2d48bad7126fa37e0cdba0dc94b872423/README.md) · W L M | [`qwen --acp`](https://qwenlm.github.io/qwen-code-docs/en/developers/architecture/) · каталог `qwen-code` и стенд 0.33.1 | `/auth` в Qwen, подписка или явно настроенный поставщик. | ACP. Проверено распознавание отсутствующего входа. |
| [Xiaomi MiMo Code](https://mimo.xiaomi.com/mimocode/install) · W L M | [`mimo acp`](https://mimo.xiaomi.com/mimocode/cli-options) · версия неизвестна | [`mimo auth login`](https://mimo.xiaomi.com/mimocode/cli-subcommands) у выбранного поставщика. | ACP. Нужны версия и фактический ответ `initialize`. |
| [MiniMax Code](https://github.com/MiniMax-AI/minimax-code/blob/main/README.md) · W L M WSL | `mcode acp` · каталог `minimax-code`, загрузчик 0.9.3 | `mcode login`, с явным выбором региона при необходимости. | ACP установленного клиента. Не запускать автоматическую загрузку через npx. Проверить разрешение `.cmd` на Windows. |
| [DeepSeek Harness](https://github.com/deepseek-ai/deepseek-harness/blob/a27af8b2726eccfcbdbffc1c79b5100248bb81bc/README.md) · Node.js, ОС профиля требуют проверки | [`dsh --profile acp`](https://github.com/deepseek-ai/deepseek-harness/blob/a27af8b2726eccfcbdbffc1c79b5100248bb81bc/packages/bundle/acp-app/README.md) · исходники 0.4.0-rc.1 | [Настройки поставщика DSH](https://github.com/deepseek-ai/deepseek-harness/blob/a27af8b2726eccfcbdbffc1c79b5100248bb81bc/docs/user/guide/providers.md), в `initialize` пустой `authMethods`. | Только экспериментальный профиль автоматизации. Не считать готовым по успешному созданию сессии. |
| [OpenCode](https://opencode.ai/docs/cli/) · W L M | [`opencode acp`](https://opencode.ai/docs/cli/acp/) · стенд 1.19.6, каталог `opencode` 2.6.7 | `opencode auth login` у поставщика, локальная модель может обходиться без входа. | ACP с обязательным выбором маршрута. Результаты 1.x не распространяются на 2.x. |
| [Meta Muse Code](https://dev.meta.ai/docs/muse-code) · W L M | [`muse acp`](https://dev.meta.ai/docs/muse-code/changelog) · каталог `muse-code` 1.5.5 | Вход через браузер из Muse, `/login`, отдельное доверие рабочей папке. | Экспериментальный ACP. При недостаточном покрытии рассмотреть MSP. |
| [Z.ai ZCode](https://github.com/zai-org/ZCode/blob/82a618d43999f50b22115cfba5d602ec2c6b9e8b/README.md) · W L M | `zcode app-server` · исходники 82a618d, протокол V4 | Параметры поставщика синхронизирует хост ZCode. Отдельный вход вне приложения не проверен. | Отложен. GLM проверять отдельно как модель через OpenCode. |
| [Perplexity Computer](https://www.perplexity.ai/help-center/en/articles/2026121102-use-computer-from-your-terminal-with-the-perplexity-cli) · W L M | `perplexity computer exec --json` · версия неизвестна | Учётная запись с доступом к CLI, полный вход через браузер может привязать устройство. | Исключён из выбора агента, нет подтверждённого двустороннего канала. |

Входом управляет CLI. Syntra обрабатывает запрос входа, но не собирает ключи, не создаёт профили новых агентов и не должна заменять подписку платным API. До проверки конкретной сборки важно убедиться, что её окружение и пользовательская конфигурация выбирают ожидаемый способ оплаты. Один успешный обмен `initialize` не подтверждает личность, баланс или сетевую доступность модели.

## Модель, агент и среда исполнения

Для [OpenCode](https://opencode.ai/docs/models/) каталог приходит из процесса **в выбранной среде**. В новом чате выберите проект, Windows или нужный WSL, OpenCode и точную строку модели. Цель определяет, где исполняются команды и лежат файлы. Адрес вычислений задаёт поставщик в настройках OpenCode. Например, `127.0.0.1` из WSL не обязательно соответствует Windows. Надпись в списке отражает ID поставщика, а не проверку сетевого пути. Ссылка на локальный прокси также не гарантирует, что модель работает на этой машине.

| Выбор в Syntra | Что проверить в [настройках поставщика](https://opencode.ai/docs/providers/) | Выбор маршрута / вызов инструмента |
| --- | --- | --- |
| OpenCode · Ollama · модель | По умолчанию `127.0.0.1:11434`, обнаружение через `/api/tags` и `/api/show`. Нужна установленная модель [с поддержкой инструментов](https://docs.ollama.com/capabilities/tool-calling), например Qwen3. | П / ? |
| OpenCode · LM Studio · модель | По умолчанию `127.0.0.1:1234/v1`, обнаружение через `/api/v1/models`. Нужна загруженная модель с подходящим [форматом вызова](https://lmstudio.ai/docs/developer/openai-compat/tools). | П / ? |
| OpenCode · vLLM · модель | По умолчанию `127.0.0.1:8000/v1`. После проверки `/health` используются `/v1/models`. В автоматически обнаруженных моделях OpenCode по умолчанию отключает инструменты. Проверить явную поддержку в каталоге и [разбор вызовов на сервере](https://docs.vllm.ai/en/v0.28.0/features/tool_calling/) для этой модели. | П / ? |
| OpenCode · zai · glm-5.3 | [Z.AI API](https://models.opencode.ai/providers/zai/) и [Z.AI Coding Plan](https://models.opencode.ai/providers/zai-coding-plan/) — разные облачные маршруты. Для второго ожидается ID `zai-coding-plan/glm-5.3`. Проверить фактический каталог своей подписки. | Р / ? |

«П» в этой таблице относится только к `session/set_config_option` с синтетическими именами из временной `OPENCODE_CONFIG_CONTENT`. В Windows найден исполняемый файл Ollama, слушателей на портах 11434, 1234 и 8000 не было. Службы не запускались, модели не скачивались. Работа GLM подтверждена только на уровне заявленной совместимости каталога. Живого запроса к Z.AI не было.

Для каждого локального маршрута нужен изолированный профиль без облачных поставщиков и с запрещённым внешним трафиком, включая сторонние вспомогательные модели. В тестовой папке попросить модель прочитать файл с уникальной меткой при помощи инструмента, вывести её командой и предложить правку. Сопоставить вызов, результат и фактическую правку с запросом выбранному серверу. После остановки тестового сервера должна появиться ошибка без переключения маршрута. ACP позволяет проверить идентификатор модели, но не удостоверяет адрес за ним. Встроенное обнаружение 2.x не следует предполагать в версии 1.19.6.

## Матрица возможностей

### Настройка

«Вход» означает повторное использование входа CLI и распознавание необходимости авторизации. «Профили» означает переключение учётной записи в Syntra. «Усилие» соответствует выбору глубины рассуждения, «быстро» — отдельному ускоренному режиму. Для ACP поддерживается только объявленный выбор `thought_level` и логическая настройка `speed`. Обновление означает обслуживание программы из настроек Syntra.

| Агент | Вход / профили | Каталог / выбор | Усилие / быстро | Local / WSL | Обновление |
| --- | --- | --- | --- | --- | --- |
| Antigravity | Р / ? | Р / Р | Р / ? | Р / Р | В |
| Kimi | Р / В | Р / Р | Р / ? | Р / Р | В |
| Devin | Р / ? | В / ? | ? / В | Р / Р | В |
| Grok Build | Р / ? | ? / ? | ? / ? | Р / Р | В |
| Vibe | Р / В | Р / Р | ? / ? | Р / Р | В |
| Qwen | П / В | Р / Р | ? / ? | П / Р | В |
| MiMo | Р / В | В / ? | ? / ? | Р / Р | В |
| MiniMax | Р / В | Р / Р | В / ? | Р / Р | ? |
| DeepSeek | ? / ? | Р / Р | Р / ? | Р / Р | ? |
| OpenCode | Р / В | П / П | Р / ? | П / Р | В |
| Muse | Р / ? | ? / ? | ? / ? | Р / Р | ? |
| ZCode | ? / ? | В / В | ? / ? | В / ? | ? |
| Computer | В / ? | ? / ? | ? / ? | В / ? | В |

У [Antigravity](https://antigravity.google/docs/cli/reference/) есть `agy update`, у Kimi — `kimi upgrade`, [Qwen](https://qwenlm.github.io/qwen-code-docs/en/users/support/troubleshooting/) документирует обновление через пакетный менеджер. [OpenCode 1.x](https://opencode.ai/changelog/v1.19.3) сохраняет свою ветку при обычном обновлении. [Обслуживание в Syntra](../../crates/syntra-host/src/requests/maintenance.rs) не выбирает установщик для ACP.

### Ход и инструменты

«Рассуждения» означает только предназначенный для клиента текст. «Вопрос» относится к форме, «решение» к разовому разрешению и отказу. «Фон» требует отслеживания после завершения основного хода. «Правка» означает событие с данными о файле, «diff» — сравнение до и после. Событие общего инструмента без данных о файле не доказывает правку.

| Агент | Ответ / рассуждения | Шаги / режим плана | Вопрос / решение | Ход инструмента | Команда / вывод | Правка / diff | Отмена / итог | Субагент / фон |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Antigravity | Р / Р | Р / В | Р / Р | Р | Р / Р | Р / Р | Р / Р | ? / ? |
| Kimi | Р / Р | Р / В | В / Р | Р | Р / Р | Р / Р | Р / Р | ? / В |
| Devin | Р / Р | Р / В | Р / Р | Р | Р / Р | Р / Р | Р / Р | ? / ? |
| Grok Build | Р / Р | Р / ? | Р / Р | Р | Р / Р | Р / Р | Р / Р | ? / ? |
| Vibe | Р / Р | Р / ? | Р / Р | Р | Р / Р | Р / Р | Р / Р | В / ? |
| Qwen | Р / Р | Р / В | Р / Р | Р | Р / Р | Р / Р | Р / Р | В / В |
| MiMo | Р / Р | Р / ? | Р / Р | Р | Р / Р | Р / Р | Р / Р | ? / ? |
| MiniMax | Р / Р | Р / В | Р / Р | Р | Р / Р | Р / Р | Р / Р | В / ? |
| DeepSeek | Р / Р | Н / Н | Н / Р | Р | Д / Р | Д / Д | Р / Р | В / В |
| OpenCode | Р / Р | Р / В | Р / Р | Р | Р / Р | Р / Р | Р / Р | Р / ? |
| Muse | Р / Р | Р / В | Р / Р | Р | Р / Р | Р / Р | Р / Р | В / В |
| ZCode | В / ? | ? / В | В / В | В | ? / ? | В / ? | В / В | В / В |
| Computer | ? / ? | ? / ? | Д / Д | ? | В / ? | В / ? | Д / В | ? / ? |

### История, расход и расширения

«Команды» в этой таблице — [подтверждаемые команды ACP](acp-protocol.md#команды-текущего-сеанса), если агент их объявил. Поддержка ограничена перечисленными в описании адаптера именами. «История» — список сессий самого агента. Локальная лента Syntra сохраняется отдельно. «Импорт» означает получение старой переписки из CLI. «Файл / изображение» относится к отправке. «Сжатие» — видимая граница сжатия. «Навыки», «плагины» и «MCP» означают управление из Syntra, а не способность агента загрузить уже настроенные инструменты.

| Агент | История / импорт / продолжение | Файл / изображение | Контекст / сжатие | Токены / цена | Квота / сброс | Команды / навыки | Плагины / MCP |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Antigravity | В / В / Р | В / В | Р / ? | Р / ? | В / ? | Р / ? | В / В |
| Kimi | В / В / Р | В / В | Р / ? | Р / ? | ? / ? | Р / ? | ? / В |
| Devin | В / ? / Р | ? / ? | Р / В | Р / ? | ? / ? | Р / В | В / В |
| Grok Build | В / ? / Р | ? / ? | Р / ? | Р / ? | ? / ? | Р / ? | ? / ? |
| Vibe | В / В / Р | В / В | Р / ? | Р / В | В / В | Р / В | ? / В |
| Qwen | В / В / Р | В / В | Р / ? | Р / ? | В / ? | Р / В | ? / В |
| MiMo | В / ? / Р | В / ? | Р / ? | Р / ? | ? / ? | Р / ? | ? / В |
| MiniMax | В / В / Р | В / В | Р / В | Р / ? | ? / ? | Р / В | ? / В |
| DeepSeek | В / Н / Р | В / В | Р / Д | ? / Д | Д / Д | Н / ? | В / В |
| OpenCode | В / В / П | Р / Р | Р / Р | Р / В | ? / ? | Р / В | ? / В |
| Muse | В / В / Р | ? / ? | Р / В | Р / ? | ? / ? | Р / В | В / В |
| ZCode | В / В / В | В / ? | ? / В | ? / ? | ? / ? | В / В | В / В |
| Computer | В / В / ? | ? / ? | ? / ? | ? / ? | ? / ? | В / ? | ? / ? |

## Выбор транспорта и отличия от исходных приложений

Один [адаптер ACP](../../crates/syntra-providers/src/acp/mod.rs) на соединение согласует версию, открывает или продолжает сессию и отвечает за окончание хода. [Настройки](../../crates/syntra-providers/src/acp/config.rs) применяются до запроса. При неизменных параметрах можно продолжить диалог без запуска процесса на каждое сообщение. [Поток событий](../../crates/syntra-providers/src/acp/stream.rs), [инструменты](../../crates/syntra-providers/src/acp/tools.rs) и [обратные запросы](../../crates/syntra-providers/src/acp/requests.rs) используют те же типы, что другие чаты Syntra. Адаптер не запускает параллельно SDK и не повторяет запрос после сбоя.

Ниже приведено сравнение доступных контрактов. Численного сравнения задержек с SDK и исходными приложениями нет. Для сопоставления нужны одинаковые CLI, модель, профиль и проект, отдельные замеры до готовности, первого фрагмента, первого запроса разрешения и закрытия хода. Техническое преимущество stdio здесь в отсутствии отдельного HTTP-сервиса со стороны Syntra и дополнительного языка исполнения для SDK. Сам CLI может обращаться к собственному серверу.

### Особенности профилей и следующая проверка

**Antigravity.** [ACP Google](https://antigravity.google/docs/ide/extensions/acp/) описывает потоковые правки, формы, отмену, выбор модели, глубины рассуждения, режима, а также `/usage`. [Пакетный запуск](https://antigravity.google/docs/cli/headless/) с `--output-format stream-json` передаёт расход и инструменты. [Python SDK](https://antigravity.google/docs/sdk/overview/) предназначен для построения агентов. Для локальной беседы достаточно ACP. Проверить, что `auto` и `accept-edits` не принимаются за режим с запросом доступа, а отклонённое изменение не появляется среди применённых. Отдельно сверить идентификаторы квот в `/usage`. Каталог команды ещё не даёт структурированного счётчика.

**Kimi.** [Таблица методов ACP](https://www.kimi.com/code/docs/en/kimi-code-cli/reference/kimi-acp) различает `load` с историей и `resume` без неё. Один `session/request_permission` может означать как разрешение, так и вопрос. Syntra принимает только известные разовые решения. Проверить нестандартный вопрос и отсутствие ложной кнопки согласия. Критичный пробел — автономные ходы после завершения `session/prompt`. Их нельзя приписывать следующему сообщению пользователя. [`kimi -p` с потоковым JSON](https://www.kimi.com/code/docs/en/kimi-code-cli/reference/kimi-command) не заменяет этот двусторонний канал. Не переносить внутренний формат истории прежнего [kimi-cli](https://www.kimi.com/code/docs/en/kimi-code-cli/guides/migration) в клиент.

**Devin.** [Справочник](https://docs.devin.ai/cli/reference/commands) различает локальные ACP, `-p`, списки моделей и сессий в JSON и отдельные облачные команды. В ACP доступны команды `/plan`, `/fast`, `/compact`, `/session-stats`, `/mcp`. Следует сравнить `devin models list --format json` с фактическим каталогом ACP, подтвердить привязку точной модели и возобновление локального ID. Частичное сопоставление имени флагом `--model` недостаточно. Вызов облачного API создал бы другой контекст исполнения. Проверить, что команды входа с аргументами не записывают секреты в историю.

**Grok Build.** [Руководство по ACP](https://docs.grok.com/build/cli/headless-scripting) разделяет фрагменты в `session/update` и метаданные ответа на `session/prompt`. Пакетный `-p` поддерживает `streaming-json`. [Agent SDK](https://docs.grok.com/build/agents-window/agent-sdk) описывает отдельные программируемые процессы. Для локального запуска выбран документированный `grok agent stdio`. [Инструкция для JetBrains](https://docs.grok.com/build/agents-window/integrations/jetbrains) упоминает Cursor. Не делать из названия в редакторе вывод о взаимозаменяемости бинарников. Сверить ID сервера, частичный вывод команды, запрос на запись, повторное открытие и поведение автоматического обновления в установленной версии.

**Vibe.** В [исходниках ACP](https://github.com/mistralai/mistral-vibe/blob/41cad90b80efbb33d2f6f6d23acca4cdef74d737/vibe/acp/agent.py) версии 3.2.9 есть загрузка и продолжение, формы, каталог, изображения и время сброса при ошибке исчерпания лимита. Это не постоянная оценка остатка. [Собственный app-server](https://github.com/mistralai/mistral-vibe/blob/41cad90b80efbb33d2f6f6d23acca4cdef74d737/docs/reference/app-server-protocol.md) умеет разделять сеансы между клиентами, требует отдельного согласования версий и доверия папке. В [пакетном режиме](https://docs.mistral.ai/vibe/code/cli/work-with-cli) есть `--output streaming` и экспорт стоимости, запросы с обязательным подтверждением отклоняются. На реальном ACP проверить начальный режим правок, отказ, обязательные и необязательные поля формы и сброс лимита.

**Qwen.** [Сервер](https://github.com/QwenLM/qwen-code/blob/46f44cd2d48bad7126fa37e0cdba0dc94b872423/packages/harness/cli/src/acp/acpServer.ts) поддерживает обратный запрос разрешений, а [добавление квоты](https://github.com/QwenLM/qwen-code/blob/46f44cd2d48bad7126fa37e0cdba0dc94b872423/packages/harness/cli/src/acp/acpSessionQuota.ts) зависит от источника данных. Для `_meta.quota` в Syntra пока нет отдельного преобразования. [Потоковый ввод JSON](https://qwenlm.github.io/qwen-code-docs/en/users/features/headless/) помечен как развивающийся интерфейс SDK. [HTTP daemon](https://qwenlm.github.io/qwen-code-docs/en/developers/architecture/) добавляет собственные права доступа и жизненный цикл. После входа проверить ответ на `session/new`, выбор модели, переход в план, управление целью, дочерние потоки и область действия квоты в ответе и ошибке.

**MiMo.** [Справочник CLI](https://mimo.xiaomi.com/mimocode/cli-options) перечисляет `mimo acp`, `mimo models`, `mimo session list`, `mimo run --format json`, `mimo serve` и `mimo upgrade`. Открытого описания совместимости всех методов сервера с SDK OpenCode в этом справочнике нет. Проверить фактические `agentCapabilities`, модель и режим, получить запрос на запись и сравнить идентификатор после перезапуска. До этого не переносить расширения OpenCode на MiMo.

**MiniMax.** [Реализация ACP](https://github.com/MiniMax-AI/minimax-code/tree/83d6ef829e74471eef2ab0adfac9fad361c71967/packages/tui/src/acp) в пакете 0.8.5 разделяет `interactions.ts` с разрешениями и опросниками, `updates.ts` с текстом и рассуждениями и `agent.ts` с командами и входом. [Документация CLI и SDK](https://github.com/MiniMax-AI/minimax-code/blob/main/README.md) описывает также `mcode exec`, проверку изменений и SDK для TypeScript и Python. [TypeScript SDK](https://github.com/MiniMax-AI/minimax-code/blob/main/packages/code-sdk/README.md) для каждого `runStreamed()` запускает отдельный `mcode exec` и закрывает stdin после отправки запроса. Для ответов на разрешения выбран ACP. Проверить возврат модели с вариантом `provider/model#variant`, выбор окна контекста и опросник, сравнить с `mcode/session/btw` для побочного вопроса. Побочный запрос не должен создавать второй оплачиваемый ход автоматически.

**DeepSeek Harness.** В [контракте профиля](https://github.com/deepseek-ai/deepseek-harness/blob/a27af8b2726eccfcbdbffc1c79b5100248bb81bc/packages/acp/acp/README.md) клиент считается доверенным контроллером. В частности, указанные клиентом MCP-команды и адреса уже считаются разрешёнными. Syntra не передаёт новые серверы. [Обработчик](https://github.com/deepseek-ai/deepseek-harness/blob/a27af8b2726eccfcbdbffc1c79b5100248bb81bc/packages/acp/acp/src/index.ts) при наличии связанного вызова всё же отправляет `session/request_permission` с `toolCallId` и двумя разовыми вариантами. Он сообщает версию адаптера 0.0.1 независимо от версии пакета. В Syntra для запроса только по ID нужна активная операция с доступными аргументами. Без неё запрос отменяется. Проверить с реальным профилем, что при отказе файл остаётся неизменным.

[События DSH](https://github.com/deepseek-ai/deepseek-harness/blob/a27af8b2726eccfcbdbffc1c79b5100248bb81bc/packages/acp/acp/src/updates.ts) приходят законченными блоками. Тип инструмента `other` и его входные параметры позволяют показать операцию, но не дают надёжной типизации команды или diff. Режимы, формы, план и повтор истории через `load` исключены в этом профиле. Доступно `resume`. После отмены корневого задания дочерние сообщения ещё могут начать работу. До подтверждения их поведения и политики [безопасности DSH](https://github.com/deepseek-ai/deepseek-harness/blob/a27af8b2726eccfcbdbffc1c79b5100248bb81bc/SAFETY.md) профиль остаётся экспериментальным.

**OpenCode.** [ACP](https://opencode.ai/docs/cli/acp/) даёт сведения о дочерних сессиях, повторных попытках, сжатии, выборе модели и разрешениях. Сумма `usage_update.cost` охватывает сессию и её дочерние сессии, а токены в результате хода исключают дочерние. Нельзя записывать сумму как цену сообщения. Сравнить эти области с [HTTP API](https://opencode.ai/docs/build/api) и [встраиваемым SDK](https://opencode.ai/docs/build/sdk/) на одной тестовой конфигурации, не отправляя один запрос дважды. У [CLI](https://opencode.ai/docs/cli/) есть общий сервер. На 2.x отдельно подтвердить владельца инструментов, изоляцию двух каталогов и завершение клиента без остановки чужого процесса.

**Muse.** Помимо экспериментального ACP, есть [версионированный Muse Session Protocol](https://dev.meta.ai/docs/muse-code) через `muse serve` и [TypeScript SDK](https://dev.meta.ai/resources/blog/muse-code-new-plans-and-features). MSP поддерживает поток, управление разрешениями и загрузку сессии. Следующим шагом сравнить `muse schema` и поведение ACP при отказе и восстановлении. Если ACP теряет запросы, рассматривать MSP как единственного владельца сессии. [`muse exec --json`](https://dev.meta.ai/docs/muse-code/extending) передаёт JSONL и продолжает работу по `--session-id`, но не ждёт интерактивного согласия. Отключение подтверждений или песочницы не подходит.

### Почему два продукта исключены

**ZCode.** [Парсер](https://github.com/zai-org/ZCode/blob/82a618d43999f50b22115cfba5d602ec2c6b9e8b/apps/zcode-cli/packages/cli/src/arguments.ts) принимает `app-server` и `agent-server`. [Входная точка](https://github.com/zai-org/ZCode/blob/82a618d43999f50b22115cfba5d602ec2c6b9e8b/apps/zcode-cli/packages/bootstrap/src/zcode-protocol-entrypoint.ts) создаёт NDJSON-соединение. Запуск без Electron предусмотрен. [Протокол V4](https://github.com/zai-org/ZCode/blob/82a618d43999f50b22115cfba5d602ec2c6b9e8b/docs/zcode-protocol.md) ориентирован на один процесс в рабочей области. Для каждого потока данных нужно независимо восстановить снимок, последовательность и эпоху. Принятая [команда](https://github.com/zai-org/ZCode/blob/82a618d43999f50b22115cfba5d602ec2c6b9e8b/packages/shared/src/zcode-protocol-v4/command.ts) `resolveInteraction` или `stop` ещё не подтверждает итог операции. За реестр поставщиков отвечает отдельный хост. Не подтверждены контракт совместимости со сторонним хостом и работа с существующим входом без передачи секретов. [Пакетный режим](https://github.com/zai-org/ZCode/blob/82a618d43999f50b22115cfba5d602ec2c6b9e8b/apps/zcode-cli/docs/usage/02-cli-reference.md) по умолчанию использует `yolo` для `--prompt`, в том числе при потоковом формате. Нужен изолированный тест двух версий с созданием, отказом, остановкой и повторной подпиской без запуска фирменного хоста.

**Perplexity Computer.** [Основная справка](https://www.perplexity.ai/help-center/en/articles/2026121102-use-computer-from-your-terminal-with-the-perplexity-cli) подтверждает общие с веб-приложением сессии, импорт из Claude Code и Codex и выбор устройства командой `/devices`. [Руководство для организаций](https://www.perplexity.ai/help-center/en/articles/2026121107-perplexity-cli-for-enterprise) описывает машинные события `--json` и код выхода 5 при необходимости ввода или подтверждения. Состав событий инструмента, ответ на конкретный запрос, адресная отмена удалённой работы, продолжение по ID и фиксация устройства при пакетном запуске не подтверждены. Остановка процесса CLI не доказывает остановку Computer. Для пересмотра решения нужны версия, справка `computer exec --help` и публичный двусторонний контракт с этими гарантиями. Поисковый CLI `pplx` не управляет Computer.

## Проверки до включения по умолчанию

[Тесты адаптера](../../crates/syntra-providers/src/acp/tests.rs) воспроизводят два хода с редьюсером для реестра, разрыв потока, повторы RPC, отмену и устаревшие ответы, разрешение по ID, формы, смену модели, обновление вывода, diff, расход и привязку вложения. Они проверяют реакцию Syntra на заданную последовательность кадров. Вопрос, выдаёт ли такую последовательность настоящий агент, остаётся открытым.

Для каждого профиля нужно зафиксировать следующие результаты отдельно по версии и среде. Этот порядок относится и ко всем «?» в матрице.

1. **Запуск и настройки.** Сопоставить версию установленного CLI и `agentInfo`, проверить отсутствие установки, несовместимую версию, отсутствие входа и отключённую сеть по отдельности. В двух тестовых профилях сравнить текущего владельца, каталог, `configOptions`, доступность усилия, быстрого режима, проверки версии и обновлений без установки.
2. **Ход.** В двух параллельных проектах провести по два сообщения с разными контрольными файлами. Получить команду с промежуточным выводом, подтвердить одну правку, отклонить другую и сверить состояние диска. Проверить форму, план, отмену во время работы и во время подтверждения. Задержать старый ответ до начала нового хода. Оценить поведение при дубликате события, некорректной строке и аварийном завершении дочернего процесса. Убедиться, что окна консоли не появляются, повтора отправки нет и соседняя сессия продолжает работу.
3. **История.** Сопоставить список CLI и ID в Syntra, перезапустить оба процесса. Проверить `resume` и отдельно `load` с воспроизведением истории, отсутствие дублирования и корректный отказ при смене ID. Без поддержки продолжения должна оставаться доступна только сохранённая переписка. Проверить вложения на той же цели, завершение дочерней задачи после родительского хода и повторное подключение.
4. **Учёт и расширения.** Получить снимки до и после сжатия, сверить токены, цену, область действия квоты и время сброса с исходным клиентом. Сопоставить `available_commands_update` со списками навыков, плагинов и MCP в доверенном пустом проекте. Проверить, какие команды доступны без хода модели. До такого подтверждения не выводить неподтверждённые числа и не инициировать платную проверку.

## Следующие кандидаты после запрошенных

Порядок отражает ожидаемую пользу для Syntra при текущей архитектуре. Стоимость означает объём поддержки адаптера. Это инженерная оценка без данных о числе пользователей.

| Приоритет | Кандидат | Польза | Стоимость | Зрелость и ближайшая проверка |
| --- | --- | --- | --- | --- |
| 1 | [GitHub Copilot CLI](https://docs.github.com/en/copilot/reference/copilot-cli-reference/acp-server) | Высокая, отдельная экосистема GitHub | Низкая или средняя | `copilot --acp --stdio`, публичная предварительная версия. Сверить отказ, выбор подписки и продолжение без переключения на сторонний ключ. |
| 2 | [Kiro CLI](https://kiro.dev/docs/cli/acp/) | Высокая для работы со спецификациями | Средняя | `kiro-cli acp`, стандартное ядро и [расширения Kiro](https://kiro.dev/docs/acp/). Сравнить режимы V2 и V3, запросы разрешений и сохранение контекста. |
| 3 | [Cursor Agent](https://github.com/agentclientprotocol/registry/blob/796e50a8586f1e03902c282ff2c1ea6ccba98788/cursor/agent.json) | Средняя до подтверждения самостоятельного продукта | Средняя | В реестре есть отдельный Cursor 2026.12.23 с аргументом `acp`. [Справка Cursor](https://cursor.com/docs/cli/acp) ведёт к Grok Build. Проверить идентичность CLI, тариф и фактическую поддержку обеих команд до добавления второго пункта. |
| 4 | [Pi](https://github.com/earendil-works/pi/blob/main/packages/coding-agent/docs/rpc.md) | Средняя, программируемый локальный агент | Высокая | Собственный долгоживущий `pi --mode rpc` с JSON по stdio. Нужен отдельный автомат. Проверить, можно ли гарантировать отказ до выполнения обычного инструмента без установки расширений в пользовательский профиль. |
