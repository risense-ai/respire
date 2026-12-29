# Synthetic Vault compatibility vectors

The fixture is generated only from fixed public test strings and byte sequences.
It contains no real credential, profile, model, OS keychain export, or user data.

The wrapping definitions come from the pinned Windows release source
`risense-ai/respire-runtime@1d8a1bda4b6c43ec4df0dad8f4578908e13ba322`,
`crates/crypto/src/crypto.rs`. Generation is an independent Node crypto
implementation, not a call into the Runtime under test. Each version checks
both historically used data namespaces; v2 wrapping itself is namespace-neutral.
Vault v4 uses the A3 Secret Key as the unlock factor, not a login password.
The provided values are intentionally public and must be used only in tests.

Regenerate explicitly with Node 26 or later:
`node test-cases/fixtures/crypto/generate-vault-vectors.mjs --write`.
Verify deterministic generation by omitting `--write`. Generation does not
certify the production unlock path, legacy OS keyring lookup, or SQLite upgrade.

For an independent native check, use the included
verify-runtime-vectors.rs as src/main.rs in a disposable Cargo project.
Depend on the current Runtime crates/crypto package (path dependency) and
anyhow = "1", hex = "0.4", serde_json = "1". Run the probe with the absolute
path of vault-v1-v4.json. It calls the actual SessionKeys methods, compares
the complete synthetic plaintext and root key, and rejects a wrong factor
for each vector. This tests crypto behavior, not a real OS keyring lookup.

## Compiled Runtime unlock and legacy local RPC (Windows)

Build the included `seed-runtime-vault-case.rs` as `src/main.rs` in a
disposable Rust 2021 package. Depend on the current Runtime storage crate
(`respire_storage` path) and `anyhow = "1"`, `serde_json = "1"`, and
`rusqlite = { version = "0.32", features = ["bundled", "functions"] }`.
The seed invokes the real witness function registration and is only for
newly copied synthetic test databases.

Run `node test-cases/fixtures/crypto/verify-runtime-vault-win.mjs <owned-temp-dir>
<absolute-runtime-exe> <lowercase-runtime-sha256> <absolute-seed-exe>`.
The test verifies the binary digest and published endpoint before sending
fixture factors. It checks wrong-factor refusal and correct-factor unlock
of the same owned process in all eight cases, and authenticated legacy
`/api/rpc` `show` reads the exact expected UTF-8 bytes. The original frozen
data ciphertext is also verified separately. The retrieval row carries the
same plaintext in an actual historical memory record under the matching
synthetic key/domain, because the vector ciphertext by itself is a raw string.
This is an ID-based read, not vector-ranked recall or native OS credential
store coverage. It does not exercise other platforms.

## Published old client and plaintext-store sync (Windows)

Set `RSRS_TEST_OLD_RUNTIME` to the authentic published `v1.0.21-dev.17`
Windows executable and `CARGO_TARGET_DIR` to the task's shared target directory.
Run `cargo test --locked --manifest-path apps/runtime/Cargo.toml -p respire_app
--lib released_old_client_roundtrips_production_plaintext_sync -- --ignored --nocapture`.
The Node fixture pins executable SHA-256
`ce42f64781e736759bcb23860979a3e8bcec997514c24e2907d3ddc206f13c8a`.
It copies the frozen empty old database into a disposable profile and uses only
public synthetic Vault v4 factors. Production `sync_all` supplies the new-client
payload. The real old Runtime executes `sync`, `show`, `promote`, and `sync`;
the new client receives the old client's resealed relationship edit. All four
V1/V2 and marked/unmarked combinations check plaintext absence on captured cloud
requests and preserve body, title, tags, project, and author. Contract-1 metadata
uses the separate controlled-writer tests; old-client tests retain contract 0.
The loopback server only delivers scripted wire records and records requests.
This is not service conflict arbitration, model-dependent body editing, recall,
native credential storage, or cross-platform qualification.
