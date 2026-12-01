#!/bin/sh
set -eu

ROOT=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
DEST=${DEFLANG_BIN_DIR:-"$HOME/.local/bin"}

mkdir -p "$DEST"
DEST=$(CDPATH= cd -- "$DEST" && pwd)
ln -sfn "$ROOT/def-lang" "$DEST/def-lang"

printf 'Installed the def-lang launcher at %s/def-lang\n' "$DEST"
printf 'Run directly with: %s/def-lang run PROGRAM\n' "$DEST"
printf 'To make this command take priority in this shell, run: export PATH="%s:$PATH"; hash -r\n' "$DEST"
