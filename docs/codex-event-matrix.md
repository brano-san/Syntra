# Матрица событий Codex 0.177.4 в Syntra

> Исторический срез до удаления терминала. Упоминания Dot и тестов его моста относятся к версии 0.2.0. В текущей рабочей версии этот канал отсутствует.

Приложение к [аудиту возможностей](codex-capability-audit.md). Дата, методика подсчёта и сравнение с main указаны в аудите. Все строки ниже относятся к локальному экспорту `generate-ts --experimental` установленного app-server 0.177.4. Ссылки на исходники OpenAI закреплены за тегом той же версии. Примеры — искусственные фрагменты JSON. Если не сказано иначе, опущены поля адресации `threadId="t"`, `turnId="u"`, `itemId="i"`, идентификаторы, время и прочие обязательные поля. Их нельзя использовать для воспроизведения команд.

**Статусы.** «Полно» означает, что покрыто описанное действие. «Часть» указывает на конкретную потерю. «Потеря» означает, что информация пропадает до UI. «Отключено» означает явную отписку. «Внутр.» означает служебные данные, которые не следует публиковать. «Интеграция» требует отдельной функции или подписки, без неё интерфейса и действий сейчас нет. «Отказ» означает ошибку RPC. Если вместо текущего действия дано предложение, оно находится в столбце «Представление и действие». Его реализация не подразумевается.

**Покрытие.** Буквы указывают, где найден сценарий для события, а не утверждают, что тесты прошли в данном окружении. Частичное покрытие не проверяет все поля и состояния.

