#!/usr/bin/env bash
# BuildWiz runs this after install.sh, with the installed awz and its home folder.
set -euo pipefail
program=$1 home=$2
if [[ "$(uname -s)" == Darwin ]]; then
    app=$home/Applications/ApiWiz.app/Contents/MacOS
    for command in awz apiwiz; do
        test -L "${program%/*}/$command"
        test "${program%/*}/$command" -ef "$app/$command"
    done
    exit
fi
id=io.github.batchrouter.apiwiz
entry=$home/.local/share/applications/$id.desktop
desktop-file-validate "$entry"
grep -Fxq "Exec=\"$program\" desktop" "$entry"
cmp assets/apiwiz.svg "$home/.local/share/icons/hicolor/scalable/apps/$id.svg"
# Older scripts use these to open the window.
bash "$BUILDWIZ/linux/window.sh" '^ApiWiz$' "$program"
bash "$BUILDWIZ/linux/window.sh" '^ApiWiz$' "$program" gui
