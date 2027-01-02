use crate::frame::FrameError;
use crate::proto::{HostError, HostErrorKind};
use std::{fmt, io};
use syntra_core::{git, phrase};

pub(crate) const AGY_WITHOUT_ACP: &str = "agy without acp ";

impl From<io::Error> for HostError {
    fn from(error: io::Error) -> Self {
        use io::ErrorKind::*;
        let (kind, reason) = match error.kind() {
            NotFound => (HostErrorKind::NotFound, "file not found"),
            AlreadyExists => (HostErrorKind::AlreadyExists, "destination exists"),
            PermissionDenied => (HostErrorKind::PermissionDenied, "access denied"),
            StorageFull | QuotaExceeded => (HostErrorKind::Io, "storage full"),
            ReadOnlyFilesystem => (HostErrorKind::Io, "read-only filesystem"),
            IsADirectory => (HostErrorKind::Io, "not a regular file"),
            NotADirectory => (HostErrorKind::Io, "not a folder"),
            InvalidFilename | InvalidInput => (HostErrorKind::Io, "invalid file or argument"),
            InvalidData => (HostErrorKind::Io, "invalid input data"),
            UnexpectedEof => (HostErrorKind::Io, "incomplete input"),
            TimedOut => (HostErrorKind::Io, "command timed out"),
            BrokenPipe | NotConnected | ConnectionReset | ConnectionAborted => (HostErrorKind::Io, "host disconnected"),
            OutOfMemory => (HostErrorKind::Io, "not enough memory"),
            _ => (HostErrorKind::Io, "host I/O"),
        };
        Self::new(kind, reason)
    }
}

impl From<FrameError> for HostError {
    fn from(error: FrameError) -> Self {
        match error {
            FrameError::Magic | FrameError::Version => Self::new(HostErrorKind::Unsupported, "incompatible host protocol"),
            FrameError::Io(_) | FrameError::Truncated => Self::new(HostErrorKind::Io, "host disconnected"),
            FrameError::Length(_) => Self::new(HostErrorKind::Io, "invalid host frame size"),
            FrameError::Codec(_) | FrameError::Trailing | FrameError::Poisoned => Self::new(HostErrorKind::Io, "invalid host frame"),
        }
    }
}

