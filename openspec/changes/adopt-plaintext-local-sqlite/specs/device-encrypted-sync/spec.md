## ADDED Requirements

### Requirement: SYN-1 Durable versions

Runtime SHALL commit eligible edits and their immutable snapshots atomically and match receipts to captured versions.

#### Scenario: Interrupted edit

- **WHEN** a write transaction aborts
- **THEN** neither the change nor its new operation is visible

#### Scenario: Late receipt

- **WHEN** A is acknowledged after B was edited with the same timestamp
- **THEN** B stays pending until its own confirmation

#### Scenario: Local use before binding

- **WHEN** an unbound user edits a record repeatedly
- **THEN** local changes persist with zero cloud queue entries and first binding reconciles eligible heads before upload

#### Scenario: Minimum identity and retention

- **WHEN** an existing scoped operation identity passes the concurrent edit and restart cases
- **THEN** the queue reuses it and retains only versions required for pending delivery, history or recovery

#### Scenario: First V2 negotiation or explicit snapshot reset

- **WHEN** first V2 negotiation finds a pending child of a legacy-confirmed parent or an explicit snapshot reset is applied
- **THEN** preserve the old lineage, rebuild pending IDs and per-object ancestry in order with unknown bases and prevent delayed old receipts from confirming replacements

#### Scenario: Ordinary retry

- **WHEN** the same negotiated scope restarts without a reset
- **THEN** the original pending operation identity and envelope survive without requeue

### Requirement: SYN-2 Ciphertext egress

Clients SHALL transmit only existing protocol metadata and encrypted business payloads to the unchanged server.

#### Scenario: Retry after server commit

- **WHEN** an upload reply is lost and the client restarts
- **THEN** the same sealed bytes are reused and V2 retains its operation ID

#### Scenario: Unavailable key

- **WHEN** a key is unavailable or the account binding changes
- **THEN** no business payload is sent and the edit stays available locally

#### Scenario: Encoded operation exceeds the limit

- **WHEN** a single sealed operation exceeds the effective batch size
- **THEN** retain the pending version, report an explicit error and never send it or mark it acknowledged

#### Scenario: Legacy fallback

- **WHEN** a V1 batch returns 404
- **THEN** both batch items and single-record calls omit user, set embedding_enc to an empty string and preserve sealed content

#### Scenario: V2 operation

- **WHEN** a V2 batch is prepared
- **THEN** each operation retains its existing identity and ancestry fields and the encrypted blob includes user without local projections

### Requirement: SYN-3 Inbound recovery

Runtime SHALL authenticate incoming content before applying it and durably preserve undecodable evidence before advancing past it.

#### Scenario: V2 mixed page

- **WHEN** a page contains a malformed remote payload and a valid record
- **THEN** the visible valid head survives and cursor advancement requires the raw failed version and its reason in the same committed transaction

#### Scenario: V1 decode failure

- **WHEN** one item in a legacy fetch cannot be decoded
- **THEN** the entire fetch rolls back and the previous cursor remains active

#### Scenario: V1 rejection

- **WHEN** a V1 response rejects a submitted version
- **THEN** preserve rejected evidence, refetch the winner and protect newer local work even after restart

#### Scenario: V2 saved conflict

- **WHEN** the server saves a conflict for a known operation
- **THEN** retire only that upload, preserve both recoverable versions and leave newer edits pending

#### Scenario: History restore

- **WHEN** a resolution reply is lost
- **THEN** the original recovery intent remains usable and any restored edit follows the encrypted push path

### Requirement: SYN-4 Mixed writers

The candidate SHALL interoperate with supported old clients on the deployed cloud contract with no required server changes.

#### Scenario: Old writer edits new content

- **WHEN** a shipped client reads, edits and reparents a candidate record and syncs back
- **THEN** new clients retain all unrelated business fields or surface a recoverable conflict before loss

#### Scenario: Old-only service

- **WHEN** old clients sync before and after a candidate session
- **THEN** authentication, incremental updates and deletions continue on the same server build
