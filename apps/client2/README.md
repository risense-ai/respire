# Respire Client2

This directory contains the Wails desktop client imported for CARD-008 under
OpenSpec `003-monorepo-merge-and-release-bridge`.

The import is **not ready for integration**. See
[SOURCE-PROVENANCE.md](SOURCE-PROVENANCE.md) for the exact source revision,
preserved safety behavior, migration exceptions, and verification results.

The application retains the source desktop shell, tray, onboarding, quick
panel, memory views, diary, models, accounts and
spaces, injection, settings, updates, operations, and
diagnostics. Model management retains GPU/CPU selection and the original
uninstall workflow. Source preservation is not proof of compatibility with
the monorepo Runtime.

## Local checks

Run the repository guardrail command from the monorepo root:

```text
node scripts/check-guardrails.mjs
```

Client2 uses the monorepo's generated Go Runtime SDK. Generate it from the
pinned contract as described in [Runtime SDKs](../../packages/README.md) before
running Go checks or desktop build scripts. Keep `GOMODCACHE` and `GOCACHE`
outside the worktree. Once the locked dependencies are available locally,
`GOPROXY=off`, `GOSUMDB=off`, and `GOTOOLCHAIN=local` keep Go checks offline.

Run component checks from this directory:

```text
go vet ./...
go test ./...
node scripts/test-account-session-state.cjs
node scripts/test-client-refresh.cjs
node scripts/test-settings-proxy.cjs
```

The JavaScript tests execute production frontend code with synthetic DOM and
backend fixtures. They do not validate a real browser or native Wails window.
Native Runtime integration tests require separately supplied fixture artifacts.
Set `RESPIRE_TEST_REAL_RUNTIME` to the executable inside the verified extracted
package, `RESPIRE_TEST_REAL_RUNTIME_VERSION` to its exact version, and
`RESPIRE_TEST_REAL_RUNTIME_METADATA` to the matching `runtime-build-<target>.json`.
The real-Runtime fixtures install all declared native resources through the
normal managed installation path.

## Preview local library and first sync

The selected library owner and the cloud account are separate identities.
Client2 confirms both, plus the server, selected profile, space and Runtime
generation, before requesting first sync. Runtime authorizes binding and owns
the initial pull, collision handling and queue admission. A fresh local owner
must not be replaced with the cloud user hash in the library selection check.

Login and registration use Runtime's host-control transaction. Runtime may
select another account directory; the authentication dialog discloses this
before submission. The original library stays on the device. Inspect the
selected directory after login before confirming Link library to sync. Client2
does not move databases or override Runtime's selection to attach a session.

`scripts/test-sync-bind-e2e.mjs` covers fresh and migrated owner shapes in English
and Chinese, including disclosure, cancellation, stale confirmation and restart.
`TestExplicitSyncBinding` checks the host request against synthetic loopback
responses. These checks do not qualify actual conversion, native credential
custody or a real login-to-binding transaction. Rerun real-binary evidence after
the #405 prerequisites independently pass; the Preview draft grants no gate
approval or integration authorization.

## macOS signing and notarization

`scripts/macos-signing.sh` owns Developer ID signing and notarization for the
macOS artifacts. `build.sh` signs `Respire.app` with the hardened runtime,
notarizes and staples the bundle before zipping it; `build-dmg.sh` signs and
notarizes the DMG after its final bytes exist, staples it, and verifies the
shipped app's team inside the mounted image. Without an identity both scripts
keep the historical ad-hoc signature, so local builds need no Apple account.

The tag release workflow imports a temporary keychain on the macOS runners and
removes it at the end of the job. Configure these repository secrets:

| Secret | Purpose |
| --- | --- |
| `APPLE_CERTIFICATE_P12` | Base64-encoded `Developer ID Application` certificate with its private key. |
| `APPLE_CERTIFICATE_PASSWORD` | Password of that `.p12` file. |
| `APPLE_API_KEY_P8` | Base64-encoded App Store Connect team API key (`.p8`). |
| `APPLE_API_KEY_ID` | Key ID of that API key. |
| `APPLE_API_ISSUER_ID` | Issuer ID of the App Store Connect team. |

Create the certificate as `Developer ID Application` (not `Apple Distribution`,
which only serves App Store distribution) in the developer portal or Xcode,
then export it with its private key from the Keychain Access "My Certificates"
category. The helper imports Xcode's `DeveloperIDCA-G2.cer` intermediate into
the temporary keychain first, because the G2 intermediate is not part of the
base macOS trust store; a `.p12` that carries the intermediate as well is still
fine. Verify locally with:

```sh
openssl pkcs12 -in certificate.p12 -nokeys -passin pass:'<password>' | grep 'subject='
```

The workflow resolves the identity from the imported keychain instead of a
hard-coded certificate name, so certificate rotation needs no code change.
Pull-request dry runs never import the secrets; they only build ad-hoc
packages. A manual dispatch from `main` does import them, which exercises the
whole signing path before a tag exists. When the identity imports but
notarization credentials are missing, the macOS build fails instead of
publishing a signed but unnotarized artifact. With no Apple secrets at all the
job warns and keeps the ad-hoc output, so releases are not blocked before the
secrets exist.

For a local signed build, export the resolved identity and key path by hand,
because `prepare` only persists them through `GITHUB_ENV`:

```sh
security import certificate.p12 -k "$(security default-keychain -d user | tr -d ' "')" -P '<p12 password>' -T /usr/bin/codesign
export CODESIGN_IDENTITY='Developer ID Application: <team name> (<TEAMID>)'
export APPLE_API_KEY_PATH="$PWD/AuthKey_<KEYID>.p8" APPLE_API_KEY_ID='<KEYID>'
export APPLE_API_ISSUER_ID='<issuer uuid>'
bash scripts/build.sh && bash scripts/build-dmg.sh
```

`bash scripts/test-macos-signing.sh` runs the helper against fixture Apple
tools, so the import, failure and cleanup paths are covered without a
certificate or a network call.

## Licensing

First-party source uses the root Respire Noncommercial License 1.0, copied
into [LICENSE](LICENSE) for component packaging. Third-party notices and font
licenses remain in `internal/desktop/frontend/notices.txt` and
`internal/desktop/frontend/fonts/*-OFL.txt`.