impl fmt::Display for HostError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(version) = self.message.strip_prefix(AGY_WITHOUT_ACP) {
            return write!(f, phrase!("Antigravity CLI {0} has no ACP mode (agy acp), which Syntra needs. Update agy, then check again.", "В Antigravity CLI {0} нет режима ACP (agy acp), который нужен Syntra. Обновите agy и проверьте снова."), version);
        }
        f.write_str(match self.message.as_str() {
            "opencode not found on PATH" => phrase!("Install OpenCode or select its executable in this environment.", "Установите OpenCode или выберите исполняемый файл в этой среде."),
            "opencode profile busy" => phrase!("Another Syntra server is using this OpenCode profile. Finish its work and check again.", "Этот профиль OpenCode уже использует другой сервер Syntra. Дождитесь завершения работы и повторите проверку."),
            "opencode service registered" => phrase!("OpenCode has a registered service. Stop it through OpenCode before starting the Syntra server.", "Зарегистрирована служба OpenCode. Остановите её через OpenCode перед запуском сервера Syntra."),
            "opencode profile mismatch" => phrase!("OpenCode reported a different profile. Check XDG_STATE_HOME and reconnect.", "OpenCode сообщил о другом профиле. Проверьте XDG_STATE_HOME и подключитесь снова."),
            "opencode custom database" => {
                phrase!("A custom OPENCODE_DB prevents Syntra from verifying exclusive access. Use an environment with the default database.", "Из-за настройки OPENCODE_DB нельзя подтвердить монопольный доступ. Выберите среду со стандартной базой OpenCode.")
            }
            "opencode port" => phrase!("The local OpenCode port is unavailable. Check loopback access and try again.", "Локальный порт OpenCode недоступен. Проверьте доступ к 127.0.0.1 и повторите попытку."),
            "opencode startup timeout" => phrase!("OpenCode did not become ready in 18 seconds. Check CLI startup and try again.", "OpenCode не ответил за 18 секунд. Проверьте запуск CLI и повторите попытку."),
            "opencode profile unavailable" => phrase!("Cannot lock the OpenCode profile. Check directory access in this environment.", "Не удалось заблокировать профиль OpenCode. Проверьте доступ к папке в этой среде."),
            "opencode authentication" => phrase!("OpenCode failed private server authentication. Verify the CLI version and reconnect.", "Ошибка авторизации на локальном сервере OpenCode. Проверьте версию CLI и подключитесь снова."),
            "opencode probe" => {
                phrase!("OpenCode 2.7.0 or later is required. Check opencode --version in this environment.", "Требуется OpenCode 2.7.0 или новее. Проверьте opencode --version в выбранной среде.")
            }
            "opencode protocol" => phrase!("Incompatible OpenCode API. Use OpenCode 2.7.0 or later.", "Несовместимый API OpenCode. Используйте OpenCode 2.7.0 или новее."),
            "opencode unavailable" => phrase!("OpenCode did not start a local server. Check the installation and available loopback ports.", "OpenCode не запустил локальный сервер. Проверьте установку и доступность локальных портов."),
            "CLI maintenance requires host protocol 7" => phrase!("Update the Syntra helper to check CLI versions.", "Обновите помощник Syntra для проверки версий CLI."),
            "review base unavailable" => {
                phrase!("Could not find the commit to compare with. The project needs a main or master branch that shares history with the current one.", "Не удалось определить коммит для сравнения. В проекте нужна ветка main или master с общей историей.")
            }
            "file not found" => phrase!("File or folder not found. Check whether it was moved or deleted.", "Файл или папка не найдены. Проверьте, не переместили ли их или не удалили."),
            "working folder unavailable" => phrase!("Cannot open the working folder. Check its location and permissions in the selected environment.", "Рабочая папка недоступна. Проверьте её расположение и права в выбранной среде."),
            "storage full" => phrase!("No space left. Free space on the destination drive or check your quota.", "Нет места для записи. Освободите место на целевом диске или проверьте квоту."),
            "read-only filesystem" => phrase!("The destination is read-only. Choose a writable folder.", "Диск доступен только для чтения. Выберите папку с правом записи."),
            "not a regular file" => phrase!("The selection is not a regular file. Select a file instead of a folder or device.", "Выберите обычный файл. Папки и устройства не подходят."),
            "not a folder" => phrase!("Part of the path points to a file. Choose an existing folder.", "Часть пути указывает на файл. Выберите существующую папку."),
            "invalid file or argument" => phrase!("Invalid file name or argument. Check the name and command options.", "Неверное имя файла или аргумент. Проверьте имя и параметры команды."),
            "invalid input data" | "incomplete input" => phrase!("Input is incomplete or unreadable. Check the file format and contents.", "Данные неполные или не читаются. Проверьте формат и содержимое файла."),
            "not enough memory" => phrase!("The host ran out of memory. Close unused apps in the selected environment.", "Исполнителю не хватает памяти. Закройте лишние программы в выбранной среде."),
            "invalid file search" => phrase!("Search requires a local project path and a query up to 512 bytes. Check the folder and shorten the query.", "Для поиска нужна локальная папка проекта и запрос до 512 байт. Проверьте папку и сократите запрос."),
            "file index unavailable" => phrase!("The project file index is unavailable. Restart Syntra to rebuild it.", "Индекс файлов проекта недоступен. Перезапустите Syntra, чтобы создать его заново."),
            "ignore rules exceeded the search budget" => phrase!("Too many ignore rules to search this folder. Narrow the search or simplify the ignore files.", "Слишком много правил исключения. Выберите вложенную папку или упростите файлы исключений."),
            "upload exceeds 64 MiB" => phrase!("The file exceeds the 64 MiB transfer limit. Choose a smaller file.", "Файл превышает лимит передачи в 64 МиБ. Выберите файл поменьше."),
            "upload interrupted or queue full" | "invalid upload offset or size" => phrase!("File transfer was interrupted. Check the source file and the connection.", "Передача файла прервана. Проверьте исходный файл и подключение."),
            "non-Unicode path" | "non-Unicode executable path" => phrase!("The path is not valid Unicode. Rename the file or folder.", "Путь не представим в Юникоде. Переименуйте файл или папку."),
            "git not found on PATH" | "git.exe not found on PATH" => phrase!("Git was not found. Install Git in the selected environment and check PATH.", "Git не найден. Установите Git в выбранной среде и проверьте PATH."),
            "node not found on PATH" => phrase!("The launcher needs Node.js. Install it in the selected environment and check PATH.", "Для запуска нужен Node.js. Установите его в выбранной среде и проверьте PATH."),
            "agy desktop only" => phrase!("Antigravity was detected without its CLI. Install agy in this environment, then check again.", "Обнаружено приложение Antigravity без CLI. Установите agy в этой среде и повторите проверку."),
            "agy not found on PATH" => phrase!("Antigravity CLI was not found. Install agy or select its executable.", "Antigravity CLI не найден. Установите agy или укажите путь к исполняемому файлу."),
            "agy history unavailable" => phrase!("Antigravity CLI did not provide session history. Check its ACP support.", "Antigravity CLI не предоставил историю чатов. Проверьте поддержку ACP."),
            "agy history sign in" => phrase!("Sign in to Antigravity CLI in this environment, then refresh the list.", "Войдите в Antigravity CLI в этой среде и обновите список."),
            "qwen not found on PATH" => phrase!("Qwen Code was not found. Install qwen or select its executable.", "Qwen Code не найден. Установите qwen или укажите путь к исполняемому файлу."),
            "kimi not found on PATH" => phrase!("Kimi Code was not found. Install kimi or select its executable.", "Kimi Code не найден. Установите kimi или укажите путь к исполняемому файлу."),
            "kimi legacy" => phrase!("This kimi is the old Kimi CLI (kimi-cli on Python), which Syntra does not support. Install Kimi Code.", "Найдена старая программа Kimi CLI (kimi-cli на Python). Syntra её не поддерживает. Установите Kimi Code."),
            "kimi incompatible" => phrase!("Kimi Code did not report its version. Check the installation; npm installations need Node.js 24.15 or later.", "Kimi Code не сообщил свою версию. Проверьте установку; для установки через npm нужен Node.js 24.15 или новее."),
            "provider access unreadable" => phrase!("Kimi Code returned an unknown provider list. Update Kimi Code and try again.", "Kimi Code вернул непонятный список провайдеров. Обновите Kimi Code и повторите попытку."),
            "qwen incompatible" => phrase!("Check the Qwen Code CLI version (0.36.0 or later) and Node.js 22+ for npm installations.", "Проверьте версию Qwen Code CLI (0.36.0 или новее) и Node.js 22+ для установок через npm."),
            "qwen daemon startup failed" => phrase!(
                "Qwen Code could not start a local authenticated server. Check workspace access and update the CLI for qwen serve --require-auth.",
                "Не удалось запустить локальный сервер Qwen Code с авторизацией. Проверьте доступ к рабочей папке и обновите CLI для поддержки qwen serve --require-auth."
            ),
            "qwen daemon not running" => phrase!("No Syntra Qwen Code daemon is running for this folder and installation. Select Auto to start one.", "Для этой папки и установки нет запущенного сервера Qwen Code под управлением Syntra. Выберите «Авто» для запуска."),
            "qwen external daemon unverified" => phrase!(
                "Syntra cannot verify the owner and profile of an external Qwen Code server. Select Auto or Managed by Syntra.",
                "Syntra не может проверить владельца и профиль внешнего сервера Qwen Code. Выберите автоматический запуск или управление через Syntra."
            ),
            "qwen daemon capacity" => phrase!("Qwen Code server limit reached. Disconnect unused Qwen Code sessions.", "Достигнут лимит серверов Qwen Code. Отключите неиспользуемые сеансы Qwen Code."),
            "zcode desktop only" => phrase!(
                "ZCode Desktop was found without a usable Agent CLI. Select a compatible zcode.cjs and install Node.js 24 in this environment.",
                "Обнаружен ZCode Desktop без подходящего Agent CLI. Укажите совместимый zcode.cjs и установите Node.js 24 в этой среде."
            ),
            "zcode not found on PATH" => phrase!("ZCode Agent CLI was not found. Select a compatible ZCode launcher or zcode.cjs.", "ZCode Agent CLI не найден. Укажите совместимую программу запуска ZCode или zcode.cjs."),
            "zcode incompatible" => phrase!("ZCode Agent CLI could not start. Check its runtime files and Node.js 24, then check again.", "Не удалось запустить ZCode Agent CLI. Проверьте файлы среды выполнения и Node.js 24, затем повторите проверку."),
            "zcode history unavailable" => phrase!("ZCode did not provide read-only session history. Check the Agent CLI version.", "ZCode не предоставил историю для чтения. Проверьте версию Agent CLI."),
            "claude desktop only" => {
                phrase!("Claude Desktop detected. Install Claude Code CLI with stream-json support in this environment, then check again.", "Обнаружен Claude Desktop. Установите Claude Code CLI с поддержкой stream-json в этой среде и повторите проверку.")
            }
            "codex desktop only" => phrase!("Desktop detected. Install Codex CLI with app-server support in this environment, then check again.", "Обнаружено настольное приложение. Установите Codex CLI с поддержкой app-server в этой среде и повторите проверку."),
            "incompatible provider executable" => phrase!("The file is not a compatible CLI or did not respond. Check the installation and PATH, then try again.", "Файл не является совместимым CLI или не ответил. Проверьте установку и PATH, затем повторите проверку."),
            "invalid provider override" => {
                phrase!("The configured CLI path is invalid or incompatible. Set an absolute executable path in the selected environment.", "Заданный путь к CLI недействителен или программа несовместима. Укажите абсолютный путь к исполняемому файлу в выбранной среде.")
            }
            "codex not found on PATH" => phrase!("Codex CLI was not found. Install it in the selected environment and check PATH.", "Codex CLI не найден. Установите его в выбранной среде и проверьте PATH."),
            "claude not found on PATH" => phrase!("Claude Code was not found. Install it in the selected environment and check PATH.", "Claude Code не найден. Установите его в выбранной среде и проверьте PATH."),
            "program not found on PATH" => phrase!("Cannot find the program. Check its installation and PATH in the selected environment.", "Программа не найдена. Проверьте установку и PATH в выбранной среде."),
            "Windows executable in Linux" => phrase!("The launcher targets Windows. Install the Linux CLI in this environment.", "Файл запуска предназначен для Windows. Установите CLI для Linux в этой среде."),
            "missing native program" => phrase!("The launcher did not resolve to a Windows executable. Check the CLI installation.", "Не удалось найти программу Windows по файлу запуска. Проверьте установку CLI."),
            "interpreter recursion" | "complex executable wrapper" | "expected ELF or interpreter directive" => {
                phrase!("Unsupported Linux launcher. Install a native Linux CLI or check its interpreter.", "Формат запуска в Linux не поддерживается. Установите CLI для Linux или проверьте интерпретатор.")
            }
            "invalid environment key" | "invalid PATH" => phrase!("The launch environment is invalid. Check variable names and PATH.", "Неверные переменные окружения. Проверьте имена переменных и PATH."),
            "Git worktree unavailable" => phrase!("Cannot locate a Git worktree. Check that the selected folder belongs to a repository.", "Не найдена рабочая копия Git. Проверьте, что выбранная папка входит в репозиторий."),
            "Git worktree creation failed" => phrase!("Git could not create the worktree. Check HEAD and write access to the parent folder.", "Git не создал рабочую копию. Проверьте наличие коммита HEAD и права на запись в родительской папке."),
            "Git worktree unfinished" => git::COPY_UNFINISHED,
            "Git worktree has existing files" => git::COPY_CONFLICT,
            "Git branch without worktree" => git::COPY_BRANCH_ONLY,
            "Git worktree created with errors" => git::COPY_FAILED,
            "Git worktree timed out" => git::COPY_TIMED_OUT,
            "Git branch exists" => git::BRANCH_EXISTS,
            "invalid branch name" => phrase!("Git does not accept this branch name. Use letters, digits, dots, dashes, underscores and slashes.", "Git не примет такое имя ветки. Используйте буквы, цифры, точки, дефисы, подчёркивания и косую черту."),
            "Git worktree incomplete" => {
                phrase!("Git has not finished this copy, so files are missing. It cannot be connected.", "Git не закончил эту копию, часть файлов отсутствует. Подключить её нельзя.")
            }

            "Git command failed" => phrase!("Git returned an error. Check repository access and run git status in the selected environment.", "Git завершился с ошибкой. Проверьте доступ к репозиторию и выполните git status в выбранной среде."),
            "invalid or changed Git selection" => phrase!("The Git selection changed or is no longer available. Refresh changes and select it again.", "Выбранные данные Git изменились или недоступны. Обновите список изменений и повторите выбор."),
            "Git cache unavailable" => phrase!("The Git status cache is unavailable. Restart Syntra to reload it.", "Кэш состояния Git недоступен. Перезапустите Syntra для его обновления."),
            "too many workspaces" => phrase!("Git can check up to 64 folders with paths up to 8192 bytes. Reduce the selection.", "Git может проверить до 64 папок с путями до 8192 байт. Сократите список."),
            "too many worktrees" => phrase!("The worktree list exceeds 128 entries or 128 KiB. Check the list with git worktree list.", "Список рабочих копий превышает 128 записей или 128 КиБ. Проверьте его командой git worktree list."),
            "invalid Git filter" | "invalid Git filters" => phrase!("Syntra cannot validate the Git filters. Check filter names and configuration.", "Не удалось проверить фильтры Git. Проверьте их имена и настройки."),
            "too many Git settings" => phrase!("Git configuration exceeds the 4 MiB read limit. Check the configuration files.", "Конфигурация Git превышает лимит чтения в 4 МиБ. Проверьте файлы настроек."),
            "Git output too large" => phrase!("Git output exceeds 4 MiB. Select a smaller change.", "Ответ Git превышает 4 МиБ. Выберите изменение меньшего размера."),
            "WSL registry unavailable" => phrase!("Cannot read WSL registrations. Check your Windows account and access to the WSL settings.", "Не удалось прочитать регистрации WSL. Проверьте учётную запись Windows и доступ к параметрам WSL."),
            "WSL registration changed" => phrase!("The WSL registration is missing or changed. Reconnect to the original distribution.", "Регистрация WSL отсутствует или изменилась. Подключитесь к исходному дистрибутиву."),
            "WSL account changed" => phrase!("The Linux user does not match the saved profile. Reconnect as the original WSL user.", "Пользователь Linux не совпадает с сохранённым профилем. Войдите под исходной учётной записью WSL."),
            "WSL system mismatch" => phrase!("The WSL helper did not report Linux. Check the distribution and helper installation.", "Помощник WSL сообщил другую ОС вместо Linux. Проверьте дистрибутив и установку помощника."),
            "WSL unavailable" | "WSL targets exist only on Windows" => phrase!("Cannot start WSL. Check that WSL is installed and available on Windows.", "Не удалось запустить WSL. Проверьте установку и доступность WSL в Windows."),
            "WSL timeout" => phrase!("WSL did not respond within 15 seconds. Check whether the distribution starts.", "WSL не ответила за 15 секунд. Проверьте, запускается ли дистрибутив."),
            "WSL list failed" | "WSL output too large" => phrase!("Cannot read WSL status. Check the distributions with wsl -l -v.", "Не удалось получить состояние WSL. Проверьте список дистрибутивов командой wsl -l -v."),
            "invalid WSL username" | "WSL user lookup failed" => phrase!("Cannot identify the WSL user. Check the default account in the distribution.", "Не удалось определить пользователя WSL. Проверьте учётную запись по умолчанию в дистрибутиве."),
            "invalid installed path" | "WSL installation failed" => {
                phrase!("Cannot install the Syntra helper in WSL. Check free space and write access to the Linux home folder.", "Не удалось установить помощник Syntra в WSL. Проверьте место на диске и право записи в домашнюю папку Linux.")
            }
            "missing Linux helper" => phrase!("This build has no Linux helper. Install a Syntra build with WSL support.", "В сборке нет помощника для Linux. Установите Syntra с поддержкой WSL."),
            "invalid SHA-256" | "SHA-256 unavailable" => phrase!("Cannot verify the WSL helper. Check the Syntra installation.", "Не удалось проверить помощник WSL. Проверьте установку Syntra."),
            "cloud run failed" => phrase!("Codex Cloud did not complete the task. Check sign-in and the cloud environment.", "Codex Cloud не завершил задачу. Проверьте вход и выбранное облачное окружение."),
            "daemon command failed" => phrase!("The Codex daemon command failed. Check the Codex CLI version and daemon status.", "Команда фоновой службы Codex завершилась с ошибкой. Проверьте версию Codex CLI и состояние службы."),
            "logout failed" => phrase!("The CLI did not confirm sign-out. Check the account in its terminal.", "CLI не подтвердил выход. Проверьте состояние учётной записи в терминале."),
            "invalid utility name" => {
                phrase!("Use up to 128 bytes of letters, digits, dots, underscores or dashes. Start with a letter, digit or underscore.", "В имени до 128 байт допустимы буквы, цифры, точки, дефисы и подчёркивания. Начните с буквы, цифры или подчёркивания.")
            }
            "invalid home folder" => phrase!("The home or working folder is not an absolute path. Check the environment settings.", "Домашняя или рабочая папка задана относительным путём. Проверьте настройки среды."),
            "invalid prompt path" => phrase!("Select a regular Markdown prompt and a prompts folder without symbolic links.", "Выберите обычный файл подсказки Markdown и папку prompts без символических ссылок."),
            "invalid prompt text" => phrase!("Use a UTF-8 prompt up to 32 KiB without null bytes.", "Используйте подсказку в UTF-8 до 32 КиБ без нулевых байтов."),
            "invalid report text" => phrase!("Enter a report description of up to 8192 bytes.", "Введите описание проблемы объёмом до 8192 байт."),
            "invalid system time" => phrase!("The system clock is set before 1970. Correct the date to save the report.", "Системные часы показывают год до 1970. Для сохранения отчёта исправьте дату."),
            "utility output too large" => phrase!("The command returned more than 1 MiB. Check the output in the terminal.", "Команда вернула больше 1 МиБ. Проверьте результат в терминале."),
            "invalid daemon command" => phrase!("Use version or stop. Start or restart the Codex daemon in a terminal.", "Используйте version или stop. Запускайте и перезапускайте службу Codex в терминале."),
            "invalid cloud request" => phrase!("Check the cloud environment name and enter a prompt of up to 16 KiB.", "Проверьте имя облачного окружения и введите запрос до 16 КиБ."),
            "cloud response invalid" => phrase!("Codex Cloud returned no complete reply within 64 KiB. Check the task in Codex.", "Codex Cloud не вернул полный ответ в пределах 64 КиБ. Проверьте задачу в Codex."),
            "unsupported command or response" => phrase!("Unsupported command or unreadable CLI response. Check the arguments and CLI version.", "Команда не поддерживается или ответ CLI не читается. Проверьте аргументы и версию CLI."),
            "host heartbeat timed out" | "host handshake timed out" => phrase!("The host did not respond. Check that the selected environment is running.", "Исполнитель не ответил. Проверьте, что выбранная среда запущена."),
            "host disconnected" => phrase!("The host connection closed. Check the environment and task status before retrying.", "Связь с исполнителем прервалась. Перед повтором проверьте среду и состояние задачи."),
            "invalid host frame" | "invalid host frame size" => phrase!("The host sent an invalid packet. Restart Syntra and check the helper version.", "Исполнитель передал неверный пакет. Перезапустите Syntra и проверьте версию помощника."),
            "command timed out" => phrase!("The command timed out. Check its status in the selected environment.", "Время ожидания команды истекло. Проверьте её состояние в выбранной среде."),
            "command failed" => phrase!("The command exited unsuccessfully. Check the program and working folder in the selected environment.", "Команда завершилась с ошибкой. Проверьте программу и рабочую папку в выбранной среде."),
            "host closed or queue full" | "request already active or upload capacity exhausted" | "request queue full" | "process limit or duplicate id" => {
                phrase!("The host cannot start another task. Wait for active tasks to finish and check the connection.", "Исполнитель не может запустить ещё одну задачу. Дождитесь окончания текущих задач и проверьте подключение.")
            }
            "incompatible host protocol"
            | "working copies require a newer host protocol"
            | "Profile images require host protocol 11"
            | "Reviewed installation requires host protocol 10"
            | "CLI installation requires host protocol 9"
            | "Review targets require host protocol 11"
            | "File review requires host protocol 5"
            | "Git inspection requires host protocol 4"
            | "Commands require host protocol 3"
            | "Git counters require host protocol 2" => {
                phrase!("The helper protocol is incompatible. Update Syntra and reconnect the environment.", "Версия протокола помощника несовместима. Обновите Syntra и заново подключите среду.")
            }
            _ => fallback(self.kind),
        })
    }
}

