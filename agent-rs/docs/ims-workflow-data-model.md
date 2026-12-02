# IMS workflow project and run model

This is the persistence contract introduced by `IMS-UX-02`. A project is the
long-lived container; a run is one attempt from a chosen plan/source baseline.
Neither is a chat session, and reading a run does not create, resume or extend
a chat session.

## Entities and identity

| Entity | Identity | Relationship |
|---|---|---|
| Project | Existing JAIne project UUID | Owns sources, artifacts and IMS runs. |
| Run | Client-generated UUID, unique within a project | Belongs to one project and points to one plan/source baseline. |
| Plan snapshot | Existing immutable source UUID plus its SHA-256 | One per run; changing the plan requires another source snapshot and a new run. |
| Source baseline item | Existing immutable source UUID plus its SHA-256 | Zero or more source snapshots captured for the run. |
| Gate evidence | Artifact name plus immutable artifact revision UUID and gate | References evidence without copying its content into run metadata. |
| Human decision | Decision UUID, gate, actor, outcome and timestamp | Records a consultant or business-specialist decision. |
| Generated model | 2c8 repository UUID plus model UUID | References output; the run record does not duplicate model content. |

The run record's `baselineSha256` is SHA-256 over the UTF-8 JSON serialization
of `[plan, sourceBaseline]`. `sourceBaseline` is sorted by `sourceId` before
hashing. Each source hash is read and verified by JAIne from the immutable
project source; a client cannot assert a hash for different content.

The record schema is versioned and uses camelCase JSON fields:

```json
{
  "version": 1,
  "id": "<run UUID>",
  "projectId": "<project UUID>",
  "createdAtMs": 1,
  "plan": { "sourceId": "<source UUID>", "sha256": "<64 lowercase hex>" },
  "sourceBaseline": [],
  "baselineSha256": "<64 lowercase hex>",
  "targetRepositoryId": null,
  "phase": "g0",
  "status": "in_progress",
  "gateEvidence": [],
  "decisions": [],
  "generatedModels": []
}
```

The model defines phases `g0`, `g1`, `handoff`, `g2`, `pilot`, `expansion`,
`l0`, `q4_q5` and `acceptance`. Run statuses are `in_progress`,
`waiting_for_user`, `needs_correction`, `blocked` and `complete`. Creation
currently starts at G0 / in progress; the later workflow milestones add
validated state transitions and persisted checkpoints.

## Invariants

- A project ID and run ID must be canonical UUIDs. The optional target repository
  ID and all source IDs are also validated UUIDs.
- A run ID is idempotent for the same project, plan snapshot, sorted source
  baseline and target repository. Repeating that request returns the existing
  record; using the ID for a different baseline returns `409`.
- The baseline is a point-in-time reference to immutable source snapshots. A
  changed source must be imported under a new source UUID and used by a new run.
- Run records contain only IDs, hashes, workflow status and references; they
  do not contain source text, API keys, chat history or 2c8 model payloads.
- GET/list operations return persisted records and do not open sessions or
  change run state. Historical runs are read-only; a rerun creates a new run.
- Gate evidence and decisions are references/records, not proof by themselves.
  Later gate implementations must validate required evidence and human decisions
  before advancing phase or enabling modelM8 writes.

## Current storage contract

Runs are stored below `ims-workflows/<project UUID>/` in JAIne's private local
data directory. Records are limited to 64 source references, 64 KiB each and
1,000 runs per project. The run store is currently Unix-only, like the existing
project/source/artifact stores. Run metadata has its own bounds and does not
count toward the project workspace quota.

The project workspace accepts immutable UTF-8 source snapshots up to 4 MiB and
revisioned artifacts up to 512 KiB. Source and artifact content is private,
hash-verified and limited to 256 MiB per project. The current import accepts
plain UTF-8 text only; document extraction, user-facing deletion and automatic
history pruning are not implemented. See [storage.md](storage.md) for the full
retention and capacity contract.
