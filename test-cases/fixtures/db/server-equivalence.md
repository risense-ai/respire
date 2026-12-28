# Preview #363 · unchanged server evidence

2026-12-28 UTC · Codex · Windows x64 · Project 5 M20.03

Respire baseline `cedb4e6f1dcf9c0c51c7813a6c302600dda59f0e`. Independent review of this comparison pending.

**Source match PASS. Deployed build and effective configuration UNTESTED.**
The latest successful main API package and the isolated server both identify
[respire-server 1.0.1 at fb370b2a49193db64d2530c9af9a2a3895fd231c](https://github.com/risense-ai/respire-server/tree/fb370b2a49193db64d2530c9af9a2a3895fd231c).
The workflow ends at package delivery. The actual rollout revision remains unknown.
Hold #363 and dependent gates for deployment equivalence.

## Build provenance · 2026-10-29 UTC

[Server CI](https://github.com/risense-ai/respire-server/actions/runs/40851419299)
and [Server image](https://github.com/risense-ai/respire-server/actions/runs/40851419555)
succeeded for that main push. The manual API workflow checked both results,
verified a clean checkout, supplied the SHA as `RSRS_BUILD_REVISION` and OCI
revision label, and rebuilt the image on Ubuntu 24.04. Both builds used
`service/Dockerfile`, locked release mode, Rust 1.95.0 and Debian trixie-slim.

| Receipt | Object | SHA-256 |
| --- | --- | --- |
| [API build](https://github.com/risense-ai/respire-server/actions/runs/40853182734/job/123377503253) | Docker image ID before save | `3bd88bec2f92dc01296fb12d0d110313eaa5a5920cd40748ac54a8a9a8902ead` |
| Same job | Uploaded ZIP 12888556030, 50,219,323 bytes | `7fdf0101c38c4a03e3336d8b9094780647e70eac57c112c311ea3c0401e366cd` |
| [Compose smoke and publish](https://github.com/risense-ai/respire-server/actions/runs/40851419555/job/123375087538) | CI Docker image ID | `b96e5702465dfe44dda5031b8371fc91adc27593a5bd29840bd5e900e758fc03` |
| Same job | GHCR manifest for `ghcr.io/risense-ai/respire-server:1.0.1-dev.40851419555` | `977441ff32849b16d5ea512bd05489dd58273608dd45bbb0ae2c0ccd4d0ed907` |

The two Docker image IDs differ. The smoke receipt applies to the CI image.
The [packaging workflow](https://github.com/risense-ai/respire-server/blob/fb370b2a49193db64d2530c9af9a2a3895fd231c/.github/workflows/api-deployment-artifact.yml)
sets one-day retention. The run's artifact list returned zero entries.
The ZIP digest comes from the upload log. The inner `server-image.tar.gz`
checksum and archive contents could not be independently verified.

## Configuration and observed behavior

The [operator guide](https://github.com/risense-ai/respire-server/blob/fb370b2a49193db64d2530c9af9a2a3895fd231c/docs/api-deployment.md)
and [deployment script](https://github.com/risense-ai/respire-server/blob/fb370b2a49193db64d2530c9af9a2a3895fd231c/deploy/ssh-deploy-api.sh#L180-L199)
use the packaged Compose file, external operator settings and an immutable
image ID with loopback binding. They reuse the restored database and replace
only the API service. Compose health and loopback readiness precede writing
`current-api-revision`. A failed attempt can leave an older marker in place.
The GitHub deployments query returned an empty list. Neither that list nor
artifact creation establishes which image served requests.

- **Linux CI.** Compose specifies PostgreSQL 16 Bookworm. The smoke job
  asserted schema 10, health source SHA and persistence across recreation.
  Its real `service/sync_probe.py` reported four versions and one processed
  conflict, including V2 replay, a rejected stale V1 write and repeated
  conflict resolution. The [service job](https://github.com/risense-ai/respire-server/actions/runs/40851419555/job/123371558913)
  recorded 146 passing tests.
- **Windows isolation.** The clean `server363/respire-server` checkout matched
  the package SHA. The sibling `target/debug/respire-server.exe` hashed to
  `0e32c01336d38e53e00e1dfb4c57aef2139a8dd563d9eecca81436e8c7e4bf3f`,
  matching the [two-device receipt](https://github.com/risense-ai/respire/issues/363#issuecomment-8138606364)
  and [baseline](legacy-readers.md). This native debug run used loopback,
  PostgreSQL 16.16, schema 10 and disabled mail. The retained synthetic
  observations on port 18363 show health and readiness 200, matching revision,
  anonymous capabilities 401, authenticated capabilities 200, protocols
  `[1,2]`, V2 selected, conflict resolution enabled, 100 items and 1,048,576
  bytes. V1 batch returned `replaced=[true]`, V2 snapshot returned one row
  at revision 1 and the same probe reported four versions and one processed
  conflict. The supplementary 404 fallback harness cannot establish deployed
  endpoint availability. This comparison reuses the recorded executions.

## Reproduction and recovery

From the Preview worktree in PowerShell, compare the run heads, job IDs and
artifact inventory. Inspect only build IDs, upload digest, push digests and
probe summaries in the linked job logs. The four local Git blob IDs below
must equal the corresponding HEAD entries in the clean server checkout.

~~~powershell
$repo = 'risense-ai/respire-server'
foreach ($workflow in 'ci.yml','server-image.yml','api-deployment-artifact.yml') {
  gh run list -R $repo -w $workflow -b main -L 3 --json databaseId,headSha,conclusion,createdAt,attempt,event
}
gh api "repos/$repo/actions/runs/40853182734/artifacts" --jq .total_count
gh api "repos/$repo/deployments" --jq 'map({id,sha,created_at})[:3]'
$server = '../../server363/respire-server'
git --no-optional-locks -C $server status -sb
git -C $server rev-parse HEAD
git -C $server hash-object compose.yaml service/Dockerfile Cargo.lock deploy/ssh-deploy-api.sh
Get-FileHash ../../server363/target/debug/respire-server.exe
~~~

| Input | Git blob |
| --- | --- |
| `compose.yaml` copied as `compose-api.yaml` | `44e2fd42dc21ae74ddfd80c289a1a0dec8c3404b` |
| `service/Dockerfile` | `081692916a062d889eb15aa6338c688442bcbe08` |
| `Cargo.lock` | `20aec6ac07db4c1244c51068de6192c9a36b17ef` |
| `deploy/ssh-deploy-api.sh` | `3bab8c98369b2c1557a0284ee8b81a041c01c002` |

Required external inputs for an isolated replay:

1. A dated, sanitized operator receipt tying the active image ID and OCI
   revision to the successful API marker, health source revision and readiness,
   accounting for any later rollback or interrupted attempt.
2. Access to the matching immutable image or retained verified API package,
   plus the applied Compose identity and a redacted description of effective
   database version/schema, authentication and mail modes, ingress limits
   and sync capabilities. Supply synthetic equivalents for credentials.

Resume from that verified image with a disposable database and fresh synthetic
profiles. Repeat the probe and compare capabilities and the two-device cases.
Discard the isolated state on mismatch and retain the original receipts.
An alternate deployed SHA requires fresh provenance and replay. No live
service or profile was accessed for this comparison.
