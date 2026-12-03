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
inherited run identity. No modelM8 tool calls are replayed. The guided UI
appends user-entered pilot, expansion and L0 model UUIDs to `generatedModels`;
that field alone does not establish creation or existence in 2c8.

A run-bound chat may attach only a source in that run's baseline. The server
compares both the source ID and the digest of the attached content with the
snapshot; free project chats retain their existing source selection. A selected
source is sent for one message only and is bounded, so this does not prove that
the agent has read all sources or their complete content.

The model defines phases `g0`, `g1`, `handoff`, `g2`, `pilot`, `expansion`,
`l0`, `q4_q5` and `acceptance`. Run statuses are `in_progress`,
`waiting_for_user`, `needs_correction`, `blocked` and `complete`. Creation
starts at G0 / in progress. The checkpoint `PATCH
/v1/projects/{id}/ims/runs/{runId}` uses `expectedRevision` for compare-and-swap
updates. G0 → G1 requires a stored `STATE.md` revision and an accepted
consultant decision. G1 → Handoff requires a stored `G1-DESIGN.md` revision
and an accepted business-specialist decision explicitly referencing that
revision. Its leading `IMS-G1-SCOPE` JSON comment records version, project
and originating run IDs, pilot area and process, and the complete ordered
planned-area list. Version 2 also records a `processRegister` of 1–256
case-insensitively unique process titles, each linked to a plan or source UUID
in the locked baseline; it must include the pilot process. The remaining
Markdown is the reviewed design narrative.
The pilot area must belong to that list. Pilot evidence must use that area,
and Expansion's area list must match it exactly. These fields are reviewed
human assertions, not independently verified source facts. Handoff → G2
requires a version 3 `HANDOFF-<runId>.json` revision in the `handoff` evidence
gate. It records the reviewed contract, its `contractRows` (one row per shared
business object naming its producing and consuming G1 register process), the
accepted G1 revision, project/run, target repository and initial G2 setup. The
first G2 language is the primary language. Version 2 handoffs remain readable
for running work but cannot pass Consolidation; start a new run at Handoff. The server checks its identity and
revision on subsequent checkpoints and model writes; its language list and
document root must match the current G2 setup. Changing those requires a new
run starting at Handoff. Forks from G2 or later inherit the pinned handoff.
The contract and review are human assertions, not verified producer/consumer
relationships. Older unpinned handoffs require a new Handoff run.
G2 → Pilot requires the latest `G2-REPOSITORY.json` artifact to exactly match
the persisted setup, a complete G2 checklist and an accepted consultant
decision. It also requires, in G2 and after G2's last write, a recorded unfiltered
`verify_document_links` result that passes (the smoke check) and a recorded
`get_write_scope` result from modelM8 3.0 or later showing `config.writeMode`
`direct`, `allowWrites`, `requireLockBeforeWrite` and a lock on the target
repository. Its `instance.instanceId` registers the modelM8 process. Before each
Pilot, Expansion, L0 or Consolidation write, JAIne reads `get_write_scope` again
and refuses the write unless the process shows the same settings and an
instance registered in the run. After a modelM8 restart the agent may call
`lock_write_repository` with only the target repository and then
`get_write_scope` to register the new process. modelM8 3.0 writes only to the
target repository; a creation result with `writeMode` other than `direct` (from
an older modelM8) is never counted as a created model and blocks further writes
as an unresolved outcome. G2 may also create a missing document or description
type with only `repositoryId`, `title` and the primary `languageId`;
`create_repository` remains a manual preparation before Handoff.

Older designs without the structured scope and G1 decisions without a revision
remain readable but cannot authorize later checkpoints or model writes. Start
a new run at G1 and explicitly review and approve its design revision before
continuing. A later-phase fork of legacy data cannot bypass this requirement.
Version 1 structured designs remain readable for existing runs, but cannot be
newly approved at G1 or satisfy Q4; start a new run at G1 and review a version
2 register. The register is a human-reviewed inventory, not proof that every
process in every source has been discovered or faithfully represented.

