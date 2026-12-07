#!/usr/bin/env bash
# Self-test for scripts/macos-signing.sh. Runs on Linux and macOS with fixture
# versions of the Apple tools on PATH; it never imports a real certificate and
# never contacts Apple.
set -euo pipefail
cd "$(dirname "$0")/.."

script="$PWD/scripts/macos-signing.sh"
[[ -f "$script" ]] || { echo "missing $script" >&2; exit 1; }

work=$(mktemp -d "${TMPDIR:-/tmp}/respire-signing-test.XXXXXX")
trap 'rm -rf "$work"' EXIT

fixtures="$work/bin"
state="$work/runner"
mkdir -p "$fixtures" "$state"

cat > "$fixtures/uname" <<'EOF'
#!/usr/bin/env bash
[[ "${1:-}" == -s ]] && { echo Darwin; exit 0; }
for candidate in /bin/uname /usr/bin/uname; do
    [[ -x "$candidate" ]] && exec "$candidate" "$@"
done
exit 1
EOF
cat > "$fixtures/security" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
log="${FIXTURE_SECURITY_LOG:?}"
echo "security $*" >> "$log"
case "$1" in
    create-keychain|set-keychain-settings|unlock-keychain|import|set-key-partition-list)
        ;;
    delete-keychain)
        keychain="$2"
        [[ -e "$keychain" ]] && rm -f "$keychain"
        ;;
    list-keychains)
        if [[ " $* " == *" -s "* ]]; then
            while [[ "$1" != -s ]]; do shift; done
            shift
            printf '%s\n' "$@" > "$FIXTURE_KEYCHAIN_STATE"
        else
            printf '%s\n' "$(cat "$FIXTURE_KEYCHAIN_STATE" 2>/dev/null || echo '"/Users/test/Library/Keychains/login.keychain-db"')"
        fi
        ;;
    find-identity)
        cat "$FIXTURE_IDENTITIES"
        ;;
    *) echo "unexpected security command: $*" >&2; exit 1;;
esac
EOF
cat > "$fixtures/xcrun" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
log="${FIXTURE_NOTARY_LOG:?}"
echo "xcrun $*" >> "$log"
case "$1" in
    notarytool)
        case "$2" in
            submit)
                printf '{"id":"00000000-0000-0000-0000-000000000001","status":"%s"}\n' "${FIXTURE_NOTARY_STATUS:-Accepted}"
                ;;
            log)
                echo '{"issues":["fixture rejection"]}'
                ;;
            *) exit 1;;
        esac
        ;;
    stapler)
        ;;
    *) exit 1;;
esac
EOF
cat > "$fixtures/codesign" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
echo "codesign $*" >> "${FIXTURE_CODESIGN_LOG:?}"
case "$1" in
    -d) printf 'Identifier=ai.risense.respire.client2\nTeamIdentifier=ABCDE12345\n' ;;
