#!/bin/sh
set -eu

fail() {
    case ${LC_ALL:-${LC_MESSAGES:-${LANG:-}}} in
        ru*) printf '%s\n' "$2" >&2 ;;
        *) printf '%s\n' "$1" >&2 ;;
    esac
    exit 1
}

root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
stage=${DESTDIR:-}
if [ -n "${PREFIX:-}" ]; then
    prefix=$PREFIX
    data=$prefix/share
else
    prefix=$HOME/.local
    data=${XDG_DATA_HOME:-$prefix/share}
fi
binary=${1:-${CARGO_TARGET_DIR:-$root/target}/release/syntra}
if [ "$#" -gt 1 ] || [ ! -f "$binary" ] || [ ! -x "$binary" ]; then
    fail 'Run cargo build --release -p syntra first or pass the path to the syntra executable.' \
         'Сначала выполните cargo build --release -p syntra или укажите путь к исполняемому файлу syntra.'
fi
for dir in "${stage:-/}" "$prefix" "$data"; do
    case "$dir/" in
        *'/../'*|*[[:cntrl:]]*) fail 'Invalid installation directory.' 'Некорректная папка установки.' ;;
        /*) ;;
        *) fail 'Use an absolute installation path.' 'Укажите абсолютный путь для установки.' ;;
    esac
done

launcher=$(mktemp)
trap 'rm -f -- "$launcher"' EXIT
exe=$(printf '%s' "$prefix/bin/syntra" | sed 's/\\/\\\\\\\\/g; s/["$`]/\\\\&/g; s/%/%%/g')
while IFS= read -r line; do
    case "$line" in
        Exec=*) printf 'Exec="%s"\n' "$exe" ;;
        *) printf '%s\n' "$line" ;;
    esac
done < "$root/assets/syntra.desktop" > "$launcher"

install -Dm755 -- "$binary" "$stage$prefix/bin/syntra"
theme=$stage$data/icons/hicolor
for source in "$root"/assets/icon/hicolor/*/apps/syntra.png; do
    install -Dm644 -- "$source" "$theme/${source##*/hicolor/}"
done
touch "$theme"
install -Dm644 -- "$launcher" "$stage$data/applications/syntra.desktop"
