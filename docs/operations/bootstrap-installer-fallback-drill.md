# Bootstrap Installer Signing and Mirror Fallback Drill

## Code Signing Policy

- **macOS (`Respire-Installer` and `Respire-Installer.dmg`)**:
  - Release tag builds (`client2-v*`) in `.github/workflows/release.yml` (`bootstrap-installer` job) reuse `apps/client2/scripts/macos-signing.sh`.
  - Required GitHub Actions secrets: `APPLE_CERTIFICATE_P12`, `APPLE_CERTIFICATE_PASSWORD`, `APPLE_API_KEY_P8`, `APPLE_API_KEY_ID`, `APPLE_API_ISSUER_ID`.
  - `bootstrap-installer` fails closed if signing or notarization credentials are missing on a release tag, signs the universal `lipo` binary (`sign_macos_bundle`), creates `Respire-Installer.dmg`, signs (`sign_macos_dmg`), notarizes and staples (`notarize_macos_dmg`), and computes `installer-SHA256SUMS` over the final stapled artifacts.
- **Windows (`Respire-Setup.exe`) and Linux (`respire-installer-linux-{amd64,arm64}`)**:
  - Currently published unsigned with strict SHA-256 checksums in `installer-SHA256SUMS` and full-file SHA-256 verification before installation.

## All-Mirrors-Down Fallback Drill

1. Verify automatic failover from unhealthy mirrors (`502`, HTML error pages, timeouts) to direct GitHub Releases origin, and fail-closed behavior during a total outage:

   ```bash
   cd apps/installer
   go test -v -run TestAllMirrorsDownFallbackDrill .
   ```

2. Verify `installer-manifest.json` health refresh refuses to overwrite existing mirrors when all candidate mirrors fail:

   ```bash
   node --test scripts/installer-manifest.test.mjs
   ```