esac
EOF
cat > "$fixtures/spctl" <<'EOF'
#!/usr/bin/env bash
echo "spctl $*" >> "${FIXTURE_CODESIGN_LOG:?}"
EOF
chmod +x "$fixtures"/*
printf '%s\n' '    "/Users/test/Library/Keychains/login.keychain-db"' > "$work/keychains"
cat > "$work/identities" <<'EOF'
  1) 0123456789ABCDEF0123456789ABCDEF01234567 "Developer ID Application: Test Team (ABCDE12345)"
     1 valid identities found
EOF
: > "$work/security.log"
: > "$work/notary.log"
: > "$work/codesign.log"
echo 'fixture certificate payload' > "$work/certificate.p12"
echo 'fixture api key payload' > "$work/authkey.p8"

export PATH="$fixtures:$PATH"
export RUNNER_TEMP="$state"
export GITHUB_ACTIONS=true
export GITHUB_ENV="$work/github-env"
export FIXTURE_SECURITY_LOG="$work/security.log"
export FIXTURE_NOTARY_LOG="$work/notary.log"
export FIXTURE_CODESIGN_LOG="$work/codesign.log"
export FIXTURE_KEYCHAIN_STATE="$work/keychains"
export FIXTURE_IDENTITIES="$work/identities"
: > "$GITHUB_ENV"

fail() { echo "FAIL: $*" >&2; exit 1; }
pass() { echo "ok - $*"; }

# 1. No credentials: warn, succeed, and never touch the Keychain.
out=$(bash "$script" prepare 2>&1) || fail 'prepare without credentials must succeed'
grep -q 'not configured' <<<"$out" || fail 'missing warning without credentials'
grep -q '::warning' <<<"$out" || fail 'missing GitHub warning annotation'
if grep -q 'create-keychain' "$work/security.log"; then
    fail 'no credentials must not create a keychain'
fi
pass 'no credentials fall back to ad-hoc without touching the Keychain'

# 2. Partial credentials: fail loudly, never silently downgrade.
if APPLE_CERTIFICATE_P12=abc bash "$script" prepare >/dev/null 2>&1; then
    fail 'a certificate without its password must fail'
fi
if APPLE_API_KEY_P8=abc bash "$script" prepare >/dev/null 2>&1; then
    fail 'an API key without its key id must fail'
fi
pass 'partial credentials fail closed'

# 3. Complete credentials: import, resolve the Developer ID identity, export
#    the notarization environment, then clean everything up.
b64() { base64 < "$1" | tr -d '\n'; }
mkdir -p "$work/Xcode/Contents/Developer" "$work/Xcode/Contents/SharedFrameworks/DVTFoundation.framework/Versions/A/Resources"
: > "$work/Xcode/Contents/SharedFrameworks/DVTFoundation.framework/Versions/A/Resources/DeveloperIDCA-G2.cer"
export DEVELOPER_DIR="$work/Xcode/Contents/Developer"
APPLE_CERTIFICATE_P12="$(b64 "$work/certificate.p12")" \
APPLE_CERTIFICATE_PASSWORD=fixture-password \
APPLE_API_KEY_P8="$(b64 "$work/authkey.p8")" \
APPLE_API_KEY_ID=FIXTUREKEY1 \
APPLE_API_ISSUER_ID=00000000-0000-0000-0000-000000000002 \
    bash "$script" prepare 2>/dev/null || fail 'prepare with complete credentials must succeed'
grep -q 'DeveloperIDCA-G2.cer' "$work/security.log" ||
    fail 'prepare must import the Developer ID G2 intermediate from the toolchain'
grep -q '^CODESIGN_IDENTITY=Developer ID Application: Test Team (ABCDE12345)$' "$GITHUB_ENV" ||
    fail 'prepare must export the resolved Developer ID identity'
grep -q "^APPLE_API_KEY_PATH=$state/respire-macos-signing/private_keys/AuthKey_FIXTUREKEY1.p8$" "$GITHUB_ENV" ||
    fail 'prepare must export the decoded API key path'
[[ "$(cat "$state/respire-macos-signing/private_keys/AuthKey_FIXTUREKEY1.p8")" == 'fixture api key payload' ]] ||
    fail 'the API key must be base64 decoded'
head -n 1 "$work/keychains" | grep -q 'signing.keychain-db' ||
    fail 'the temporary keychain must be first in the search list'
grep -q 'login.keychain-db' "$work/keychains" ||
    fail 'the existing keychain must stay in the search list'
pass 'complete credentials import, resolve and export the signing configuration'

# 4. Notarization accepts only an Accepted verdict.
export APPLE_API_KEY_PATH="$state/respire-macos-signing/private_keys/AuthKey_FIXTUREKEY1.p8"
export APPLE_API_KEY_ID=FIXTUREKEY1
FIXTURE_NOTARY_STATUS=Accepted bash -c 'source "$1"; notarize_macos_artifact fixture.zip' _ "$script" 2>/dev/null ||
    fail 'an Accepted notarization must succeed'
grep -q 'notarytool submit' "$work/notary.log" || fail 'notarytool submit was not called'
if FIXTURE_NOTARY_STATUS=Invalid bash -c 'source "$1"; notarize_macos_artifact fixture.zip' _ "$script" 2>/dev/null; then
    fail 'a rejected notarization must fail'
fi
pass 'notarization status is enforced'

# 5. Cleanup removes the temporary keychain and restores the search list.
bash "$script" cleanup 2>/dev/null || fail 'cleanup must succeed'
[[ ! -e "$state/respire-macos-signing" ]] || fail 'cleanup must remove the state directory'
[[ "$(head -n 1 "$work/keychains")" == '/Users/test/Library/Keychains/login.keychain-db' ]] ||
    fail 'cleanup must restore the original keychain search list'
pass 'cleanup restores the keychain search list'

# 6. Signing and verification paths.
mkdir -p "$work/Respire.app/Contents/MacOS"
: > "$work/Respire.app/Contents/MacOS/respire"
CODESIGN_IDENTITY='Developer ID Application: Test Team (ABCDE12345)' \
    bash -c 'source "$1"; sign_macos_bundle "$2"' _ "$script" "$work/Respire.app" 2>/dev/null ||
    fail 'sign_macos_bundle must succeed with an identity'
grep -q -- '--options runtime --timestamp' "$work/codesign.log" ||
    fail 'a Developer ID signature must enable the hardened runtime and timestamp'
CODESIGN_IDENTITY='Developer ID Application: Test Team (ABCDE12345)' \
APPLE_API_KEY_PATH=/fixture/AuthKey.p8 APPLE_API_KEY_ID=FIXTUREKEY1 \
    bash -c 'source "$1"; verify_macos_gatekeeper "$2"' _ "$script" "$work/Respire.app" 2>/dev/null ||
    fail 'the Gatekeeper check must run for signed bundles'
grep -q 'spctl --assess --type execute' "$work/codesign.log" ||
    fail 'the Gatekeeper assess step was not executed'
pass 'signing uses the hardened runtime and Gatekeeper assessment'

echo 'macOS signing self-test passed'
