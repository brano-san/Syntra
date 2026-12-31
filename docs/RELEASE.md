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

После локальных проверок отправьте `master` и легковесный тег одним атомарным push. GitHub Actions запустит два независимых пайплайна параллельно. Ожидать завершения CI для `master` перед отправкой тега не нужно.

Проверьте, что `origin` указывает на `brano-san/Syntra`, просмотрите весь diff относительно удалённого `master` и замените `vX.Y.Z` на версию выпуска. При существующем теге или выпуске, включая черновик, остановитесь. Не переносите теги и не используйте принудительную отправку.

```bash
set -euo pipefail
tag=vX.Y.Z
sha=$(git rev-parse HEAD)
git fetch origin master
git merge-base --is-ancestor origin/master "$sha"
git diff --check "origin/master...$sha"
remote_tag=$(git ls-remote --tags origin "refs/tags/$tag")
releases=$(gh api --paginate 'repos/brano-san/Syntra/releases?per_page=100' --jq '.[].tag_name')
test -z "$remote_tag"
if grep -Fxq "$tag" <<<"$releases"; then exit 1; fi
git tag --no-sign "$tag" "$sha"
test "$(git cat-file -t "refs/tags/$tag")" = commit
git push --atomic origin "$sha:refs/heads/master" "refs/tags/$tag"
```

До публикации сохраняйте `master` на коммите выпуска. Скрипт `check.sh` проверяет совпадение удалённой ветки и тега. Если push отклонён, проверьте обе удалённые ссылки и оставшийся локальный тег до повторной попытки.

### Контроль обоих запусков

Используйте имя ветки или тега вместе с SHA, поскольку у двух запусков один коммит. Дождитесь результатов обоих. Если один из них завершился ошибкой, проверьте и второй запуск, и состояние выпуска перед повторными действиями.

```bash
find_run() {
  local id
  for attempt in {1..30}; do
    id=$(gh run list --workflow ci.yml --event push --branch "$1" --commit "$sha" --limit 1 --json databaseId --jq '.[0].databaseId // empty') || return 1
    if [[ -n "$id" ]]; then echo "$id"; return 0; fi
    sleep 5
  done
  return 1
}
master_run=$(find_run master)
tag_run=$(find_run "$tag")
test "$master_run" != "$tag_run"
mkdir -p target
gh run watch "$master_run" --exit-status --interval 20 >target/ci-master.log &
master_pid=$!
gh run watch "$tag_run" --exit-status --interval 20 >target/ci-tag.log &
tag_pid=$!
result=0
wait "$master_pid" || result=1
wait "$tag_pid" || result=1
test "$result" = 0
```

### Проверка опубликованного выпуска

```bash
gh release view "$tag"
test "$(gh api "repos/brano-san/Syntra/git/ref/tags/$tag" --jq 'select(.object.type == "commit") | .object.sha')" = "$sha"
gh release download "$tag" --dir verified
(cd verified && sha256sum -c SHA256SUMS)
for archive in verified/syntra-* verified/syntra_*_amd64.deb verified/latest.json; do
  gh attestation verify "$archive" -R brano-san/Syntra --signer-workflow brano-san/Syntra/.github/workflows/ci.yml --source-ref "refs/tags/$tag" --source-digest "$sha"
done
```

Оба запуска выполняют одинаковые проверки и собирают пакеты. `windows` проверяет форматирование, Clippy и тесты. `windows-package` собирает ZIP для Windows и тесты не запускает. `linux` выполняет Clippy и тесты, затем собирает tar.gz и deb. `update-package` скачивает оба архива этого запуска и проводит их через распаковку и подготовку обновления на Windows и Linux. Только `master` сохраняет кеши сборки. Только тег запускает `release` после успеха всех четырёх собственных заданий. Публикация не зависит от результата отдельного запуска `master`. Скрипт проверяет версию, репозиторий и прямую ссылку тега на коммит. Аннотированные и подписанные теги несовместимы с клиентами 0.1.1 и 0.1.2. Actions выпускает аттестацию происхождения для обоих архивов, пакета Debian и подписанного манифеста. Сертификат Authenticode не настроен. После побайтовой проверки загруженных из черновика файлов задание публикует его. Если черновик уже существует, остановитесь и проверьте его вручную. Не перезаписывайте файлы. Повторите запуск из скачанных архивов.
