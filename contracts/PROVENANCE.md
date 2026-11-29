# Contract Provenance

Promoted contracts are copied from `imports/aviutlas-rust-contracts/` into
canonical `contracts/` paths. The imported source files remain frozen
provenance and should not be edited during promotion.

## Promotion Rules

- Preserve source meaning and record the source path here.
- Keep `schema_version` or `schema_name` metadata intact when present.
- Sanitize local absolute paths before adding examples under `contracts/`.
- Keep native loading closed; these files are contracts, not approvals.

## Trace Contracts

| Canonical path | Source | Notes |
| --- | --- | --- |
| `contracts/trace/host_trace_event.schema.json` | `docs/PROJECT_DESIGN_2026-07-03.md`, Host Behavior Oracle design | Locally authored machine-readable event contract; not imported and contains no observed AE data. |
| `contracts/trace/host_trace_session.schema.json` | `docs/PROJECT_DESIGN_2026-07-03.md`, Host Behavior Oracle design | Session envelope for validating trace identity and completeness metadata. |
| `contracts/trace/conformance_rules.json` | `docs/PROJECT_DESIGN_2026-07-03.md`, Host Behavior Oracle design | Initial comparison policy for future AE-versus-minihost traces. |
| `contracts/trace/examples/synthetic_session.jsonl` | Locally generated synthetic example | Contains no native plug-in payload or measured After Effects behavior. |

## AEPX Edge Fixtures

Files under `tests/fixtures/aepx/` are byte-identical copies of the same-named
files under `imports/aviutlas-rust-contracts/aviutl-rs/tests/fixtures/`.
They cover BOM/CRLF, Unicode, duplicate IDs, ambiguous selections, multiple
compositions, scanner edges, and preservation sentinels. Tests enforce the
byte-for-byte provenance boundary; the imported originals remain unmodified.
