#!/bin/sh
# Compositors without xdg-toplevel-icon-v1 look up the running window by its app ID.
set -eu
[ "$(uname -s)" = Linux ] || exit 0
case "$1" in install|remove) action=$1 ;; *) exit 2 ;; esac
bin_dir=$(cd "$2" && pwd -P)
managed="$bin_dir/.roomkit-code/desktop"
share=${XDG_DATA_HOME:-"$HOME/.local/share"}
app=live.roomkit.Code

asset() {
    source=$1
    target="$share/$2"
    own="$managed/${source##*/}"
    case "$action" in
        install)
            install -Dm644 "$source" "$own"
            mkdir -p "$(dirname "$target")"
            if [ ! -e "$target" ] && [ ! -L "$target" ]; then
                ln -s "$own" "$target"
            fi
            ;;
        remove)
            if [ "$(readlink "$target" 2>/dev/null || true)" = "$own" ]; then
                rm -f "$target"
            fi
            ;;
    esac
}

asset "desktop/assets/$app.desktop" "applications/$app.desktop"
asset desktop/assets/roomkit-mark.svg "icons/hicolor/scalable/apps/$app.svg"
