#!/bin/sh
set -eu
case "$SYNTRA_STAGE_HOME" in
    /tmp/syntra-stage-????????) ;;
    *) exit 1 ;;
esac
test "$(dirname -- "$SYNTRA_STAGE_HOME")" = /tmp
test ! -L "$SYNTRA_STAGE_HOME"
test "$(stat -c '%u:%a' -- "$SYNTRA_STAGE_HOME")" = "$(id -u):700"
export HOME="$SYNTRA_STAGE_HOME"
export PATH="$HOME/.local/bin:/usr/bin:/bin"
for name in claude codex; do
    test "$(command -v "$name")" = "$HOME/.local/bin/$name"
done
exec "$HOME/syntra-hostd" "$@"
