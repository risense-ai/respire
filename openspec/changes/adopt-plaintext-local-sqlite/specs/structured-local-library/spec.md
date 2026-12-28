## ADDED Requirements

### Requirement: LOC-1 Structured authority

Runtime SHALL persist complete, structured memory content and relationships and serve ordinary local operations without decryption.

#### Scenario: Long content

- **WHEN** a user edits the tail of a Unicode entry beyond character 500 and restarts
- **THEN** show and recall use the new full body and unrelated raw fields remain identical

#### Scenario: Deleted entries

- **WHEN** a record is deleted
- **THEN** active listings exclude it and its tombstone remains available to sync

#### Scenario: Soft deletion and permanent purge

- **WHEN** a soft-deleted fresh or converted row is restored, deleted again and permanently purged twice
- **THEN** the initial restore succeeds, both purge calls succeed, subsequent ordinary restore returns 404 and no live plaintext, old body, vector or derived hit survives

#### Scenario: Remote purge and expiry

- **WHEN** a winning remote empty tombstone arrives or a deleted row reaches its purge age
- **THEN** the same clearing rule applies even with empty legacy columns, preserves required audit and recovery evidence, records the purge without a user edit echo and leaves non-due rows intact

#### Scenario: Minimal storage authority

- **WHEN** an existing metadata column can represent the complete typed value
- **THEN** the value has one writable authority and any derived projection has an owner and an invalidation rule

### Requirement: LOC-2 Independent readiness

Runtime SHALL support local use without a cloud account or Vault after conversion and preserve owner and network admission.

#### Scenario: Unavailable credentials

- **WHEN** a migrated or new space opens offline with no keyring
- **THEN** CRUD, diary, CLI, MCP and recall succeed while cloud work is paused

#### Scenario: Account switch

- **WHEN** the user signs out of A and binds B while A has pending edits
- **THEN** local files survive and B receives no operations or receipts belonging to A

### Requirement: LOC-3 Portable access

Runtime SHALL expose memory_entries to read-only SQLite tools and create standalone consistent backups.

#### Scenario: Online backup

- **WHEN** a committed write is still in WAL at backup time
- **THEN** the snapshot contains the write and opens offline without sync credentials

#### Scenario: Backup scope

- **WHEN** a portable copy and a private rollback image are prepared from a library with grants
- **THEN** the portable copy excludes access_grants and the private image retains them without altering the source

#### Scenario: Third-party reader

- **WHEN** a reader selects active entries from the view in read-only mode
- **THEN** the documented columns include full content without runtime-specific SQL functions

### Requirement: LOC-4 Scoped performance

Runtime SHALL preserve scoped writes, cache invalidation and lightweight status reads from #359.

#### Scenario: Warm status

- **WHEN** an unchanged warm status snapshot is polled repeatedly
- **THEN** the poll path performs no per-request filesystem probe

#### Scenario: Scoped mutation

- **WHEN** a single scoped edit runs on a large library
- **THEN** the query plan avoids a library-wide scan and the changed entry becomes visible

#### Scenario: Resource budgets

- **WHEN** the candidate runs against the frozen baseline fixtures
- **THEN** each measured cost meets its predeclared budget and each additional mechanism has a verified need
