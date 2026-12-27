#!/usr/bin/env bash
# Build the Apple Silicon desktop DMG, sign and notarize it when Apple Developer
# credentials are configured, verify the final bytes and append their hash.
# CLI and Runtime are downloaded independently at first use until upstream macOS
# component releases are signed with Developer ID and hardened runtime.
set -euo pipefail
cd "$(dirname "$0")/.."

app="dist/Respire.app"
dmg="dist/respire-darwin-arm64.dmg"
volname="Respire"

[[ "$(uname -s)" == Darwin ]] || { echo "DMG builds need macOS (hdiutil)" >&2; exit 1; }
[[ -d "$app" ]] || { echo "$app is missing; run scripts/build.sh first" >&2; exit 1; }
[[ ! -e "$app/Contents/Resources/bootstrap" ]] || {
    echo 'DMG must not bundle unsigned macOS CLI or Runtime components' >&2
    exit 1
}
if file "$app/Contents/MacOS/respire" | grep -qv arm64; then
    echo "the bundle binary is not arm64; the full DMG is Apple Silicon only" >&2
    exit 1
fi
# shellcheck source=scripts/macos-signing.sh
source scripts/macos-signing.sh
macos_require_complete_configuration
codesign --verify --deep --strict "$app"

# The image must ship exactly the signed app bytes; an unsigned or stale bundle
# would be a separate, unsigned product.
expected_team=""
if macos_signing_available; then
    expected_team=$(codesign -d --verbose=2 "$app" 2>&1 | sed -n 's/^TeamIdentifier=//p')
    [[ -n "$expected_team" && "$expected_team" != 'not set' ]] || {
        echo "the app bundle is missing a Developer ID team identifier" >&2
        exit 1
    }
fi

staging=$(mktemp -d)
mountpoint=$(mktemp -d)
trap 'hdiutil detach "$mountpoint" -force >/dev/null 2>&1 || true; rm -rf "$staging" "$mountpoint"' EXIT

# ditto preserves extended attributes, including a stapled notarization ticket;
# a plain cp could silently drop it.
ditto "$app" "$staging/Respire.app"
ln -s /Applications "$staging/Applications"

rm -f "$dmg"
hdiutil create -volname "$volname" -srcfolder "$staging" -ov -format UDZO "$dmg" >/dev/null

if macos_signing_available; then
    # Sign, notarize and staple the image before verification so the checked
    # bytes are the bytes that ship.
    sign_macos_dmg "$dmg"
    notarize_macos_dmg "$dmg"
fi

# Mount-verify-unmount the final image: volume contents, symlink target, the
# signature of the shipped app, and the stapled tickets.
hdiutil attach -readonly -nobrowse -mountpoint "$mountpoint" "$dmg" >/dev/null
[[ -d "$mountpoint/Respire.app" ]] || { echo "mounted volume is missing Respire.app" >&2; exit 1; }
[[ -L "$mountpoint/Applications" ]] || { echo "mounted volume is missing the /Applications symlink" >&2; exit 1; }
[[ "$(readlink "$mountpoint/Applications")" == /Applications ]] || { echo "Applications symlink must target /Applications" >&2; exit 1; }
[[ ! -e "$mountpoint/Respire.app/Contents/Resources/bootstrap" ]] || { echo "DMG contains bundled components" >&2; exit 1; }
codesign --verify --deep --strict "$mountpoint/Respire.app"
if macos_signing_available; then
    shipped_team=$(codesign -d --verbose=2 "$mountpoint/Respire.app" 2>&1 | sed -n 's/^TeamIdentifier=//p')
    [[ "$shipped_team" == "$expected_team" ]] || {
        echo "the app inside the DMG is not signed by the expected team" >&2
        exit 1
    }
    xcrun stapler validate "$mountpoint/Respire.app"
fi
hdiutil detach "$mountpoint" >/dev/null

(cd dist && shasum -a 256 "respire-darwin-arm64.dmg") >> dist/SHA256SUMS
# Re-sign the checksums file listing so zip and DMG hashes sit side by side.
grep -q "respire-darwin-arm64.zip" dist/SHA256SUMS || {
    echo "dist/SHA256SUMS lost the zip line; refusing to leave a partial manifest" >&2
    exit 1
}
echo "DMG ready: $dmg" >&2
