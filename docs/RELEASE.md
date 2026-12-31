# Выпуск Syntra

Единственный источник версии — `workspace.package.version` в Cargo.toml. Обновите также Cargo.lock. Окно «О Syntra», `--version`, ресурсы Windows (четвёртая цифра равна нулю), WSL-помощник и архивы используют эту версию.

[Переход с 0.1.0 и проверка обновлений](architecture/updates.md). Для совместимости сохраняйте имена архивов, прямые теги коммитов и формат подписи.

## Подпись обновлений

После 0.1.0 каждый выпуск включает `latest.json`. Скрипт `.github/release/manifest.mjs` подписывает его через встроенный модуль Node.js. Секрет Actions `SYNTRA_UPDATE_KEY` содержит закрытый ключ Ed25519 в PKCS#8 DER, кодированный Base64. Его получает только шаг подписи. В `assets/update.pub` хранится Base64 открытого ключа из 32 байт. При отсутствии секрета или несовпадении ключей задание останавливается до публикации. Не меняйте ключ для существующих клиентов без предварительного выпуска с поддержкой перехода.

Для независимой сверки скачанного манифеста положите файлы выпуска в `packages` в чистой копии соответствующего тега и выполните

```bash
GITHUB_REPOSITORY=brano-san/syntra GITHUB_REF_NAME="$(git describe --tags --exact-match)" GITHUB_SHA="$(git rev-parse HEAD)" node .github/release/manifest.mjs verify
```

Для этой проверки секрет не нужен. GitHub CLI используется только разработчиком и в CI для публикации и независимой проверки происхождения файлов.

## Заметки

Ориентиры — Aster `docs/releases/0.1.0.md` и `0.20.1.md`, Flit `docs/releases/0.20.0.md`, их опубликованные версии, оба `.github/workflows/ci.yml`, `.github/release/{draft,publish}.sh` Aster и `scripts/package-linux.sh` Flit. У первого выпуска структура Aster. Заголовок «Syntra X.Y.Z» и дата публикации UTC принадлежат GitHub. В `docs/releases/X.Y.Z.md` хранится только тело по-английски, без второго заголовка, даты и дублирующего перевода. Короткий вводный абзац, заметные изменения первыми, затем исправления, при необходимости ограничения и шаги перехода. Оставляйте только нужные разделы. Каждый пункт — законченное предложение с точкой. Не включайте номера задач, планы и неподтверждённые возможности.

```markdown
Syntra X.Y.Z adds … .

## New

- Open … .

## Fixes

- … now … .

## Getting started

… .
```

## Проверки

Работайте из чистого дерева. Нужны rustup, Git, GitHub CLI и системные зависимости из CI. Версию Rust, rustfmt, Clippy и цель musl задаёт [rust-toolchain.toml](../rust-toolchain.toml), rustup устанавливает их при первом вызове cargo. Проверяйте версии в Cargo.lock через `cargo metadata --locked --no-deps --format-version 1`. На Windows (PowerShell) выполните

```powershell
$env:CARGO_BUILD_JOBS = '8'
$env:SYNTRA_REQUIRE_HOSTD = '1'
rustup target add x86_64-unknown-linux-musl
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo build --locked -p syntra -p syntra-lab --bins
cargo test --workspace --locked --no-fail-fast -- --test-threads=2
./scripts/package-windows.ps1
```

Для сборки Debian-пакета нужны `dpkg-dev` и `desktop-file-utils`. На Linux x86-64, включая отдельный каталог сборки в WSL, выполните

```bash
export CARGO_BUILD_JOBS=8
rustup target add x86_64-unknown-linux-musl
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo build --locked -p syntra -p syntra-lab --bins
xvfb-run -a cargo test --workspace --locked --no-fail-fast -- --test-threads=2
cargo build --profile dist --locked -p syntra-host --bin syntra-hostd --target x86_64-unknown-linux-musl
bash scripts/package-linux.sh
bash scripts/package-deb.sh
```

Архивы в `$CARGO_TARGET_DIR/packages` (обычно `target/packages`). Распакуйте каждый, проверьте на новом `SYNTRA_DATA` и на копии закрытого тестового профиля. Откройте настройки, смените модель, отправьте сообщение тестовому провайдеру, откройте агента, оставьте черновик, перезапустите и проверьте вкладки, историю и черновик. CI не запускает тесты с настоящим WSL, поэтому перед каждым выпуском выполните на Windows `wsl_mentions`, `wsl_matrix` и `wsl_lost` по [инструкции для WSL](wsl-tests.md). Ошибка в них останавливает выпуск. Не упаковывайте профили и журналы.

### Обновление Rust

Локальная сборка, master и тег используют одну версию. Чтобы её сменить, измените `channel` в rust-toolchain.toml, `toolchain` во всех установках Rust в [ci.yml](../.github/workflows/ci.yml), `rust-version` в Cargo.toml, `msrv` в clippy.toml и номер в обоих README. Закреплённая версия одновременно служит минимальной, поэтому отдельной проверки старого компилятора нет. Расхождение находит `cargo test -p syntra-lab --test repository`. Исправления новых предупреждений Clippy отправляйте вместе со сменой версии.

## Публикация

Проверьте владельца `brano-san/syntra`, отсутствие одноимённых тега и выпуска, включая черновики, и весь diff относительно удалённого master. После локальных проверок отправьте проверенный коммит обычной перемоткой master и дождитесь успеха CI. В примере замените версию. Не переносите существующий тег.

```bash
tag=vX.Y.Z
git fetch origin master
git diff --check origin/master...HEAD
git push origin HEAD:refs/heads/master
gh run list --commit "$(git rev-parse HEAD)"
gh run watch RUN_ID --exit-status
git tag --no-sign "$tag" HEAD
test "$(git cat-file -t "refs/tags/$tag")" = commit
git push origin "refs/tags/$tag"
gh run list --branch "$tag"
gh run watch TAG_RUN_ID --exit-status
gh release view "$tag"
test "$(gh api "repos/brano-san/syntra/git/ref/tags/$tag" --jq 'select(.object.type == "commit") | .object.sha')" = "$(git rev-parse HEAD)"
gh release download "$tag" --dir verified
(cd verified && sha256sum -c SHA256SUMS)
for archive in verified/syntra-* verified/syntra_*_amd64.deb verified/latest.json; do
  gh attestation verify "$archive" -R brano-san/syntra --signer-workflow brano-san/syntra/.github/workflows/ci.yml --source-ref "refs/tags/$tag" --source-digest "$(git rev-parse HEAD)"
done
```

В CI три независимых задания. `windows` проверяет форматирование, Clippy и тесты. `windows-package` собирает ZIP для Windows и тесты не запускает. `linux` выполняет Clippy и тесты, затем собирает tar.gz и deb. Только тег запускает `release`, и только после успеха всех трёх. Скрипт проверяет версию, репозиторий и прямую ссылку тега на коммит. Аннотированные и подписанные теги несовместимы с клиентами 0.1.1 и 0.1.2. Actions выпускает аттестацию происхождения для обоих архивов, пакета Debian и подписанного манифеста. Сертификат Authenticode не настроен. После побайтовой проверки загруженных из черновика файлов задание публикует его. Если черновик уже существует, остановитесь и проверьте его вручную. Не перезаписывайте файлы. Повторите запуск из скачанных архивов.
