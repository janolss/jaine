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

Set `"structuredDetails": true` in a **new** Ollama run's authenticated
`POST /v1/ims/runs` request. The default is false. Selection is durable and
part of the create key check. Existing runs keep their original tools.
No new web control is required for this API trial.

After inventory coverage and the preliminary register have been recorded,
the agent can call the local tool `ims_generate_detail` with
`{"processId":"p1","baseRevision":0,"additionalSourceIds":[]}`.
Use the detail register ID, not its flow ID. Provide up to six additional
inventoried source IDs for relevant role tables, application lists or policies.
The first revision is 1. Read the resulting `ims-v1/p1` with `ims_read_artifact`.
For regeneration supply the current revision. A stale base is rejected.
The generator receives no MCP tools. The normal publication path is unchanged.

K05 ranks passages from the frozen source text using the inventoried section,
steps and process name. Table rows retain distinct offsets. PDF windows can
span broken lines. Only passage IDs supplied in the current request can be
cited. The server supplies offsets, quotes, hashes, process ID, revision,
object types and arrow directions. One supplemental lookup may add text
to answer open questions. Repeated content errors can use one higher effort
if available. An unresolved claim can remain a question. Passing this check
proves local structure and provenance, not semantic correctness.

### Test commands

Run `cargo test --locked --bin jaine-agent detail` for local tests. For live
tests set JAINE_IMS_TEST_MODEL to the exact Ollama model tag.
Run `cargo test --locked --bin jaine-agent live_detail_example -- --ignored --nocapture`
for the synthetic example. For a registered development sample set JAINE_IMS_DATA
to the data root, JAINE_IMS_RUN to its full run ID and JAINE_IMS_PROCESS to a
single detail ID. Run `cargo test --locked --bin jaine-agent live_detail_replay -- --ignored --nocapture`.
The replay attaches the sample database read-only, copies the inventory and
register into memory and reads the frozen source files. It sends selected
excerpts to local Ollama. Only counts and timings are printed for this replay.
For a separate replay experiment JAINE_IMS_TEST_DESIGN overrides the design
level in the in-memory copy only. Omit it for an unchanged replay. When
measuring time, run one local inference at a time to avoid including queue time.

## Local draft review (K06)

Structured generation requests read-only `validate_ims_proposal` over MCP.
Use `ims_review_detail` with processId and baseRevision to retry, or include
`correction: {target, field, replacement}` to save a single field change first.
Review results at `review/detail/<processId>` depend on the exact proposal.
If validation fails to run, the saved revision survives. Reload it before
retrying. Never infer approval from a missing report or unresolved questions.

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
