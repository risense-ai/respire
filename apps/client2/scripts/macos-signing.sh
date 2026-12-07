#!/usr/bin/env bash
# Developer ID signing and notarization for the macOS desktop artifacts.
#
# Source this file to reuse the functions, or run it directly:
#   macos-signing.sh prepare   import credentials for the current CI job
#   macos-signing.sh cleanup   remove the temporary keychain and key file
#   macos-signing.sh status    print the resolved signing configuration
#
# `prepare` is idempotent and succeeds with a warning when no Apple Developer
# credentials are configured: the build scripts then fall back to the ad-hoc
# signature they used before notarization existed. A partial credential set is
# a configuration error, never a silent downgrade.
#
# Keep this file compatible with the macOS system Bash (3.2).
set -euo pipefail

MACOS_SIGNING_STATE_NAME="respire-macos-signing"
MACOS_NOTARY_ARGS=()

macos_info() {
    printf '%s\n' "$*" >&2
}

macos_die() {
    printf 'macos-signing: %s\n' "$*" >&2
    exit 1
}

macos_state_dir() {
    printf '%s/%s' "${RUNNER_TEMP:-${TMPDIR:-/tmp}}" "$MACOS_SIGNING_STATE_NAME"
}

macos_require_darwin() {
    [[ "$(uname -s)" == Darwin ]] || macos_die 'Apple signing requires macOS'
}

macos_signing_available() {
    [[ -n "${CODESIGN_IDENTITY:-}" ]]
}

macos_notarization_available() {
    [[ -n "${NOTARY_KEYCHAIN_PROFILE:-}" ]] && return 0
    [[ -n "${APPLE_API_KEY_PATH:-}" && -n "${APPLE_API_KEY_ID:-}" ]]
}

macos_warn() {
    if [[ -n "${GITHUB_ACTIONS:-}" ]]; then
        printf '::warning title=%s::%s\n' "$1" "$2"
    fi
    macos_info "$2"
}

# Fill MACOS_NOTARY_ARGS with the notarytool authentication arguments.
macos_notary_arguments() {
    MACOS_NOTARY_ARGS=()
    if [[ -n "${NOTARY_KEYCHAIN_PROFILE:-}" ]]; then
        MACOS_NOTARY_ARGS=(-p "$NOTARY_KEYCHAIN_PROFILE")
        return 0
    fi
    if [[ -n "${APPLE_API_KEY_PATH:-}" && -n "${APPLE_API_KEY_ID:-}" ]]; then
        MACOS_NOTARY_ARGS=(-k "$APPLE_API_KEY_PATH" -d "$APPLE_API_KEY_ID")
        if [[ -n "${APPLE_API_ISSUER_ID:-}" ]]; then
            MACOS_NOTARY_ARGS+=(-i "$APPLE_API_ISSUER_ID")
        fi
        return 0
    fi
    return 1
}

macos_decode_credentials() {
    local value="$1"
    printf '%s' "$value" | tr -d '[:space:]' |
        python3 -c 'import base64, sys; sys.stdout.buffer.write(base64.b64decode(sys.stdin.buffer.read()))'
}

# Signing is all-or-nothing: with an identity the artifacts are signed and
# notarized, without any Apple credentials they stay ad-hoc. An identity without
# notarization credentials is a misconfiguration, never a silent downgrade.
macos_require_complete_configuration() {
    macos_signing_available || return 0
    macos_notarization_available || macos_die \
        'CODESIGN_IDENTITY is set but no notarization credentials are available; unset the identity for an ad-hoc build'
}

# Sign the staged bundle with Developer ID, the hardened runtime and a secure
# timestamp; without an identity the historical ad-hoc signature is kept.
# `--deep` is not used for signing: the bundle has no nested code to re-sign.
sign_macos_bundle() {
    local bundle="$1"
    if macos_signing_available; then
        codesign --force --options runtime --timestamp \
            --sign "$CODESIGN_IDENTITY" "$bundle"
    else
        codesign --force --deep --sign - "$bundle"
    fi
    codesign --verify --deep --strict "$bundle"
}

# Gatekeeper must accept the notarized bundle without network access, which is
# what a stapled ticket proves.
verify_macos_gatekeeper() {
    local bundle="$1"
    macos_signing_available || return 0
    spctl --assess --type execute --verbose=2 "$bundle"
}

