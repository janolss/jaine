# IMS workflow in `/simple`: UX journey and information architecture

Status: UX-01 design deliverable, updated through UX-09. UX-01–09 are
implemented in the current `feat/ims-workflow-ux` branch. UX-10 (end-to-end
acceptance and release verification) remains outstanding. Evidence-entry forms
record user-observed results; they do not capture modelM8 output automatically.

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

- Keep one clear primary action at a time. Do not expose the advanced view's
  full set of independent controls as the main workflow.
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
project card should make it possible to choose confidently between projects by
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
structure. Existing project/source/artifact functions in `/ui` should be
progressively brought into this flow when they serve a step. `/ui` may remain
an advanced/operator view; it should not be required to complete the guided
workflow.

### 3. Guided stages and human responsibilities

| Stage | Purpose and required inputs | User and agent responsibilities | Output, gate and next action |
|---|---|---|---|
| **G0 — Prepare** | Establish scope from the filled plan, source folder, target-repository name, languages and confirmed parameters. | Consultant prepares the extract and work files, reads methodology, checks available repositories, and proposes/confirms parameters with the business. The agent can guide this checklist but must not claim consultant-owned evidence is complete. | Persist parameters, extract status, methodology/readiness and repository-inventory evidence in project state. **No model writes.** Proceed to analysis/design only when G0 evidence is complete. |
| **Analysis and design / G1** | Understand process register, roles, governing documents, shared objects and document bases. | Agent drafts process cards, catalog, source-map skeleton and proposed document roots. Business specialist reviews the design, resolves questions and requests corrections or approves it. | Persist design artifacts and G1 decision/evidence. **No model writes.** On approval, establish handoff contracts; on rejection, revise design. |
| **Handoff contract** | Define canonical business-object names and producer/consumer relationships before text-to-model work. | Agent prepares the contract and records canonical symbol IDs once the repository exists; user reviews naming and unresolved relationships. | Persist the contract in catalog/state. **No model writes.** Continue to target-repository setup only when required handoffs are defined; otherwise return to design questions. |
| **G2 — Target repository** | Select or create the confirmed target repository before G2. Confirm languages, any required types, document roots, an empty model inventory and locked write scope. | In a project-bound chat, the agent can read back repository/language/root/scope data and is narrowly allowed to lock the exact target, create the configured root, and link one run-specific smoke document to a user-created disposable symbol. Every write still needs approval. The user creates and removes that symbol and removes the smoke link/document in Modeling Tool. Repository creation and any missing document/description types remain user-managed prerequisites. The user also matches document roots in the 2c8 UI because the API does not bind them automatically. | Persist repository ID, language IDs, root key, smoke-link result, all-language `verify_document_links` result and locked scope in `G2-REPOSITORY.json`. The API validates checkpoint/artifact identity and shape; checkboxes are explicit consultant attestations, not captured tool output. Pilot becomes available only after evidence and consultant approval. |
| **Pilot / G3** | Validate one pilot area before committing to expansion. Inputs are accepted design, handoff contract and passed G2 evidence. | Project workspace prepares a step-by-step prompt: detail models first; review/fix, breakdown, actual translations, document links and handoffs; then an area overview from detail scopes. Every write still needs explicit tool approval. | Persist `PILOT-DELIVERY.json`, model UUIDs, review-check attestations and decision. Submission pauses writes for business-specialist review in Modeling Tool; rejection requires an explicit correction resume, and acceptance is required before expansion. Checklist values are consultant attestations, not captured tool results. |
| **Area expansion** | Apply the accepted design to remaining agreed areas, normally core → support → management → optional areas. | Agent creates each area's process card, details and map, then performs Q1–Q3 and records untranslated-symbol and handoff checks. Business specialist reviews exceptions and risk-based source fidelity. | Persist each area's outputs and checks. Continue to L0 when planned areas are complete or explicitly scoped out. |
| **L0 and navigation** | Make the model set navigable as one management system, using the same canonical business-object UUIDs as the detail models. | Agent builds/completes the three-band L0, links breakdowns and checks the navigation tree; user reviews client-specific behavior. | Persist L0 and navigation evidence. Continue to consolidation only after required links and navigation are verified. |
| **Consolidation / Q4–Q5** | Prove whole-repository navigation, process coverage, handoffs, document links, translations, orphan handling and source-map completeness. | Agent runs `get_navigation_tree`, `verify_process_coverage`, `verify_handoffs`, `verify_document_links`, `list_orphan_symbols` and `list_untranslated_symbols`; user resolves or accepts documented exceptions. | Persist each tool result, exceptions, completed SOURCE-MAP and final report. Q4 checks must pass (or have an approved logged exception) and Q5 SOURCE-MAP must be complete; otherwise delivery acceptance remains unavailable. |
| **Delivery acceptance** | Confirm the complete deliverable and remaining human-only work. | Consultant matches document roots in 2c8 UI; business specialist accepts the visual IMS. Agent presents the evidence-backed report. | Persist acceptance and final project state. The process source does not specify a final-rejection loop; define this recovery path before implementation rather than assume it. |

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

The simple workflow combines the IMS project library, immutable plan/source
baselines, revisioned artifacts, persisted runs, the project-bound chat and the
G0 → G1 → handoff → G2 → G3 → expansion → L0 → Q4/Q5 → acceptance journey.
Each run can be revisited independently of chat history. G0/G1 and the later
stages expose the evidence and human decisions needed at their gates; G2/G3
prompts and expansion/L0/Q4/Q5 prompts are prepared in the verified project
chat and must still be reviewed and sent by the user. Rejected pilot and
delivery reviews preserve the run and require an explicit correction/resubmit
path. Completing delivery blocks further model writes for that run.

Expansion areas can be saved incrementally, with completed or explicitly
out-of-scope dispositions. L0, Q4, Q5 and delivery evidence is identity-bound
to the project, run and target repository. The server validates required tool
names, result text, source-map coverage, gate decisions and artifact revisions.
These are attestations entered by a person, not results pulled automatically
from modelM8. Q4/Q5 prompts request an audit without repair mutations; any
findings must be reviewed before a separately approved correction.

UX-09 adds a history selector and safe-fork flow. The UI verifies the selected
plan and source snapshots against their SHA-256 hashes, displays added,
removed, changed and unchanged inputs, and permits a later starting phase only
when the source baseline, target repository and preceding accepted gates match.
The server creates a new run linked to its source run; inherited evidence keeps
its original artifact revisions. A changed baseline or target restricts the
fork to G0. The flow never replays previous tool calls and explicitly disclaims
rollback.

The 2c8 comparison is deliberately not automatic: the UI can prepare a
read-only instruction in the verified project-bound chat, which the user must
review and send. Expected changes and observed current state are manually
recorded in the new run; these entries are attestations, not captured or
independently verified modelM8 results. UX-10 end-to-end acceptance and release
verification remains outstanding. The agent still relies on user-managed
repository/type preparation and Modeling Tool tasks documented above. Sources
are plain UTF-8 text only; extraction from PDF, DOCX or other formats, user-
facing deletion and automatic history pruning are not implemented. Source and
artifact limits and retention details remain in [storage.md](storage.md).

## Open decisions for later milestones

- How users provide a document folder and how DOCX/PDF/XLSX extraction is
  performed, including unsupported or failed files.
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
