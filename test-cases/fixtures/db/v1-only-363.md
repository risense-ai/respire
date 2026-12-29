# #363 V1-only package verification and Windows replay plan

**Five byte matches. Linux loopback exercised. Deployment equivalence on HOLD.** The Preview roster at
`031e68fdcbbd423acba0ff096adb8978b7c3daf6` (`test-cases/fixtures/db/support-roster.md`)
identifies Linux x64 npm 0.1.0 as the earliest observed package and v0.2.1 as
the earliest observed Windows x64 release. The support floor remains open.

## Byte checks

Read the five existing files in ignored `target/v1probe/` with PowerShell 7.7
`Get-FileHash`. Each SHA-256 below matched the indicated upstream bytes or digest.

| File | Bytes | SHA-256 | Upstream |
| --- | ---: | --- | --- |
| old.exe | 30517248 | 50f3e3d60a37eed2b7d8d048029077bccf3613914ed92350e6c1a32d6c55e70a | GitHub asset 548204236 |
| npm.tgz | 1464 | 426bf903652d89c6f3c54615375bbf7e31d6d6dcacfa23dac014e3cb030335a5 | launcher, local SHA-256 after SRI match |
| npm-linux-x64.tgz | 13511753 | cedea52b20bf095d5aec540b9b39d352d16d86137caa4de2a58678ff6d9f3bd5 | Linux payload, local SHA-256 after SRI match |
| 9.tgz | 224132 | 44a2ed3b73208cd5fc7d87462e5607ec66eaa5b3deaba48873a4bfb50f5bd25c | GitHub tarball of Windows revision |
| a.tgz | 182222 | 7c334a01e9cda5f61303c72a255c1289f3c0c549f142e8f1adcb227169a9c3f6 | GitHub tarball of npm revision |

- Authenticated `gh api repos/one-memory/1memory/releases/tags/v0.2.1` returned
  the recorded ID, size and SHA-256 for `1memory-x86_64-pc-windows-msvc.exe`.
  The same repository's `commits/v0.2.1` endpoint resolved to
  `9878e22672374c6ef9b2bfa2d87919e32d23847d`. The PE machine is AMD64 (0x8664).
