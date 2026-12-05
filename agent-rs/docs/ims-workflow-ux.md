# IMS workflow in `/simple`: UX journey and information architecture

Status: UX-01 is the design deliverable. `/simple` now has a project library,
a guided baseline-to-delivery workspace, project-bound step chat, run history
and a baseline-aware fork dialog. UX-08 adds guided Expansion, L0, Q4/Q5 and
delivery acceptance; UX-09 still covers history comparison and safe reruns.

## Goal

Make `/simple` the primary place to create, carry out, review, resume and revisit
multiple IMS-from-plan projects. Keep the existing chat as the conversational
interface to JAIne, but surround it with enough workflow context that the user
can understand the current phase, decisions, evidence and next action.

The workflow follows the modelM8
[IMS-from-plan guide](https://github.com/janolss/modelM8/blob/main/docs/workflows/ims-from-plan.md),
[process card](https://github.com/janolss/modelM8/blob/main/docs/workflows/cards/IMS-FROM-PLAN.md)
and [plan template](https://github.com/janolss/modelM8/blob/main/templates/Create-2c8-IMS-Plan-Template.md).
Those documents define the process; JAIne should orchestrate it through
modelM8's MCP tools rather than implement a second modeling engine.

## UX principles carried over from `/simple`

- Keep one clear primary action at a time. Do not expose a full set of
  independent controls as the main workflow.
- Keep chat available in the project context. A user can ask questions or
  clarify a decision without losing the current step.
- Keep provider/model choice, repository identity, connection status and write
  permission visible when they affect an action; do not make users configure
  them repeatedly.
- Keep credentials in the agent, not browser persistent storage. Continue to
  use the agent API as the only client boundary.
- Show consequential writes and ask for the existing tool-level approval.
  Separately, require a human gate decision before moving between workflow
  phases. A phase approval is not blanket permission for future writes.
- Use progressive disclosure: show the purpose, required input, expected
  deliverable and next action first; reveal tool details, evidence and
  implementation details on request.
- Distinguish `in progress`, `waiting for user`, `needs correction`, `blocked`
  and `complete`. A phase is not complete without its required evidence.
- Do not offer blind replay or imply that a completed 2c8 write can be rolled
  back.

## Information architecture

### 1. Project library

The landing view is a list of IMS projects, separate from saved chats. Each
project card makes it possible to choose confidently between projects by
showing:

- project name and target 2c8 repository;
- current workflow phase and state;
- the next user action, if one is needed;
- last activity and latest run;
- the source/plan baseline used by that run.

Primary action: **Create IMS from plan**. Reopening a project resumes its
workflow context, not merely an old chat. A project may have multiple saved
chats and multiple historical runs; the relationship between concurrent runs
is an open decision below.

### 2. Project workspace

Keep the project identity and workflow status in a stable header. The workspace
has four conceptual areas:

1. **Progress:** a compact phase path with the current phase, completed gates
   and pending gates.
2. **Next step:** the central content area explains what is happening, who is
   responsible, what input is needed and what will be produced.
3. **Chat:** the current project conversation remains available alongside the
   step. The agent reports actions and asks clarifying questions in context.
4. **Project record:** a side panel or drawer exposes sources, plan, artifacts,
   decisions, gate evidence and run history without making them competing
   primary screens.

This is a conceptual layout, not a commitment to a specific route or component
structure. Existing project/source/artifact APIs should be integrated into the
guided `/simple` flow only when they serve the current step. A separate
operator-style web view is not part of this user journey.

### 3. Guided stages and human responsibilities

| Stage | Purpose and required inputs | User and agent responsibilities | Output, gate and next action |
|---|---|---|---|
| **G0 — Prepare** | Establish scope from the filled plan, source folder, target-repository name, languages and confirmed parameters. | Consultant prepares the extract and work files, reads methodology, checks available repositories, and proposes/confirms parameters with the business. The agent can guide this checklist but must not claim consultant-owned evidence is complete. | Persist parameters, extract status, methodology/readiness and repository-inventory evidence in project state. **No model writes.** Proceed to analysis/design only when G0 evidence is complete. |
| **Analysis and design / G1** | Understand process register, roles, governing documents, shared objects and document bases. | Agent drafts process cards, catalog, source-map skeleton and proposed document roots. Business specialist reviews the design, resolves questions and requests corrections or approves it. | Persist design artifacts and G1 decision/evidence. **No model writes.** On approval, establish handoff contracts; on rejection, revise design. |
| **Handoff contract** | Define canonical business-object names and producer/consumer relationships before text-to-model work. | Agent prepares the contract and records canonical symbol IDs once the repository exists; user reviews naming and unresolved relationships. | Persist a reviewed contract revision bound to G1, the target and G2 language/root setup. **No model writes.** The server checks the revision and identity, not the completeness of its human-authored relationships. |
| **G2 — Target repository** | Select or create the confirmed target repository before G2. Confirm languages, any required types, document roots, an empty model inventory and locked write scope. | In a project-bound chat, the agent can read back repository/language/root/scope data and is narrowly allowed to lock the exact target, create the configured root, and link one run-specific smoke document to a user-created disposable symbol. Every write still needs approval. The user creates and removes that symbol and removes the smoke link/document in Modeling Tool. Repository creation and any missing document/description types remain user-managed prerequisites. The user also matches document roots in the 2c8 UI because the API does not bind them automatically. | Persist repository ID, language IDs, root key, smoke-link result, all-language `verify_document_links` result and locked scope in `G2-REPOSITORY.json`. The API validates checkpoint/artifact identity and shape; checkboxes are explicit consultant attestations, not captured tool output. Pilot becomes available only after evidence and consultant approval. |
| **Pilot / G3** | Validate one pilot area before committing to expansion. Inputs are accepted design, handoff contract and passed G2 evidence. | Project workspace prepares a step-by-step prompt: detail models first; review/fix, breakdown, actual translations, document links and handoffs; then an area overview from detail scopes. Every write still needs explicit tool approval. | Persist version 2 `PILOT-DELIVERY.json`, model UUIDs, recorded model reviews, per-detail breakdown checks, handoff, document and per-language checks, exceptions and decision. Submission pauses writes for business-specialist review in Modeling Tool; rejection requires an explicit correction resume, and acceptance is required before expansion. Content and completeness still require human review. |
| **Area expansion** | Apply the accepted design to the planned areas from G1. | The user records one area at a time as completed or out of scope. The area list is read from the approved G1 revision, not independently entered. Completed areas include detail/overview model IDs, an observed `review_process_model` result for each model, and `verify_handoffs`, `verify_document_links` and `list_untranslated_symbols` for each G2 language. | Persist the full planned-area list and each area's latest version 2 evidence revision. Expansion cannot advance until every planned area is recorded and the consultant explicitly approves. |
| **L0 and navigation** | Make the model set navigable as one management system, using the same canonical business-object UUIDs as the detail models. | Agent builds/completes L0 (three-band); user records the L0 model UUID and observed `review_process_model` (layout `threeBand`) and `get_navigation_tree` results. `get_breakdowns(L0)` is not used: breakdowns live on the detail models. | Persist version 2 `L0-DELIVERY.json`; the consultant explicitly approves before consolidation. |
| **Consolidation** | Template phase 6: verify the whole handoff contract and fix duplicates, aliases, translations of business objects and roles, document links and descriptions before the read-only checks. | Agent makes the allowed fixes; user maps each contract process to its detail model and records `verify_handoffs`, `list_orphan_symbols`, translation checks per secondary language, a `describe_role` spot check and `verify_document_links`. | Persist `CONSOLIDATION.json`; the consultant explicitly approves before Q4/Q5. |
| **Q4–Q5** | Prove whole-repository navigation, process coverage, handoffs, document links, translation and orphan handling, plus source-map completeness. | Q4 records `get_navigation_tree`, `verify_process_coverage`, `verify_handoffs`, `verify_document_links`, `list_orphan_symbols` and one `list_untranslated_symbols` result per secondary G2 language compared with the primary. The server denies mutating modelM8 calls in Q4/Q5; the chat instructions also require verification without repair writes. Q5 maps every plan/source UUID in the locked baseline. | Persist separate Q4 and Q5 artifact revisions and consultant decisions. Failed checks require documented exceptions; a complete Q5 map must contain every baseline UUID and no known placeholders. |

G1 approval includes a reviewed process register entered as `title | source UUID`
per line; UUIDs must belong to the locked baseline and the pilot process must
be included. Q4 displays that pinned register and instructs the chat to run
coverage with an exact `title` selector for every entry. The register is a
human assertion, not an automatic check of source completeness. Existing
version 1 designs remain readable but require a new G1 run with a version 2
register before Q4.
| **Delivery acceptance** | Confirm the complete deliverable and remaining human-only work. | The agent presents the evidence-backed report. The business specialist accepts or rejects with correction notes. | Persist `IMS-DELIVERY.json` and the final decision. Rejection remains in Acceptance and permits a corrected delivery report to be resubmitted; model writes stay blocked, so model changes require a separate new run. |

The UI should label actions by responsible party: **JAIne can do this**,
**You need to review this**, or **Requires Modeling Tool**. It must not imply
that a human validation step has been automated.

## Project history and reruns

Treat each execution as a run associated with a project. A run should refer to
an agreed plan revision and exact source baseline, record its target repository,
phase/gate decisions and evidence, and retain references to generated 2c8
objects and tool outcomes.

To rerun from an agreed document state:

1. Let the user select a prior baseline and the phase from which to continue.
2. Compare the selected baseline with current documents and plan; show changed,
   added and removed inputs.
3. Re-read the current 2c8 state and show the target repository and expected
   changes before writing.
4. Create a new run linked to the chosen baseline. Do not repeat old tool calls
   automatically.
5. Apply only after the user confirms the new work and approves each
   change-capable tool call through the existing approval policy.
6. Retain the previous run and explain that JAIne does not guarantee rollback
   of completed 2c8 operations.

The source baseline, plan revision and outputs must remain distinguishable.
Editing a document after a run must not silently rewrite that run's history.
See the current persisted identity and baseline contract in the
[workflow data model](ims-workflow-data-model.md).

## Current implementation boundary

The `/simple` project library creates, lists and opens persistent projects
without creating a chat session. Project cards show the latest run's phase,
status, next action, baseline digest, target repository and start time. The
workspace guides the user from a locked plan/source baseline through G0/G1,
handoff, G2, pilot/G3, Expansion, L0, Q4/Q5 and delivery acceptance. Each
checkpoint is stored as a revisioned artifact and the API validates phase
transitions. Step chat is bound to the active project and initially selects
the run's locked plan, not another project plan. It can include one selected
source per message, bounded to 16 KiB. A run-bound session permits only sources
whose IDs and content digests match its baseline; a free project chat may use
other project sources. The prompt does not claim that unselected or truncated sources were
read. Long Pilot handoff contracts are excerpted with an explicit warning;
the user must supply relevant omitted details. Model-work stages lock chat to
the run's target repository.
Plan import blocks remaining `{{UPPERCASE_PLACEHOLDERS}}` from the linked
modelM8 template. G0 captures an agreed target-repository name separately in
`STATE.md`, or records that it is not decided; the repository ID and access
are verified in G2. A stale checkpoint response reloads the current run and
explicitly leaves the gate unapproved; reopening a stage restores its latest
run-bound artifact revision.

Run history is paged and can be reopened read-only. The fork dialog loads the
selected run record, compares plan/source IDs by baseline, requires the
source-change review fields and permits a later start phase only when the
baseline is unchanged and required prior decisions are accepted. A changed
baseline is restricted to G0. No previous tool calls are replayed. It does not
perform a 2c8 readback; the current-state field is a user-provided observation.

The web UI implements the post-pilot workflow as an evidence and decision
recorder. Expansion reads the planned areas from the accepted G1 revision and
requires the user to record model IDs, per-model reviews and the other per-area checks. L0, Q4 and Q5 similarly
require explicit user-entered review notes. Q4/Q5 are enforced as read-only by the
backend policy, in addition to the chat prompt forbidding repair writes.
Unsaved Q4 and Q5 fields survive workspace re-rendering but are not carried
into another project's or run's Q4/Q5 form; save them before switching context.
Q5 displays recorded creation and readback results for the Pilot, Expansion and
L0 models. For each baseline source the consultant records model IDs and the
source rationale, or explicitly marks and explains an unmapped exception.
The interface requires the model results to load before Q5 approval and offers
a retry on failure. The delivery view shows each source link with the recorded
model results. The source-to-model relationship still requires human review;
readback establishes identity and existence, not source fidelity or freshness.
Actual tool outcomes from Pilot, Expansion, L0 and Q4/Q5 are persisted in
server-managed run-bound events and shown in the workspace. G3 uses model
creation/readback events, and Expansion, L0 and Q4 reference check events.
The L0 view lists missing and unexpected model IDs, missing area-overview
relationships and `missingUpwardLinks` from the last recorded navigation result
for the selected root. These observations are a snapshot, not live monitoring.
Submitting the Pilot records a consultant attestation tied to the submitted
revision; the business-specialist decision follows separately and cannot
change its review basis. The actor labels do not establish authenticated roles.
These checks do not prove complete coverage, current external state or all
result semantics; consultants must inspect the recorded results.
Pilot and Expansion now allow only named detail-model and process-map
generation/link/update tools; L0 allows only named process-map and link/update
tools; Consolidation allows only symbol, translation, document and description
fixes. Destructive, repository/configuration, version-management and
write-scope tools are denied in those phases, except re-locking the write scope
to the target repository after a modelM8 restart. The chat binds any
`repositoryId` argument to the session repository. JAIne requires modelM8 3.0
or later, which always writes directly to the locked target repository; 2c8
Lite drafts are not part of the IMS flow, and `accept_draft_model` no longer
exists. G2 records `get_write_scope`, and every later write checks that the
same registered modelM8 process still writes directly to the target.
Delivery rejection can correct and resubmit the delivery report, but
Acceptance blocks model writes; a model correction must start in a separate
run. Generated model references are accumulated from the pilot, Expansion and
L0 IDs. G1 design content is still supplied/reviewed in the workspace; the
user reviews and copies the project chat's draft into `G1-DESIGN.md` and
explicitly supplies its pilot process, pilot area and planned areas.

## The agent does the work, the person approves

Every step after G1 is run by JAIne. The page shows one button that starts a
server job, a progress line with a spinner while it works (never a notice), a
result in names and counts, a list of what must be corrected and one approval.
The job runs on the server, so closing the page stops nothing; reopening the step
shows the saved result or follows the job. A notice appears only when a step has
finished (green) or failed (red). The same `phaseJob` helper in `simple.js` and
`phase_job.rs` on the server give every step the same behaviour.

| Step | What JAIne does | Approval saves |
|---|---|---|
| Handoff | Reads the cards, the register and 2c8; fills in repository (created if missing), languages, document root and the deliverables. The confirmation boxes are set from JAIne's own reading of the repository. Anything adjustable is under *Justera själv*. | `HANDOFF-<run>.json`, then G2 |
| G2 | One button: checks repository and write lock, runs the smoke test of the document link, removes it again and saves the result. | G2 decision |
| Pilot | `pilot-run`: designs, builds, links, translates and checks. | G3 decision |
| Expansion | `expansion-run`: for each planned area, in order, designs its processes, builds them and an overview, links the sources, translates, and **only then** runs the checks of every area, each under its active area. The gate only accepts checks recorded after the last write of the whole phase, so all writing comes first. An area without process documents is proposed as out of scope with the reason. Processes in the pilot area that the pilot did not build become that area's own models with their own overview. | `IMS-EXPANSION.json` (the job's `areas`, unchanged), then L0 |
| L0 | `l0-run`: the model sorts the areas into ledning, kärna and stöd; one `threeBand` map with a chevron per area overview (or lone detail model), read back, translated, then `review_process_model` and `get_navigation_tree` with the coverage the gate demands. | `L0-DELIVERY.json`, then Consolidation |
| Consolidation | `consolidation-run`: translates what is untranslated, ties the processes of the handoff contract to their models (from the business objects, then the titles) and runs the handover, orphan, translation, sample-role and document-link checks. Only translations are fixed; the rest is listed as a problem. | `CONSOLIDATION.json`, then Q4/Q5 |
| Q4/Q5 | `qa-run`: read-only checks (navigation from L0, coverage of the register, handovers, links, orphans, translations) and the source map, built from the coverage result. Sources without a model (the plan, requirement documents, other material) are marked with the reason. | Q4 and Q5 decisions, then delivery |

A run without handovers is valid: the handoff is saved as version 2 without rows,
the consolidation needs no process models, and the handover check is recorded as
"no handovers", not as a failure.

The agent still relies on user-managed repository/type preparation and
Modeling Tool tasks documented above. Sources are plain UTF-8 text only;
extraction from PDF, DOCX or other formats, user-facing deletion and automatic
history pruning are not implemented. Source and artifact limits and retention
details remain in [storage.md](storage.md).

## Open decisions for later milestones

- ~~How users provide a document folder and how DOCX/PDF/XLSX extraction is
  performed~~ — decided: the user names a local folder in `/simple`; the agent
  extracts pdf, docx/dotx, xlsx/xltx, pptx, md, txt, csv and zip listings itself
  (`POST /v1/projects/{id}/ims/folder-import`), drafts the plan, G0 state and G1
  design/process register, and starts the run. Unreadable files are listed, not
  fatal. Still open: scanned PDFs (no OCR) and legacy `.doc`/`.xls`/`.ppt`.
- Whether a project can have multiple active runs or only one active run in
  the initial version.
- The exact baseline/version model for source files, generated work files and
  plan parameters.
- How changed or deleted source files affect a previously accepted baseline.
- Which modelM8 operations can be previewed as proposals and which require
  direct, individually approved writes.
- Which additional evidence is sufficient for each gate, including human checks
  in Modeling Tool and document-root matching. Current structured checklists
  are bounded attestations and do not replace specialist review.
- How project storage is bounded, exported, deleted and backed up.
