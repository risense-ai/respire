## ADDED Requirements

### Requirement: Complete plaintext records
Runtime SHALL store the complete working entry in structured SQLite fields and atomically capture each local edit in the existing outbox. The local version SHALL protect conditional writes and refresh derived state.

#### Scenario: A long entry survives restart
- **WHEN** the owner saves a Unicode body longer than 500 characters with ordered links and metadata, then reopens the database
- **THEN** standard read-only SQLite and Runtime return the same complete content, and a tail-only edit refreshes recall

#### Scenario: Capture fails
- **WHEN** the outbox insert fails during an edit
- **THEN** both the edit and its captured version roll back

### Requirement: Rebuild retrieval after conversion
Runtime SHALL rebuild derived retrieval data from complete plaintext with the selected model on each converted root, child or restored copy. It SHALL verify coverage and recall before publication.

#### Scenario: Rebuild cannot finish
- **WHEN** the model is unavailable or a rebuild is interrupted
- **THEN** the original and backup remain recoverable, no incomplete result is published and retry can finish the rebuild

#### Scenario: A later edit races an earlier worker
- **WHEN** only the Unicode tail after character 500 changes at the same timestamp and an old worker finishes late
- **THEN** the local version prevents stale publication, incremental recall uses the new entry and a clean restart reuses the verified index without another full rebuild

### Requirement: Existing encrypted sync contract
The client SHALL seal outgoing business content before transmission and use existing V1 and V2 formats, APIs and server behavior with zero cloud changes. It SHALL preserve inbound history, version identity and existing conflict semantics.

#### Scenario: Retry and late receipt
- **WHEN** a reply is lost, the client restarts and a later edit exists
- **THEN** the original operation retries with identical encrypted bytes and its receipt leaves the later edit pending

#### Scenario: Old and new clients share a space
- **WHEN** either client uploads and the other pulls on a supported protocol
- **THEN** the receiving client reconstructs the intended entry or deletion and captured requests contain no plaintext business fields

#### Scenario: A V2 change cannot be decoded
- **WHEN** a page contains an unreadable encrypted change
- **THEN** raw wire, decode status and cursor commit together without overwriting protected local changes

### Requirement: Optional accounts
Local startup, memory operations and recall SHALL work without cloud credentials. Runtime SHALL preserve space and API authorization and require the correct account for sync.

#### Scenario: Work offline before and after cloud use
- **WHEN** a new user works offline, binds a space, signs out and restarts
- **THEN** the same local records remain accessible without a vault and switching accounts cannot upload them implicitly

### Requirement: Lossless upgrades and recovery
Runtime SHALL protect originals and validate full content and sync state before publishing an upgrade from supported databases or backup copies.

#### Scenario: Convert an older library
- **WHEN** a populated v0 or v1 library with committed WAL, pending operations, unknown fields, tombstones and history is upgraded
- **THEN** the verified backup remains recoverable, the converted library preserves all authoritative data and restarting creates no duplicate edits

#### Scenario: An upgrade fails or is interrupted
- **WHEN** keys are unavailable, a required record cannot be decoded, space runs out or publication is interrupted
- **THEN** a complete original or verified converted library remains recoverable and the failure is reported

#### Scenario: Restore a historical backup
- **WHEN** the original archive passes authentication and inventory checks
- **THEN** the same conversion runs on a detached copy and recovery protects any newer local edits before replacement

### Requirement: Behavior-preserving cutover

Runtime SHALL preserve existing ordered query results and access boundaries across format changes.

#### Scenario: An incremental edit produces tied scores

- **WHEN** the same stored records and query produce equal scores after an edit
- **THEN** the ordered IDs and cutoff membership match the baseline and the cold restart

#### Scenario: An existing device space is reopened

- **WHEN** the owner opens an authenticated legacy child database and later upgrades its space identity
- **THEN** the same space, selection, grants, owners and pending work remain recoverable and the current writer can reopen the database

#### Scenario: Another account signs in

- **WHEN** account A signs out, local work continues and account B signs in
- **THEN** account B receives no automatic access to A's data or queued work and offline writes survive restart
