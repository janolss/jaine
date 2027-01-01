# IMS runs

An IMS run builds a management system (processes, overviews, navigation and
document links) in a 2c8 repository from a folder of source documents. The
model does the work through [modelM8](https://github.com/janolss/modelM8); the
user approves the decisions that matter. A run is a durable record on the
agent's side, separate from a chat session, so a closed browser tab stops
nothing.

The run view is the page `/simple/ims-run?projectId=<uuid>`. Opening a project
in the project library of the [web UI](web-ui.md) leads there.

## Start

1. The user chooses a folder of source documents. The agent scans it
   (`POST /v1/system/pick-folder`, then `POST /v1/ims/source-manifests`) and
   saves a **source manifest**: one text file per readable document and a
   `manifest.json` with each source's name, status and SHA-256. At most 5 000
   files, 64 MiB per file and 128 MiB of text in all; a file's text is cut at
   60 000 characters. Documents that cannot be read, are empty, are cut or are
   not supported (such as archives) are listed with that status.
2. The user chooses provider, model and reasoning level. The levels can also be
   set per kind of work (see below).
3. `POST /v1/ims/runs` creates the run. The request carries a client-generated
   idempotency key, so a retry gives the same run.

The task for the run is the project's description (the user's own information:
language, name of the target repository, scope) together with the sources.

## Phases

The run page shows five steps:

| Step | What happens | Decision |
|---|---|---|
| Inventera och förbered | Sources are read, a process register and a design are made. | Design and proposed target repository. |
| Bygg pilotprocess | One representative process is chosen. | Limited write mandate for the pilot. |
| Granska pilotprocess | The pilot is built and read back; the user reviews it. Its set-up is the template for the rest. | Pilot approval. |
| Bygg ledningssystem | The remaining processes are built and reviewed one at a time from a work list, then consolidated. | Write mandate for the rest, before building starts. |
| Godkänn leverans | A final check of language, document links, navigation and coverage. | Delivery approval. |

The five decisions (`preparation_review`, `pilot_write`, `pilot_review`,
`build_write`, `delivery_review`) are asked in this order and each one needs
its evidence first.

After the delivery approval the model reports and calls `ims_complete`; the run
is then `completed`. The work plan the model follows is embedded in the agent
(`ims-plan-v3`).

## Run states

`queued`, `running`, `waitingForDecision`, `stopping`, `stopped`,
`reconciling`, `blocked` and `completed`. When the agent starts again, runs
that were active become `stopped` and wait for **Fortsätt** (resume); a run
waiting for a decision keeps waiting. A write whose outcome is unknown is
recorded as such and must be reconciled before the run continues.

## Decisions and write mandate

