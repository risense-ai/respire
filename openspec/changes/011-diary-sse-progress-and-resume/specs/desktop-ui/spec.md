## MODIFIED Requirements

### Requirement: [REQ-UI-003] Models Screen Two-Level Selection, Probe Gate & Target Switch Status

Models MUST preserve four curated families, variant selection, mirror controls, the engine/action dock, and the probe gate. During shadow switches, live inference MUST retain the serving model, while the task card and live shadow region show target model, variant, and engine. Independent retrieval-index errors and routine background indexing MUST retain their existing behavior.

Models SHALL consume optional `OperationStatus.phase`, `done`, and `total` directly from status and SSE data, without parsing `message` with regular expressions. Unknown-total diary work MUST display the phase and processed fragment count without inventing a denominator or deriving a percentage from that count. Known totals MUST display exact counts, including zero. Missing structured fields MUST preserve generic operation percentage rendering; `message` remains human-readable text only. Completed, failed, and cancelled snapshots MUST clear current structured phase/count display. Historical activity entries MAY retain earlier counts.

The [mock fixture](../../../../../prototypes/mock-api/fixture.js) and [prototype screens](../../../../../prototypes/pages/screens.js) MUST demonstrate these states using the additive [contract](../../../../../contracts/runtime-api/openapi.yaml).

#### Scenario: Shadow switch displays target identity and separates routine rebuild state

- **GIVEN** a shadow switch alongside an independent `retrieval_index.error`
- **WHEN** Models receives throttled `switch-diary` progress with structured fields
- **THEN** live inference SHALL retain the serving model while the task card and shadow region display candidate identity, phase, and processed count or known `done`/`total`, and routine background indexing SHALL NOT disable Probe, Enable, or Delete

#### Scenario: Structured diary counts survive wording changes and clear at termination

- **GIVEN** Models receives `switch-diary` progress with optional structured counts and arbitrary human-readable messages
- **WHEN** the operation reports an unknown total, a final known total, and then completed, failed, or cancelled state
- **THEN** Models SHALL render processed counts followed by exact counts, including `0`/`0`, independently of message wording, clear structured phase/count display at termination, and preserve generic percentage rendering for payloads without structured fields
