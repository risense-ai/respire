# Preview qualification

Use [the delivery plan](tasks.md) and [evidence gates](acceptance.md) for decisions. Only the original #361, #362 and #365 results carry forward into V2 #361. The original deadline (2026-12-29 03:38:05 UTC) elapsed without a waiver.

## Cleanup baseline

At Preview [c880536b](https://github.com/risense-ai/respire/commit/c880536b957e4dfdb49efbcb1f9c4be8c90232a8), [#414](https://github.com/risense-ai/respire/pull/414) was verified closed and unmerged. Its retained branch `task/plaintext-preview-qualification` points to [320a4b46](https://github.com/risense-ai/respire/commit/320a4b461e74fc502f4aad0aa90db3fdd7f8b794), outside Preview ancestry. Retain the review history and check the cumulative diff for bulk imports at #441 and #447.

## Evidence still required

M27's reviewed [preparation checkpoints](tasks.md#2-m27--cleanup-before-local-integration) cover changed existing paths. #445 is excluded from preparation deferral: full independent real-sync acceptance is required before the #447 preparation checkpoint. Full shared structured schema/write/reopen, transaction and recall acceptance remains with #367, #371 and #373 and their integrated phase audits. The #447 preparation checkpoint does not close the cleanup issues or establish full integration acceptance. It cannot satisfy #363/#366; revalidate each affected case through the real entry path when ready.

- #363 requires the supported roster, oldest supported real-service replay and sanitized proof of the deployed API revision, immutable package or image and effective configuration. Packaging source alone cannot establish equivalence.
- #366 depends on #363. The [baseline audit](../../../test-cases/fixtures/db/baseline-audit.md), [Windows replay](../../../test-cases/fixtures/db/legacy-readers.md) and [V1 replay](../../../test-cases/fixtures/db/v1-only-363.md) cover only their recorded cases.
- Preserve the [original conversion and recovery receipts](https://github.com/risense-ai/respire/blob/c880536b957e4dfdb49efbcb1f9c4be8c90232a8/openspec/changes/adopt-plaintext-local-sqlite/qualification.md#L76-L103). Synthetic recovery cannot replace the six original cases. Require the [full recovery decision table](migration.md#recovery-decision-table) and preservation of later writes.
- An optional macOS ARM cancellation may be deferred only with capacity annotations, no runner and no steps. Record the PR, exact head and run as UNTESTED. Require native verification on assembled Preview before platform acceptance. Actual failures block. Never duplicate active runs.

See the [dated observations and platform gaps](https://github.com/risense-ai/respire/blob/c880536b957e4dfdb49efbcb1f9c4be8c90232a8/openspec/changes/adopt-plaintext-local-sqlite/qualification.md) for historical evidence. Revalidate each affected case on the integrated head.
