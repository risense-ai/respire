# Change 011: Diary SSE Progress and Resume

## Why

[Issue #168](https://github.com/risense-ai/respire/issues/168) tracks diary progress that can publish one SSE revision per fragment, duplicated Client2 message regex parsers, a process-wide test gate, and redundant work when resuming a candidate diary index. Large cache-hit runs can repeatedly render Models even while the operation percentage remains unchanged.

## Surfaces

Surfaces: runtime-http, runtime-core, client2-ui

## What Changes

- Add optional `phase`, `done`, and `total` fields to `OperationStatus` in the [OpenAPI 3.1 contract](../../../contracts/runtime-api/openapi.yaml), preserving existing required fields, routes, and event names.
- Specify per-operation throttling of unknown-total `switch-diary` SSE updates while preserving initial, first-fragment, phase-change, and final-count frames and unthrottled cancellation/watchdog checkpoints.
- Require Client2 Models to read structured fields directly and use `message` only as human-readable text.
- Specify operation-scoped test gates and safe reuse of unchanged, complete candidate diary sources on resume.
- Align the [mock fixture](../../../prototypes/mock-api/fixture.js) and [prototype screens](../../../prototypes/pages/screens.js) with structured unknown-total, known-total, and terminal states.

## Scope and Delivery

This Wave 1 MUST update only Resource artifacts: this Change, the [canonical Runtime spec](../../specs/runtime-api/spec.md), the [canonical desktop spec](../../specs/desktop-ui/spec.md), the contract, and the mock/prototype. Product implementation and SDK regeneration SHALL remain pending. Wave 1 neither records Maintainer approval nor claims Issue #168 is complete.

Before any later product edits, the Maintainer MUST approve this Change and label Issue #168 `spec:approved`; the Resource artifacts MUST then be committed first under Mode A. That later wave MUST land generated SDK changes and Runtime/Client2 implementation together, with independent verification.

## Compatibility and Acceptance

Existing clients MAY ignore the new optional fields. Existing operation routes, required fields, generic percentages, probe gates, incumbent serving behavior, background indexing, and legacy integrations MUST remain compatible. No new endpoint or capability flag is introduced.

The [design](design.md), [tasks](tasks.md), [Runtime delta](specs/runtime-api/spec.md), and [desktop delta](specs/desktop-ui/spec.md) define acceptance. Wave 1 MUST pass the three repository governance gates and the existing mock API suite. Later product checks remain explicitly pending.