# Submit one archive to the Notary service and fail with its log on rejection.
notarize_macos_artifact() {
    local artifact="$1"
    local output id status
    macos_notary_arguments || macos_die \
        'No notarization credentials: set NOTARY_KEYCHAIN_PROFILE or APPLE_API_KEY_PATH/APPLE_API_KEY_ID'

    if ! output=$(xcrun notarytool submit "$artifact" "${MACOS_NOTARY_ARGS[@]}" \
        --wait --timeout "${NOTARY_TIMEOUT:-15m}" --output-format json); then
        macos_die "The Notary service did not accept $artifact"
    fi
    id=$(python3 -c 'import json,sys; print(json.load(sys.stdin)["id"])' <<<"$output" 2>/dev/null || true)
    status=$(python3 -c 'import json,sys; print(json.load(sys.stdin)["status"])' <<<"$output" 2>/dev/null || true)
    if [[ -z "$id" || -z "$status" ]]; then
        macos_info "$output"
        macos_die "Could not parse the Notary response for $artifact"
    fi
    if [[ "$status" != Accepted ]]; then
        macos_info "Notarization status for $artifact: $status"
        xcrun notarytool log "$id" "${MACOS_NOTARY_ARGS[@]}" >&2 || true
        macos_die "Notarization failed for $artifact"
    fi
    macos_info "Notarization accepted $artifact ($id)"
}

# Notarize the app bundle and attach its ticket so the shipped copy validates
# offline. The app must already carry a Developer ID signature.
notarize_macos_bundle() {
    local bundle="$1"
    local work archive status=0
    macos_signing_available || macos_die 'Cannot notarize an ad-hoc signed bundle'
    work=$(mktemp -d "${TMPDIR:-/tmp}/respire-notarize.XXXXXX")
    archive="$work/$(basename "$bundle" .app).zip"
    ditto -c -k --sequesterRsrc --keepParent "$bundle" "$archive"
    notarize_macos_artifact "$archive" || status=$?
    if [[ "$status" -eq 0 ]]; then
        xcrun stapler staple "$bundle" || status=$?
        xcrun stapler validate "$bundle" || status=$?
    fi
    rm -rf "$work"
    return "$status"
}

sign_macos_dmg() {
    local dmg="$1"
    macos_signing_available || macos_die 'Cannot sign a DMG without a Developer ID identity'
    codesign --force --timestamp --sign "$CODESIGN_IDENTITY" "$dmg"
    codesign --verify --verbose=2 "$dmg"
}

notarize_macos_dmg() {
    local dmg="$1"
    macos_signing_available || macos_die 'Cannot notarize an unsigned DMG'
    notarize_macos_artifact "$dmg"
    xcrun stapler staple "$dmg"
    xcrun stapler validate "$dmg"
}

macos_credentials_present() {
    [[ -n "${APPLE_CERTIFICATE_P12:-}" || -n "${APPLE_CERTIFICATE_PASSWORD:-}" ||
        -n "${APPLE_API_KEY_P8:-}" || -n "${APPLE_API_KEY_ID:-}" ||
        -n "${APPLE_API_ISSUER_ID:-}" || -n "${NOTARY_KEYCHAIN_PROFILE:-}" ]]
}

# Developer ID leaf certificates chain to the G2 intermediate, which is not part
# of the base macOS trust store. Xcode ships it, so import it from the selected
# toolchain; without the intermediate the imported identity is reported as
# CSSMERR_TP_NOT_TRUSTED and cannot sign anything.
macos_import_developer_id_intermediate() {
    local keychain="$1" developer_dir xcode_root candidate
    developer_dir="${DEVELOPER_DIR:-}"
    if [[ -z "$developer_dir" ]] && command -v xcode-select >/dev/null 2>&1; then
        developer_dir=$(xcode-select -p 2>/dev/null || true)
    fi
    # Strip the trailing Contents/Developer instead of joining with "..": the
    # path must resolve even when the fixture toolchain has no Developer
    # directory, and on Linux a missing component makes ".." unresolvable.
    xcode_root="${developer_dir%/Contents/Developer}"
    for candidate in \
        "$xcode_root/Contents/SharedFrameworks/DVTFoundation.framework/Versions/A/Resources/DeveloperIDCA-G2.cer" \
        /Applications/Xcode.app/Contents/SharedFrameworks/DVTFoundation.framework/Versions/A/Resources/DeveloperIDCA-G2.cer; do
        if [[ -f "$candidate" ]]; then
            security import "$candidate" -k "$keychain" -f x509 >/dev/null 2>&1 || macos_die \
                "Could not import the Developer ID G2 intermediate from $candidate"
            return 0
        fi
    done
    macos_info 'Developer ID G2 intermediate not found in Xcode; relying on the keychain trust settings.'
}

