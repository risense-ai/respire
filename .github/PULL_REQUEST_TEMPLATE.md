## Problem and result

Explain the concrete problem and the behavior after this change.
Link the related Issue; use `Fixes owner/repo#number` only when it is completed.

## Scope

- Affected components and callers:
- Contract, generated SDK, fixture, and documentation updates:
- Sibling paths inspected:
- Explicit exclusions:

## Verification

List exact commands, platform, and observed results. Mark missing checks
`UNTESTED` with a reason. Distinguish mock checks from native integration.

| Check | Command or action | Result |
| --- | --- | --- |
| Relevant checks and tests | | |
| Regression with fix reverted | | |
| Regression with fix restored | | |
| Changed user path and failure cases | | |

## Review checklist

- [ ] The diff solves one goal and covers the whole affected path.
- [ ] Failed reads remain unknown and fail closed; user settings are preserved.
- [ ] App boundaries, storage/Vault compatibility, and public interfaces are preserved.
- [ ] Source files stay within 600 lines and existing UI budgets are respected.
- [ ] Non-test Rust contains no unwrap or expect calls.
- [ ] Repository prose is English; localized strings stay in i18n resources.
- [ ] Tests use isolated profiles, no live services, and clean up owned resources.
- [ ] Security-sensitive paths and external execution have been inspected.
- [ ] Relevant docs and recurring lessons are updated.
- [ ] An independent reviewer checked this head; co-authors are credited accurately.

Mark inapplicable items with a reason.

## Risks and release checks

Describe compatibility risks, untested platforms, and artifact installation,
upgrade, or recovery checks needed before release.

Reviewed commit SHA:
