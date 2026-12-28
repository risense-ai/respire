# #363 V1-only package verification and Windows replay plan

**Five byte matches. Behavioral qualification on HOLD.** The Preview roster at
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

Verification covered package identity and static source only. Source-to-binary
reproducibility, guest dependencies, execution, real server compatibility, mixed
writers, migration and independent replay remain unverified. No downloaded code
ran, no package was installed and no live profile or production service was used.
