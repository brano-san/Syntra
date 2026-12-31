# Проверка Windows и WSL

Три теста используют настоящий WSL 2 и два локальных имитатора провайдеров. Им не нужен вход в Claude Code или Codex. CI эти тесты не запускает: доступность WSL 2 на размещённых исполнителях GitHub не проверялась. Прогон обязателен [перед каждым выпуском](RELEASE.md). Нужны Linux x64, Python 3 с поддержкой `pidfd` и доступ к `/proc` для процессов своего пользователя.

## Подготовка в Linux

Запустите из корня проекта в проверяемом дистрибутиве. Последняя команда выведет путь к отдельной папке. Оставьте её вне `PATH`.

```sh
export CARGO_BUILD_JOBS=4
export CARGO_TARGET_DIR="$HOME/syntra-target/wsl-lab"
cargo build --locked -p syntra-lab --bins
fakes=$(mktemp -d "$HOME/syntra-fakes.XXXXXXXX")
install -m 755 "$CARGO_TARGET_DIR/debug/fake-claude" "$fakes/claude"
install -m 755 "$CARGO_TARGET_DIR/debug/fake-codex" "$fakes/codex"
printf '%s\n' "$fakes"
```

## Проверка в Windows

Откройте отдельный процесс PowerShell в корне проекта. Укажите дистрибутив и путь, полученный в Linux. У этой сборки собственный каталог и специальная обёртка помощника. Для обычной программы переменную `SYNTRA_HOSTD` задавать не нужно.

```powershell
rustup target add x86_64-unknown-linux-musl
$env:CARGO_BUILD_JOBS = '4'
$env:CARGO_TARGET_DIR = Join-Path (Get-Location) 'target/wsl-tests'
$env:SYNTRA_WSL = 'Ubuntu-22.04'
$env:SYNTRA_WSL_FAKES = Read-Host 'Путь к папке имитаторов в Linux'
cargo build --locked --target x86_64-unknown-linux-musl -p syntra-host --bin syntra-hostd --profile helper
if ($LASTEXITCODE) { exit $LASTEXITCODE }
cargo build --locked -p syntra-lab --bins
if ($LASTEXITCODE) { exit $LASTEXITCODE }
$env:SYNTRA_HOSTD = (Resolve-Path 'crates/syntra/tests/stage/wsl-host.sh').Path
foreach ($test in 'wsl_mentions', 'wsl_matrix', 'wsl_lost') {
    cargo test --locked -p syntra --test $test -- --ignored --test-threads=1
    if ($LASTEXITCODE) { exit $LASTEXITCODE }
}
```

Тест проверяет встроенную обёртку и программы до открытия окна. У каждого сценария временный домашний каталог с отдельным `PATH`. Сценарий потери связи проверяет владельца процесса по рабочему каталогу, бинарнику и цепочке родителей, затем останавливает один тестовый хост. Весь дистрибутив продолжает работать.

После выхода тест возвращает в кэш обычный `syntra-hostd`. Если насильно завершить тестовый процесс, помощник установится заново при следующем обычном подключении. Пользовательская папка `~/.local/bin` остаётся без изменений.

## Установленный Codex

Откройте новый PowerShell с обычной сборкой и без `SYNTRA_HOSTD`. Для проверки уже выполненного входа достаточно узнать состояние программы. Временный профиль Syntra отключает Claude. Следующий тест не отправляет сообщение.

```powershell
$env:SYNTRA_WSL = 'Ubuntu-22.04'
$env:SYNTRA_WSL_FOLDER = $null
cargo build --locked -p syntra -p syntra-lab --bins
cargo test --locked -p syntra --test wsl_codex -- --ignored --test-threads=1
```

Для отдельной проверки ответа задайте `SYNTRA_WSL_FOLDER` путём к новой пустой папке, созданной через `mktemp -d /tmp/syntra-codex-XXXXXXXX` в выбранном дистрибутиве. В этом режиме тест отправляет один запрос на ответ `pong` в режиме «Только чтение». Это реальный запрос по тарифу аккаунта. После него сбросьте переменную и удалите пустую папку через `rmdir`.

Тест `wsl_signed_out` предназначен для отдельного дистрибутива с двумя установленными провайдерами без входа. Для него не нужно выходить из рабочих аккаунтов.