macos_prepare() {
    macos_require_darwin
    local state keychain key_path identity password line
    local existing_keychains=()

    if ! macos_credentials_present; then
        macos_warn 'macOS signing skipped' \
            'Apple Developer credentials are not configured; macOS archives stay ad-hoc signed and are not notarized.'
        return 0
    fi

    [[ -n "${APPLE_CERTIFICATE_P12:-}" && -n "${APPLE_CERTIFICATE_PASSWORD:-}" ]] || \
        macos_die 'APPLE_CERTIFICATE_P12 and APPLE_CERTIFICATE_PASSWORD must be set together'
    [[ -n "${APPLE_API_KEY_P8:-}" && -n "${APPLE_API_KEY_ID:-}" ]] || \
        macos_die 'APPLE_API_KEY_P8 and APPLE_API_KEY_ID must be set together for notarization'

    # A failed import must not leave a temporary keychain in the user's search
    # list; the workflow's cleanup step only runs after a successful prepare.
    trap 'status=$?; if [[ $status -ne 0 ]]; then macos_cleanup; fi' EXIT

    state="$(macos_state_dir)"
    # A previous failed or interrupted run may still own a search-list entry.
    [[ ! -d "$state" ]] || macos_cleanup >/dev/null 2>&1 || true
    rm -rf "$state"
    mkdir -p "$state"
    chmod 700 "$state"

    macos_decode_credentials "$APPLE_CERTIFICATE_P12" > "$state/certificate.p12"
    chmod 600 "$state/certificate.p12"
    mkdir -p "$state/private_keys"
    chmod 700 "$state/private_keys"
    key_path="$state/private_keys/AuthKey_${APPLE_API_KEY_ID}.p8"
    macos_decode_credentials "$APPLE_API_KEY_P8" > "$key_path"
    chmod 600 "$key_path"

    keychain="$state/signing.keychain-db"
    password=$(openssl rand -hex 24)
    security create-keychain -p "$password" "$keychain"
    security set-keychain-settings -lut 21600 "$keychain"
    security unlock-keychain -p "$password" "$keychain"
    macos_import_developer_id_intermediate "$keychain"
    security import "$state/certificate.p12" -k "$keychain" -f pkcs12 \
        -P "$APPLE_CERTIFICATE_PASSWORD" \
        -T /usr/bin/codesign -T /usr/bin/security -T /usr/bin/productbuild
    security set-key-partition-list -S apple-tool:,apple: -s -k "$password" "$keychain" >/dev/null

    while IFS= read -r line; do
        line="${line#"${line%%[![:space:]]*}"}"
        line="${line%"${line##*[![:space:]]}"}"
        line="${line%\"}"
        line="${line#\"}"
        [[ -n "$line" ]] && existing_keychains+=("$line")
    done < <(security list-keychains -d user)
    if [[ "${#existing_keychains[@]}" -gt 0 ]]; then
        printf '%s\n' "${existing_keychains[@]}" > "$state/keychains"
        security list-keychains -d user -s "$keychain" "${existing_keychains[@]}"
    else
        : > "$state/keychains"
        security list-keychains -d user -s "$keychain"
    fi

    identity=$(security find-identity -v -p codesigning "$keychain" 2>/dev/null |
        sed -n 's/^[[:space:]]*[0-9]*) [0-9A-F]\{40\} "\(.*\)"$/\1/p' |
        grep '^Developer ID Application: ' | head -1 || true)
    [[ -n "$identity" ]] || \
        macos_die 'The imported certificate has no valid Developer ID Application identity with its private key'

    if [[ -n "${GITHUB_ENV:-}" ]]; then
        {
            printf 'MACOS_SIGNING=developer-id\n'
            printf 'CODESIGN_IDENTITY=%s\n' "$identity"
            printf 'APPLE_API_KEY_PATH=%s\n' "$key_path"
            printf 'APPLE_API_KEY_ID=%s\n' "$APPLE_API_KEY_ID"
            printf 'APPLE_API_ISSUER_ID=%s\n' "${APPLE_API_ISSUER_ID:-}"
        } >> "$GITHUB_ENV"
    fi
    macos_info "Developer ID identity ready: $identity"
}
macos_cleanup() {
    local state keychain line
    local restore=()
    state="$(macos_state_dir)"
    keychain="$state/signing.keychain-db"
    if [[ -d "$state" ]]; then
        if [[ -f "$state/keychains" ]]; then
            while IFS= read -r line; do
                [[ -n "$line" ]] && restore+=("$line")
            done < "$state/keychains"
            if [[ "${#restore[@]}" -gt 0 ]]; then
                security list-keychains -d user -s "${restore[@]}" || true
            fi
        fi
        security delete-keychain "$keychain" >/dev/null 2>&1 || true
        rm -rf "$state"
    fi
    if [[ -n "${GITHUB_ENV:-}" ]]; then
        {
            printf 'MACOS_SIGNING=\n'
            printf 'CODESIGN_IDENTITY=\n'
            printf 'APPLE_API_KEY_PATH=\n'
        } >> "$GITHUB_ENV"
    fi
    macos_info 'Removed the temporary macOS signing credentials.'
}

macos_status() {
    if macos_signing_available; then
        macos_info "identity: $CODESIGN_IDENTITY"
    else
        macos_info 'identity: ad-hoc'
    fi
    if macos_notarization_available; then
        macos_info 'notarization: configured'
    else
        macos_info 'notarization: disabled'
    fi
}

if [[ "${BASH_SOURCE[0]}" == "$0" ]]; then
    case "${1:-}" in
        prepare) macos_prepare ;;
        cleanup) macos_cleanup ;;
        status) macos_status ;;
        *) macos_die 'usage: macos-signing.sh {prepare|cleanup|status}' ;;
    esac
fi
