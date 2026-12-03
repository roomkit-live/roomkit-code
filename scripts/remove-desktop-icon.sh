#!/bin/sh
# Remove only the current installation's XDG registrations.
set -eu
[ "$(uname -s)" = Linux ] || exit 0
managed="$(cd -- "$1" && pwd -P)/.roomkit-code/desktop"
share=${XDG_DATA_HOME:-"$HOME/.local/share"}
remove_link() {
    if [ "$(readlink "$share/$1" 2>/dev/null || true)" = "$managed/$2" ]; then
        rm -f "$share/$1"
    fi
}
remove_link applications/live.roomkit.Code.desktop live.roomkit.Code.desktop
remove_link icons/hicolor/scalable/apps/live.roomkit.Code.svg roomkit-mark.svg