- For each npm version below, fetch `https://registry.npmjs.org/<package>/0.1.0`
  with the scope separator encoded as %2F. Both gitHeads were
  `a3d77f092852d127f53610cd0bf82fcd12b9cdf6`. Base64 SHA-512 of each compressed
  file matched its dist.integrity below. Node crypto.verify verified both
  registry signatures over UTF-8 `name@version:integrity` with ECDSA/SHA-256
  using [npm's registry key](https://registry.npmjs.org/-/npm/v1/keys)
  `SHA256:DhQ8wR5APBvFHLF/+Tc+AYvPOdTpcIDqOhxsBHRwC7U`.
- Stream each authenticated `gh api repos/one-memory/1memory/tarball/<full SHA>`
  directly into SHA-256. Both fresh responses matched the cached archives and
  their root directory names contained the expected commit. GitHub can regenerate
  compressed archives. These are observed hashes, with commit IDs as source pins.

| npm package at 0.1.0 | Signed integrity |
| --- | --- |
| @fslong520/1memory-cli | sha512-xCp1wueUsMFxUmTrTr25LntQYEbHM3K1kRQOOVk63KVaLGUTr83KVI/Bd7qzRZq3LXdEX0fTPTkjpFQ8w+l0IA== |
| @fslong520/1memory-cli-linux-x64 | sha512-iR7Jdkiz69flmVkAUrEHtSk/Xgj21KvETC3wBCLpAYOa1Zzl0j3EEMstHOBjWSQUlCWO5lRvB+exaxc5F80Iyg== |

Static tar inspection traced `package/bin/cli.js` to the Linux package.
Its `package/bin/1memory` is ELF64 x86-64 with PT_INTERP
`/lib64/ld-linux-x86-64.so.2` (GNU), SHA-256
`12b8c56b8835f807fc35e7a6cb3823af4d24e205ff480d767a6262f164c5fcb5`.

## Linux 0.1.0 replay on 2026-12-28 UTC

Use the verified ELF above with Debian amd64 6.12.117+deb13 in a disposable
RAM-only QEMU 11.2.0 guest. TCG, max CPU, 2 vCPUs, 4096 MiB, no disks, no NIC,
no shared directory, serial console only. The guest runs a synthetic V1 HTTP
peer on 127.0.0.1:18369. The Windows host never runs the old client. The stock
trixie initrd lacked GLIBC_2.43. Supply the loader, libc and libm from the
Debian 2.44-7 package together, plus libstdc++ from 14.2.0-19.

| Input | SHA-256 |
| --- | --- |
| qemu-system-x86_64.exe | c685be563d0e139596a8aa9ddb6be7236e205ab104b89a69a7798d1b319d11bc |
| Debian trixie installer netboot linux | 14159c607ad9762133db41e479dafecde1d6a5fe715a8d65d292a3262e4b6bed |
| Debian trixie installer netboot initrd.gz | 8931fe75c6fefc90009f833afd6bb52d10e6f30d9723664eeee5f4258a7eabc3 |
| libc6_2.44-7_amd64.deb | cc840db481ca03b3f9f124e099248c39ffc77355b81fffc194f9a8333badc0a0 |
| libstdc++6_14.2.0-19_amd64.deb | ab1fa05837aa7a92aae748fd07a18a35f7d18bb4a71c4724fe2bbf0e32089de0 |
| bge-base-zh-v1.5 onnx/model.onnx | 5e5619f7cca7380b824d329c157dba10bee7cc00d0c139e82fdb7906051b8e4f |
| tokenizer.json | 7dfbf1966ebf99d471c3796e9b457329d2b2182b817e144f1e904b957745c839 |
| Guest initrd including test harness | e6507ca2088149895f830fea8ca28ec2b8fb038325f6104806ae4dea45a2fb4c |

Use a new process per command. Set ONEMEMORY_MODEL_DIR to the guest model
directory and ONEMEMORY_NO_AUTOSYNC=1. Generate the offline session inside A,
copy just its session to blank B and suppress all keygen output. Remember one
synthetic marker with --force. Supply the loopback address and synthetic bearer
only after creation. Return blobs with user=local, increment the cursor on
accepted writes and return a blob only to clients behind the current cursor.

| Process and response | Observed request order and checks |
| --- | --- |
| A sync, HTTP 503 on push | GET /pull without since, POST /push, error exit |
| A sync, replaced=true | GET without since, byte-identical POST body, GET since=0 returns cursor 1 |
| B sync then show | GET without since, received one blob, decrypted marker present |
| A forget, clone A to C before sync | Both start with cursor 1 and pending tombstone |
| A sync, replaced=false | GET since=1, POST deleted=true, no cursor refetch |
| A sync again | Only GET since=1. No retry of the rejected tombstone |
| C sync, replaced=true | GET since=1, POST deleted=true, GET since=1 returns cursor 2 |
| B sync then show | GET since=1, one blob, ID present in missing response, marker absent |

Four POSTs had exactly id, ciphertext, nonce, embedding_enc, updated_at and
deleted. Each carried a 6201-character encrypted vector. The literal marker
was absent from all four bodies. Preserve the #359 empty embedding_enc on new
V1 uploads. The old writer's vector is a legacy input case. This peer tests
client behavior only. Server persistence and mixed-writer convergence remain open.

## Local rerun on 2026-12-29 UTC

WSL was unavailable. From the M20 worktree, use the cached QEMU inputs after
checking the QEMU, kernel, bundle and npm payload hashes above. The bundled
40,236,664-byte CLI matched the npm ELF byte for byte. The bundled boot script
and peer also matched the cached files.

```powershell
$p = (Resolve-Path ../../project5-evidence-20261229/v1only363/target/v1probe).Path
& "$p/qemu/qemu-system-x86_64.exe" -no-user-config -nodefaults `
  -machine pc,accel=tcg -cpu max -smp 2 -m 4096 -nic none -display none `
  -monitor none -serial stdio -no-reboot -kernel "$p/linux" -initrd "$p/bundle" `
  -append "console=ttyS0 quiet rdinit=/boot.sh panic=1"
```

**PASS** on the synthetic peer. Serial output showed `1memory 0.1.0`,
`RETRY IDENTICAL`, `SECOND_READER_OK`, `SECOND_DELETE_OK` and `PROBE_EXIT=0`.
All four pushes carried 6201-character vectors. Between `AFTER_REJECT` and
`TOMBSTONE` the only request was `PULL 1 1 0`. The accepted deletion came
from C. The [separate server run](server-equivalence.md) was outside this guest.

### Frozen server with the Linux npm 0.1.0 client

**PASS with one consumer deletion echo.** The same diskless QEMU guest ran
without a NIC. A second serial port relayed only V1 pull and push to a Windows
loopback service, supplying a disposable account bearer on the host. The service
was rebuilt offline from clean `fb370b2` with `cargo build --frozen` and a fresh
PostgreSQL 16.16 cluster. Health reported 1.0.1 and the pinned revision. Readiness
confirmed the database. This checks local sync only, not deployment equivalence.

- A started at cursor 16 and pushed one live row. B started with only A's
  offline session, pulled at cursor 17 and decrypted the marker (`SECOND_READER_OK`).
  Ciphertext, nonce and encrypted vector matched the upload byte for byte.
- A forgot the row and pushed a tombstone. Both A's refetch and B's incremental
  pull returned the same ID at cursor 18 with `deleted=true`. The server cleared
  `ciphertext`, `nonce` and `embedding_enc` from 472, 24 and 6201 characters to zero.
- B pushed the deletion back once with a 6201-character vector. All three pushes
  returned HTTP 200 and `replaced=true`. B's echo left the cursor at 18. Its
  refetch and next fresh-process sync both returned no rows for `since=18`.
  No fourth push occurred. B showed the missing ID without the marker
  (`SECOND_DELETE_OK`). Final full pull found one tombstone, zero live rows.
  The guest logged `RECHECK_OK` and `PROBE_EXIT=0`.

The npm client's `src/sync.rs` calls `LocalStore::forget` on an empty-ciphertext
tombstone. That marks a live row dirty, so the same sync pushes it and clears
the flag. The server's `service/src/store/sync.rs` treats a repeated deletion
as applied at the existing revision. No continuing loop appeared in this run.

## Proposed Windows replay (unexecuted)

Paths below refer to [v0.2.1 memory/src](https://github.com/one-memory/1memory/tree/9878e22672374c6ef9b2bfa2d87919e32d23847d/memory/src).

1. Use a disposable Windows x64 VM with a new local user, disconnected network
   adapters, host shares and clipboard disabled, and a test-owned loopback peer
   only. Start with an empty guest home and clean environment. Verify the guest
   Windows profile resolves inside the VM. `main.rs:210-235` and `auth.rs:14-23`
   use `dirs::home_dir()/.onememory/` for `onememory.db` and `session.json`.
   Changing HOME or RSRS_DATA_DIR alone provides no isolation guarantee.
2. Preflight guest dependencies including PE imports DirectML.dll, MSVCP140[_1].dll
   and VCRUNTIME140[_1].dll. Set ONEMEMORY_MODEL_DIR to an absolute offline
   bge-base-zh-v1.5 directory containing `onnx/model.onnx` and `tokenizer.json`.
   Even explicit sync loads BGE (`main.rs:699-715`, `memory/bge.rs:34-61`).
3. Offline `keygen --pass <synthetic-only>` bypasses BGE and writes a local
   session without remote fields. Suppress output and discard the guest after
   testing. The command prints recovery material and saves plaintext factors
   (`main.rs:522-544`, `auth.rs:35-70`). A missing session aborts before the
   environment unlock fallback. Saved addr/token take precedence over environment.
4. Set ONEMEMORY_NO_AUTOSYNC=1, ONEMEMORY_USER to a synthetic identity,
   ONEMEMORY_ADDR to the owned `http://127.0.0.1:<port>` base and ONEMEMORY_TOKEN
   to a dummy bearer accepted only by that peer. Reject redirects and unexpected
   routes. Use `remember <synthetic-text> --force` then explicit `sync`
   (`service.rs:616-626`, `main.rs:985-992,1345-1349`).
5. Expect GET /pull returning blobs, cursor, total and alive, then one POST /push
   per dirty row with id, ciphertext, nonce, embedding_enc, updated_at and deleted.
   Return a boolean replaced field. Include user on echoed blobs. For true expect
   GET /pull?since=<first cursor> and the returned cursor on restart. That second
   fetch consumes only the cursor, so separately test an intervening peer edit.
   In a second disposable guest with the same synthetic session and an empty DB,
   run `sync` before `show <id>`. Check the decrypted content. Repeat with
   `forget <id>` and sync both guests to verify deletion.
6. From separate single-row snapshots, compare replaced=false (dirty cleared,
   no second pull) with HTTP failure (current row remains pending, cursor write
   skipped). Check retry requests and row identity across restart. Earlier rows
   may already be cleared. Counts alone cannot establish convergence.
   See `transport/remote.rs:21-131`, `transport/local.rs:140-154` and `sync.rs:46-85`.
   The npm revision's `src/sync.rs:69-85` shares this dirty-clearing behavior.

Windows verification covered package identity and static source only.
Source-to-binary reproducibility, guest dependencies, Windows execution,
real server compatibility, mixed writers and migration remain unverified.