`g2Setup` stores repository/empty-repository confirmation, language UUIDs,
document-root key/value, the disposable smoke-symbol UUID, all-language smoke
and cleanup confirmations, and the repository whose write scope was locked.
The G2 artifact is JSON with `version`, `projectId`, `runId`,
`targetRepositoryId`, and a `setup` object equal to the checkpoint. The API
validates identity and structural consistency; the checkbox values are
consultant attestations, not tool results captured automatically from 2c8.
ModelM8 mutation calls are checked against the active run, phase and target
repository before user approval. G2 allows only its configured repository
setup and smoke operations. Pilot, Expansion, L0 and Consolidation allow model writes only
when their preceding gates and evidence are valid. Q4/Q5 and Acceptance are
read-only; the server rejects mutations regardless of the chat prompt.
Read-only tool events record a valid requested model UUID as `requestedModelId`
for model-specific overview, description, review and breakdown calls, and
record `rootModelId` for navigation and coverage calls. The requested ID is not
proof of a successful readback or model creation. Version 1 events remain readable. The
artifact API rejects writes to `IMS-TOOL-` names. New events are stored in a
separate server-managed, run-specific directory and returned with
`storageOrigin: "server"`; old artifact-backed events remain readable with
`storageOrigin: "legacy"`. Legacy events may have been modified through the
artifact API and cannot prove creation or readback. Project workflow chats
are bound to a specific run and phase, including when saved and reopened.
Legacy saved chats without a recorded scope are read-only for model writes.
Project-scoped mutations require individual approval, regardless of session
grants. The server rechecks the latest run identity, revision and write policy
after approval; a per-project cross-process lock serializes modelM8 calls with
run creation and checkpoints. For G2 and later writing phases, version 3
events record an approved operation before the remote call and a correlated
result afterwards. A missing result, a failure, an unknown outcome or invalid
operation pairing prevents further writes and submission or phase advancement
in that run. Read-only calls remain available. Space for both events is checked
before the write. A new run can still be created, but model writes in the same
project and repository, as well as submission and phase advancement, are also
blocked after G2 when any other run has an unresolved write. A new run may
reach G2 for read-only inspection. This guard does not span different JAIne
projects using the same repository. No call is automatically replayed.
A human can record a recovery decision in a new run after inspecting the source
events and a successful current-run read; each unresolved source run needs its
own decision. Version 6 decision events bind the current run revision, source
run revision and write snapshot, inspection event, notes and confirmation.
Known created models without source-run readback also require matching
`get_process_overview` readback in the decision run. Changes to the source
revision or write snapshot invalidate the decision. Inspection and notes do
not prove what an uncertain mutation did; the human must assess the repository.
Version 4 records whether a model-writing call attempted creation. Successful
creation is identified only from the supported modelM8 result shapes, and a
subsequent successful `get_process_overview` must return the same UUID and a
process/swimlane type in the same run and repository. Until then, further
writes and submission are blocked. G3 requires every submitted pilot model ID
to have this server-recorded creation/readback pair in Pilot; later checkpoints
and writes recheck the pinned G3 evidence, including its originating run on a
fork. Previously entered IDs and older event versions cannot satisfy this
requirement. This establishes identity and existence, not model correctness,
scope, current content, or the validity of the human checklist.
Pilot checkpoints persist the pilot area, detail/overview model UUIDs, review
checks and business-specialist notes in `pilotEvidence`. The pinned
version 2 `PILOT-DELIVERY.json` must match that state. Submission records a
consultant acceptance referencing the submitted artifact revision. Pilot →
Expansion additionally requires a later business-specialist acceptance and
the same review basis; only business review fields may change in between.
Later writes and checkpoints recheck the consultant revision and its review
basis. These actor labels are attestations, not independently authenticated roles.
Older pilot approvals without a revision-bound consultant decision remain
readable but require a new Pilot run. A rejection remains in Pilot with `needs_correction`; model writes
stay paused until the user explicitly resumes corrections.
Submission and acceptance also require run-bound `review_process_model`
events for every pilot model (an overview review must pass `detailModelIds`
equal to the pilot's detail models), `get_breakdowns` for every detail model,
`verify_handoffs`, `verify_document_links`, and one
`list_untranslated_symbols` event per secondary G2 language with
`compareLanguageId` set to the primary language (a one-language repository
checks its only language), all taken after the latest
Pilot write. A passing review must contain the matching model ID and no error
findings; a failed check requires an explicit exception. Actual results are
displayed with the pilot decision and delivery evidence. A breakdown result
proves that a link exists, not that it links the intended models. Handoff and
document checks do not prove their input covers every expected relationship.
Later Pilot writes invalidate these checks; external changes and later-phase
writes remain outside the snapshot. Older pilot records remain readable but
cannot advance or authorize later writes without the new check evidence; a new
Pilot run is required.

Expansion evidence is stored in version 3 revisioned `IMS-EXPANSION.json` artifacts.
Each artifact records the planned areas and the latest saved evidence per area.
The consultant makes one area active at a time (`active-area`); Expansion writes
are refused without an active area, and every Expansion event records it.
A completed area must identify its detail and overview model UUIDs, which must
have been created while the area was active, and include a separate observed
`review_process_model` result for every model (the overview with its detail
models as `detailModelIds`), a `get_breakdowns` result for every detail model,
plus results for `verify_handoffs`, `verify_document_links` and the secondary-
language translation checks, all recorded for that area. An out-of-scope area
must have a reason and no model IDs or checks. Expansion → L0 requires every
planned area to be completed or explicitly scoped out, plus an accepted
consultant decision.
Versions 1 and 2 remain readable but cannot advance or authorize later writes;
restart Expansion to record the per-area evidence in version 3.

In Pilot and Expansion a new model is refused unless a `find_models` call after
the latest write, whose query is part of the new title, shows no model with that
title (repair it instead), and a new overview map is refused until
`get_detail_process_scope` has been read for each of its detail models.

L0 evidence is stored in version 2 `L0-DELIVERY.json`, including the L0 model
UUID, a `review_process_model` result for L0 with `layoutMode: "threeBand"` and
`detailModelIds` naming registered models on its core spine, and a
`get_navigation_tree` result. Breakdowns live on the detail models, so
`get_breakdowns(L0)` is not a check; approved three-band findings are reported
as `info`. Version 1 L0 evidence cannot pass. L0 → Consolidation requires this
evidence and an accepted consultant decision.

Consolidation (template phase 6) allows only symbol, translation, document
(G2 root only) and description fixes plus light layout edits; it creates no
models, maps or breakdown links. `CONSOLIDATION.json` maps each handoff-contract
process to a registered Pilot or Expansion detail model and records results for
`verify_handoffs`, `list_orphan_symbols`, the secondary-language translation
checks, a `describe_role` spot check and unfiltered `verify_document_links`,
taken after the last consolidation write. A passing `verify_handoffs` must have
a passing row for every contract row from the producer's to the consumer's
mapped model. Consolidation → Q4/Q5 requires this evidence and an accepted
consultant decision; Q4's `verify_handoffs` must cover the same contract. A passing L0 or Q4 navigation
tree must place each registered detail model directly beneath its registered
Pilot or Expansion overview, when one exists, as well as include all registered
models under L0. This checks the recorded tree, not external freshness or
the correctness of the human-assigned area. A failed tree can be documented
as an exception. Q4 is recorded in
`Q4-VALIDATION.json` with results for `get_navigation_tree`,
`verify_process_coverage`, `verify_handoffs`, `verify_document_links`,
`list_orphan_symbols` and the secondary-language translation checks. Q5 is
recorded in
version 2 `Q5-SOURCE-MAP.json`; its mapped IDs and structured `sourceLinks`
must each exactly cover the run's plan and source baseline, and its map cannot
contain known template placeholders. Each source link has a reviewed note and
either one or more distinct Pilot, completed Expansion or L0 model IDs, or an
explicitly justified exception with no model IDs. The server requires these
models to have passed the corresponding creation/readback gates. The relationship
between a source and model is a human assertion, not automated proof of source
fidelity. Version 1 Q5 artifacts remain readable but cannot pass a checkpoint;
return to Q4/Q5 in a suitable new run and record version 2 before acceptance.
An approved process-coverage result must contain nonempty, passing rows with
consistent counts, valid model IDs and reported reachability from the requested
L0 root. Its rows must match the complete approved G1 register exactly, once per
title, with each `expected` containing only `title` (not `code` or
`titleContains`). This checks the reviewed inventory, not completeness against
the sources. Failed checks may still be recorded as documented exceptions.
Q4/Q5 → Acceptance requires both artifacts and separate accepted consultant
decisions for both gates.

Delivery evidence is stored in version 2 `IMS-DELIVERY.json` with the final
summary, remaining human tasks, review notes and the exact latest G3, Expansion,
L0, Consolidation, Q4 and Q5 artifact references. The view lists open exceptions
and the remaining Modeling Tool tasks; the business specialist reviews the
delivery in 2c8, and JAIne only records the decision. The server requires these references when
submitting or deciding on delivery. The delivery view reconstructs its supporting
model and check information from the referenced artifacts and server tool
events, including source links, exceptions and actual creation/readback results; a read failure blocks
the UI decision and can be retried. Older version 1 delivery artifacts remain
readable but must be rejected and resubmitted as version 2 before acceptance.
The source map and parts of the pilot remain human-authored and require review.
Submission pauses in
`waiting_for_user`; a business specialist can reject for correction or accept.
Rejection retains the run and its history, and resubmission creates a new
artifact revision. The current Acceptance UI corrects and resubmits the
delivery report only; model-writing tools remain denied in Acceptance, so
model changes require a separate new run. `complete` is valid only in
Acceptance after a delivery artifact and accepted business-specialist decision
exist.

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
- Expansion requires its model IDs to have creation/readback evidence in
  Expansion or to be part of the verified pilot. L0 requires a created and
  read-back process map. Expansion, L0 and Q4 check evidence references an
  immutable server-recorded tool event from the same run, repository and phase.
  Version 5 check events include a digest of the phase's write events, so a
  later write in that phase invalidates the check. A check marked passed
  requires a successful call. Model review, navigation, coverage, handoff,
  document, orphan and translation checks also reject a passing assertion when their structured
  result reports findings, missing data or incomplete document checks; handoff
  I/O read errors, empty handoff results and failed rows are not accepted as
  a pass. Passing document checks must
  cover all languages and documents with root checks enabled; passing orphan
  checks cannot filter by title or object type, and passing translation checks
  cannot filter by object type. Translation checks identify their language by
  `languageId`, and version 5 events retain the requested ID as
  `requestedLanguageId`; each event must match the check, and a passing result
  must report that same ID. Coverage must exactly match all G2 languages,
  including the primary language. Where that language cannot pass, record a
  reviewed exception. Older translation artifacts or events lacking the
  language ID must be rerun and resubmitted; older events lacking the scope
  flag cannot pass but may be recorded as exceptions. A failed check can only be
  recorded with a documented exception. The event retains the actual result separately from the
  human's review note. A passing model review must report the requested model,
  `ok` and a zero error count, with no error or unrecognized finding severity;
  warnings remain subject to human review. Each completed Expansion area's review must target one
  of that area's models; this does not establish that every model was reviewed.
  L0 navigation must target its L0 model, and its breakdown
  check must target a detail model from the verified Pilot or Expansion. A
  passing breakdown check must return at least one link with a canonical
  symbol UUID; this does not establish that the symbol belongs to L0. Passing
  L0 and Q4 navigation checks must contain every recorded Pilot and Expansion
  model under the requested L0 root. Q4 coverage must also target L0. Other arguments, complete
  coverage of all detail models, the completeness of handoff and process
  registers, external changes and writes in later phases are not verified;
  the consultant must inspect the results and their intended scope. Q5 and the
  delivery narrative remain human-authored, and a human decision is required at
  each gate.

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
