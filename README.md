# Syntra

<p align="center">
  <a href="https://github.com/brano-san/syntra">
    <img src="assets/icon/hicolor/512x512/apps/syntra.png" width="160" alt="Syntra">
  </a>
</p>

<p align="center">
  <a href=".github/workflows/ci.yml"><img src="https://img.shields.io/badge/CI-workflow-555?style=flat-square&logo=github" alt="CI workflow"></a>
  <a href="docs/STATUS.md"><img src="https://img.shields.io/badge/Status-in%20development-0078d4?style=flat-square" alt="In development"></a>
  <a href="https://www.rust-lang.org/"><img src="https://img.shields.io/badge/Rust-stable-orange?style=flat-square&logo=rust" alt="Rust stable"></a>
  <img src="https://img.shields.io/badge/Platform-Windows%20%7C%20Linux-blue?style=flat-square" alt="Windows and Linux">
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-MIT-green?style=flat-square" alt="MIT license"></a>
</p>

## A native workspace for Claude Code and Codex

**[Syntra](https://github.com/brano-san/syntra) собирает чаты Claude Code и Codex в одном окне на Windows и Linux.** Разместите рядом несколько проектов, разделите окно на панели и перетаскивайте вкладки между ними. Пока один агент запускает тесты, в соседней панели можно читать ответ другого и проверять изменения в файлах.

В каждом чате видно, где работает агент, какую модель он использует и сколько осталось от лимита. Когда агент задаёт вопрос, на вкладке, рядом с чатом и в разделе «В работе» появляется **«Нужен ответ»**. Для запуска команды или правки файла, требующей подтверждения, показано **«Нужно разрешение»**. Нажмите `F8`, чтобы перейти к следующему такому чату.

## Free, open source and private

Syntra хранит историю, черновики и раскладку локально в SQLite. Вход выполняется в самом Claude Code или Codex. Сообщения и вложения обрабатывает выбранная программа по правилам её провайдера. Для WSL нужен отдельный вход внутри дистрибутива.

![Три чата Syntra с разбором SQL-запроса, изменениями в коде и запросом на запуск команды в Ubuntu](assets/screenshots/syntra_main.png)

## Native performance on Windows & Linux

* **Нативный интерфейс.** Syntra написан на Rust и использует графический движок [Flit](https://github.com/brano-san/Flit). На Windows окно рисуется через Direct3D 11 и DirectWrite, на Linux через OpenGL ES под Wayland и X11. Доступны светлая и тёмная темы, русский и английский языки.
* **Windows и WSL рядом.** Для каждого чата можно выбрать локальную папку или папку в конкретном дистрибутиве WSL 2. Поиск через `@`, ссылки на файлы и команды работают в среде этого чата. После первого сообщения она закрепляется.
* **История длинных чатов.** Syntra загружает текст по мере чтения. В [замерах на Windows](docs/PERFORMANCE.md) первый экран проиндексированной истории на миллион слов открывался за 16 мс по медиане и 28 мс по p95 в уже запущенном приложении.
* **Изменения проекта.** Нажмите на `+` и `−` у названия проекта, чтобы увидеть ветку и изменённые файлы. Счётчики относятся ко всей рабочей папке, включая изменения за пределами Syntra.
* **Код и действия агента.** Между ответами видна краткая сводка. Раскройте её, чтобы посмотреть изменения по строкам, вывод команд и прочитанные файлы. Отдельную фоновую задачу можно остановить, пока остальные продолжают работу.
* **Настройки.** Через поиск можно найти сочетания клавиш, размер текста, подсветку работающих чатов, уведомления и прозрачность фона. [Примеры интерфейса и замеры](docs/design/review.md).
* **Очередь сообщений.** Пишите следующее сообщение, пока агент отвечает. После остановки, сбоя или перезапуска очередь ждёт вашего решения. В Codex можно уточнить текущую задачу через `Ctrl+Enter`.

## Getting Syntra

Syntra находится в разработке. [Состояние функций и проверок](docs/STATUS.md) приведено отдельно для Windows, WSL и Linux. Для работы установите Claude Code или Codex, выполните вход и убедитесь, что команда `claude` или `codex` доступна в нужной системе.

Для WSL откройте **Настройки → Локально и WSL**, найдите нужного пользователя и дистрибутив и нажмите **Проверить установку**. Если Syntra просит войти, нажмите **Как войти**, скопируйте команду для PowerShell, выполните её и нажмите **Проверить вход**. Команда запускает Linux-версию CLI в выбранном дистрибутиве. Учётные данные остаются у провайдера. После входа отправьте сообщение сами.

### Compiling from source

Для сборки из корня репозитория понадобится [Rust](https://rustup.rs/) 1.98 или новее.

#### Windows (MSVC)

На Windows 10 и 11 x64 установите средства сборки Visual Studio для C++ и Windows SDK. Первая команда добавляет цель для сборки помощника WSL, который встраивается в `syntra.exe`.

```powershell
rustup target add x86_64-unknown-linux-musl
cargo build --release --locked -p syntra
.\target\release\syntra.exe
```

#### Linux (Wayland / X11)

```sh
cargo build --release --locked -p syntra
sh scripts/install-linux.sh
```

[Скрипт установки](scripts/install-linux.sh) помещает программу в `~/.local/bin`, добавляет значок и пункт Syntra в меню приложений. Для запуска без установки выполните `./target/release/syntra`.

### Первый запуск

Нажмите «Добавить проект», выберите папку и откройте «Новый чат». Выберите провайдера и режим разрешений. Чтобы начать второй чат рядом, перетащите «Новый чат» к краю панели.

База данных находится в `%LOCALAPPDATA%\Syntra\syntra.db` на Windows и в `~/.local/share/syntra/syntra.db` на Linux. Другую папку можно указать в `SYNTRA_DATA`.

<details>
<summary>Клавиши и команды</summary>

| Действие | Клавиши |
| --- | --- |
| Все клавиши | `F1` |
| Новый чат, закрыть, вернуть закрытый | `Ctrl+T`, `Ctrl+W`, `Ctrl+Shift+T` |
| Поиск чатов и команд, поиск в чате | `Ctrl+K`, `Ctrl+F` |
| Разделить вправо, вниз | `Ctrl+D`, `Ctrl+Shift+D` (или с `\`) |
| Перейти в соседнюю панель | `Ctrl+Alt+стрелка` |
| Перенести вкладку в соседнюю панель | `Ctrl+Shift+стрелка` |
| Следующая вкладка, вкладка по номеру, переставить | `Ctrl+Tab`, `Ctrl+1` … `Ctrl+9`, `Ctrl+Shift+PgUp` / `PgDn` |
| Назад и вперёд по чатам | `Alt+←`, `Alt+→` |
| Боковая панель, поле ввода, конец ленты | `Ctrl+B`, `Ctrl+L`, `Ctrl+End` |
| Приложить файлы | `Ctrl+O` |
| Действия чата, проекта | `Ctrl+Shift+K`, `Ctrl+Shift+P` |
| Следующий чат, требующий внимания | `F8` |
| Обход областей окна | `F6` |
| Отправить, во время ответа — поставить в очередь | `Enter` |
| Уточнение в идущий ход (Codex) | `Ctrl+Enter` |
| Файл проекта, команда чата | `@`, `/` в поле ввода |

</details>

## Community and contributing

* Сообщайте о проблемах в [GitHub Issues](https://github.com/brano-san/syntra/issues). Укажите ОС, версию провайдера и шаги для воспроизведения. Перед отправкой удалите личные данные из примеров.
* Перед изменениями прочитайте [описание проекта](docs/PROJECT.md), [архитектуру](docs/architecture/architecture.md) и [решения по реализации](docs/DECISIONS.md).
* В [плане](docs/ROADMAP.md) собраны ближайшие задачи, в [списке ограничений](docs/KNOWN_ISSUES.md) отмечены известные проблемы.

## License

Код Syntra распространяется по лицензии [MIT](LICENSE). Источники стороннего кода и сведения о правах на иллюстрацию значка приведены в [THIRD-PARTY.md](THIRD-PARTY.md).