- **А** — [тесты адаптера](../crates/syntra-providers/src/codex/tests.rs), **З** — [обезличенный обмен](../crates/syntra-providers/fixtures/codex/run1.jsonl) и `recorded_stream_whole_fragmented_and_repeated`.
- **П** — [побочный вопрос](../crates/syntra/src/runtime/tests/side.rs), **Д** — [канал Dot](https://github.com/brano-san/syntra/blob/05691583c7a0e080e3f08f4230b4d6f66cf9b411b0c0eeb88666dd22a236732d/crates/syntra-providers/src/codex/dot/tests.rs), **И** — [импорт](../crates/syntra-providers/src/history/tests.rs).
- **М** — событие посылает [имитатор](../tools/syntra-lab/src/fake/codex.rs), без утверждения про проверку отображения. **О** — только общая проверка отказа `review_unknown_rpc_with_unexpected_params_and_unknown_thread`. Прочерк — специальный тест не найден. Реальная доставка всех событий **не проверена**.

## Уведомления сервера

[ServerNotification.ts](https://github.com/openai/codex/blob/50c90d2e9294930c2a5ee77eb106498f1e2a096e/codex-rs/app-server-protocol/schema/typescript/ServerNotification.ts) определяет 90 имён. Канал — строка `{"method":"skills/changed","params":{}}` без `id`. В примерах указаны только `params`. Поле `emittedAtMs` конверта Syntra не учитывает. В [rpc.rs](../crates/syntra-providers/src/codex/rpc.rs) выделены быстрый путь дельт, аккаунт, подсказки, навыки и отписки. Остальные события проходят через [threads.rs](../crates/syntra-providers/src/codex/threads.rs). Dot использует [отдельное соединение](https://github.com/brano-san/syntra/blob/05691583c7a0e080e3f08f4230b4d6f66cf9b411b0c0eeb88666dd22a236732d/crates/syntra-providers/src/codex/dot.rs).

### Поток, каталог, окружение

| Метод | Пример | Что происходит и что теряется | Представление и действие | Тест |
| --- | --- | --- | --- | --- |
| `thread/started` | `{"thread":{"id":"c","parentThreadId":"t"}}` | Часть. Добавляется дочерний агент. Основной чат связывается по ответу на открытие, отдельные чужие потоки не открываются | Открыть ленту работника из списка | А |
| `thread/status/changed` | `{"status":{"type":"active","activeFlags":[]}}` | Часть. Активность, простой и системная ошибка, без отдельных флагов ожидания | Статус чата и агента. Отвечать только на реальный RPC | А, З |
| `thread/readState/changed` | `{"readState":{"revision":"r","firstUnread":null}}` | Интеграция. Внешняя отметка чтения не меняет локальную | Сверять ревизию перед перемещением метки непрочитанного | — |
| `thread/archived` | `{"threadId":"t"}` | Потеря. Перемещение в архив снаружи не видно | Предлагать сверку с архивом, сохранять локальную историю | — |
| `thread/deleted` | `{"threadId":"t"}` | Потеря. Исчезновение внешней беседы не видно | Показать недоступность оригинала, не удалять копию | — |
| `thread/unarchived` | `{"threadId":"t"}` | Потеря. Возврат из архива не отражён | Обновлять статус внешней копии | — |
| `thread/closed` | `{"threadId":"t"}` | Полно. Закрытие основного потока отключает его, для дочернего отдельная ветка | Переподключаться вручную, без отправки старого сообщения | — |
| `thread/reverted` | `{"threadId":"t"}` | Потеря. Внешний откат не сверяется с локальной лентой | Показать расхождение и предложить перечитать историю | — |
| `skills/changed` | `{}` | Полно. Запускается обновление каталога открытых сессий с объединением запросов | Выбрать актуальный навык для своего каталога | А |
| `thread/name/updated` | `{"threadName":"Тест"}` | Название применяется к текущему временному заголовку своего соединения | Ручные и восстановленные имена защищены | feedback_06_22 |
| `thread/section/changed` | `{"sectionId":"s"}` | Интеграция. Раздел провайдера не связан с панелями | Метка внешнего раздела без перестановки вкладок | — |
| `thread/attachment/updated` | `{"attachmentId":"a","operation":"created"}` | Интеграция. Постоянные вложения потока не обновляются | Перечитать список вложений, открывать по выбору | — |
| `thread/goal/updated` | `{"goal":{"status":"active","objective":"Сборка"}}` | Потеря. `/goal` даёт снимок, фоновые изменения и бюджет не видны | Обновлять цель, паузу и бюджет в текущем чате | — |
| `thread/prediction/updated` | `{"sourceTurnId":"u","result":{"type":"completed","text":"Дальше"}}` | Интеграция. Собственные подсказки используют `thread/sample` | Сверять ход, вставлять подсказку только по Tab | — |
| `thread/goal/cleared` | `{"threadId":"t"}` | Потеря. Удаление внешней цели не обновляет выданный снимок | Снимать отметку цели после проверки потока | — |
| `thread/queue/changed` | `{"threadId":"t"}` | Интеграция. У Syntra собственная очередь | Различать две очереди, не дублировать отправку | — |
| `project/changed` | `{"projectId":"p","changeType":"updated"}` | Интеграция. Каталог проектов Codex не синхронизирован | Сверять привязку вручную | — |
| `thread/project/updated` | `{"projectId":"p"}` | Интеграция. Внешняя привязка чата не меняет проект Syntra | Показывать расхождение, не подменять cwd | — |
| `thread/environment/connected` | `{"environmentId":"e"}` | Интеграция. Прикрепление среды Codex не отображается | Отдельный индикатор среды без смены Local или WSL | — |
| `thread/environment/disconnected` | `{"environmentId":"e"}` | Интеграция. Потеря прикреплённой среды не отражается | Предупреждать, не перепривязывать команду | — |
| `thread/settings/updated` | `{"threadSettings":{"model":"m","effort":"low"}}` | Часть. Сверка модели, усилия и режима доступа. Не весь профиль, в частности список плагинов | Показывать подтверждённые настройки. При неподдерживаемой изоляции переподключиться | А |
| `thread/tokenUsage/updated` | `{"tokenUsage":{"last":{"totalTokens":15},"modelContextWindow":1000}}` | Часть. Контекст и счётчики активного хода, без выдуманного окна и тарифа | Смотреть статистику хода. Не выводить фактическую модель из неполных чисел | А, З |
| `thread/sample/textDelta` | `{"requestId":"s","delta":"Да"}` | Полно. Ответ привязан к запросу, отдельно от главной ленты | Просмотреть ответ `/btw` или отменить | П |

### Ход, инструменты и проверки

| Метод | Пример | Что происходит и что теряется | Представление и действие | Тест |
| --- | --- | --- | --- | --- |
| `turn/started` | `{"turn":{"id":"u","status":"inProgress"}}` | Полно. Привязка хода, защита от устаревших идентификаторов | Статус выполнения, остановка или уточнение указанного хода | А, З |
| `hook/started` | `{"run":{"status":"running"}}` | Потеря. `/hooks` показывает перечень, без запуска | Строка работающего хука без содержимого команды | — |
| `turn/completed` | `{"turn":{"id":"u","status":"completed","items":[]}}` | Часть. Итог и очистка ожиданий. Массив элементов из ответа не перечитывается как новая лента | Различать успех, отказ, прерывание. При пропуске ответа не повторять ход | А |
| `hook/completed` | `{"run":{"status":"blocked"}}` | Потеря. Причина остановки хука может остаться незаметной | Обновлять строку запуска, выделять отказ | — |
| `turn/diff/updated` | `{"diff":"@@ -1 +1 @@"}` | Отключено. Общий снимок diff хода не используется. Есть отдельные `fileChange` и Git | Открывать diff с обозначением источника, не суммировать два снимка | М |
| `turn/plan/updated` | `{"plan":[{"step":"Тест","status":"inProgress"}]}` | Часть. Шаги и статусы видны, `explanation` пропускается | Показать пояснение над планом при наличии | А |
| `item/started` | `{"item":{"id":"i","type":"agentMessage","text":""}}` | Часть. Старт операции или подготовка элемента, без `startedAtMs` | Раскрыть операцию. Конкретные виды перечислены ниже | А, З |
| `item/autoApprovalReview/started` | `{"reviewId":"r","targetItemId":"i"}` | Потеря. Нет статуса автоматической проверки | Статус проверки на действии без кнопки одобрения | — |
| `item/autoApprovalReview/completed` | `{"reviewId":"r","review":{"status":"denied"}}` | Потеря. Не привязывается результат и его источник | Обновить действие с причиной отказа без повтора | — |
| `autoApprovalReview/strictReviewRequired` | `{"startedAtMs":10}` | Потеря. Переход к строгой проверке не виден | Предупреждение без обхода ограничений | — |
| `item/completed` | `{"item":{"id":"i","type":"agentMessage","text":"Да"}}` | Часть. Итоговый снимок заменяет текст, поздние повторы отсеиваются. Без `contentTokenCount` и `completedAtMs` | Закрыть элемент, не завершать весь ход | А, З |
| `item/agentMessage/delta` | `{"delta":"Да"}` | Полно. Дописывает фрагмент, до снимка нельзя различить повтор без уникального ID | Читать поток, дождаться полной директивы | А, З |
| `item/plan/delta` | `{"delta":"Шаг"}` | Отключено. Пропущен промежуточный текст плана, итоговый `plan` виден | При необходимости показывать черновик отдельно от списка шагов | — |
| `command/exec/outputDelta` | `{"processId":"p","stream":"stdout","deltaBase64":"YQ=="}` | Интеграция. Отдельный процесс `command/exec` не запрашивается | Привязывать вывод к своему процессу, не смешивать с командой модели | — |
| `process/outputDelta` | `{"processHandle":"p","stream":"stdout","deltaBase64":"YQ=="}` | Часть. Только Dot, контроль идентификатора и лимита, потоки объединяются | Читать терминальный вывод Dot | Д |
| `thread/search/partial` | `{"requestId":1,"data":[]}` | Интеграция. Поиск Syntra идёт по собственной базе | Отдельная область поиска Codex и отмена по ID | — |
| `process/exited` | `{"processHandle":"p","exitCode":0}` | Часть. Только Dot, код выхода и превышение лимита, без отдельного индикатора `outputDrainTimedOut` | Остановить отображение и сообщить о неполном выводе | Д |
| `item/commandExecution/outputDelta` | `{"delta":"ok"}` | Полно. Накапливает вывод, учитывает ранние дельты и подтверждённый фон | Раскрыть вывод команды | А, З |
| `item/commandExecution/terminalInteraction` | `{"processId":"p","stdin":""}` | Потеря. Не виден факт взаимодействия с терминалом | Только отметка активности, не хранить и не показывать stdin | — |
| `item/fileChange/outputDelta` | `{"delta":"ok"}` | Полно. Добавляет вывод к операции правки | Раскрыть вывод отдельно от diff | — |
| `item/fileChange/patchUpdated` | `{"changes":[{"path":"a","kind":{"type":"add"},"diff":"x"}]}` | Часть. Обновляется промежуточный набор изменений, без немедленного обновления карточки | Использовать актуальный diff при подтверждении, отдельно показывать черновик | — |
| `serverRequest/resolved` | `{"requestId":"q"}` | Полно. Снятие уже решённого вопроса в своём потоке | Убрать устаревшие кнопки | А, З |
| `item/mcpToolCall/progress` | `{"message":"2/3"}` | Часть. Добавляется к выводу активного вызова MCP, итоговый снимок может заменить прогресс. Ограничения на размер и секреты | Раскрыть действие, не создавать отдельное сообщение | А |
| `mcpServer/oauthLogin/completed` | `{"name":"demo","success":true}` | Интеграция. Отсутствует цикл входа MCP через этот метод | Обновлять статус сервера после явного входа, не показывать данные авторизации | — |
| `mcpServer/startupStatus/updated` | `{"name":"demo","status":"failed"}` | Отключено. Нет потоковой диагностики запуска, `/mcp` запрашивает снимок | Различать запуск, отказ и необходимость повторного входа | А, отписка |
| `mcpServer/event/stream/notification` | `{"subscriptionId":"s","notification":{"method":"demo"}}` | Интеграция. Нет подписки на события MCP | Отдельная подписка с фильтром типов, без исполнения произвольного содержимого | — |

### Аккаунт, диагностика и фоновые услуги

| Метод | Пример | Что происходит и что теряется | Представление и действие | Тест |
| --- | --- | --- | --- | --- |
| `account/updated` | `{"authMode":"chatgpt"}` | Часть. Обновляется привязка аккаунта и каталоги. Нет отдельной карточки причины | Проверить состояние входа, не переносить лимиты другой учётной записи | А |
| `account/gatewayOAuth/changed` | `{"providerId":"p","status":"failed"}` | Интеграция. Нет отдельного входа через шлюз | Показывать этап только в начатом пользователем диалоге входа | — |
| `account/rateLimits/updated` | `{"rateLimits":{"primary":{"usedPercent":20}}}` | Полно. Обновление доступных окон с проверкой владельца | Смотреть лимиты и время сброса | А |
| `app/list/updated` | `{"data":[]}` | Потеря. `/apps` получает снимок, список не синхронизируется | Предложить обновление списка приложений | — |
| `remoteControl/status/changed` | `{"status":"connected"}` | Отключено. Доступен запрос статуса, потоковых обновлений нет | Обновлять индикатор без автоматического включения | М |
| `externalAgentConfig/import/progress` | `{"importId":"j","itemTypeResults":[]}` | Интеграция. Импорт Syntra не использует API переноса настроек агента | Счётчик в отдельном мастере импорта | — |
| `externalAgentConfig/import/completed` | `{"importId":"j","itemTypeResults":[]}` | Интеграция. Результаты переноса не принимаются | Итог по категориям, пропуски и ошибки | — |
| `fs/changed` | `{"watchId":"w","changedPaths":["/demo/a"]}` | Интеграция. Нет `fs/watch`, файловые операции выполняет собственный хост | Обновлять по ID подписки и цели, без чтения на UI-потоке | — |
| `item/reasoning/summaryTextDelta` | `{"summaryIndex":0,"delta":"Этап"}` | Часть. Копится только краткая сводка до итогового элемента, разделение по индексу теряется | Показывать разрешённую сводку без внутренних данных | А, только проверка подписки |
| `item/reasoning/summaryPartAdded` | `{"summaryIndex":1}` | Отключено. Пропадают границы фрагментов до итогового снимка | При необходимости сохранять группировку сводки | — |
| `item/reasoning/textDelta` | `{"contentIndex":0,"delta":""}` | Отключено, внутр. Непубличное содержимое не попадает в ленту | Оставить отключённым | А |
| `thread/compacted` | `{"turnId":"u"}` | Полно. Устаревший сигнал сжатия, обрабатывается вместе с `contextCompaction` | Одна отметка сжатия без повтора | А |
| `model/rerouted` | `{"fromModel":"a","toModel":"b"}` | Часть. Для активного хода показывается проверенное имя новой модели, без причины и исходной модели | Информационная строка. Не менять настройку будущих ходов | А |
| `model/verification` | `{"verifications":[]}` | Потеря. Нет результатов проверки модели | Доступные для показа сведения в деталях хода, без подмены модели | — |
| `modelProvider/authRecoveryStarted` | `{"provider":"p","message":"start"}` | Потеря. Начало восстановления авторизации провайдером незаметно | Показывать статус ожидания без исходного текста | — |
| `modelProvider/authRecoveryCompleted` | `{"provider":"p","message":"end"}` | Потеря. Окончание восстановления незаметно | Снять статус и обновить доступность без повторной отправки | — |
| `turn/moderationMetadata` | `{"metadata":[]}` | Внутр. Отдельная метаинформация хода не обрабатывается | Проверять политику отображения отдельно от сырых данных | — |
| `model/safetyBuffering/updated` | `{"model":"m","showBufferingUi":true}` | Потеря. Пользователь не видит причину задержки | Показывать ожидание при установленном флаге | — |
| `error` | `{"willRetry":false,"error":{"message":"failed"}}` | Часть. Причина классифицируется, повтор самого Codex отделён от окончательной ошибки, исходный текст фильтруется | Замечать отказ в своём чате. Проверить результат до ручного повтора | А |
| `warning` | `{"message":"warning"}` | Часть. Общее предупреждение или безопасная категория | Смотреть уведомление потока или соединения | А |
| `guardianWarning` | `{"message":"check"}` | Часть. Предупреждение о риске без сырого сообщения | Вручную проверить действие и предложенные права | — |
| `deprecationNotice` | `{"summary":"old"}` | Часть. Счётчик и безопасное предупреждение без полнотекстового описания | Проверить версию клиента и настройки | А |
| `configWarning` | `{"summary":"invalid"}` | Часть. Безопасное предупреждение без пути и диапазона | Проверить настройки в среде CLI | — |
| `fuzzyFileSearch/sessionUpdated` | `{"sessionId":"s","query":"a","files":[]}` | Интеграция. Поиск упоминаний Syntra реализован отдельно | Заменять список совпадений только для текущего запроса | — |
| `fuzzyFileSearch/sessionCompleted` | `{"sessionId":"s"}` | Интеграция. Нет подписки на поиск app-server | Закрывать индикатор поиска этой сессии | — |
| `windows/worldWritableWarning` | `{"samplePaths":[],"extraCount":1,"failedScan":false}` | Потеря. Не сообщается о каталогах с широкими правами | Предупреждать до продолжения, не выводить пути без проверки | — |
| `windowsSandbox/setupCompleted` | `{"success":false}` | Интеграция. Есть запрос готовности, нет процесса настройки через API | Обновлять панель изоляции после явного запуска | — |
| `account/login/completed` | `{"loginId":"l","success":true}` | Интеграция. Статус входа проверяется через аккаунт, без сопоставления OAuth RPC | Закрывать только собственный диалог входа, перепроверять аккаунт | — |
| `rawResponseItem/completed` | `{"item":{"type":"message"}}` | Отключено, внутр. Отдельный исходный элемент модели, риск дублирования и вывода приватных данных | Не включать в ленту и диагностику | — |
| `rawResponse/completed` | `{"responseId":"r","usage":null}` | Отключено, внутр. Нет разбивки по каждой сетевой генерации | Оставить статистику хода без протоколирования ответа | — |

Два последних имени присутствуют в TypeScript и [реестре методов](https://github.com/openai/codex/blob/50c90d2e9294930c2a5ee77eb106498f1e2a096e/codex-rs/app-server-protocol/src/protocol/common.rs#L2167-L2169). Для сырых событий предусмотрен [отдельный фильтр](https://github.com/openai/codex/blob/50c90d2e9294930c2a5ee77eb106498f1e2a096e/codex-rs/app-server/src/request_processors/thread_lifecycle.rs#L574-L588). Syntra не запрашивает `experimentalRawEvents` при создании потока. `experimentalApi` сам по себе не включает этот режим.

### Голосовой режим

Все 11 уведомлений требуют отдельной интеграции. Syntra не начинает сессию `thread/realtime/start` на этом соединении. Ниже указаны потерянные при получении данные и возможная роль в таком режиме. Диктовка текста в поле ввода не проверяет этот протокол.

| Метод | Пример | Потеря | Представление и действие при подключении | Тест |
| --- | --- | --- | --- | --- |
| `thread/realtime/started` | `{"realtimeSessionId":"r","version":"v2"}` | Версия и ID сеанса | Индикатор сеанса с доступной остановкой | — |
| `thread/realtime/itemAdded` | `{"item":{}}` | Неструктурированный элемент | Поддерживать совместимость без повторов | — |
| `thread/realtime/item/started` | `{"item":{"type":"realtimeSessionStarted"}}` | Начало элемента шкалы | Открыть строку голосовой ленты | — |
| `thread/realtime/item/transcript/delta` | `{"itemId":"i","delta":"Да"}` | Текст части реплики | Дописывать в привязанную строку | — |
| `thread/realtime/item/completed` | `{"item":{"type":"transcriptSegment","text":"Да"}}` | Снимок элемента | Закрывать соответствующий элемент | — |
| `thread/realtime/transcript/delta` | `{"role":"user","delta":"Да"}` | Фрагмент плоской расшифровки | Отображать речь по роли, не дублировать шкалу | — |
| `thread/realtime/transcript/done` | `{"role":"user","text":"Да"}` | Полная расшифровка | Заменить промежуточную реплику | — |
| `thread/realtime/outputAudio/delta` | `{"audio":{"sampleRate":24000,"numChannels":1,"data":""}}` | Порция звука | Воспроизведение только в явно начатом режиме с остановкой | — |
| `thread/realtime/sdp` | `{"sdp":""}` | Согласование медиаканала | Служебный обмен без записи в ленту | — |
| `thread/realtime/error` | `{"message":"failed"}` | Сбой сеанса | Безопасное сообщение, ручное продолжение | — |
| `thread/realtime/closed` | `{"reason":"closed"}` | Закрытие сеанса | Снять индикацию и освободить аудиоканал | — |

В [ThreadRealtimeItem](https://github.com/openai/codex/blob/50c90d2e9294930c2a5ee77eb106498f1e2a096e/codex-rs/app-server-protocol/schema/typescript/v2/ThreadRealtimeItem.ts) свои варианты `realtimeSessionStarted`, `frame`, `transcriptSegment`, `bemItemPromoted`, `realtimeSessionClosed`, `turnInputAccepted`, `sessionInputSaved`. Они не входят в 19 вариантов обычного `ThreadItem`.

## Встречные запросы

[ServerRequest.ts](https://github.com/openai/codex/blob/50c90d2e9294930c2a5ee77eb106498f1e2a096e/codex-rs/app-server-protocol/schema/typescript/ServerRequest.ts) содержит 10 методов. Канал — `{"id":"q","method":"attestation/generate","params":{}}`, в примерах только `params`. [Обработчик](../crates/syntra-providers/src/codex/approvals.rs) различает пять методов. Неизвестный метод возвращает `-32601`, неверные параметры поддерживаемого метода могут вернуть `-32602`. Устаревший запрос, превышение лимита или смена владельца могут привести к `-32000`. Связь между внутренним `ApprovalId` и типизированным RPC ID действует только на своём соединении.

| Метод | Пример | Что происходит и что теряется | Представление и действие | Тест |
| --- | --- | --- | --- | --- |
| `item/commandExecution/requestApproval` | `{"kind":"command","command":"pwd","availableDecisions":["accept","decline"]}` | Часть. Видны команда, каталог, сеть и допустимые решения. Неизвестные виды и неполные данные отвергаются | Одобрить заявленную область, отклонить или остановить при наличии варианта | А, З |
| `item/fileChange/requestApproval` | `{"itemId":"i","reason":"edit"}` | Часть. Данные берутся из элемента изменения, неполный diff не даёт разрешения. Доступ к корню выделен отдельно | Проверить файлы и область, подтвердить или отклонить | А, З |
| `item/tool/requestUserInput` | `{"questions":[{"id":"x","question":"Какой файл?"}],"isBlocking":true}` | Часть. Вопрос, варианты, свой ответ, секретное поле, блокировка. Нет таймера `autoResolutionMs` | Ответить на открытый вопрос или отказаться | А |
| `mcpServer/elicitation/request` | `{"serverName":"demo","mode":"url","url":"https://example.org","message":"Вход"}` | Часть. URL и поддерживаемые поля формы. Полный JSON Schema не поддерживается, расширенное согласование форм не заявлено. `openai/userVerification` отклоняется | Проверить сервер и URL, заполнить доступные поля или отказаться | А |
| `item/permissions/requestApproval` | `{"permissions":{"network":{"enabled":true}}}` | Часть. Профиль сети и файлов, чужие поля отвергаются | Выбрать ход, сессию или отказ, не расширять выданные права | А |
| `item/tool/call` | `{"callId":"i","tool":"demo","arguments":{}}` | Отказ. Запрошен исполнитель динамического инструмента. Показ `dynamicToolCall` не предоставляет исполнитель | Только для явно зарегистрированных инструментов с отдельными разрешениями | О |
| `account/chatgptAuthTokens/refresh` | `{"reason":"unauthorized"}` | Отказ. Обновление токена клиентом не предоставляется | Вход через штатный CLI. Не запрашивать токен в ленте | О, Д |
| `attestation/generate` | `{}` | Отказ. Возможность `requestAttestation` не заявлена | Только авторизованный хост, не имитировать ответ | О |
| `applyPatchApproval` | `{"callId":"i","fileChanges":{}}` | Отказ. Старый формат согласования патча | Поддерживать современный запрос по элементу, не давать молчаливого разрешения | О |
| `execCommandApproval` | `{"callId":"i","command":["pwd"]}` | Отказ. Старый формат согласования команды | То же ограничение при запуске команды | О |

## Элементы чата

[ThreadItem.ts](https://github.com/openai/codex/blob/50c90d2e9294930c2a5ee77eb106498f1e2a096e/codex-rs/app-server-protocol/schema/typescript/v2/ThreadItem.ts) содержит 19 вариантов. Канал — `params.item` уведомления о начале или завершении. В левой колонке приведено точное значение `item.type`, в соседней остальные поля. Основной путь — [items.rs](../crates/syntra-providers/src/codex/items.rs), [workers.rs](../crates/syntra-providers/src/codex/workers.rs) и [декодер изображений](../crates/syntra-providers/src/images.rs).

| Тип | Пример | Что происходит и что теряется | Представление и действие | Тест |
| --- | --- | --- | --- | --- |
| `userMessage` | `{"clientId":"m","content":[{"type":"text","text":"Да"}]}` | Часть. Подтверждение локального ввода или внешний текст. Не все нетекстовые части внешнего ввода восстанавливаются | Одна реплика без дубля собственного сообщения | А, З |
| `hookPrompt` | `{"fragments":[]}` | Внутр. Явно пропускается, детали внедрённого контекста не выводятся | При необходимости показывать факт работы хука, без фрагментов | — |
| `agentMessage` | `{"phase":"final_answer","text":"Ответ"}` | Часть. Видны текст и распознанные директивы. В основном потоке отдельно не обрабатываются `phase`, `delivery`, `memoryCitation`, `questions`, `moderation` | Различать промежуточный текст, ответ и асинхронный вопрос. Соблюдать указания отображения при восстановлении | А, З |
| `functionCallOutput` | `{"namespace":"demo","name":"read","output":"ok"}` | Явно пропускается. Теряется результат, если он не представлен другим типом | Связывать с проверенным вызовом без дубля, сырые служебные данные не показывать | — |
| `plan` | `{"text":"Проверить сборку"}` | Полно для итогового снимка. Предложенный план отделён от `turn/plan/updated` | Читать итог, решение о продолжении принимает пользователь | М, [сценарий](../crates/syntra/tests/providers.rs) |
| `reasoning` | `{"summary":["Проверка"]}` | Часть. Публичная сводка или накопленные фрагменты. `content` не публикуется | Сводка без внутренних данных | А |
| `commandExecution` | `{"command":"pwd","cwd":"/demo","commandActions":[],"status":"completed","exitCode":0}` | Часть. Команда, классификация чтения и поиска, фон, код выхода, время, вывод. Нет отдельной привязки `scriptPath` и `pluginId` | Раскрыть команду, проверить вывод, останавливать только подтверждённый процесс | А, З |
| `fileChange` | `{"changes":[{"path":"a","kind":{"type":"add"},"diff":"x"}],"status":"completed"}` | Часть. Файлы, переносы, счётчики и ограниченный diff. Неизвестный результат не считается подтверждённым изменением | Открыть файл или изменения хода | А, З |
| `mcpToolCall` | `{"server":"cua_repl","tool":"js","arguments":{"title":"Вкладки"},"status":"completed","result":{"content":[{"type":"text","text":"ok"}]}}` | Часть. Карточка инструмента, текст, статус и поддерживаемые изображения. `_meta["codex/toolSurface"].kind=browserUse` задаёт категорию браузера. Нет сеанса встроенного приложения по `mcpAppUi` или `mcpAppResourceUri`, произвольные `structuredContent` и `_meta` не отображаются | Раскрыть результат. Ошибку хоста показывать отдельно от статуса MCP. Для приложения нужна изолированная отдельная интеграция | А |
| `dynamicToolCall` | `{"namespace":"demo","tool":"inspect","arguments":{},"contentItems":[{"type":"inputText","text":"ok"}]}` | Часть. Имя с пространством имён, разрешённый текст и поддерживаемые изображения. Нет проигрывания `inputAudio` | Открыть результат. Не выполнять полученное содержимое | А |
| `collabAgentToolCall` | `{"tool":"spawnAgent","receiverThreadIds":["c"],"status":"completed"}` | Часть. Назначение, получатели и статусы работников. Полный состав данных вызова не представлен отдельными полями | Открыть ленту работника, остановить конкретный запуск | А |
| `subAgentActivity` | `{"agentThreadId":"c","kind":"started","agentPath":"child"}` | Часть. Жизненный цикл агента и подпись операции, без полной копии его переписки | Перейти в отдельную ленту агента | А |
| `webSearch` | `{"query":"пример","action":{"type":"findInPage","url":"https://example.org","pattern":"пример"}}` | Часть. Различаются поиск и работа со страницей. Нет полной коллекции непрозрачных `results` | Раскрыть действие и запрос, URL проверять перед переходом. Это не доступ к вкладке пользователя | А |
| `imageView` | `{"path":"/demo/a.png"}` | Часть. Чтение изображения на нужной цели с лимитами и предупреждением об ошибке | Открыть просмотр снимка, без автозагрузки по произвольной ссылке | А |
| `sleep` | `{"durationMs":500}` | Часть. Операция ожидания и длительность без собственного обратного отсчёта | Наблюдать паузу в группе действий | А |
| `imageGeneration` | `{"status":"completed","savedPath":"/demo/out.png"}` | Часть. Картинка и подпись либо предупреждение. Нет полного описания входов, прозрачности и метаданных генерации | Открыть результат в просмотрщике | А |
| `enteredReviewMode` | `{"review":"Изменения"}` | Часть. После завершения элемента в активном ходе выводятся начало проверки и допустимые детали. Не восстанавливается при дочитывании работника | Читать отметку начала и пояснение | А |
| `exitedReviewMode` | `{"review":"Итог"}` | Часть. Отметка окончания проверки в активном ходе. Детали не повторяют последний идентичный ответ. Учитываются секреты и лимит размера | Просмотреть итог без повторения ответа | А |
| `contextCompaction` | `{}` | Полно. Граница сжатия, объединяется с устаревшим уведомлением | Одна отметка в ленте | А |

### Части ввода

[UserInput.ts](https://github.com/openai/codex/blob/50c90d2e9294930c2a5ee77eb106498f1e2a096e/codex-rs/app-server-protocol/schema/typescript/v2/UserInput.ts) содержит семь вариантов. Транспорт — `input[]` в `turn/start` или `turn/steer`, а также `userMessage.content[]`. [Отправка](../crates/syntra-providers/src/codex/threads.rs) и [разрешение навыков](../crates/syntra-providers/src/codex/skills.rs) формируют четыре из них. Таблица относится к основному вводу.

| Тип | Пример | Что происходит и что теряется | Представление и действие | Тест |
| --- | --- | --- | --- | --- |
| `text` | `{"text":"Да","text_elements":[]}` | Часть. Передаётся текст, без разметки отдельных диапазонов | Редактировать и отправлять явно | А, З |
| `image` | `{"fileId":"f"}` | Интеграция. Ввод по ID или URL напрямую не формируется | При необходимости выбирать доверенное вложение | — |
| `localImage` | `{"path":"/demo/a.png"}` | Полно для локального вложения на цели сессии | Прикрепить изображение и подтвердить отправку | [Просмотр вложений](../crates/syntra/tests/attachment_preview.rs), без проверки формата RPC |
| `audio` | `{"fileId":"f"}` | Интеграция. Нет отправки аудио по ID или URL | Явно выбирать аудио, не путать с диктовкой | — |
| `localAudio` | `{"path":"/demo/a.wav"}` | Интеграция. Такой тип не формируется, импорт может восстановить ссылку | Отдельная кнопка прикрепления при поддержке аудио | И, только импорт |
| `skill` | `{"name":"demo","path":"/demo/SKILL.md"}` | Часть. Точное упоминание в начале ввода по активному каталогу в подтверждённом cwd | Выбрать включённый навык | А |
| `mention` | `{"name":"a.rs","path":"/demo/a.rs"}` | Часть. Файлы текущей цели, без общего выбора сущностей приложений | Прикрепить файл или выбрать через `@` | [Упоминания](../crates/syntra/tests/compose_mentions.rs), [WSL](../crates/syntra/tests/wsl_mentions.rs) |

## Клиентские запросы

[ClientRequest.ts](https://github.com/openai/codex/blob/50c90d2e9294930c2a5ee77eb106498f1e2a096e/codex-rs/app-server-protocol/schema/typescript/ClientRequest.ts) и локальный экспериментальный экспорт определяют исходящие вызовы. Они не входят в число событий сервера. По коду Syntra обнаружено 38 имён из 197, из них 27 обычных и 11 дополнительных. Это учёт используемых методов, а не процент готовности приложения. Команды Syntra могут быть реализованы через CLI, локальную базу или собственный хост. Наличие метода в имитаторе без его вызова в приложении не засчитывается.

| Источник и назначение | Обычные методы | Только в экспериментальном экспорте |
| --- | --- | --- |
| [Соединение](../crates/syntra-providers/src/codex/mod.rs), [аккаунт](../crates/syntra-providers/src/codex/account.rs) и каталог | `initialize`, `account/read`, `account/rateLimits/read`, `model/list` | — |
| [Сеанс](../crates/syntra-providers/src/codex/threads.rs) и [дочерние потоки](../crates/syntra-providers/src/codex/child.rs) | `thread/start`, `thread/resume`, `thread/fork`, `thread/unsubscribe`, `thread/read`, `thread/turns/list`, `thread/compact/start`, `turn/start`, `turn/steer`, `turn/interrupt` | `thread/settings/update` |
| [Фоновые процессы](../crates/syntra-providers/src/codex/workers.rs) | — | `thread/backgroundTerminals/list`, `thread/backgroundTerminals/terminate` |
| [Подсказки и побочный вопрос](../crates/syntra-providers/src/codex/sample.rs) | Также `thread/turns/list` | `thread/sample`, `thread/sample/cancel` |
| [Навыки](../crates/syntra-providers/src/codex/skills.rs) и [команды](../crates/syntra-providers/src/codex/slash.rs) | `skills/list`, `hooks/list`, `plugin/installed`, `app/installed`, `mcpServerStatus/list`, `experimentalFeature/list`, `windowsSandbox/readiness`, `feedback/upload`, `review/start`, `thread/goal/set`, `thread/goal/get`, `thread/goal/clear`, `thread/metadata/update` | `thread/memory/read`, `remoteControl/status/read` |
| [Отдельный мост Dot](https://github.com/brano-san/syntra/blob/05691583c7a0e080e3f08f4230b4d6f66cf9b411b0c0eeb88666dd22a236732d/crates/syntra-providers/src/codex/dot.rs) | Также `initialize` | `process/spawn`, `process/writeStdin`, `process/kill`, `process/resizePty` |

Единственное исходящее уведомление, [`initialized`](https://github.com/openai/codex/blob/50c90d2e9294930c2a5ee77eb106498f1e2a096e/codex-rs/app-server-protocol/schema/typescript/ClientNotification.ts), отправляется без ID после успешного `initialize`. Это внутренний этап установления соединения, он не требует действий в чате. Покрытие — А и Д.

### Что адаптер не вызывает

Полный остаток нужен для сравнения при следующем обновлении CLI. Все имена ниже отсутствуют в исходящих вызовах адаптера. На данных этого аудита нельзя установить, доступны ли они конкретной учётной записи. Выделяется [внешняя проверка браузера](providers/browser-use.md), где тестовый скрипт может напрямую вызвать `mcpServer/tool/call` вне адаптера Syntra. В колонке v1 учтены три имени только из TypeScript.

| Область | Обычный экспорт JSON, 83 | Дополнительно с `--experimental`, 73 | v1, 3 |
| --- | --- | --- | --- |
| Аккаунт, вход и параметры | `account/gatewayOAuth/cancel`, `account/gatewayOAuth/login`, `account/gatewayOAuth/read`, `account/login/cancel`, `account/login/start`, `account/logout`, `account/rateLimitResetCredit/consume`, `account/securitySetup/read`, `account/sendAddCreditsNudgeEmail`, `account/usage/read`, `account/workspaceMessages/read` | `account/bedrock/checkGovCloudRequirements`, `account/bedrock/discover`, `account/bedrock/setup`, `account/gcp/setup`, `account/voiceSettings/read`, `account/voiceSettings/write`, `accountSession/list`, `accountSession/switch`, `userVerification/cancel`, `userVerification/delete`, `userVerification/enroll`, `userVerification/status`, `userVerification/verify` | `getAuthStatus` |
| Приложения, маркетплейс и плагины | `app/list`, `app/read`, `marketplace/add`, `marketplace/remove`, `marketplace/upgrade`, `plugin/install`, `plugin/list`, `plugin/read`, `plugin/reconcile`, `plugin/share/checkout`, `plugin/share/delete`, `plugin/share/list`, `plugin/share/save`, `plugin/share/updateTargets`, `plugin/skill/read`, `plugin/uninstall`, `skills/config/write`, `skills/extraRoots/set` | `plugin/search` | — |
| MCP | `config/mcpServer/reload`, `mcpServer/oauth/login`, `mcpServer/resource/read`, `mcpServer/tool/call` | `mcpServer/event/stream/start`, `mcpServer/event/stream/stop` | — |
| Файлы, поиск и исполнение | `command/exec`, `command/exec/resize`, `command/exec/terminate`, `command/exec/write`, `fs/copy`, `fs/createDirectory`, `fs/getMetadata`, `fs/readDirectory`, `fs/readFile`, `fs/remove`, `fs/unwatch`, `fs/watch`, `fs/writeFile`, `fuzzyFileSearch`, `windowsSandbox/setupStart` | `environment/add`, `environment/info`, `environment/status`, `fs/createUniqueDirectory`, `fuzzyFileSearch/sessionStart`, `fuzzyFileSearch/sessionStop`, `fuzzyFileSearch/sessionUpdate` | `gitDiffToRemote` |
| Провайдер и диагностика | `config/batchWrite`, `config/read`, `config/value/write`, `configRequirements/read`, `experimentalFeature/enablement/set`, `externalAgentConfig/detect`, `externalAgentConfig/import`, `externalAgentConfig/import/readHistories`, `externalAgentConfig/import/recordHistory`, `feedback/save`, `modelProvider/capabilities/read`, `modelProvider/config/write`, `modelProvider/default/set`, `modelProvider/list`, `permissionProfile/list` | `collaborationMode/list`, `memory/reset`, `memory/status`, `mock/experimentalMethod`, `rollout/compress`, `server/diagnostics` | — |
| Проекты, разделы и удалённый доступ | `threadSection/create`, `threadSection/delete`, `threadSection/list`, `threadSection/update` | `project/create`, `project/delete`, `project/import`, `project/list`, `project/move`, `project/read`, `project/update`, `remoteControl/client/list`, `remoteControl/client/revoke`, `remoteControl/disable`, `remoteControl/enable`, `remoteControl/pairing/start`, `remoteControl/pairing/status` | — |
| Поток и ход | `thread/approveGuardianDeniedAction`, `thread/archive`, `thread/attachment/add`, `thread/attachment/list`, `thread/attachment/remove`, `thread/attachmentOwner/list`, `thread/delete`, `thread/inject_items`, `thread/items/list`, `thread/list`, `thread/loaded/list`, `thread/name/set`, `thread/revert`, `thread/section/move`, `thread/shellCommand`, `thread/unarchive` | `thread/backgroundTerminals/clean`, `thread/decrement_elicitation`, `thread/environment/attach`, `thread/guardianReview`, `thread/increment_elicitation`, `thread/items/read`, `thread/memoryMode/set`, `thread/metadata/list`, `thread/prediction/request`, `thread/prepareApprovedPlan`, `thread/readState/update`, `thread/search`, `thread/search/cancel`, `thread/search/stream`, `thread/search/stream/cancel`, `thread/searchOccurrences`, `thread/timeline/list`, `turn/settings/update` | `getConversationSummary` |
| Очередь и голос | — | `thread/queue/add`, `thread/queue/delete`, `thread/queue/list`, `thread/queue/reorder`, `thread/queue/start`, `thread/queue/update`, `thread/realtime/appendAudio`, `thread/realtime/appendSpeech`, `thread/realtime/appendText`, `thread/realtime/list`, `thread/realtime/listVoices`, `thread/realtime/start`, `thread/realtime/stop` | — |
