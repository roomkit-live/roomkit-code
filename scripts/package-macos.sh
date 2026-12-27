#!/usr/bin/env bash
# Make the macOS application and its disk image from tested release binaries:
#   bash scripts/package-macos.sh BINARY [BINARY]
# Two binaries, one per architecture, make a universal application.
#
# The result is dist/macos/roomkit-code-macOS.dmg. To distribute it, name the
# signing identity and a profile saved by `xcrun notarytool store-credentials`:
#   CODESIGN_IDENTITY       "Developer ID Application: …"
#   APPLE_NOTARY_PROFILE    the profile's name
# Without both, the image has an ad-hoc signature: a check of the packaging.
set -euo pipefail
cd "$(dirname "$0")/.."
(( $# == 1 || $# == 2 )) || { sed -n '2,11s/^# \{0,1\}//p' "$0" >&2; exit 2; }
identity=${CODESIGN_IDENTITY:--}
profile=${APPLE_NOTARY_PROFILE:-}
if [[ "$identity" == - && -n "$profile" || "$identity" != - && -z "$profile" ]]; then
    echo 'Set CODESIGN_IDENTITY and APPLE_NOTARY_PROFILE together.' >&2
    exit 2
fi
out=dist/macos
app="$out/RoomKit Code.app"
program="$app/Contents/MacOS/roomkit-code"
dmg="$out/roomkit-code-macOS.dmg"

rm -rf "$out"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
if (( $# == 2 )); then lipo -create "$1" "$2" -output "$program"; else cp "$1" "$program"; fi
chmod 755 "$program"
cp packaging/macos/icon.icns LICENSE "$app/Contents/Resources/"
cp packaging/macos/Info.plist "$app/Contents/Info.plist"
version=$("$program" --version)
version=${version#roomkit-code }
for key in CFBundleShortVersionString CFBundleVersion; do
    plutil -insert "$key" -string "$version" "$app/Contents/Info.plist"
done
plutil -lint "$app/Contents/Info.plist"

# The hardened runtime also applies to the ad-hoc signature: what it refuses
# shows before the release.
signature=(--force --options runtime --entitlements packaging/macos/entitlements.plist --sign "$identity")
if [[ "$identity" != - ]]; then signature+=(--timestamp); fi
codesign "${signature[@]}" "$app"
codesign --verify --deep --strict "$app"

notarize() {
    xcrun notarytool submit "$1" --keychain-profile "$profile" --wait
}
if [[ "$identity" != - ]]; then
    ditto -c -k --keepParent "$app" "$out/notarize.zip"
    notarize "$out/notarize.zip"
    rm "$out/notarize.zip"
    xcrun stapler staple "$app"
    xcrun stapler validate "$app"
fi

# Paths in dmg.json are relative to the repository.
if command -v uvx >/dev/null 2>&1; then
    build_image=(uvx --from dmgbuild==2.0.0 dmgbuild)
else
    python3 -m venv "$out/tools"
    "$out/tools/bin/pip" install --quiet dmgbuild==2.0.0
    build_image=("$out/tools/bin/dmgbuild")
fi
# Spotlight may still hold the new application open.
for attempt in 1 2 3 4 5; do
    if "${build_image[@]}" -s packaging/macos/dmg.json 'RoomKit Code' "$dmg"; then break; fi
    if [[ "$attempt" == 5 ]]; then exit 1; fi
    sleep 15
done
if [[ "$identity" == - ]]; then
    echo "$dmg $version is for tests: it has an ad-hoc signature, and Gatekeeper refuses it."
    exit 0
fi
codesign --force --timestamp --sign "$identity" "$dmg"
notarize "$dmg"
xcrun stapler staple "$dmg"
xcrun stapler validate "$dmg"
spctl --assess --type execute "$app"
echo "$dmg $version is signed and notarized."
