# Code standards

Prefer the smallest complete change that solves a real problem. Reuse the
surrounding design before adding a helper, dependency, option, or abstraction.
These standards apply to human and agent contributions.

## What a change contains

- **One goal.** State the user-visible problem and the intended behavior. Keep
  unrelated cleanup and future flexibility out of the diff.
- **Exact cases.** Name the inputs, success conditions, failure conditions, and
  compatibility boundaries. "Works" is not an acceptance criterion.
- **The whole path.** Follow the request through entry points, shared logic,
  persistence, API contracts, generated SDKs, clients, fixtures, and docs.
- **A sibling sweep.** Inspect every caller and adjacent branch that can share
  the defect. Fix the shared cause rather than one visible symptom.
- **Honest reads.** A failed, denied, malformed, or incomplete read is unknown,
  not empty, missing, or permission to overwrite. Fail closed and surface the
  error at the boundary. Do not swallow errors or invent successful defaults.
- **Short lock ownership.** Never do blocking I/O, hashing, inference, callbacks,
  or waits under reader locks. Copy the required state, release the lock, then
  do the work and revalidate identity or generation before publishing.
- **User settings stay user settings.** Never override an explicit selection,
  proxy, thread count, model, storage location, or preference to make a path work.
  Defaults apply only when the setting is absent.
- **Small files and UI.** Keep source files at or below 600 lines. Split by
  responsibility instead of raising the limit. Respect existing UI budgets;
  split crowded views instead of raising size, scrolling, or layout budgets.
  Prefer new production source files at or below about 250 lines, with unit
  tests in sibling `tests.rs` or `*.test.*` files.
- **Costed hot paths.** Account for allocations, copies, hash passes, queries,
  disk reads, lock duration, polling, and thread use. Measure representative
  input sizes. Idle status must not trigger full scans or background rebuilds.
- **Explicit failures.** Keep validation and cleanup. Do not add silent fallback,
  fake-success paths, layered retries, or arbitrary caps to hide a root cause.

Write source, comments, scripts, and documentation in English. Product translations
belong in dedicated i18n resources. Non-test Rust must contain zero `.unwrap()`
or `.expect()` calls. Keep app build manifests independent and enforce the
ownership boundaries in [AGENTS.md](../AGENTS.md).

Runtime owns SQLite and business state. Core accepts in-memory data. CLI and
Client2 use Runtime contracts. Edit canonical contracts and regenerate SDKs;
never maintain a second handwritten DTO set. Preserve legacy profiles, Vault
versions, public CLI behavior, and capability-based discovery.

## Tests

- **Prove the regression.** A bug fix includes a fail-first test. Temporarily
  revert only the fix, observe the expected failure, restore the fix, and record
  the passing result. Do this in your own worktree without touching others' edits.
- **Zero live network.** Tests do not contact public services, download models,
  or use real accounts. Use local fixtures or test-owned loopback services.
  Provision dependencies separately; missing prerequisites are explicit failures.
- **Real fixtures.** Exercise actual parsers, storage formats, migrations, and
  protocol shapes using sanitized representative data. Do not replace the
  behavior under test with a stub that merely repeats the implementation.
- **Behavior over implementation.** Assert observable outputs, state transitions,
  refusal paths, and compatibility. Avoid snapshots of source spelling or
  private call order unless that order itself protects a required invariant.
- **Red on main is a bug now.** Do not dismiss a failing check as pre-existing.
  Reproduce and report it with scope and ownership; fix it in scope or track the
  blocker explicitly. Never weaken assertions to get a green run.
- **Isolate the profile.** Give every run a temporary HOME and RSRS_DATA_DIR;
  isolate USERPROFILE on Windows too. Never use a real library or credential
  store. Restore environment changes and leave user files untouched.
- **Finish what you start.** Stop and join owned child processes and threads,
  close handles, and remove temporary resources even on failure. Do not kill
  unrelated processes by name.
- **One full suite per box.** Coordinate expensive runs. Use targeted checks
  during iteration, then one relevant full suite; do not stack competing suites.
- **Report coverage.** Name the command, platform, input, and observed result.
  Mark unavailable checks UNTESTED with the reason. A mock pass is not native
  integration acceptance, and a skipped case is not a pass.

Use [test-cases](../test-cases/README.md) and its compatibility fixtures for
cross-component behavior. Keep positive, negative, restart, cancellation, and
cleanup cases where the changed lifecycle requires them.

## Acceptance and PR review

1. **Run it.** Exercise the changed user path with the real component build.
   Verify the output and persisted result, not just a successful build or setup.
2. **Break it on purpose.** Try malformed input, denied reads, cancellation,
   interruption, stale identity, and restart where relevant. Verify refusal,
   rollback, resource cleanup, and preservation of existing data.
3. **Check supported platforms.** Windows paths, process spawning, reparse points,
   and command encoding differ from Unix. Linux credential behavior must remain
   Linux-only. Test affected platforms or mark them UNTESTED explicitly.
4. **Review independently.** A fresh read-only reviewer checks the goal, whole
   path, sibling sweep, contracts, evidence, and risks. Concrete P0/P1 defects
   block acceptance; track lower-priority edge cases as advisory follow-ups.
5. **Merge the reviewed head.** Record the reviewed commit SHA. If it changes,
   rerun affected checks and review the delta. Use
   `gh pr merge <number> --match-head-commit <reviewed-sha>` when merging with
   GitHub CLI. Never merge a newer, unreviewed head.
6. **Verify releases.** Check the built artifact's identity, version, digest,
   installation, launch, upgrade, and relevant rollback or recovery path.
   Confirm behavior from the distributed artifact on the target platform.
   A merged PR or green source suite alone is not release verification.

## Commits and worktrees

Work on your own feature branch in `../.worktrees/<task>/respire`. Keep the main
clone clean, inspect status before editing, and preserve unrelated work.
Never reset, overwrite, or remove another author's files.
When Rust agents run in parallel worktrees, isolate `CARGO_TARGET_DIR` per
worktree to avoid build locks and competing artifacts.

Use one goal per commit and a Conventional Commit subject. The commit body
records the reason, behavior change, exact verification commands and outcomes,
and any untested cases. Keep contract and affected implementation changes
reviewable together. Commit and push only when authorized.

After the third occurrence of a failure pattern, promote the lesson into this
document and add an in-tree guard test. Promote a hard architectural violation
immediately. [LESSONS.md](../LESSONS.md) holds the incident evidence and
remaining limitations; prose alone is not an automated guard.
