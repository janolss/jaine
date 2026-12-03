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
  "revision": 1,
  "createdAtMs": 1,
  "plan": { "sourceId": "<source UUID>", "sha256": "<64 lowercase hex>" },
  "sourceBaseline": [],
  "baselineSha256": "<64 lowercase hex>",
  "targetRepositoryId": null,
  "phase": "g0",
  "status": "in_progress",
  "gateEvidence": [],
  "decisions": [],
  "g2Setup": null,
  "pilotEvidence": null,
  "generatedModels": []
}
```

## Forked runs and rerun review

The run-creation endpoint accepts `sourceRunId`, `startPhase` and `rerunReview`
only as a complete set. A rerun review stores bounded, non-empty user-entered
text for the source changes, expected 2c8 changes and observed current state.
These fields are review notes, not independently verified modelM8 results.

The server creates a new run with `forkedFromRunId`, `inheritedRunIds` and the
review notes. A G0 fork may use a changed plan, source baseline or target
repository. Any later start phase requires an unchanged plan/source snapshot
set and target repository, a source run that has reached that phase, and every
preceding gate accepted by its required actor with evidence present. Blocked
and correction-needed runs cannot be forked. The new record inherits only the
required gate decisions, evidence references and phase-relevant setup; the
referenced artifact revisions remain immutable and are accepted under the
inherited run identity. No modelM8 tool calls are replayed.

The model defines phases `g0`, `g1`, `handoff`, `g2`, `pilot`, `expansion`,
`l0`, `q4_q5` and `acceptance`. Run statuses are `in_progress`,
`waiting_for_user`, `needs_correction`, `blocked` and `complete`. Creation
starts at G0 / in progress. The checkpoint `PATCH
/v1/projects/{id}/ims/runs/{runId}` uses `expectedRevision` for compare-and-swap
updates. G0 → G1 requires a stored `STATE.md` revision and an accepted
consultant decision. G1 → Handoff requires a stored `G1-DESIGN.md` revision
and an accepted business-specialist decision. Handoff → G2 requires the
accepted G1 decision, a target repository ID and structurally valid G2 setup.
G2 → Pilot requires the latest `G2-REPOSITORY.json` artifact to exactly match
the persisted setup, a complete G2 checklist and an accepted consultant
decision.

`g2Setup` stores repository/empty-repository confirmation, language UUIDs,
document-root key/value, the disposable smoke-symbol UUID, all-language smoke
and cleanup confirmations, and the repository whose write scope was locked.
The G2 artifact is JSON with `version`, `projectId`, `runId`,
`targetRepositoryId`, and a `setup` object equal to the checkpoint. The API
validates identity and structural consistency; the checkbox values are
consultant attestations, not tool results captured automatically from 2c8.
Pilot checkpoints persist the pilot area, detail/overview model UUIDs, review
checks and business-specialist notes in `pilotEvidence`. The pinned
`PILOT-DELIVERY.json` must match that state. Pilot → Expansion requires the
latest G3 evidence, complete pilot checks and an accepted business-specialist
decision. A rejection remains in Pilot with `needs_correction`; model writes
stay paused until the user explicitly resumes corrections.

Expansion evidence is stored in revisioned `IMS-EXPANSION.json` artifacts.
Each artifact records the planned areas and the latest saved evidence per area.
A completed area must identify its detail model UUIDs and include observed
results for `review_process_model`, `verify_handoffs`,
`verify_document_links` and `list_untranslated_symbols`. An out-of-scope area
must have a reason and no model IDs or checks. Expansion → L0 requires every
planned area to be completed or explicitly scoped out, plus an accepted
consultant decision.

L0 evidence is stored in `L0-DELIVERY.json`, including the L0 model UUID and
observed `get_breakdowns` and `get_navigation_tree` results. L0 → Q4/Q5 requires
this evidence and an accepted consultant decision. Q4 is recorded in
`Q4-VALIDATION.json` with results for `get_navigation_tree`,
`verify_process_coverage`, `verify_handoffs`, `verify_document_links`,
`list_orphan_symbols` and `list_untranslated_symbols`. Q5 is recorded in
`Q5-SOURCE-MAP.json`; its mapped IDs must exactly cover the run's plan and
source baseline, and its map cannot contain known template placeholders.
Q4/Q5 → Acceptance requires both artifacts and separate accepted consultant
decisions for both gates.

Delivery evidence is stored in `IMS-DELIVERY.json` with the final summary,
remaining human tasks and review notes. Submission pauses in
`waiting_for_user`; a business specialist can reject for correction or accept.
Rejection retains the run and its history, and resubmission creates a new
artifact revision. `complete` is valid only in Acceptance after a delivery
artifact and accepted business-specialist decision exist. Model-writing tools
are denied once the run reaches Acceptance.

## Invariants

- A project ID and run ID must be canonical UUIDs. The optional target repository
  ID and all source IDs are also validated UUIDs.
- A run ID is idempotent for the same project, plan snapshot, sorted source
  baseline and target repository. Repeating that request returns the existing
  record; using the ID for a different baseline returns `409`.
- The baseline is a point-in-time reference to immutable source snapshots. A
  changed source must be imported under a new source UUID and used by a new run.
- Run records contain IDs, hashes, workflow status, bounded structured gate
  attestations and references; they do not contain source documents, API keys,
  chat history or 2c8 model payloads.
- Every checkpoint update increments the run's `revision`; a stale
  `expectedRevision` is rejected. Existing evidence and decisions cannot be
  removed, target repository identity cannot be changed after it is set, and
  evidence references must point to an existing immutable artifact revision in
  the same project.
- GET/list operations return persisted records and do not open sessions or
  change run state. Historical runs are read-only; a rerun creates a new run.
- G0/G1/G2/G3 gate transitions validate the required evidence and latest decision by
  the required actor before advancing. These persisted references do not replace
  review of the artifact content by the human decision-maker.
- In G2, a project-bound modelM8 session can only call `lock_write_repository`
  for the configured target, `create_document_root` with the exact configured
  key/value after the user records a matching scope lock, and `link_document`
  for the configured smoke symbol and run-specific smoke path with titles for
  every configured language. Every call still requires explicit user approval.
  Other G2 writes, including model/symbol creation and deletion, are denied.
- General non-read-only modelM8 calls from a project-bound session require the
  target repository to match, an in-progress run in Pilot or later, accepted G1
  and G2 decisions, complete G2 setup and a matching G2 evidence revision.
  Expansion and later additionally require complete pilot evidence and the
  latest accepted G3 decision. A missing run or unreadable project/run state
  denies the call. The pinned G2 artifact is re-read before model writes; after
  expansion is unlocked, the pinned G3 artifact is also re-read and must still
  match its checkpoint. Repository creation, any missing document/description
  types, and creation/removal of the temporary smoke fixture remain
  user-managed prerequisites in modelM8/Modeling Tool.
- G3 artifact checklist values are consultant attestations, not automatically
  captured modelM8 results. The business specialist must review the pilot in
  Modeling Tool and explicitly accept or reject it; rejection keeps the run in
  Pilot and does not unlock writes until correction is resumed.
- Expansion, L0, Q4/Q5 and delivery checklist results are persisted as
  evidence text and are validated for identity, required tool names and
  non-empty results. They are not automatically captured from modelM8; the
  person recording them must confirm the observed result. A failed check
  requires a documented exception, and a human decision is still required at
  each phase gate.

## Current storage contract

Runs are stored below `ims-workflows/<project UUID>/` in JAIne's private local
data directory. Records are limited to 64 source references, 64 KiB each and
1,000 runs per project. The run store uses the same private storage as the
project/source/artifact stores, on macOS and Windows
([storage](storage.md#private-storage-on-each-system)). Run metadata has its own bounds and does not
count toward the project workspace quota.

The project workspace accepts immutable UTF-8 source snapshots up to 4 MiB and
revisioned artifacts up to 512 KiB. Source and artifact content is private,
hash-verified and limited to 256 MiB per project. The current import accepts
plain UTF-8 text only; document extraction, user-facing deletion and automatic
history pruning are not implemented. See [storage.md](storage.md) for the full
retention and capacity contract.
