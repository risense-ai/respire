# Preview #376 · Edit identity draft

2026-12-28, Windows x64, task/p376, base c627ea57e58156b794e23009ba92b58a7f02ea72.
The containing commit identifies the draft. #374 (requires #370 and #373) is open
with no independent verdict recorded on the issue. Rerun against the audited
store after #374 PASS. Independent review and integration remain pending.

## Decision for #375 and #377

Within a verified account, space, database and binding generation, identify a
submitted edit by its existing op_id and check the submitted object id.
Resolve its immutable seq from the pending row. For a dirty, locally captured
head require that seq to equal the greatest retained seq for that id across
**all** states. A missing or terminal operation has no pending match. A clean
row has no dirty head even if pruning exposes an older pending ancestor.
A receipt may retire a historical operation without clearing the current edit.
Revalidate scope and evaluate this predicate in the same transaction as the
terminal update, before changing state. V1 uses the submitted operation paired
with the validated ordered response. V2 also checks the echoed op_id.

This relies on atomic capture for each eligible edit, protection from remote
overwrite while pending, and correct dirty bookkeeping. Ambiguous legacy
ownership or a missing capture requires reconciliation before applying the rule.
Unbound writes have no upload identity. A new per-object counter would require
another durable head-to-operation mapping, backfill and atomic updates during
capture and requeue. It would still need scope validation and the submitted
op_id. The scenarios below expose no ordering gap requiring that counter.

The test-only LOOKUP uses one statement with unique op_id and memories.id
searches and a covering sync_outbox_object(id, seq DESC) seek. EXPLAIN showed
three indexed searches, zero scans and zero temporary sorts. Classification
copies no bodies and runs no codecs. The global memory_revision() token in
revision.rs changes on unrelated content edits. sync_base.rev and sync_v2_cursor
track remote progress. None participates in the predicate.

## Expected and observed heads

Numbers are actual database seq values in separate fresh fixtures. Assertions
compare submitted op_ids at runtime, including after close and reopen.

| Input | Observed winner and pending evidence |
| --- | --- |
| Equal-time x A1 → B2 → A3 | B2 then A3. Late A1 is historical even with byte-identical A3. |
| Tombstone 4 → recreate A5 | Delete 4 then live A5. After other object 6, base 42, cursor 900 and restart, x remains A5. Wrong id and other store miss. |
| Confirm B2 before A1 | Visible B2, clean. A1 stays historical through B2 pruning and restart. Late A1 leaves B2 and zero pending. |
| Abort receipt after state update | SQLite rolls back. A1 remains current with identical retry bytes on reopen. Matching retry leaves clean A1. |
| Unbound A → B → delete → C | Visible C, zero operations through restart. |
| Legacy parent x1, x2, y3, x4 | Ordinary reopen preserves original pending operations. First V2 replaces them with x5, y6, x7. Heads y6 and x7, parent of x7 is x5. |
| Changed epoch then explicit reset | Epoch change refuses and retains work. Reset yields x8, y9, x10. Heads y9 and x10, parent of x10 is x8. |

Both rebuilds invalidate the old boundary and old op_ids, retain archived
parent/base evidence at transition, and clear replacement bases. Ordinary V2
reopen preserves serialized operations. History retention after maintenance
and protocol reconciliation remain separate work.

## Reproduction and limits

Run from the worktree with a disposable HOME and USERPROFILE under
target/profile376, RSRS_DATA_DIR under that home, TEMP and TMP in its tmp
subdirectory and CARGO_TARGET_DIR under target/p376. Use provisioned Cargo
and Rustup caches. On this machine set ORT_LIB_PATH to the cached DirectML
ORT directory (f7c654b3 prefix), prepend it to PATH and set LINK=directml.lib.

    cargo test --offline --locked --manifest-path apps/runtime/Cargo.toml -p respire_storage --lib -j 2 edit_identity -- --nocapture

Six tests executed, zero failures, 91 filtered. Test executable SHA-256
FAD8E468C6D8B83C18B656765E2FD7C039D6E9EAE3518F8F3E0538C3B724D740.
The synthetic fixture supplies eligibility via dirty and uses put_inner_policy
with authoritative writes to reach real triggers despite the legacy dirty-row
time tie guard. Public equal-time admission, binding and generation checks,
structured capture, converted stores and end-to-end sync are UNTESTED.

A disposable control called confirm(&store, &aba[0], false) immediately after
capturing A3 in the ABA fixture. The existing acknowledge cleared dirty with
two operations still pending (expected dirty A3). Its envelope comparison
cannot distinguish A1 from A3. #377 owns that production change. The draft
classifies stale receipts read-only. After interruption the last committed
queue is the recovery point. Reopen and retry the same submitted operation.
Discard the temporary fixture to repeat the experiment.
