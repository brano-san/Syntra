use syntra_core::event::{ApprovalChoice, ApprovalOption, ApprovalRequest, ApprovalSubject, ProviderKind, WorkerKind};
use syntra_core::phrase;
use syntra_core::command::PermissionMode;
use syntra_core::target::Target;
use syntra_core::records::Language;
use std::fmt::Write as _;
#[cfg(test)]
mod tests;
#[derive(Clone, Copy, Default)]
pub(crate) struct Lang(pub bool);
macro_rules! catalogue {
    ($($key:ident: $en:literal, $ru:literal;)*)=>{
        #[derive(Clone,Copy,Debug,PartialEq,Eq,Hash)]
        pub(crate) enum Label { $($key,)* }
        pub(crate) const ALL:&[Label]=&[$(Label::$key,)*];
        impl Lang {
            pub fn t(self,key:Label)-> &'static str {
                let (en,ru)=match key {$(Label::$key=>($en,$ru),)*};
                if self.0 {ru} else {en}
            }
        }
    }
}
catalogue! {
CompletedCount:"Completed · {count}","Завершено · {count}";
HistoryCount:"History · {count}","История · {count}";
AgentHistory:"Read only · Agent history","Только чтение · История агента";
AgentPermissions:"Run permissions do not grant editing access to agent history.","Разрешения запуска не позволяют редактировать историю агента.";
ViewCommand:"View command","Просмотреть команду";
ViewTaskText:"View task text","Просмотреть текст задачи";
CopyCommand:"Copy command","Копировать команду";
CopyTaskText:"Copy task text","Копировать текст задачи";
Phone:"Phone summary","Сводка на телефоне";
TurnUsage:"Token usage for this turn","Расход за ход";
TurnMetrics:"Turn metrics","Статистика хода";
ForkAt:"Fork after this turn…","Ветка после этого хода…";
RewindAt:"Rewind before this turn…","Вернуться к началу хода…";
ForkChat:"Fork conversation","Создать ветку чата";
BranchChat:"Fork with a name [name]","Создать ветку чата [название]";
BackgroundChat:"Fork in the background [prompt]","Создать фоновую ветку [запрос]";
RestartChat:"Restart Claude and resume this chat","Перезапустить Claude и продолжить чат";
Recover:"Recover conversation","Восстановить чат";
RecoverySummary:"Review or type a summary","Проверьте или введите резюме";
Import:"Import conversations","Импортировать чаты";
ImportMessages:"Local copy · Add messages to draft…","Локальная копия · Добавить реплики в черновик…";
ImportContext:"Review context for the new thread","Проверьте контекст новой ветки";
TransferContext:"Review text for another provider","Проверьте текст для другого провайдера";
TransferAccount:"Review text for another account","Проверьте текст для другого аккаунта";
CompareHistory:"Compare with CLI history","Сверить с историей CLI";
ContextChanged:"The draft or recipient changed. Reopen the message picker.","Черновик или адресат изменились. Откройте выбор сообщений заново.";
ContextLimit:"Context exceeds 64 KiB. Select fewer messages.","Контекст превышает 64 КиБ. Выберите меньше сообщений.";
QueueTitle:"Queue","Очередь";
QueueContinue:"Continue","Продолжить";
QueueRestart:"Paused · restart","Пауза · перезапуск";
QueueStop:"Paused · stopped","Пауза · остановка";
QueueError:"Paused · error","Пауза · ошибка";
QueueReject:"Paused · rejected","Пауза · отказ";
QueueLost:"Paused · offline","Пауза · нет связи";
QueueSettings:"Paused · settings","Пауза · настройки";
QueueArchive:"Paused · archived","Пауза · архив";
QueueApproval:"Paused · approval","Пауза · разрешение";
QueueStorage:"Paused · save failed","Пауза · сбой записи";
QueueChanged:"Paused · turn changed","Пауза · смена хода";
QueueUnanswered:"Paused · no reply","Пауза · нет ответа";
QueueWaiting:"Waiting for Codex","Ждём ответ Codex";
QueueEdit:"Edit queued message","Изменить сообщение";
QueueRemove:"Remove from queue","Убрать из очереди";
QueueEarlier:"Earlier messages","Выше по очереди";
QueueLater:"Later messages","Ниже по очереди";
QueueEmpty:"Clear the composer before editing a queued message","Освободите поле ввода для правки сообщения";
QueueAdd:"Add to queue","В очередь";
CodexDaybreak:"Daybreak thread preference","Настройка Daybreak для чата";
CodexPet:"Choose a companion","Выбрать питомца";
CodexStatusline:"Customize the status line","Настроить строку состояния";
CodexTitle:"Customize the tab title","Настроить заголовок вкладки";
CodexTui:"Interface density","Плотность интерфейса";
CodexVim:"Vim editing","Режим Vim";
CodexVoice:"Voice dictation","Голосовой ввод";
CodexIde:"Add file context","Добавить контекст из файлов";
CodexPresets:"Prompt presets","Шаблоны запросов";
CodexPersistent:"Persistent reasoning","Режим рассуждений Persistent";
CodexApprove:"Review pending requests","Рассмотреть запросы";
CodexApp:"Continue in Syntra","Продолжить в Syntra";
CodexChats:"Find a chat","Найти чат";
CodexInit:"Prepare AGENTS.md","Подготовить AGENTS.md";
SlashExpired:"The chat or command changed. Reopen the command from /.","Чат или команда изменились. Откройте команду заново через /.";
SlashCommands:"Chat commands","Команды чата";
SlashHelp:"Tab  Complete   Enter  Run   Esc  Close   //  Send as text","Tab  Дополнить   Enter  Запустить   Esc  Закрыть   //  Как текст";
SideQuestion:"Side question [question]","Вопрос по чату [вопрос]";
SlashDenied:"Command unavailable in this chat. Enter / for the list or // to send as text.","Команда недоступна в этом чате. Введите / для списка команд или // для отправки текста.";
InvalidUtilityName:"Use 1–128 bytes of letters, digits, dots, hyphens or underscores. No leading dot or hyphen, no trailing dot.","Имя до 128 байт из букв, цифр, точек, дефисов и подчёркиваний. Без точки или дефиса в начале и точки в конце.";
PromptHeader:"Unclosed prompt header. Add a closing --- line.","Заголовок шаблона не закрыт. Добавьте строку --- в конце заголовка.";
PromptQuotes:"Close the quotes in the prompt arguments.","Закройте кавычки в аргументах шаблона.";
PromptArgs:"Reduce the number of prompt arguments to 128.","Сократите число аргументов шаблона до 128.";
PromptMissing:"A required prompt argument is missing. Check positions and NAME=value pairs.","Не хватает аргумента шаблона. Проверьте порядок аргументов и пары ИМЯ=значение.";
PromptLarge:"The expanded prompt exceeds 64 KiB. Shorten the template or arguments.","Текст после подстановки превышает 64 КиБ. Сократите шаблон или аргументы.";
PromptEmpty:"The expanded prompt is empty. Add text to the template or arguments.","После подстановки шаблон пуст. Добавьте текст в шаблон или аргументы.";
SlashNoArgs:"This command takes no arguments. Remove the text after it.","У этой команды нет аргументов. Уберите текст после неё.";
SlashAttachments:"Remove attachments before running this command.","Перед запуском команды уберите вложения.";
SlashInput:"Finish composing the text before running this command.","Завершите ввод текста перед запуском команды.";
SlashCharacters:"Remove control characters from the command arguments.","Уберите управляющие символы из аргументов команды.";
SlashBusy:"Wait for the current response or stop it before running this command.","Перед запуском команды дождитесь ответа или остановите его.";
SlashConnect:"Connect this chat to the provider before running the command.","Перед запуском команды подключите чат к провайдеру.";
SideTooLong:"Shorten the side question to 8 KiB.","Сократите вопрос по чату до 8 КиБ.";
SideChanged:"The source or draft changed. Review the question and send again.","Исходный чат или черновик изменился. Проверьте и отправьте вопрос заново.";
SideLoading:"Wait for chat history to load.","Дождитесь загрузки истории чата.";
SideSensitive:"Remove possible secrets from the question.","Уберите из вопроса возможные секреты.";
SideNoContext:"No finished messages to include. Send again to ask without chat context.","Нет завершённых сообщений для контекста. Отправьте ещё раз, чтобы спросить без него.";
SideConnect:"Connect the source chat first.","Сначала подключите исходный чат.";
SideNoReply:"No complete reply. Check the source chat and try again.","Нет полного ответа. Проверьте исходный чат и повторите вопрос.";
SideCodexReply:"No complete text reply. Ask Codex a question that needs no tools.","Нет полного текста ответа. Задайте Codex вопрос без вызова инструментов.";
SlashPath:"Working directory","Рабочая папка";
ExternalCommand:"Check Claude session support","Проверить поддержку в сессии Claude";
AutoCompact:"Auto-compact window","Окно автосжатия";
ClaudeTerminal:"Claude terminal only","Только в терминале Claude";
CodexFeedback:"Feedback · save locally or --send text","Отзыв · сохранить или --send текст";
UtilityReport:"Save feedback locally [description]","Сохранить отзыв локально [описание]";
UtilityCloud:"Run a separate cloud task [prompt]","Запустить отдельную облачную задачу [запрос]";
UtilityEnvironment:"Cloud environment [ID | default]","Облачная среда [ID | default]";
OpenCodeTools:"OpenCode controls","Управление OpenCode";
OpenCodeAgent:"Agent instructions","Инструкции агента";
OpenCodePort:"Local Ollama port","Локальный порт Ollama";
OpenCodePull:"Download model by name","Скачать модель по имени";
UtilityDaemon:"Codex daemon [version | stop]","Служба Codex [version | stop]";
UtilityTree:"Create a Git worktree [name]","Создать рабочую копию Git [имя]";
UtilityPrompt:"Expand a saved prompt","Развернуть сохранённый шаблон";
UtilityLogout:"Sign out on this host","Выйти из аккаунта в этой среде";
UtilityExit:"Close this tab","Закрыть текущую вкладку";
ClaudeAccess:"Account verification","Верификация аккаунта";
ClaudeAuto:"Set up auto mode","Настройка авторежима";
ClaudePasses:"Claude invitations","Приглашения Claude";
ClaudeLimits:"Options at the usage limit","При достижении лимита";
ClaudeRemote:"Remote Control availability","Доступность удалённого управления";
ClaudeSandbox:"Command sandbox","Песочница команд";
ClaudeSchedule:"Scheduled tasks [description]","Задачи по расписанию [описание]";
ClaudeShip:"Publish and monitor a pull request","Публикация и отслеживание пул-реквеста";
ClaudeUpgrade:"Claude subscription","Подписка Claude";
ClaudeCredits:"Usage credits","Дополнительные кредиты";
CodexCommand:"Codex command","Команда Codex";
CodexGoal:"Goal [objective / pause / resume / clear]","Цель [текст / pause / resume / clear]";
CodexMemory:"Thread memory summary","Память чата";
CodexHooks:"Registered hooks","Зарегистрированные хуки";
CodexApps:"Installed apps","Установленные приложения";
CodexPlugins:"Installed plugins","Установленные плагины";
CodexMcp:"MCP servers","Серверы MCP";
CodexFeatures:"Experimental features","Экспериментальные функции";
CodexRemote:"Remote control status","Состояние удалённого управления";
CodexSandbox:"Windows sandbox readiness","Готовность песочницы Windows";
CodexReview:"Review changes [--base branch / --commit SHA / instructions]","Проверить изменения [--base ветка / --commit SHA / инструкции]";
SlashDirectory:"Choose a workspace [path]","Выбрать рабочую папку [путь]";
SlashLocal:"Local workspaces","Локальные рабочие папки";
SlashUnknownFolder:"Enter a unique workspace path on this target or use /cd to choose one","Укажите однозначный путь к папке в этой среде или выберите её через /cd";
SlashNoFolders:"No workspaces on this target","В этой среде нет рабочих папок";
SlashLogin:"Sign-in instructions for this target","Как войти в этой среде";
SlashContext:"Context usage","Использование контекста";
ChatContext:"This chat’s context","Контекст этого чата";
SlashTokens:"Context tokens","Токены контекста";
SlashRecap:"Activity and recent messages","Состояние и последние сообщения";
SlashYou:"You","Вы";
SlashWarnings:"Recent chat warnings and errors","Последние предупреждения и ошибки чата";
SlashNotice:"Notice","Уведомление";
SlashNoWarnings:"No warnings in recent loaded messages","В последних загруженных сообщениях нет предупреждений";
SlashConfiguration:"Chat settings and provider values","Настройки чата и значения провайдера";
SlashSavedConfig:"Syntra chat settings","Настройки чата Syntra";
SlashAgents:"Agents in this chat","Агенты в этом чате";
SlashNoAgents:"No agents reported in this chat","В этом чате нет агентов";
SlashStopTerminals:"Review and stop this chat’s background terminals","Проверить и остановить фоновые терминалы чата";
SaveChat:"Save chat as Markdown…","Сохранить чат в Markdown…";
Exporting:"Saving chat…","Сохранение чата…";
SlashExport:"Copy messages or use /export file to save the full chat","Скопировать сообщения или сохранить весь чат через /export file";
SlashRaw:"Copy the latest reply’s original Markdown","Скопировать исходный Markdown последнего ответа";
SlashNotLoaded:"History is partially loaded. Use /export file to save all messages.","История загружена частично. Для сохранения всех сообщений используйте /export file.";
SlashNotFinished:"Wait for the reply to finish before copying","Дождитесь окончания ответа перед копированием";
SlashNothingToCopy:"No messages to copy","Нет сообщений для копирования";
SlashTooLarge:"The chat exceeds the 64 MiB copy limit. Save it with /export file.","Чат превышает лимит копирования в 64 МиБ. Сохраните его через /export file.";
SlashOmittedFiles:"Attachments omitted","Вложения пропущены";
AvailableSkills:"Available skills","Доступные навыки";
SessionInfo:"Session status","Сведения о чате";
MentionFiles:"Project files","Файлы проекта";
MentionBusy:"Searching files…","Поиск файлов…";
MentionFailed:"Cannot read the project folder","Не удалось прочитать папку проекта";
MentionPartial:"Partial results","Неполный список";
MentionHelp:"↑ ↓  Select    Tab ↵  Insert    Esc  Close","↑ ↓  Выбор    Tab ↵  Вставить    Esc  Закрыть";
Sidebar:"Toggle sidebar","Боковая панель";
Back:"Back","Назад";
Forward:"Forward","Вперёд";
Minimize:"Minimize","Свернуть";
Maximize:"Maximize","Развернуть";
Restore:"Restore","Восстановить";
Close:"Close","Закрыть";
CloseTab:"Close tab","Закрыть вкладку";
New:"New chat","Новый чат";
Search:"Search chats and commands","Поиск чатов и команд";
Find:"Find in chat","Найти в чате";
Add:"Add project","Добавить проект";
NoProject:"No project","Без проекта";
Projectless:"Chat without a project","Чат без проекта";
MoveChat:"Move to project…","Переместить в проект…";
KeepDirectory:"The working folder, environment and permissions stay the same.","Рабочая папка, среда и права останутся прежними.";
ChatFolderFailed:"Could not create an isolated local chat folder. Check access to Syntra’s data directory.","Не удалось создать отдельную локальную папку чата. Проверьте доступ к каталогу данных Syntra.";
EqualiseAll:"Equalize panes","Выровнять панели";
AddFolder:"Add folder","Добавить папку";
Projects:"Projects","Проекты";
Shortcuts:"Keyboard shortcuts","Сочетания клавиш";
CycleTabs:"Next / previous tab","Следующая / предыдущая вкладка";
JumpTab:"Go to tab","Перейти к вкладке";
Reorder:"Reorder tab","Изменить порядок вкладок";
FocusPane:"Focus adjacent pane","Фокус соседней панели";
MoveTab:"Move tab to pane or split at edge","Перенести вкладку или разделить у края";
FocusComposer:"Focus message field","Перейти к вводу";
Regions:"Next / previous region","Следующая / предыдущая область";
Controls:"Next / previous control","Следующий / предыдущий элемент";
ResizeKeys:"Resize focused divider","Сдвинуть выбранную границу";
Context:"Context menu","Контекстное меню";
NewLine:"New line","Новая строка";
ChatActions:"Chat actions","Действия с чатом";
ProjectActions:"Project actions","Действия с проектом";
GitChanges:"Git changes","Изменения Git";
GitWorktrees:"Git worktrees","Рабочие копии Git";
DiscussLine:"Discuss a line","Обсудить строку";
ReviewEdits:"Review file edits","Проверить правки файлов";
ReadChanges:"Reload changes","Перечитать изменения";
GitFilesFailed:"Could not list changes. Check Git and the project folder.","Не удалось получить изменения. Проверьте Git и папку проекта.";
GitPatchFailed:"Could not load a text diff. Check the file and refresh.","Не удалось загрузить текстовый diff. Проверьте файл и обновите список.";
GitCheckFailed:"Could not verify the lines. Refresh the diff before quoting.","Не удалось проверить строки. Обновите diff перед цитированием.";
TreeSource:"Project or environment unavailable. Reopen the project menu.","Проект или среда недоступны. Откройте меню проекта заново.";
TreePath:"Select a worktree with an absolute path in this environment.","Выберите рабочую копию с полным путём в этой среде.";
TreeList:"Could not list worktrees. Check Git and the project folder.","Не удалось получить список рабочих копий. Проверьте Git и папку проекта.";
TreeLimit:"Over 128 worktrees. Open the required folder directly.","Более 128 рабочих копий. Откройте нужную папку напрямую.";
TreeVerify:"Git could not verify the worktree. Check its folder and refresh.","Git не подтвердил рабочую копию. Проверьте папку и обновите список.";
TreeChanged:"The worktree changed. Refresh the list and select it again.","Рабочая копия изменилась. Обновите список и выберите её заново.";
DiffStale:"File or HEAD changed. Select lines again.","Файл или HEAD изменился. Выберите строки заново.";
DiffInsert:"Add to draft","Добавить в черновик";
ExistingTree:"Connect existing worktree","Подключить рабочую копию";
CopyBranch:"New working copy: branch name","Новая рабочая копия: имя ветки";
NewCopy:"Create working copy…","Создать рабочую копию…";
CopyBusy:"Wait for the current working copy operation to finish.","Дождитесь завершения текущей операции с рабочей копией.";
BranchName:"Use letters, digits, dots, hyphens, underscores and slashes, up to 128 bytes. Example: feature/login.","Буквы, цифры, точки, дефисы, подчёркивания и косая черта, до 128 байт. Пример: feature/login.";
Settings:"Settings","Настройки";
Statistics:"Statistics","Статистика";
Archive:"Archive","Архив";
ToArchive:"Archive chat","В архив";
Unarchive:"Restore from archive","Из архива";
Pin:"Pin","Закрепить";
Unpin:"Unpin","Открепить";
Rename:"Rename","Переименовать";
Delete:"Delete","Удалить";
Cancel:"Cancel","Отмена";
ClearChat:"Clear chat","Очистить чат";
ClearRunning:"Syntra will stop the current turn before clearing the conversation.","Перед очисткой Syntra остановит текущий ход.";
ClearWaiting:"Clearing conversation…","Очищаем чат…";
ClearQueued:"Queued for the new conversation…","В очереди для нового диалога…";
KeepContext:"Keep history","Оставить историю";
ClearRetry:"Could not clear · Retry","Чат не очищен · Повторить";
ClearWarning:"Delete local messages, attachments in history and turn statistics? This cannot be undone.","Удалить локальную переписку, сохранённые в ней вложения и статистику ходов? Отменить это действие нельзя.";
ClearExplanation:"Your next message starts a new provider session in this tab. Project files and provider history will remain.","Следующее сообщение начнёт новую сессию провайдера в этой вкладке. Файлы проекта и история у провайдера останутся.";
ClearEmpty:"The chat is already empty.","Чат уже пуст.";
UsageStopped:"Limit reached","Лимит исчерпан";
ClearBusy:"Finish background work, resolve requests and empty the queue before clearing.","Завершите фоновые задачи, ответьте на запросы и освободите очередь перед очисткой.";
DeleteChatWarning:"Syntra will disconnect this chat and remove its local history, draft and queued messages. Work already started outside Syntra may continue.","Syntra отключит чат и удалит его локальную историю, черновик и очередь сообщений. Уже запущенные внешние задачи могут продолжить работу.";
DeleteChatCleanup:"Provider history and project files stay intact. Syntra starts clearing local records and unused pasted images on the next launch.","История у провайдера и файлы проекта сохранятся. При следующем запуске Syntra начнёт очищать локальные записи и неиспользуемые вставленные изображения.";
KeepFiles:"Your project files will stay in place.","Файлы проекта останутся на месте.";
RemoveProject:"Remove project","Убрать проект";
RemoveWarning:"This removes the project from Syntra.","Проект исчезнет из Syntra.";
KeepHistory:"Projects with chat history move to the archive.","Проекты с историей чатов попадут в архив.";
ArchiveProject:"Archive project","В архив";
ConfirmDelete:"Confirm deletion","Подтвердить удаление";
ChangeIcon:"Choose icon","Выбрать значок";
ProjectIcon:"Project icon","Значок проекта";
DetectIcon:"Detect automatically","Определить автоматически";
RefreshIcon:"Refresh icon","Обновить значок";
ResetIcon:"Reset icon","Сбросить значок";
IconError:"Could not display the project icon. Try a smaller image.","Не удалось отобразить значок проекта. Выберите изображение поменьше.";
ImageDisplayFailed:"Could not display the image. Try opening a smaller copy.","Не удалось отобразить изображение. Откройте копию меньшего размера.";
IconMissing:"The saved project icon is missing. Use “Choose icon” in the project menu.","Сохранённый значок проекта не найден. В меню проекта нажмите «Выбрать значок».";
Tabs:"Tabs","Вкладки";
Pane:"Chat pane","Панель чата";
Resize:"Resize","Изменить размер";
Prev:"Previous tabs","Предыдущие вкладки";
More:"More tabs","Следующие вкладки";
Greeting:"How can I help?","Чем могу помочь?";
ShortPrompt:"Message…","Текст…";
ShortAsk:"Ask","Запрос";
Prompt:"Write a message…","Напишите сообщение…";
Attach:"Attach files","Прикрепить файлы";
Remove:"Remove attachment","Убрать вложение";
Send:"Send","Отправить";
Stop:"Stop","Остановить";
Steer:"Steer","Уточнить";
Project:"Project","Проект";
Target:"Target","Среда";
Local:"Local","Локально";
LocalShort:"PC","ПК";
ExtraHigh:"Extra high","Очень высокое";
ExtraHighShort:"Extra high","Оч. высокое";
Applied:"Currently applied","Применено сейчас";
Model:"Model","Модель";
Effort:"Effort","Усилие";
Permissions:"Permissions","Разрешения";
Ask:"Ask","Спрашивать";
Accept:"Accept edits","Принимать правки";
Plan:"Plan","План";
DraftTooLong:"The draft is larger than 1 MiB. Assistive tools see only its beginning and cannot replace it.","Черновик больше 1 МиБ. Средствам доступности видно только начало, заменить текст через них нельзя.";
Read:"Read only","Только чтение";
Default:"Default","По умолчанию";
ProviderDefault:"Provider default","По умолчанию у провайдера";
DefaultModelValue:"Provider default","Автоматически";
EnableProvider:"Enable a provider","Включить провайдера";
ModelUnavailable:"Model or effort unavailable","Модель или усилие недоступны";
ChooseModel:"Choose an available model or effort","Выберите доступную модель или усилие";
ModelSubstituted:"Recommended model not listed. Provider default selected","Рекомендуемой модели нет в списке. Выбрана модель провайдера по умолчанию";
ModelsLoading:"The model list is still loading. Try again in a moment.","Список моделей ещё загружается. Повторите через несколько секунд.";
ModelDiffers:"Recommended model not selected. Check the model before sending","Выбрана не рекомендуемая модель. Проверьте её перед отправкой";
AttachCancelled:"No project selected. The file was not attached.","Проект не выбран. Файл не прикреплён.";
AttachAfterProject:"Select a project. The file will then be attached to this draft.","Выберите проект. После этого файл прикрепится к черновику.";
DefaultModel:"Default model","Модель по умолчанию";
DefaultEffort:"Recommended","Рекомендуемое";
Full:"Full access","Полный доступ";
FullWarning:"The agent can run commands, change files outside the project and access the network without asking.","Агент сможет без подтверждения выполнять команды, менять файлы вне проекта и обращаться к сети.";
FullScope:"Host and project restrictions still apply.","Ограничения среды и проекта сохраняются.";
EnableFull:"Enable for this chat","Включить для этого чата";
FastUsage:"Fast · Higher usage","Fast · Повышенный расход";
Pending:"Applies to the next message","Со следующего сообщения";
Locked:"Fixed after the first message","После отправки изменить нельзя";
Choose:"Choose a project or a chat without a project","Выберите проект или чат без проекта";
WrongTarget:"An attachment belongs to another environment. Attach the file from this environment.","Вложение из другой среды. Прикрепите файл из текущей среды.";
Disabled:"Provider disabled in settings","Провайдер выключен в настройках";
Unsupported:"Provider does not support this action","Провайдер не поддерживает это действие";
WorkerPaused:"Limit reached","Лимит исчерпан";
WorkerIdle:"Idle","Ожидает";
Lost:"Connection lost","Связь прервана";
Stopped:"Stopped","Остановлено";
Running:"Running","В работе";
NextAttention:"Next chat needing attention","Следующий чат, требующий внимания";
WindowAttention:"Highlight the window for chat updates","Подсвечивать окно при событиях в чатах";
ChatFinished:"Finished","Завершено";
ChatFailed:"Failed","Ошибка";
ChatInterrupted:"Stopped when Syntra closed","Остановлено при закрытии Syntra";
Attention:"Needs a decision","Нужно решение";
NeedsReply:"Needs an answer","Нужен ответ";
NeedsPermission:"Needs approval","Нужно разрешение";
Review:"Review request","Проверить запрос";
Latest:"Jump to latest","К последнему";
Prompts:"Browse prompts","Просмотр запросов";
Workers:"Workers","Работники";
AllWorkers:"Agents and tasks by project","Агенты и задачи по проектам";
Background:"Background tasks","Фоновые задачи";
Agents:"Running agents","Активные агенты";
Finished:"Finished","Завершённые";
StopAgents:"Stop all agents","Остановить всех";
StopTasks:"Stop all tasks","Остановить все задачи";
ConfirmStop:"Confirm stop","Подтвердить остановку";
Main:"Main conversation","Основной чат";
Quota:"Usage limits","Лимиты";
ProcessUsage:"Process usage","Ресурсы процессов";
Refresh:"Refresh","Обновить";
Used:"used","использовано";
Left:"left","осталось";
Reset:"reset","сброс";
Resets:"resets","сброс";
ResetsIn:"resets in","сброс через";
Updated:"Updated","Обновлено";
Ago:"ago","назад";
Source:"Source","Источник";
NoData:"No data yet","Данных пока нет";
Unlimited:"Unlimited","Без ограничений";
SignedOut:"Sign in","Войдите в аккаунт";
Blocked:"Limit reached","Лимит исчерпан";
Hour:"h","ч";
Day:"d","д";
Minute:"m","м";
Theme:"Theme","Тема";
English:"English","English";
Russian:"Русский","Русский";
Language:"Language","Язык";
System:"System","Системная";
Dark:"Dark","Тёмная";
Light:"Light","Светлая";
TextSize:"Text size","Размер текста";
Enter:"Send with","Отправка";
Appearance:"Appearance","Внешний вид";
Copied:"Copied","Скопировано";
Providers:"Providers","Провайдеры";
On:"On","Вкл";
Off:"Off","Выкл";
Motion:"Reduce motion","Уменьшить движение";
Connect:"Connect","Подключить";
Reconnect:"Reconnect","Переподключиться";
Ready:"Ready","Готово";
Disconnected:"Connection lost.","Соединение прервано.";
Idle:"Not connected","Нет подключения";
Connecting:"Connecting…","Подключение…";
Checking:"Checking…","Проверка…";
OpeningFolder:"Opening project folder…","Открытие папки проекта…";
FolderTimeout:"Folder not confirmed. Select the project again.","Папка не подтверждена. Выберите проект снова.";
Discover:"Looking for the WSL distribution…","Поиск дистрибутива WSL…";
NoDistro:"WSL distribution unavailable","Дистрибутив WSL недоступен";
HostUnavailable:"Host unavailable","Среда недоступна";
HostMismatch:"Target identity changed","Среда изменилась";
StaleCatalogue:"Model list is out of date","Список моделей устарел";
Accounts:"Accounts","Аккаунты";
AccountChanged:"Account changed. Check models","Аккаунт сменился. Проверьте модели";
CliMissing:"CLI not found","CLI не найден";
WslProgram:"Absolute path to the CLI in WSL","Полный путь к CLI внутри WSL";
DesktopDetected:"Desktop detected","Обнаружено приложение";
IncompatibleCli:"Incompatible CLI","Несовместимый CLI";
CliForeign:"Windows CLI found in WSL","В WSL найден CLI Windows";
LoginRequired:"Sign-in required","Требуется вход";
CheckFailed:"CLI check failed","Сбой проверки CLI";
UnavailableModel:"Model unavailable","Модель недоступна";
ModelProviderNeeded:"No ZCode models yet","Модели ZCode не подключены";
ModelProviderHelp:"Sign in with Z.ai, or add a model provider with an API key in ZCode and check again.","Войдите через Z.ai или добавьте в ZCode провайдера моделей с ключом API и проверьте снова.";
ModelProviderHelpWsl:"In this environment, ZCode needs a model provider with an API key. Add one in ZCode here, then check again. A Z.ai account works only outside WSL.","В этой среде для ZCode нужен провайдер моделей с ключом API. Добавьте его в ZCode здесь и проверьте снова. Аккаунт Z.ai работает только вне WSL.";
ModelProviderGuide:"How to add a provider in ZCode…","Как добавить провайдера в ZCode…";
CheckAgain:"Check again","Проверить снова";
PickModel:"Choose model","Выбрать модель";
LastKnown:"last known","последняя";
UnverifiedModel:"Model not verified","Модель не проверена";
Login:"Sign in on this target, then reconnect","Войдите в этой среде и переподключитесь";
LoginThenCheck:"Sign in on this target, then check sign-in","Войдите в этой среде и проверьте вход";
Notifications:"Notifications","Уведомления";
SignIn:"Sign in","Войти";
CheckLogin:"Check sign-in","Проверить вход";
PowerShellLogin:"Run the command in PowerShell, then check sign-in","Выполните команду в PowerShell и проверьте вход";
RunInWsl:"Run in this WSL terminal","Выполните в терминале этой WSL";
CopyPowerShell:"Copy for PowerShell","Копировать для PowerShell";
Setup:"Check installation","Проверить установку";
Install:"The program is not installed here, or its folder is not in PATH","Программа здесь не установлена, или её папки нет в PATH";
Foreign:"Install the Linux CLI inside WSL. Windows executable found","Установите Linux-версию CLI в WSL. Найден файл Windows";
Missing:"Not found","Не найдено";
Clipboard:"Could not write to the clipboard. Try copying again.","Не удалось записать данные в буфер обмена. Повторите копирование.";
ClipboardRead:"Could not read the clipboard. Try pasting again.","Не удалось прочитать буфер обмена. Повторите вставку.";
ClipboardNull:"Cannot copy text containing a null character. Select a different passage.","В тексте есть нулевой символ. Выберите другой фрагмент для копирования.";
NoSystemDialog:"The system file dialog did not open or stopped responding. Check that xdg-desktop-portal and a file chooser for your desktop, such as xdg-desktop-portal-gtk, are installed, then try again.","Системный диалог выбора файлов не открылся или перестал отвечать. Проверьте, что установлены xdg-desktop-portal и модуль выбора файлов для вашей среды, например xdg-desktop-portal-gtk, затем повторите попытку.";
FolderBusy:"64 folder requests pending. Wait for a folder to open.","Уже открываются 64 папки. Дождитесь открытия одной из них.";
PasteLost:"The field you pasted into was closed. Nothing was pasted.","Поле, в которое вы вставляли данные, закрыто. Ничего не вставлено.";
Composing:"Finish composing the text first.","Сначала завершите ввод текста.";
PastePending:"Finish selecting files or pasting from the clipboard before sending.","Перед отправкой завершите выбор файлов или вставку из буфера обмена.";
ChatLocked:"After the first message, start a new chat to change the project, environment or provider.","После первого сообщения сменить проект, среду или провайдера можно в новом чате.";
WaitAttachments:"Wait for the attachments to finish loading.","Дождитесь подготовки вложений.";
ResendChanged:"Chat state changed. Nothing sent. Review the chat before resending.","Состояние чата изменилось. Ничего не отправлено. Проверьте чат перед повторной отправкой.";
Empty:"No results","Совпадений нет";
Save:"Save","Сохранить";
SplitRight:"Split right","Разделить вправо";
ZoomPane:"Maximize pane","Развернуть панель";
RestorePanes:"Restore panes","Вернуть панели";
SplitDown:"Split down","Разделить вниз";
Reopen:"Reopen closed tab","Вернуть вкладку";
Copy:"Copy","Копировать";
Quote:"Quote in reply","Цитировать в ответе";
QuoteChanged:"Chat or selection changed. Select the text again.","Чат или выделение изменились. Выделите текст заново.";
QuoteDraft:"Draft changed. Open the menu again.","Черновик изменился. Откройте меню заново.";
QuoteIme:"Finish typing with the IME before quoting.","Завершите ввод через IME перед цитированием.";
QuoteMissing:"Part of the selection is not loaded. Select a smaller passage.","Выделение загружено не целиком. Выберите меньший фрагмент.";
QuoteLimit:"Select up to 64 KiB and 128 blocks to quote.","Для цитаты выберите до 64 КиБ и 128 блоков.";
QuoteEmpty:"Select text to quote.","Выделите текст для цитирования.";
Paste:"Paste","Вставить";
Cut:"Cut","Вырезать";
All:"Select all","Выделить всё";
Undo:"Undo","Отменить";
Redo:"Redo","Повторить";
TooMany:"Up to 64 attachments per message. Send the rest separately.","Не более 64 вложений в сообщении. Отправьте остальные отдельно.";
Attaching:"Preparing attachments…","Подготовка вложений…";
Attachments:"Attachments","Вложения";
Preview:"Preview","Просмотр";
Truncated:"Only the beginning is shown","Показано только начало";
PreviewError:"Preview unavailable","Просмотр недоступен";
PreviewEmpty:"The file is empty. There is no text to display.","Файл пуст. В нём нет текста для просмотра.";
PreviewBinary:"This file contains binary data. Open it in an app that supports this format.","В файле есть двоичные данные. Откройте его в приложении, поддерживающем этот формат.";
Reveal:"Reveal in folder","Показать в папке";
CopyPath:"Copy path","Копировать путь";
CopyUrl:"Copy link","Копировать ссылку";
CopyImage:"Copy image","Копировать изображение";
SaveAs:"Save as…","Сохранить как…";
Open:"Open","Открыть";
Outside:"Open outside the project?","Открыть за пределами проекта?";
Loading:"Loading history…","Загрузка истории…";
Reload:"Load history again","Загрузить историю снова";
Waiting:"Waiting for delivery","Ожидание доставки";
UnsupportedStop:"This provider cannot interrupt the current turn","Провайдер не поддерживает остановку этого хода";
}
use Label::*;
impl Lang {
    pub fn language_name(self, language: Language) -> &'static str {
        self.t(match language {
            Language::System => System,
            Language::English => English,
            Language::Russian => Russian,
        })
    }

    pub fn with_count(self, key: Label, count: usize) -> String {
        self.t(key).replace("{count}", &count.to_string())
    }

    pub fn plural(self, n: usize) -> usize {
        if !self.0 {
            return usize::from(n != 1);
        }
        match (n % 10, n % 100) {
            (1, r) if r != 11 => 0,
            (2..=4, r) if !(12..=14).contains(&r) => 1,
            _ => 2,
        }
    }

    pub fn token_count(self, value: u64) -> String {
        let digits = value.to_string();
        let mut out = String::new();
        for (i, c) in digits.chars().enumerate() {
            if i > 0 && (digits.len() - i).is_multiple_of(3) {
                out.push(if self.0 { '\u{a0}' } else { ',' });
            }
            out.push(c);
        }
        out
    }

    pub fn decimal_separator(self) -> char {
        if self.0 {
            ','
        } else {
            '.'
        }
    }

    pub fn fixed_decimal(self, value: f64) -> String {
        let number = format!("{value:.1}");
        if self.0 {
            number.replace('.', ",")
        } else {
            number
        }
    }

    pub fn decimal(self, value: f64) -> String {
        let mut number = self.fixed_decimal(value);
        if number.ends_with(".0") || number.ends_with(",0") {
            number.truncate(number.len() - 2);
        }
        number
    }

    pub fn date(self, local: i64, year: bool, out: &mut String) {
        let day = local.div_euclid(86_400_000) + 719468;
        let era = day.div_euclid(146097);
        let days = day.rem_euclid(146097);
        let y = (days - days / 1460 + days / 36524 - days / 146096) / 365;
        let doy = days - (365 * y + y / 4 - y / 100);
        let m = (5 * doy + 2) / 153;
        let d = doy - (153 * m + 2) / 5 + 1;
        let month = if m < 10 { m + 3 } else { m - 9 };
        let y = y + era * 400 + i64::from(month < 3);
        let _ = match (self.0, year) {
            (true, true) => write!(out, "{d:02}.{month:02}.{y}"),
            (false, true) => write!(out, "{y}-{month:02}-{d:02}"),
            (true, false) => write!(out, "{d:02}.{month:02}"),
            (false, false) => write!(out, "{month:02}-{d:02}"),
        };
    }

    pub fn clock(self, local: i64, now: i64) -> String {
        let mut out = String::new();
        if local.div_euclid(86_400_000) != now.div_euclid(86_400_000) {
            self.date(local, false, &mut out);
            out.push(' ');
        }
        let minutes = local.div_euclid(60_000).rem_euclid(1440);
        let _ = write!(out, "{:02}:{:02}", minutes / 60, minutes % 60);
        out
    }

    pub fn pick(self, text: &str) -> std::borrow::Cow<'_, str> {
        syntra_core::phrase::pick(text, self.0)
    }
    pub fn image_reason(self, error: &str) -> std::borrow::Cow<'_, str> {
        let detail = match error {
            "TooLarge" => phrase!("Reduce the image resolution or choose a smaller file.", "Уменьшите разрешение или выберите файл поменьше."),
            "NotFound" | "Missing" => phrase!("The image file was not found. Check if it was moved.", "Файл изображения не найден. Проверьте, не переместили ли его."),
            "InvalidData" => phrase!("The image data is invalid. Export a new copy.", "Не удалось прочитать данные изображения. Сохраните новую копию."),
            "Unsupported" => phrase!("Choose a PNG, JPEG, GIF, WebP or ICO file.", "Выберите файл PNG, JPEG, GIF, WebP или ICO."),
            _ if error.contains('\u{1e}') && error.contains('\u{1f}') => error,
            _ => phrase!("Check the source file and read permissions.", "Проверьте исходный файл и права на чтение."),
        };
        self.pick(detail)
    }
    pub fn count(self, k: WorkerKind, n: usize) -> String {
        let forms = match (self.0, k) {
            (false, WorkerKind::Agent) => ["agent", "agents", "agents"],
            (false, WorkerKind::Task) => ["task", "tasks", "tasks"],
            (true, WorkerKind::Agent) => ["агент", "агента", "агентов"],
            (true, WorkerKind::Task) => ["задача", "задачи", "задач"],
        };
        let i = self.plural(n);
        format!("{n} {}", forms[i])
    }
    pub fn target(self, target: &Target) -> String {
        let label = match target {
            Target::Local => self.t(Local).into(),
            Target::Wsl(w) => format!("WSL · {}@{}", w.user, w.distro),
        };
        self.pick(&label).into_owned()
    }
    pub fn asks_by_policy(provider: ProviderKind) -> bool {
        provider.uses_cli_policy() && provider != ProviderKind::Kimi
    }
    pub fn provider_permission(self, provider: ProviderKind, mode: PermissionMode) -> &'static str {
        if Self::asks_by_policy(provider) && mode == PermissionMode::Ask {
            if self.0 {
                "По правилам CLI"
            } else {
                "CLI policy"
            }
        } else {
            self.permission(mode)
        }
    }
    pub fn permission(self, p: PermissionMode) -> &'static str {
        self.t(match p {
            PermissionMode::Auto => return if self.0 { "Авто" } else { "Auto" },
            PermissionMode::Full => Full,
            PermissionMode::Ask => Ask,
            PermissionMode::AcceptEdits => Accept,
            PermissionMode::ReadOnly => Read,
            PermissionMode::Plan => Plan,
        })
    }
    pub fn offer_button(self, provider: Option<ProviderKind>, request: &ApprovalRequest, option: &ApprovalOption) -> String {
        if provider != Some(ProviderKind::Kimi) {
            return self.approval_button(option);
        }
        let own = option.detail.as_deref().map(str::trim).filter(|name| !name.is_empty());
        if let Some(name) = own.filter(|_| plan(&request.subject).is_some()) {
            let known = match name.to_ascii_lowercase().as_str() {
                "approve" => phrase!("Approve", "Одобрить"),
                "revise" => phrase!("Revise", "Доработать"),
                "reject and exit" => phrase!("Reject and exit", "Отклонить и выйти"),
                _ => return name.to_owned(),
            };
            return self.pick(known).into_owned();
        }
        if option.kind == ApprovalChoice::AllowSession {
            let exact = match request.subject {
                ApprovalSubject::Command { .. } => phrase!("Allow this exact command in this chat", "Разрешить именно эту команду в этом чате"),
                ApprovalSubject::Edit { .. } => phrase!("Allow changes to this exact path in this chat", "Разрешить правки именно по этому пути в этом чате"),
                _ => phrase!("Allow this exact action in this chat", "Разрешить именно это действие в этом чате"),
            };
            return self.pick(exact).into_owned();
        }
        let label = self.approval_button(option);
        let repeated = request.options.iter().filter(|other| self.approval_button(other) == label).count() > 1;
        own.filter(|_| repeated).map_or(label, str::to_owned)
    }

    pub fn approval_button(self, option: &ApprovalOption) -> String {
        let label = match &option.kind {
            ApprovalChoice::AllowOnce => phrase!("Allow once", "Разрешить один раз"),
            ApprovalChoice::AllowSession | ApprovalChoice::Grant { whole_session: true, .. } => phrase!("Allow in this chat", "Разрешить в этом чате"),
            ApprovalChoice::Grant { whole_session: false, .. } => phrase!("Allow for this turn", "Разрешить на этот ход"),
            ApprovalChoice::AllowRule { rule } => match option.detail.as_deref().and_then(|d| d.strip_prefix(rule)) {
                Some(" (localSettings)") => phrase!("Always allow in this project", "Всегда разрешать в проекте"),
                Some(" (projectSettings)") => phrase!("Allow for the whole team", "Разрешить для всей команды"),
                Some(" (userSettings)") => phrase!("Allow in all projects", "Разрешить во всех проектах"),
                Some(" (session)") => phrase!("Allow in this chat", "Разрешить в этом чате"),
                _ => phrase!("Allow rule", "Разрешить правило"),
            },
            ApprovalChoice::AllowMode { mode, .. } if mode == "allow" => phrase!("Allow host", "Разрешить доступ"),
            ApprovalChoice::AllowMode { mode, .. } if mode == "deny" => phrase!("Block host", "Запретить доступ"),
            ApprovalChoice::AllowMode { mode, .. } if mode == "acceptEdits" => phrase!("Allow edits", "Разрешить правки"),
            ApprovalChoice::AllowMode { .. } => phrase!("Change mode", "Изменить режим"),
            ApprovalChoice::Deny if option.id == "cancel" && option.detail.is_none() => phrase!("Cancel", "Отменить"),
            ApprovalChoice::Deny => phrase!("Deny", "Отклонить"),
            ApprovalChoice::DenyAlways => phrase!("Always deny", "Всегда отклонять"),
            ApprovalChoice::DenyAndStop => phrase!("Deny and stop", "Отклонить и остановить"),
            ApprovalChoice::Answer => phrase!("Answer", "Ответить"),
        };
        self.pick(label).into_owned()
    }

    pub fn permission_help(self, mode: PermissionMode) -> &'static str {
        let (en, ru) = match mode {
            PermissionMode::Ask => ("The provider may ask before editing files or running commands.", "Провайдер может запросить разрешение на правку файлов или запуск команд."),
            PermissionMode::AcceptEdits => ("Accept file edits automatically. Commands may still need approval.", "Принимать правки файлов автоматически. Для команд может понадобиться разрешение."),
            PermissionMode::Plan => ("Explore the project and propose a plan before editing.", "Изучить проект и предложить план до внесения правок."),
            PermissionMode::ReadOnly => ("Read files without changing them.", "Читать файлы без внесения изменений."),
            PermissionMode::Auto => ("The CLI can approve routine actions. Consequential actions may still need your approval.", "CLI может разрешать обычные действия автоматически. Для ответственных действий может понадобиться ваше разрешение."),
            PermissionMode::Full => return self.t(FullWarning),
        };
        if self.0 {
            ru
        } else {
            en
        }
    }
    pub fn provider_permission_help(self, provider: ProviderKind, mode: PermissionMode) -> &'static str {
        if provider != ProviderKind::Kimi {
            return self.permission_help(mode);
        }
        let (en, ru) = match mode {
            PermissionMode::Ask => ("Reads files and runs read-only commands. Asks before edits and other commands.", "Читает файлы и выполняет команды только для чтения. Спрашивает перед правками и другими командами."),
            PermissionMode::Plan => ("Explores and proposes a plan. After you approve it, Kimi switches to Ask for approval.", "Изучает проект и предлагает план. После одобрения Kimi перейдёт в режим запроса разрешений."),
            PermissionMode::Auto => ("Runs tools and edits without asking. Still asks questions, shows plans and confirms dangerous deletions.", "Запускает инструменты и правит файлы без запроса. Задаёт вопросы, показывает планы и подтверждает опасное удаление."),
            PermissionMode::Full => ("Runs unattended. Kimi never asks, not even questions or plan approval.", "Работает без участия человека. Kimi ни о чём не спрашивает, даже вопросы и план."),
            _ => return self.permission_help(mode),
        };
        if self.0 {
            ru
        } else {
            en
        }
    }

    pub fn option(self, option: &ApprovalOption) -> String {
        let say = |text: &str| self.pick(text).into_owned();
        let detail = option.detail.as_deref();
        let scoped = detail.and_then(|d| d.strip_suffix(')')).and_then(|d| d.rsplit_once(" (")).and_then(|(what, place)| Some((what, lifetime(place)?)));
        let name = match (&option.kind, scoped) {
            (ApprovalChoice::AllowMode { mode, destination }, _) if matches!(mode.as_str(), "allow" | "deny") => format!("{} · {destination}", self.approval_button(option)),
            (ApprovalChoice::AllowMode { mode, destination }, _) => {
                let place = lifetime(destination).unwrap_or(destination);
                return match mode.as_str() {
                    "acceptEdits" => format!("{} {}", say(phrase!("Allow edits without asking", "Разрешать правки без вопросов")), say(place)),
                    other => format!("{} {other} {}", say(phrase!("Allow mode", "Разрешить режим")), say(place)),
                };
            }
            (ApprovalChoice::AllowSession | ApprovalChoice::AllowRule { .. }, Some((what, place))) => return format!("{} {} {}", say(phrase!("Allow", "Разрешить")), say(what), say(place)),
            (ApprovalChoice::AllowOnce, _) => say(phrase!("Allow once", "Разрешить один раз")),
            (ApprovalChoice::AllowSession, _) => say(phrase!("Allow in this chat", "Разрешить в этом чате")),
            (ApprovalChoice::AllowRule { rule }, _) => format!("{} {}", say(phrase!("Allow rule", "Разрешить правило")), say(rule)),
            (ApprovalChoice::Grant { access, whole_session }, _) => format!("{} · {}", say(access), say(if *whole_session { phrase!("For this chat", "Для этого чата") } else { phrase!("Once", "Один раз") })),
            (ApprovalChoice::Deny, _) => say(phrase!("Deny", "Отклонить")),
            (ApprovalChoice::DenyAlways, _) => say(phrase!("Always deny", "Всегда отклонять")),
            (ApprovalChoice::DenyAndStop, _) => say(phrase!("Deny and stop", "Отклонить и остановить")),
            (ApprovalChoice::Answer, _) => say(phrase!("Answer", "Ответить")),
        };
        match detail {
            Some(detail) => format!("{name} · {}", say(detail)),
            None => name,
        }
    }
}

pub(crate) fn plan(subject: &ApprovalSubject) -> Option<&str> {
    match subject {
        ApprovalSubject::Tool { name, input } if name == "ExitPlanMode" && !input.trim().is_empty() && !input.trim_start().starts_with('{') => Some(input),
        _ => None,
    }
}

fn lifetime(destination: &str) -> Option<&'static str> {
    Some(match destination {
        "session" => phrase!("in this chat", "в этом чате"),
        "localSettings" => phrase!("always in this project", "всегда в этом проекте"),
        "projectSettings" => phrase!("always in this project, for everyone", "всегда в этом проекте, для всех"),
        "userSettings" => phrase!("always, in every project", "всегда, во всех проектах"),
        _ => return None,
    })
}