fn fallback(kind: HostErrorKind) -> &'static str {
    match kind {
        HostErrorKind::NotFound | HostErrorKind::CliMissing(_) => phrase!("File or program not found. Check its location and PATH in the selected environment.", "Файл или программа не найдены. Проверьте расположение и PATH в выбранной среде."),
        HostErrorKind::PermissionDenied => phrase!("Access denied. Check file and folder permissions in the selected environment.", "Нет доступа. Проверьте права на файл и папку в выбранной среде."),
        HostErrorKind::AlreadyExists => phrase!("The destination already exists. Choose a new name.", "Объект с таким именем уже существует. Выберите другое имя."),
        HostErrorKind::ForeignExecutable | HostErrorKind::CliForeign(_) => phrase!("The program belongs to another operating system. Install the CLI for the selected environment.", "Программа предназначена для другой ОС. Установите CLI для выбранной среды."),
        HostErrorKind::TargetMismatch => phrase!("The WSL distribution or user changed. Reconnect using the original distribution and account.", "Изменился дистрибутив или пользователь WSL. Подключитесь с исходным дистрибутивом и учётной записью."),
        HostErrorKind::TooLarge => phrase!("The request exceeds the host limit. Reduce the selection or file size.", "Запрос превышает лимит исполнителя. Выберите меньше объектов или файл поменьше."),
        HostErrorKind::Cancelled => phrase!("Operation cancelled", "Операция отменена"),
        HostErrorKind::OutcomeUnknown => phrase!("No confirmation from the host. Check the result before repeating the action.", "Исполнитель не подтвердил результат. Проверьте его перед повторением действия."),
        HostErrorKind::Unsupported => phrase!("This host does not support the request. Check the program and helper versions.", "Исполнитель не поддерживает запрос. Проверьте версии программы и помощника."),
        HostErrorKind::Io => phrase!("The host could not read or write data. Check file access and the connection.", "Исполнитель не смог прочитать или записать данные. Проверьте доступ к файлам и подключение."),
    }
}

#[cfg(test)]
mod tests;
