#!/bin/sh
set -eu
case "$MELRO_STAGE_HOME" in
    /tmp/melro-stage-????????) ;;
    *) exit 1 ;;
esac
test "$(dirname -- "$MELRO_STAGE_HOME")" = /tmp
test ! -L "$MELRO_STAGE_HOME"
test "$(stat -c '%u:%a' -- "$MELRO_STAGE_HOME")" = "$(id -u):700"
export HOME="$MELRO_STAGE_HOME"
export PATH="$HOME/.local/bin:/usr/bin:/bin"
for name in claude codex; do
    test "$(command -v "$name")" = "$HOME/.local/bin/$name"
done
exec "$HOME/melro-hostd" "$@"
