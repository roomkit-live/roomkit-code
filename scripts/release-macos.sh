#!/usr/bin/env bash
# Sign and notarize the disk image of a draft release, on the Mac that holds the
# Developer ID, from the binaries that the release workflow built and signed:
#   CODESIGN_IDENTITY='Developer ID Application: …' APPLE_NOTARY_PROFILE=… \
#     bash scripts/release-macos.sh v1.2.3
# It uploads nothing: it ends with the command that does.
set -euo pipefail
cd "$(dirname "$0")/.."
tag=${1:?Usage: bash scripts/release-macos.sh v1.2.3}
: "${CODESIGN_IDENTITY:?Name the Developer ID Application identity}"
: "${APPLE_NOTARY_PROFILE:?Name the profile saved by xcrun notarytool store-credentials}"
repo=roomkit-live/roomkit-code
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
gh release download "$tag" --repo "$repo" --dir "$work" --pattern '*-apple-darwin*'
binaries=()
for arch in aarch64 x86_64; do
    name="roomkit-code-$tag-$arch-apple-darwin"
    minisign -V -H -q -P "$(cat src/updates/release-key.pub)" \
        -m "$work/$name.sha256" -x "$work/$name.sha256.minisig"
    (cd "$work" && shasum -a 256 -c "$name.sha256")
    chmod 755 "$work/$name"
    binaries+=("$work/$name")
done
bash scripts/package-macos.sh "${binaries[@]}"
python3 scripts/check-macos-app.py dist/macos/roomkit-code-macOS.dmg
printf 'Add it to the draft:\n  gh release upload %s dist/macos/roomkit-code-macOS.dmg --repo %s\n' "$tag" "$repo"
