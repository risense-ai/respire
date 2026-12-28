# core-abi — Core and Runtime Boundary Contract

This directory defines the version-independent FFI/ABI boundary between **`apps/core`** (pure in-memory computation engine, now transitioning to open-source inside `risense-ai/respire`) and **`apps/runtime`** (host persistence & service layer).

## Core Invariants

1. **Pure In-Memory Computation**: `apps/core` accepts caller-provided buffers, explicit config, and opaque index bytes via host callbacks; it NEVER performs filesystem, SQLite, keyring, or network I/O.
2. **Forward & Backward Compatibility**: Wire DTOs MUST ignore unknown fields so any cross-version pairing passes seamlessly.
3. **Single-Source Convergence**: During `003`/`004`, `respire_core.h`, `request.schema.json`, `response.schema.json`, and `core-api.json` consolidate here while retiring closed-source binary SDK tarball distribution.

The response envelope optionally carries `last_inference_unix` (Unix seconds)
after a real native run or a validated host-transport embedding response.
Evidence is process-local, including native CPU lanes, and survives later call
errors. Inspection, cached results, lexical retrieval, and test hashing carry
prior evidence without advancing time. Runtime merges evidence from replies
and worker heartbeats into its relaxed process-local atomic and exposes it in
the cached `inference` health snapshot.

An engine failure retains numeric error code `6`. When its cause is a typed
metadata validation failure, the existing `error` object also carries optional
`metadata_code` (`unsupported_metadata` or `invalid_metadata`). Runtime checks
the response identity and numeric code before reconstructing its existing typed
metadata error, and preserves that classification across its owned worker IPC.
Message text is diagnostic only. Missing, malformed or unknown classifications
remain generic failures; consumers must not infer a metadata code from text.