Every change to 2c8 passes one write gate. A decision's approval creates the
only authority for writing: the repository, the kinds of work (create, change,
lock) and optionally an area. Nothing the model reports widens it. Deleting,
configuration changes and scripts are never part of a mandate. A repository
that does not exist is created by JAIne when the user approves, and that
approval grants no writes. If the repository's identity or content cannot be
confirmed, or contains models, approval is blocked or needs an extra
confirmation; see [the web UI](web-ui.md#ims-projects-and-the-run-page).

JAIne checks that the evidence a decision needs is registered and current
before it is put to the user. Evidence is
registered against work items; a newer version of an artifact makes an earlier
registration stale.

## Delivery check

Before the delivery decision JAIne verifies what it can itself and writes the
`build` and `review` evidence from its own record of the models that were
built and read back. Each model's latest review must be current: a model
changed after its review needs a new one. The model's own claim of such
evidence is not used when JAIne could record it.

`GET /v1/ims/runs/{runId}/delivery-check` returns `ready`, what is `missing`,
the reason the coverage gate would refuse (`gate`) and the state of each
required piece of evidence. It starts nothing and changes nothing, so it can be
asked of a stopped run.

## Reasoning level per kind of work

A run has a general reasoning level and may have its own for four kinds of
work: `design`, `pilot`, `build` and `wrapup`. The levels can be changed while
the run is going (`POST /v1/ims/runs/{runId}/reasoning`, or the left panel of
the run page) and apply from the next model call. A run on a local Ollama model
can also change model there (the provider cannot change); the next call goes to
the new model and the run records a `model.changed` event. During build and wrap-up the
run uses the `pilot` level for a while when the model keeps failing or only
loads tools and reports steps without producing results.

## Context and tools

The model's conversation is kept within the context limit of the provider;
older reasoning and tool results are replaced by references it can read again,
and tools that have not been used for a while are unloaded and loaded again
when called. See [diagnostics](diagnostics.md#context-budget) for the figures
that are logged. A question in the ordinary chat that uses the same local
model makes the run wait and read its material again; the run history says so.

## Messages, stop, resume and fork

- **Message** (`POST …/messages`): free text to the run, 1–8 000 bytes. It is
  not an approval. It is read when work continues.
- **Commands** (`POST …/commands`): `stop`, `resume`, `approve`,
  `requestChanges` and `forkFromCheckpoint`. Each carries an idempotency key
  and the revision the client saw; a stale revision gives `409` and the
  current run.
- **Fork** starts a new run from a checkpoint of an earlier run. Tool calls are
  never replayed.

## Events and artifacts

The run's history is an event log (`GET …/events?after=<seq>&limit=<n>`) with
every state change in the same transaction as its event. Events carry no source
documents or raw tool results. The model's work files are versioned
**artifacts** (`GET …/artifacts/{artifactId}`), shown on the run page under
*Felsökning: arbetsfiler*; the user cannot change them there and they do not
affect the run.

The run page shows the state from the server only (a snapshot and the events
after it) and marks it as stale when it cannot be confirmed. Errors and
confirmations appear as notices, see [the web UI](web-ui.md#notices).

## Debugging

With `JAINE_DEBUG_LOG=1` the agent writes technical metadata to `debug.log`. For temporary content logging see [diagnostics](diagnostics.md#what-a-request-holds).
`python3 scripts/ims_run_metrics.py [db] [runId-prefix]` sums the timings of
a run from its store.

## Reproducing a baseline (K00)

Run from agent-rs. The checksum list uses SHA-256, two spaces and the relative
filename including the sample directory. Keep it outside the source folder.

```sh
python3 scripts/ims_baseline.py --checksums /path/to/SHA256SUMS --sample /path/to/sample
python3 scripts/ims_baseline.py --db /path/to/Data/ims-runs/ims-runs.sqlite3 --run RUN_PREFIX
```

Combine both sets of options to reject runs with a different source set.
The script reads a sibling Data/ims-sources tree and opens SQLite read-only.
The fingerprint covers normalized relative paths and original byte hashes.
Compare model, effort settings, build versions and run state separately.
The configuration is the recorded run configuration. It does not prove which
effort a provider actually used. Durations are milliseconds across observed
events, with tools timed by matching starts and completions. A decision wait
ends on approval or a request for changes. These intervals may overlap.
Missing separate structured-call and manual-intervention counts are null.

## Structured proposals v1 (internal interface)

The existing plan and legacy artifact readers are unchanged. The structured
path is staged for the later generation and publication steps. Its contract
and shared test cases are in `tests/fixtures/ims_run/ims-v1.*.json`.

* Call `Store::save_proposal` with the run's data root and current worker epoch.
  The first revision is 1. The source hash is SHA-256 of the extracted UTF-8
  snapshot. Character offsets count Unicode scalar values in a half-open range.
  Every quote must match both the manifest and the indicated range.
* Read `active_proposal` after restart. The result and immutable artifact are
  read together. Send the original JSON to modelM8 again, without a session ID.
  Use `proposal::correct` against the observed revision and save the result.
  On conflict re-read before attempting a new edit. The store retains previous
  versions under `ims-v1/<process>` for `artifact_version`.
* Fetch current fingerprints with `ims_result` before computing derived results.
  Pass the original input map and previous result version (0 for a new node)
  to `save_result`. Stale inputs, cycles and obsolete workers are rejected.
  Only use results with `current=true`. Each result records its own dependencies.
  The caller must supply all inputs that affected the result.
* Use `activities/<process>/<id>` for activity reviews, `objects/<process>/<id>`
  for catalog and handover inputs, and `ims-v1/<process>` for complete proposals.
  Link receiver reviews to handovers. Link models to their proposal, catalog
  and applicable handovers, layout to model, L1 to its children, L0 to L1
  and delivery to the verified outputs. Bind decisions to reviewed results.
  The object catalog writes `identity/`, `decision/identity/` and `catalog/`
  itself (see K07 below). `binding/<repository>/<id>` is a separate namespace.
  A saved binding or decision never authorizes an external update. Check live
  state and use the run write gate before publishing.

Run `cargo test --locked --bin jaine-agent proposal` for contract, persistence,
race, rollback and frozen-source tests. The integration test uses localhost.

## IMS reasoning measurements

The role (design, pilot, build or wrapup) selects the run's phase override
or general reasoning level. If a level is unavailable on an advertised scale,
use the advertised default or omit the override. No model switch is implied.
A manual model change starts a separate comparison. Keep the local model digest
with the test record when comparing mutable tags.

Ordinary requests emit `provider.finished`. Schema requests emit one
`structured.finished` each, also counted in run statistics. Compare task,
attempt, model, context.reasoningRole, context.configuredEffort, requestedEffort,
reportedEffort, measured.wallMs, providerReported, outputTruncated and outcome.
Null reported effort means unknown. Handover votes and names retain think=false.
A vote's attempt is its round number. Structured time can be nested in tool
time, so do not sum these durations to estimate elapsed time.

Run `cargo test --locked --bin jaine-agent structured::tests` for HTTP capture.
For a local comparison set JAINE_IMS_TEST_MODEL to an Ollama tag supporting
low and medium and run `cargo test --locked --bin jaine-agent live_effort_comparison -- --ignored --nocapture`.

## Structured detail trial (K05)

New Ollama runs created with `POST /v1/ims/runs` use structured details by
default. Set `"structuredDetails": false` for the previous workflow. The
choice is stored with the run and participates in the create key check.

The pilot comes first. Recording the register drafts nothing. Recording `pilot_scope` drafts
and reviews the pilot, and only the pilot. After the user has approved the pilot, each other
detail flow is drafted when it becomes the active work item, right before it is drawn, so the
models appear in 2c8 one by one. The run shows which draft is being made and a failure is
reported in the tool result. A run stopped during a draft goes on with it when it continues,
before the model takes over. Finished drafts are reused. Before the pilot is approved
`ims_generate_detail` is refused for any other process.
Use `ims_generate_detail` for a retry or revision, e.g.
`{"processId":"p1","additionalSourceIds":[]}`.
Use the detail register ID, not its flow ID. Provide up to six additional
inventoried source IDs for relevant role tables, application lists or policies.
Read the resulting `ims-v1/p1` with `ims_read_artifact`. JAIne numbers the drafts itself and
always works on the latest one. The agent neither gives nor sees a number.

The draft is a chain of small closed questions (`detail_steps.rs`). The model
gets no tools and judges one thing at a time. The code groups, joins and checks.

| Stage | Question | What the code does |
|---|---|---|
| `steps` | What is done, step by step? | Reads the passages where the inventory found the process |
| `scope` | Does the step belong to one case here? | Eight steps at a time. The rest is kept outside with its reason |
| `main` | What are the main tasks? | Three to seven. A new one begins only where another role takes over or the work goes into a new phase with something complete |
| `names` | What does each activity give, and what is it called? | One without a result of its own joins the activity it is a step in. The model says yes or no to that first, and an activity that others join always stays, so a whole chain never becomes one activity. Work that only receives or is told something while the case is under way is a step too, but taking in the case itself is not. The last one gives what the whole process is for. An activity is named after the work that gives its result, the first one after the work that takes in the case and the last after the work that ends the process. A title with two verbs, or with the name of the process, goes back, but is accepted if it stays |
| `infinitives` | How is the name written with the verb in the infinitive? | Asked only for activity names that modelM8's `check_titles` refuses for their verb form, such as "Stäng ärende", since they would stop the drawing. Nothing but the name changes |
| `roles` | Who answers for the work? | A role must stand by name in the source. Otherwise an open question. Each role then gets one name in the whole process |
| `likely` | Who does what the source leaves unsaid? | Only among the roles already found in the process. Saved as an interpretation with its reason |
| `ways`, `common` | Is it always done, and what is another way to the same point? | A condition counts only when some cases skip the activity. The model points at the step whose condition decides it, and the code copies that condition. Only when no step has one does the model write it. That something else comes first is order. Both ways must name each other. They give one common business object, and the choice between them becomes a gateway with a question. Work for some cases only, beside the main line, becomes steps of the activity it begins from. Where everything after a result is for some cases only, it is one activity. Conditional work that begins from other conditional work becomes steps of it |
| `needs`, `ends` | Which results does it begin from? | Five activities at a time. Circles, dead ends and self-feeding go back once. A result behind another one is left out |
| `loose` | Is work that leads nowhere a main task? | A process ends in one result. A main task has to be done before the last activity. The rest becomes steps of the activity it belongs to, as long as three activities are left |
| `border` | What comes from outside, and who goes on outside? | Five activities at a time. The outside party must stand in the cited passage |
| `support` | What governs and supports the work? | Four activities at a time. A requirement keeps the words of the source, checked letter by letter without spaces. Rules without a name of their own, such as "applicable law", are told in the description and not drawn |
| `cited` | How does the source word the requirement? | Asked only for requirements that are not copied exactly, or whose name is too long. The answer about documents and systems stays as it was. The marks of a list are no difference. After three tries the best answer counts, also when the run starts again, and a requirement still wrong is told by its name only |
| `written` | How does the source write the name? | Asked only for systems and laws whose name does not stand in the cited passage, such as "HR-systemet" for "HR system". Words that a PDF has cut apart count as standing there. Documents are not asked about, since the answer could be another document with a similar title. The answer must stand there. Otherwise the object is left out |
| `place`, `place-again` | Which activity is it about? | Asked without the first answer. A document that only a table classes is asked twice |
| `values` | What is each business object called? | Asked last, when the flow is settled. modelM8's `check_titles` checks each name against the activity before it. A name that passes is kept, a refused one goes back with its reason, at most twice. After that the least bad name is used. It is never a question to the user and never stops the drawing |

The flow is an overview: main tasks, the roles that hand over to each other, and the
information that goes with it. Steps, conditions, single requirements and stand-in roles
are written in the `description` of the activity. Only laws, standards and governing
documents are drawn above it.

Every answer is stored in `ims_detail_answers` under a hash of the model, the
level and the exact question. An interrupted draft goes on from the last valid
answer. A changed source, instruction or model asks again. An answer the code
finds faulty goes back with the faults, at most twice.

Most of the time went to reasoning, not to reading or answering. Only `scope`,
`main`, `names` and `values` are weighed: they reason at `low` whatever the run is set
to above that, with an output limit of 3,500 tokens. An answer cut off there is asked
again with reasoning off and does not reason again. The other questions are looked up in the source and start with
reasoning off when the model allows it. The third try of a faulty answer reasons. A
refused business object name is tried once with reasoning off and then once with it.

The passages are sent as a message of their own before the question. Ollama then keeps
them between questions and reads them once per process.

The questions about shared objects and handovers between drafts are asked at `low` at most, too.

Work done at set times, such as a yearly review, has no single case. When `scope` finds no
step for one case, one round of the periodic work is taken as the case.

What is still unsettled is saved as an open question. A question marked
`blocking: false` can wait. Any other holds the drawing back. The checks prove
structure and provenance, not that the content is right.

### Drawing a reviewed draft

`ims_draw_detail` takes no arguments. JAIne resolves the pilot or active item and
its bound model, then checks the exact reviewed proposal again in the transaction
that records the write intent. A failed readback prevents completion.

Titles, descriptions and conditions are prepared in batches before review.
Each translated field is cached independently of the proposal revision.
A field that another flow of the run has already had translated keeps that wording.
The names of documents and systems are the same in every language and are not sent for
translation. A text that has no usable translation after three attempts keeps the original,
line by line, and the run goes on; the event `translation.kept` names it. JAIne declares
these texts in `unchangedTitles` when a drawn model is reviewed.
Drawing uses the saved proposal without language model calls. Changed descriptions
can replace the previous verified text. Conflicting manual edits are preserved.

### A comment on the pilot or the delivery

In the pilot `update_symbol_description` may change symbols on the pilot model. If nothing has
been changed in 2c8 since the user's comment, `ims_request_decision` is refused once and the
agent told to carry the comment out. If that cannot be done it gives the reason in `notDone`,
and the question then begins with "Din kommentar är inte genomförd" and the reason. The user
is not asked anything more than before.

### Test commands

Run `cargo test --locked --bin jaine-agent detail` for local tests. For live
tests set JAINE_IMS_TEST_MODEL to the exact Ollama model tag.
Run `cargo test --locked --bin jaine-agent live_detail_example -- --ignored --nocapture`
for the synthetic example. For a registered development sample set JAINE_IMS_DATA
to the data root, JAINE_IMS_RUN to its full run ID and JAINE_IMS_PROCESS to a
detail ID. Run `cargo test --locked --bin jaine-agent live_detail_replay -- --ignored --nocapture`.
The replay attaches the sample database read-only, copies the inventory and
register into memory and reads the frozen source files. It sends selected
excerpts to local Ollama. JAINE_IMS_PROCESS takes several IDs with commas between.
With JAINE_IMS_OUT set to an existing folder, the draft, its review and all answers
are written there, and a new replay with the same folder goes on from those answers.
JAINE_MODEL_M8_TEST_COMMAND starts the modelM8 that reviews the draft.
JAINE_IMS_CORRECT, `{"<process>":{"<id>":"<title>"}}`, corrects titles after the review.
JAINE_IMS_DRAW draws the drafts in a **new** 2c8 repository with that name, through the
gate and with JAINE_MODEL_M8_WRITE_COMMAND as the writing modelM8 over stdio. The ids are
kept in `journal.json`, and the same folder and name go on in the same repository.
For a separate replay experiment JAINE_IMS_TEST_DESIGN overrides the design
level in the in-memory copy only. Omit it for an unchanged replay. When
measuring time, run one local inference at a time to avoid including queue time.

## Local draft review (K06)

Structured generation requests read-only `validate_ims_proposal` over MCP.
Use `ims_review_detail` with processId to retry, or include
`correction: {target, field, replacement}` to save a single field change first.
Review results at `review/detail/<processId>` depend on the exact proposal.
If validation fails to run, the saved draft survives. Never infer approval from a missing report or unresolved questions.

## Object catalog (K07)

Saving a draft records each process and object as an occurrence and recomputes
the catalog in the same transaction.

| Node | Content |
|---|---|
| `identity/<key>` | One occurrence. The key is `<process>` or `<process>/<object>`. |
| `decision/identity/<a:b>` | Choice (same, different, uncertain), reason, origin and keys. |
| `catalog/member/<key>` | The occurrence's catalog id. Cite this from results that use one occurrence. |
| `catalog/entry/<id>` | Names, aliases, languages, statements, passages, activities and members. Cite this from results that use the whole entry. |
| `binding/<repository>/<id>` | Verified symbol. Written at publication. |

Occurrences of the same type are compared when their titles match, when two
requirements have the same sentence, or when two processes have the same
activities. A rule joins them without the model only for the same name in the
same cited passage, an application or role that both passages name, the same
document reference, or the same requirement sentence in the same passage.
Processes are never joined by a rule.

The other pairs are put to the model after each `ims_generate_detail`, one
occurrence against at most six existing entries per question, without tools.
The model's "same" for two different requirement sentences is stored as
uncertain. An unusable answer leaves the pair unjudged. Three in a row end the
round; the next call asks again.

A person's decision overrides a rule, and a rule overrides the model. Any
contrary judgement keeps two groups apart. A person's decision lasts until a
title or requirement sentence changes; the model is asked again when anything
it read changes. A catalog id follows its occurrences through new revisions.

`ims_catalog` returns shared entries, processes to build once, open cases
(`pendingK10`) and the number of unjudged pairs. With `left`, `right`, `choice`
and `reason` it records a decision; `different` or `unsure` takes back an
earlier "same". With `split` and `reason` it detaches one occurrence and keeps
the rest together. Changing an entry invalidates only the results that cite
the changed member or entry nodes.

`Store::bind_catalog` binds one symbol to one catalog id under the run's write
mandate. Its receipt is the result of modelM8's read-only `verify_ims_symbol`.
Publication (K12) will call it. Joining entries here never merges symbols in a
repository.

Run `cargo test --locked --bin jaine-agent catalog` and `identity::`. The model
judgements need local Ollama:
`cargo test --locked --bin jaine-agent live_identity -- --ignored --nocapture`.

## K08 – handovers checked against the detail drafts

The register only says where to look: it neither names the object nor settles the handover,
and nothing here changes it. Each saved draft gets a card of what it takes in (business objects
no activity of its own makes) and what it gives out. `ims_handovers`, also run after every
`ims_generate_detail`, links them:

- For each pair of processes the register connects, the model gets one question: which of the
  sender's deliveries does the receiver take over, whatever either is called? It may answer
  none.
- For each receiver with inputs that neither the register nor the catalog explains, the model
  gets one question against the twelve end results of unconnected processes that share the most
  words with them. Naming nothing lists nothing: an input may come from outside.
- On a match the receiver's draft gets the delivery's name, as a new revision that notes the
  old one, and the two objects are one in the catalog. One handover is one business object.
  If the receiver is in 2c8 already, as the pilot is, the sender's draft takes the receiver's
  name instead: a drawn model is not renamed by a later draft.
- A register pair without a match is an open question with the model's reason, never a removal.
- Other candidates are objects that share a catalog entry and receivers named in a cited
  passage. The model answers yes, no or unsure. Processes are never compared pair by pair.
- Reading or following what another process decided is not a handover.
- Accepted means the sender makes the object, the receiver takes it in, under a shared name.
- A handover to a process without a draft, or to a draft without any input or output, is
  `waiting`. It puts no demand on the process that is drafted: neither its brief nor its finish
  asks for the register's name.
- An answer is kept with what it was given for, and asked again only when that changes.
  Without a new answer an accepted link stays listed as `recheck`.
- A built model that lacks a handover leaves a finding with process, object and model id.

In a run with drafted details the flow maps and the build instructions read the handovers and
their names from these results. The register's own stand only between processes not yet judged,
and the stored register is not changed.

Expected results (tests in `store/handovers_tests.rs`):

| Case | Result |
| --- | --- |
| Recruit → introduce, offboarding starts from its own object | one link |
| Offboarding takes what introduction gives | two links |
| "Employee" in the register out of introduction, which only takes it | open question, one link drawn |
| Strategy used to plan investments, only read by follow-up | link to planning only |
| Two intake processes, one investigation | two links |
| A process that shares nothing | no link |
| In the register the wrong way round | open, the drafts' direction listed |
| Delivery and input named differently | one link, the sender's name |

A redo is safe: run `ims_handovers` again, or draft the process anew.
