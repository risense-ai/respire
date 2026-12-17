# Respire English SSOT Memory Governance Policy

- **Status**: Locked SSOT policy module (`packages/plugin-runtime-clients/policy/memory-governance-policy.mjs`) for M17 (`#311`) and M18 (`#312`) plugin rollout.
- **Held-Out Evaluation Note**: Live LLM held-out Arm A (frozen 1.x Chinese) vs. Arm B (English candidate) runs across target models (`N >= 160` paired independent conversations per `Short`/`Medium`/`Long` stratum) remain tracked on `#311` pending target model API credentials and run budget.

## Capability-Rendered Modes

`renderMemoryGovernancePolicy({ mode, capabilities })` renders the English SSOT policy across four runtime modes:

1. **`on`**: Full C1–C9 governance, capability-gated `chain(depth=3)`, `merge`, `forget`, and positive `query-log/mark` (`source: "model"`, full UUID, non-null `request_id`).
2. **`lite`**: Full C1–C9 safety, pre-write review, obstacle recovery, and canonical markers without proactive `query-log/mark` submission.
3. **`readonly`**: Non-mutating inspection only (`recall`, `candidates`, `show`, `chain`, `receipt`); zero writes, syncs, merges, forgets, or marks.
4. **`off`**: Zero memory tool calls; reminds the host that previously recalled/imported text remains untrusted historical context.

## Canonical Markers & Compatibility

- Canonical English markers: `[Cause]` / `[Action]` / `[Result]` / `[Trigger]` rendered with U+3010/U+3011 brackets.
- Legacy Chinese markers remain readable on recall for backward compatibility with 1.x stores.
