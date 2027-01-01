# Установка и вход в Syntra

Проверка 31 декабря 2026 года. Исходная версия 0.6.0. В Applications::observed статус SignedOut после успешной установки считался ошибкой Verification. Поэтому оставались выбор установщика и отмена. В login_item и login_rows предлагалось копировать команду. Адаптер ACP распознавал ошибку -32000 и игнорировал методы входа, объявленные агентом.

Теперь вход выполняется из разделов «Провайдеры» и «Аккаунты». Для ACP «Аккаунты» открывают ту же настройку агента и среды. Состояние привязано к провайдеру, целевой системе, профилю CLI, пути и поколению подключения. Активная операция переживает навигацию в приложении. После перезапуска статус узнаётся заново. Прерванный вход автоматически не повторяется. Результат установки отделён от входа. Прогресс берётся из событий процесса, журнал ограничен и содержит только классифицированные события с отметками времени. Установка CLI из интерфейса доступна для Claude и Codex. Сайт открывается отдельно.

## Проверки и матрица

Пройдено 51 модульное испытание по выбранным фильтрам (21 runtime, 3 адаптеров, 27 интерфейса) и три интеграционных сценария Windows с тестовыми провайдерами (provider_discovery, provider_install, provider_maintenance). Визуально проверены подтверждение WinGet с предпросмотром команды, ход установки и итоговая карточка в тестовом окне 1440 × 1200. Реальная установка пакетов не выполнялась.

В Windows и Ubuntu-22.04 под WSL запускались справка, версия и команды проверки входа в одноразовых конфигурациях с очищенными переменными авторизации. На Windows и WSL команды «claude auth status» и «codex login status» вернули 1. В WSL обычный поиск из оболочки сначала находил Windows npm-обёртки. Для теста взят Linux PATH с $HOME/.local/bin, /usr/local/bin и /usr/bin. Запусков входа с реальным аккаунтом, выхода и запросов к моделям не было.

Для всех строк ACP в обеих средах нет установленного CLI в проверенном PATH. Тесты ACP используют синтетические ответы. Локальный путь, выбранный вручную, сохраняет тот же тип агента. Произвольного провайдера вне фиксированного перечисления AcpAgent в этой версии нет. ZCode и Perplexity Computer существуют только в документации.

Обозначение ACP в таблице означает [протокол v1](https://agentclientprotocol.com/protocol/v1/authentication). Syntra повторно сверяет метод и версию после initialize, передаёт methodId через authenticate, затем запускает проверку адаптера. Если агент объявляет auth.status, перед созданием пробной сессии проверяется auth/status. Для not_required вход не предлагается. Без этой возможности проверяется session/options или session/new, что может создать пустую сессию. Готовность протокола не доказывает авторизацию выбранной модели. Произвольные команды и переменные из метода terminal не исполняются. Для терминала используются только известные действия выбранного CLI.

| Провайдер | Среда | Раньше | Вход и проверка | Свидетельство и граница |
|---|---|---|---|---|
| [Claude Code](https://code.claude.com/docs/en/cli-reference) | Windows 2.1.358, WSL 2.1.347 | Команда для копирования | claude auth status, claude auth login в терминале, повторный статус и инициализация SDK | Обе версии, статус и справка вживую. Результат успешного входа только на имитации |
| [Codex](https://developers.openai.com/codex/auth) | Windows и WSL 0.177.4 | Команда для копирования | [app-server](https://developers.openai.com/codex/app-server) выполняет account/read, account/login/start, проверяет account/login/completed с тем же ID и повторяет account/read. Для [кода устройства](https://developers.openai.com/codex/cli/reference) отдельный выбор codex login --device-auth с проверками codex login status | Статус и наличие флага вживую. Браузер и отмена в имитации. Политику кода проверяет CLI |
| [OpenCode](https://opencode.ai/docs/cli/providers/) | Windows / WSL | Команда | ACP либо opencode auth login, проверка каталога | Имитация ACP, реальный маршрут модели не проверен |
| [Qwen Code](https://qwenlm.github.io/qwen-code-docs/en/users/configuration/auth/) | Windows / WSL | Инструкция | ACP либо qwen, затем /auth | Имитация ACP, OAuth не выполнялся |
| [Kimi Code](https://www.kimi.com/code/docs/en/kimi-code-cli/guides/getting-started) | Windows / WSL | Инструкция | [kimi login](providers/kimi.md) с кодом устройства в окне Syntra | Код получен от CLI 2.12.0, вход не завершался |
| [Mistral Vibe](https://docs.mistral.ai/vibe/code/use-vibe-in-other-ides) | Windows / WSL | Инструкция | ACP, при отсутствии метода ссылка на настройку Vibe | Имитация ACP, отдельный vibe автоматически не подменяет vibe-acp |
| [Antigravity](https://antigravity.google/docs/install/) | Windows / WSL | Инструкция | ACP либо agy login | Имитация ACP, Google не проверен |
| [Devin](https://docs.devin.ai/cli/reference/commands) | Windows / WSL | Команда | ACP либо devin auth login | Имитация ACP, фактический тип авторизации не проверен |
| [Grok Build](https://docs.grok.com/build/overview) | Windows / WSL | Справка | ACP либо grok login | Имитация ACP, браузер не проверен |
| [MiMo](https://mimo.xiaomi.com/mimocode/cli-subcommands) | Windows / WSL | Команда | ACP либо mimo auth login | Имитация ACP, ключи вводятся только в CLI |
| [MiniMax](https://github.com/MiniMax-AI/minimax-code) | Windows / WSL | Команда | ACP либо mcode login | Имитация ACP, регион выбирает CLI |
| [DeepSeek Harness](https://github.com/deepseek-ai/deepseek-harness/blob/master/docs/user/guide/providers.md) | Windows / WSL | Справка | ACP при наличии методов, иначе ссылка на инструкцию настройки профиля acp и повторная проверка | Имитация ACP. Путь к конфигурации зависит от профиля, прямого открытия редактора с ключами нет |
| [Muse Code](https://dev.meta.ai/docs/muse-code) | Windows / WSL | Инструкция | ACP либо muse, затем /login | Имитация ACP, доверие рабочей папке не подтверждалось |

Если закрыть настройки или панель входа, незавершённый вход через браузер или ACP отменяется и его процесс останавливается. Вход в окне терминала продолжается, пока это окно открыто, но не дольше пяти минут.

Ограничения. Живой OAuth и терминальные потоки с кодами, блокировку браузера политиками рабочего пространства и завершение дочерней Linux-программы после закрытия окна WSL не проверяли. Поддержка интерактивного входа в Linux зависит от доступности x-terminal-emulator. Вход не меняет существующие подключения чатов принудительно. Разрешение на использование платной модели не выводится из наличия локального аккаунта.
