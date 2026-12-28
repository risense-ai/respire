## ADDED Requirements

### Requirement: MIG-1 Verified admission

Runtime SHALL identify the actual source schema and ownership and verify a private online backup before modifying a legacy library.

#### Scenario: Missing destination

- **WHEN** the selected path is absent
- **THEN** only verified fresh creation at an unused destination can initialize it and an expected or ambiguous library remains in recovery

#### Scenario: Legacy versions

- **WHEN** a supported v0 or v1 library is selected
- **THEN** the owner can defer conversion or proceed after disclosure and successful original-factor verification

#### Scenario: Invalid input

- **WHEN** a library is newer, inconsistent, inaccessible or cannot be backed up
- **THEN** conversion stops without replacing or mutating the original

### Requirement: MIG-2 Transactional parity

Conversion SHALL preserve all authoritative business values, original encrypted evidence, pending effects and audit history in one verified transaction.

#### Scenario: Populated conversion

- **WHEN** a library has WAL data, historical rows and a sent but unconfirmed operation
- **THEN** manifests match, retry bytes and ancestry survive and no synthetic edits are queued

#### Scenario: Unknown prior delivery

- **WHEN** a verified legacy pending operation has intact ownership, identity and original envelope but no sent flag
- **THEN** keep its original version as possibly delivered and use V1 refetch or V2 idempotent retry for bound work

#### Scenario: Legacy device-only children

- **WHEN** two device-only spaces with independent pending histories migrate and only one is later bound
- **THEN** preserve the original active child and both aliases, send no unbound operations and enqueue eligible reconciled heads in the bound child exactly once

#### Scenario: Corrupt middle row

- **WHEN** a required source value cannot be authenticated or fails semantic comparison
- **THEN** the entire transition rolls back including schema, version and triggers

#### Scenario: Independent controls

- **WHEN** a valid target database silently changes a raw kind, nested extension, relationship, pending operation or content tail
- **THEN** the independent comparison detects each change and blocks qualification even when quick_check passes

### Requirement: MIG-3 Recovery and release

Runtime SHALL recover one complete generation after interruption and preserve subsequent edits during a rollback rehearsal.

#### Scenario: Crash around commit

- **WHEN** the runtime terminates immediately before or after commit
- **THEN** two consecutive restarts show a complete old or new generation without duplicate capture

#### Scenario: Interrupted device-space handoff

- **WHEN** startup resumes between a database commit and publication of the matching ownership receipt or selection
- **THEN** complete or recover the verified scope set before admission, block ambiguous selection and never default to the parent or send another space's work

#### Scenario: Rollback with new edits

- **WHEN** the owner needs to restore after further offline changes
- **THEN** both generations remain available and switching waits for verified reconciliation

#### Scenario: Unrepresentable downgrade

- **WHEN** an older reader cannot preserve a later field, pending operation or receipt
- **THEN** preserve both complete generations, keep sync paused and block the switch

#### Scenario: Unverified compatibility

- **WHEN** a required migration, privacy or legacy interoperability case lacks evidence
- **THEN** release remains on hold
