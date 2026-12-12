# modelM8-verktyg

Genererad från modelM8 (worktree `ims-take-3`) med skrivning, radering och repo-radering påslaget, som chatten i testläget ser dem: **132 verktyg**. Parametrar med `*` är obligatoriska. "IMS-körningar" är antalet anrop i de tre senaste körningarna (3f9efbb8, c67313e3, 58db3e93).

## Så är de kategoriserade

- modelM8 märker bara vilka verktyg som är *grundverktyg* för en aktivitet (`_meta` `modelm8/baseFor`): explore, design, model, documents, review, scoped, overview, writeControl. Det är **28 av verktygen**; resten har ingen markering.
- Det finns ingen markering som skiljer ut IMS-specifika verktyg i modelM8. I JAIne laddar IMS-körningen verktyg per fas utifrån aktiviteterna: förberedelse = explore + design, pilot = model + documents + review + scoped, bygge = model + documents + review + overview.
- Bara `run_ims_document_smoke` har IMS i namnet. Körningens egna verktyg (`ims_work_item`, `ims_report_step`, `ims_activate_tools` med flera, 19 st) finns i JAIne, inte i modelM8, och ingår inte här.

## Översikt per grupp

| Grupp | Antal | Grundverktyg för aktivitet |
|---|---|---|
| Läsa (consume) | 37 | 12 |
| Analys | 11 | 0 |
| Kvalitet | 6 | 2 |
| Metodik | 5 | 1 |
| Förslag (propose/apply) | 5 | 2 |
| Skrivområde (write scope) | 3 | 2 |
| Skriva (modeller, symboler, titlar, kopplingar) | 35 | 8 |
| Konfiguration (läs och skriv) | 27 | 1 |
| Radera | 3 | 0 |

## Grundverktyg per aktivitet

| Aktivitet | Används i IMS-fas | Verktyg |
|---|---|---|
| explore | förberedelse | `list_repositories`, `get_repository`, `find_models`, `list_document_roots`, `list_document_types`, `list_languages`, `list_description_types` |
| design | förberedelse | `get_methodology` |
| model | pilot och bygge | `get_methodology`, `get_repository`, `find_models`, `search_symbols`, `list_languages`, `propose_model_from_text`, `apply_model_proposal`, `get_write_scope`, `lock_write_repository`, `create_process_model`, `set_step_io`, `update_titles` |
| documents | pilot och bygge | `get_object_documents`, `list_document_roots`, `list_document_types`, `list_description_types`, `verify_document_links`, `run_ims_document_smoke`, `create_document_type`, `create_document_root`, `link_document`, `link_documents_to_exclusive_model_symbol` |
| review | pilot och bygge | `find_models`, `get_process_flow`, `describe_process`, `review_process_model`, `list_untranslated_symbols`, `list_canvas_vertices` |
| scoped | pilot | – |
| overview | bygge | – |
| writeControl | – | – |

## Läsa (consume) (37)

### `describe_process`

Primary tool for activity-level processes: inputs → activities (responsible + applications) → outputs, plus summaryText. For process maps / overviews (process chevrons, no activities), use describe_process_map instead (this tool will hint kind=process-map-candidate).

- Parametrar: repositoryId*, modelId*
- Grundverktyg för: review
- IMS-körningar: 4 anrop

### `describe_process_map`

Describe a process map / overview: process chevrons + BOs on FLOW, side loops, breakdowns. Pass detailModelIds (left→right) to return scopeViolations when overview I/O ≠ detail I/O.

- Parametrar: repositoryId*, modelId*, detailModelIds
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `describe_role`

Operational RACI view for a role: processes, responsible activities, IT-stöd, controlling documents, plus summaryText. For layered intro (HR + operational) use describe_role_introduction.

- Parametrar: repositoryId*, symbolId, titleQuery
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `describe_role_introduction`

Methodology-layered introduction path for a role: (1) operationalCompetence via RACI, (2) formalIntroduction via HR/rekrytera CONTROLS docs (role often subject, not performer), (3) supportContext title-hints only. Does NOT invent role→checklist CONTROLS links.

- Parametrar: repositoryId*, symbolId, titleQuery, enrichOperational
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `find_models`

Find process/swimlane models in a repository. Uses server-side title filter so matches outside the first page are found. Prefer this for process discovery.

- Parametrar: repositoryId*, query, modelType, startAt, maxResults
- Grundverktyg för: explore, model, review
- IMS-körningar: 0 anrop

### `find_symbol_usage`

Where is this symbol used? Scans process models for a role/object (symbolId or titleQuery) and lists activities it is RACI-responsible for. Prefer this over calling get_roles_and_responsibilities on many models. enrich=full adds same-model inputs/outputs/controlledBy refs per activity. Default maxModels=80 (hard max 200).

- Parametrar: repositoryId*, symbolId, titleQuery, maxModels, maxUsages, enrich
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `get_breakdowns`

List broken-down-from links for a DETAIL model (parent overview symbol). Overview models often return empty/404 — use get_navigation_tree(repositoryId) for L0→… navigation and missing links.

- Parametrar: repositoryId*, modelId*
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `get_controlling_documents`

Get CONTROLS/steering documents for activities in a model (optionally filter by activity title/vertex/symbol). E.g. Genomföra introduktion → Checklista onboarding.

- Parametrar: repositoryId*, modelId*, activityTitle, activityVertexId, activitySymbolId
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `get_detail_process_scope`

Canonical inputs/outputs (with symbolIds) of a detail process model. REQUIRED before building an overview: the map must reuse these same BOs for that process — never invent different overview I/O.

- Parametrar: repositoryId*, modelId*
- Grundverktyg för: –
- IMS-körningar: 2 anrop

### `get_directory`

Get a directory by UUID

- Parametrar: directoryId*, fields, projection
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `get_document_content`

Resolve document(s) and extract text content when the link is readable (local file:// or http(s), including PDF). Use after search_documents / get_controlling_documents.

- Parametrar: repositoryId*, documentId, documentKeys, sourceId, languageId, maxChars
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `get_model_descriptions`

Read model description(s) — syfte/scope/ägare/ISO etc. Omit descriptionTypeId to list all; set it for one type. Pair with list_description_types / update_model_description.

- Parametrar: repositoryId*, modelId*, descriptionTypeId
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `get_model_properties`

Read model properties for a provider (OpenAPI: GET only — no write). Omit key to list provider bag; set key for one property.

- Parametrar: repositoryId*, modelId*, providerId*, key
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `get_model_version`

Get one model version by version number.

- Parametrar: repositoryId*, modelId*, versionNumber*
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `get_object_documents`

List document links attached to a symbol and/or model. Provide symbolId and/or modelId.

- Parametrar: repositoryId*, symbolId, modelId
- Grundverktyg för: documents
- IMS-körningar: 2 anrop

### `get_process_flow`

Ordered process flow with titles, grouped relations (inputs/outputs/responsible/applications), and document names when present. Prefer describe_process for a ready-made narrative.

- Parametrar: repositoryId*, modelId*, includeDocuments
- Grundverktyg för: review
- IMS-körningar: 2 anrop

### `get_process_overview`

Summary of a process/swimlane model: title, type, version, vertex/edge counts, layers.

- Parametrar: repositoryId*, modelId*
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `get_repository`

Get a repository by UUID

- Parametrar: repositoryId*, fields, projection
- Grundverktyg för: explore, model
- IMS-körningar: 1 anrop

### `get_roles_and_responsibilities`

Extract performers and activities with responsible/application assignments already grouped.

- Parametrar: repositoryId*, modelId*
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `get_symbol_descriptions`

Read symbol description(s). Omit descriptionTypeId to list all; set it for one type. Pair with list_description_types / update_symbol_description.

- Parametrar: repositoryId*, symbolId*, descriptionTypeId
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `get_symbol_properties`

Read symbol properties for a provider (OpenAPI: GET only — no write). Omit key to list provider bag; set key for one property.

- Parametrar: repositoryId*, symbolId*, providerId*, key
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `get_vertex_properties`

Read canvas vertex properties for a provider (OpenAPI: GET only). Omit key to list; set key for one property.

- Parametrar: repositoryId*, modelId*, vertexId*, providerId*, key
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `list_description_types`

List description types in a repository

- Parametrar: repositoryId*
- Grundverktyg för: explore, documents
- IMS-körningar: 0 anrop

### `list_directories`

List directories

- Parametrar: startAt, maxResults, sortBy, sortOrder, fields, projection
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `list_document_roots`

List document roots in a repository. A root is a shared base URL/folder for relative document links — update the root once when the host or library path moves.

- Parametrar: repositoryId*
- Grundverktyg för: explore, documents
- IMS-körningar: 0 anrop

### `list_document_sources`

List document sources available in a repository

- Parametrar: repositoryId*
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `list_document_types`

List document types used to categorise document links

- Parametrar: repositoryId*
- Grundverktyg för: explore, documents
- IMS-körningar: 0 anrop

### `list_languages`

List languages configured for a repository; page with startAt and maxResults

- Parametrar: repositoryId*, startAt, maxResults
- Grundverktyg för: explore, model
- IMS-körningar: 0 anrop

### `list_layers`

List layers on a model. Also summarized in get_process_overview.

- Parametrar: repositoryId*, modelId*
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `list_model_versions`

List version history for a model.

- Parametrar: repositoryId*, modelId*
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `list_repositories`

List repositories available to the API key

- Parametrar: startAt, maxResults, sortBy, sortOrder, fields, projection
- Grundverktyg för: explore
- IMS-körningar: 2 anrop

### `list_symbol_versions`

List version history for a symbol (list only — no get-by-number in OpenAPI).

- Parametrar: repositoryId*, symbolId*
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `resolve_documents`

Resolve document keys/ids via documents/sources/{source}/documents/resolve to title, link and metadata.

- Parametrar: repositoryId*, documentKeys*, sourceId, languageId
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `resolve_symbols`

Batch-resolve symbol UUIDs to { uuid, title, objectType, documents }. Prefer this over N× get_object_documents when enriching a flow.

- Parametrar: repositoryId*, symbolIds*
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `review_process_model`

Post-create QA for a model: 2c8 methodology (activity/process BO in/out, performers, no join/gateway, no role fan-out, compound 'A och B' performer titles, orphan performer vertices without RACI, role→CONTROLS) + visual layout (overlap, spine alignment, spacing, FLOW left-in/right-out, edge crossings, multi-I/O stacking, satellite overlap, vägval side-branch) + translations (titles missing or identical across repository languages). Call after apply_model_proposal / create_process_map before considering the work done. Optional detailModelIds for overview scope checks. layoutMode=peerRows|parallelTracks|threeBand softens cross-row / L0 band findings.

- Parametrar: repositoryId*, modelId*, detailModelIds, layoutMode, unchangedTitles
- Grundverktyg för: review
- IMS-körningar: 41 anrop

### `search_documents`

Search MT documents by title/type substring (e.g. 'Checklista onboarding'). Returns resolved metadata + links.

- Parametrar: repositoryId*, query*, sourceId, languageId, maxResults
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `search_symbols`

Search symbols in THIS repository only (reuse-first; UUIDs are not valid across repos). Returns { total, symbols, items } — items is an alias for symbols. Param: query (title alias accepted). VÄGVAL: objectType=or|vägval|decision. NEVER join.

- Parametrar: repositoryId*, query, title, objectType, modelId, startAt, maxResults
- Grundverktyg för: model
- IMS-körningar: 30 anrop


## Analys (11)

### `execute_list`

Execute a list definition (analysis). Provide listId for a saved list, or body for an ad-hoc list.

- Parametrar: repositoryId*, listId, body
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `execute_matrix`

Execute a matrix (analysis), e.g. for responsibility/coupling views. Allowed in read-only mode. The backend requires a language; languageId (or body.language) defaults to the repository's default language. Cells hold the indexes of the matrix relations that hit.

- Parametrar: repositoryId*, matrixId*, languageId, body
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `execute_query`

Execute a repository query (analysis). Allowed in read-only mode.

- Parametrar: repositoryId*, body*
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `execute_relation`

Execute a custom relation script (saved relationId or ad-hoc body). Allowed in read-only mode.

- Parametrar: repositoryId*, relationId, body
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `get_list`

Get a saved list definition by UUID

- Parametrar: repositoryId*, listId*
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `get_lists`

List saved lists in a repository

- Parametrar: repositoryId*, startAt, maxResults, sortBy, sortOrder, fields, projection
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `get_matrices`

List matrices in a repository (e.g. responsibility matrices)

- Parametrar: repositoryId*, startAt, maxResults, sortBy, sortOrder, fields, projection
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `get_matrix`

Get a matrix by UUID

- Parametrar: repositoryId*, matrixId*
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `get_relation`

Get a custom relation by UUID

- Parametrar: repositoryId*, relationId*, fields, projection
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `get_relation_script`

Get the script for a custom relation (plain text)

- Parametrar: repositoryId*, relationId*
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `list_relations`

List custom relations in a repository

- Parametrar: repositoryId*, startAt, maxResults, sortBy, sortOrder, fields, projection
- Grundverktyg för: –
- IMS-körningar: 0 anrop


## Kvalitet (6)

### `get_navigation_tree`

Build model navigation L0→… from detail broken-down-from links. Prefer this over get_breakdowns(overview) which is often empty. Reports missingUpwardLinks.

- Parametrar: repositoryId*, rootModelId
- Grundverktyg för: –
- IMS-körningar: 1 anrop

### `list_orphan_symbols`

List symbols not placed on any model canvas (orphans). Useful for ZZ_UTGÅR cleanup and reuse-first audits. Canvas-only — documents panel / breakdowns may still reference symbols.

- Parametrar: repositoryId*, languageId, titlePrefix, objectType, includeUsedOnCanvas, maxResults
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `list_untranslated_symbols`

List symbols missing or not marked translated for a languageId. Reasons: missing, not-marked (globe), same-as-compare (identical to compareLanguageId — needs real update_titles, not confirm_translations alone), same-as-compare-with-swedish-chars. Pass compareLanguageId (=primary) for Q6 fidelity.

- Parametrar: repositoryId*, languageId*, compareLanguageId, objectType, maxResults, unchangedTitles
- Grundverktyg för: review
- IMS-körningar: 1 anrop

### `verify_document_links`

Verify MT document links resolve to absolute https:// or file:/// URLs. content/URL is per language — omit languageId to check ALL repo languages (default; catches empty SV while EN looks fine). Flags bare relative / invalid file:// / missing-link per language and optionally missing local files. Use after mass link_document / Q3–Q5. Fix: link_document with titles map (or updateDocumentBody languages.*.content) for every language. API prefix is not a root binding — user matches roots in 2c8 UI after create.

- Parametrar: repositoryId*, languageId, documentIds, requireRootsIfDocuments, checkFileExists, maxResults
- Grundverktyg för: documents
- IMS-körningar: 2 anrop

### `verify_handoffs`

Verify process handoffs: each BO (symbolId or title) must appear on producer and consumer. Provide handoffs[] and/or contract[] (producer/consumer aliases) and/or autoDiscover.modelIds (pairwise primary outputs ∩ inputs). Default checks FLOW I/O via get_detail_process_scope. Mid-spine shared BOs (not process terminals): set checkIo=false — UUID presence still verified.

- Parametrar: repositoryId*, handoffs, contract, autoDiscover
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `verify_process_coverage`

Map expected process register rows (code / title / titleContains) to models. Title matching defaults to ALL language titles (not only default) — after EN translation SV register rows still match. Optional languageId pins one language; matchAnyLanguage:false + languageId for strict. Optional rootModelId checks reachability via get_navigation_tree. Agent supplies expected[] from the register — tool does not parse documents.

- Parametrar: repositoryId*, expected*, rootModelId, languageId, matchAnyLanguage
- Grundverktyg för: –
- IMS-körningar: 1 anrop


## Metodik (5)

### `get_api_versions`

Get backend/API version information

- Parametrar: –
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `get_methodology`

Load 2c8 methodology for a topic. For branching ALWAYS prefer resolve_branching_object_type first (gateway→or). Topics: vägval, or, and, process, naming, …

- Parametrar: topic*, compact
- Grundverktyg för: design, model
- IMS-körningar: 4 anrop

### `list_allowed_types`

Compact list of allowed model/object types for a repository. Prefer get_methodology + validate_against_methodology for normal text-to-model — only call this when confirming an unfamiliar type id. Set includeRawConfig=true only if you need the full configuration dump.

- Parametrar: repositoryId*, includeRawConfig
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `resolve_branching_object_type`

REQUIRED before creating a branch/choice symbol. Translates agent jargon (gateway, vägval, decision, xor, parallel, …) into the real 2c8 methodology object type. 2c8 has NO gateway type — exclusive choice = Regel (Eller) objectType "or"; parallel = Regel (Och) objectType "and". Join is forbidden. Pass ask (or query) e.g. {"ask":"gateway"} or {"query":"gateway"}.

- Parametrar: ask, query, topic
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `validate_against_methodology`

Validate a proposed symbol (objectType + title) against naming rules and repository configuration before write. For businessObject, pass previousActivityTitle to detect status-echo names.

- Parametrar: repositoryId, objectType*, title*, previousActivityTitle
- Grundverktyg för: –
- IMS-körningar: 0 anrop


## Förslag (propose/apply) (5)

### `apply_model_proposal`

Apply a proposal: FLOW (BO↔activity↔or/vägval), branches with Ja/Nej, RACI/CONTROLS/IS_USED_BY. Pass proposalId from propose_model_from_text/document — do not type the proposal out again; to change it, propose again with corrected text. Send proposal only for one you built by hand. Exclusive choice creates as objectType or (Regel Eller). NEVER gateway/join. reuseHints { title→symbolId } reuses CATALOG symbols (avoids ZZ_ orphans).

- Parametrar: repositoryId*, languageId*, proposalId, proposal, reuseHints, modelId, permissionGroup, owner, group
- Grundverktyg för: model
- IMS-körningar: 12 anrop

### `propose_model_from_document`

Document-to-model: extract a candidate process from document text/URL metadata (no writes).

- Parametrar: text*, title, sourceUrl
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `propose_model_from_text`

Text-to-model → FLOW + RACI/CONTROLS/IS_USED_BY + vägval branches. FIRST read get_methodology(document-to-model): it describes the text format (Process:/Input:/Aktivitet: … — ansvarig: … — används: …/Mall:/Styrdokument:/Output:/Vägval:) and the rules the checks apply. Prefixed lines in document order: Activity: then Output:/Business object: (flushed immediately — never reordered). Vägval:/Ja:/Nej: (Nej = real activity, not Output:). Free prose skipped in prefix mode. On alternation fail: repairHints + suggestedPrefixedText. Exclusive choice objectType is "or" — resolve_branching_object_type first. NEVER gateway or join.

- Parametrar: text*, modelType, language
- Grundverktyg för: model
- IMS-körningar: 26 anrop

### `propose_process_map_from_models`

Propose overview chain FROM detail scopes only (get_detail_process_scope per model). BO titles/symbolIds come from detail inputs/outputs — never invent. Review readyForCreate, then create_process_map({ detailModelIds: same list }).

- Parametrar: repositoryId*, modelIds*, title
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `validate_process_map_bridges`

Validate overview SCOPE: each process's left/right BO must match that detail's inputs/outputs; a handoff between two detailed processes is verified only when its symbolId matches both detail scopes. Matching titles or missing UUIDs do not establish the same symbol. Call before create if building chain manually; prefer create_process_map(detailModelIds) instead.

- Parametrar: repositoryId*, chain*
- Grundverktyg för: –
- IMS-körningar: 0 anrop


## Skrivområde (write scope) (3)

### `get_write_scope`

Return the current write-scope lock (target repositoryId), deny lists and unlock policy, the effective write configuration (config: writeMode, allowWrites, allowDeletes, …) and this process's identity (instance: instanceId, startedAt, modelm8Version). Call before writes when unsure. Read tools are never scoped.

- Parametrar: –
- Grundverktyg för: model
- IMS-körningar: 0 anrop

### `lock_write_repository`

Lock mutating MCP tools to one repositoryId for this modelM8 process. Required before writes when requireLockBeforeWrite is enabled (default). create_repository auto-locks when unlocked. To switch repos, unlock first (operator policy).

- Parametrar: repositoryId*, repositoryName
- Grundverktyg för: model
- IMS-körningar: 0 anrop

### `unlock_write_repository`

Clear the write-scope lock so a different repository can be locked. Subject to server unlock policy (confirm phrase, restart-only, or open). Operators supply confirm when required; agents must not guess or retry unlock.

- Parametrar: confirm
- Grundverktyg för: –
- IMS-körningar: 0 anrop


## Skriva (modeller, symboler, titlar, kopplingar) (35)

### `add_process_step`

Add a process step: search/reuse or create symbol, place vertex, optionally connect with an edge. Enforces reuse-first and naming checks. Do NOT create duplicates when search_symbols finds a match — pass symbolId or allow auto-reuse.

- Parametrar: repositoryId*, modelId*, title*, languageId*, objectType, symbolId, connectFromVertexId, edgeType, x, y, owner, group, forceCreate
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `confirm_translations`

Mark existing titles as translated (translated:true) without changing text — symbols, models, and canvas edge labels (Ja/Nej etc.). Clears GUI globes ONLY. Does NOT translate: if secondary text is still English, use update_titles with real target-language strings first. Pass languageId (e.g. Swedish).

- Parametrar: repositoryId*, languageId*, includeModels, maxSymbols
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `create_breakdown`

Create a breakdown (nedbrytning) on the DETAIL model. Preferred body: { symbol: "<overviewSymbolUuid>" }. Do not use ofSymbol/ofModel/ofVertex or nested {uuid,version}. Prefer link_breakdown for the common case.

- Parametrar: repositoryId*, modelId*, body*
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `create_canvas_edge`

Create a canvas edge (orthogonal points). edgeType: FLOW, RACI_RESPONSIBLE, CONTROLS, IS_USED_BY, IS_FOLLOWED_BY. FLOW on process/activity: left-in / right-out. For RACI: never fan one role vertex to multiple activities — place a role under each activity (prefer set_activity_performer). Optional label for VÄGVAL answers (Ja/Nej).

- Parametrar: repositoryId*, modelId*, fromVertexId*, toVertexId*, languageId*, edgeType*, label
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `create_description_type`

Create a description type (syfte/scope/ägare). Minimum that works: titles + dataType se.conciliate.rich.text + inputType rich-text-editor + connectedTo[{type:PROCESS|ACTIVITY|…,position,hidden:""}]. Shorthand title+languageId fills those defaults. Do NOT send entries (400). Missing connectedTo → 400 Entries cannot be null.

- Parametrar: repositoryId*, languageId, title, connectedTo, body
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `create_document_root`

Create a document root (shared base folder/URL). Required: key + value. Filesystem paths → file:///…/ (URL-encoded). The 2c8 API does NOT bind MT documents to roots via prefix — after creating documents with full absolute URLs, the user matches paths to this root in the 2c8 UI. Create roots before mass link_document so values match the URL prefix of linked files.

- Parametrar: repositoryId*, languageId, title, key, value, body
- Grundverktyg för: documents
- IMS-körningar: 0 anrop

### `create_document_type`

Create a document type (category) in the repository. Body: { titles: { [languageId]: { title } } }. Use uuid in link_document createDocumentBody.documentTypes.

- Parametrar: repositoryId*, languageId, title, body
- Grundverktyg för: documents
- IMS-körningar: 0 anrop

### `create_layer`

Create a layer on a model. Required: layerType (MtbLayerDto). Optional uuid + extra body fields.

- Parametrar: repositoryId*, modelId*, layerType*, uuid, body
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `create_model_version`

Create a new model version (POST …/versions). Body: MtbModelVersionChangeDto (message, workflowState).

- Parametrar: repositoryId*, modelId*, message, workflowState, body
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `create_process_map`

Create a process map / overview. PREFERRED: detailModelIds (or layout.coreDetailModelIds for threeBand) — server derives BO↔process chain from detail scopes. Peers without shared BO → layout.mode=peerRows (not parallelTracks/linear). threeBand L0 (placing a process in ledning, kärna or stöd: get_methodology main-process-map): coreDetailModelIds = linear shared-BO spine; coreProcessIds = peer L1/areas as core-band chevrons without FLOW (no shared BO); managementProcessIds/supportProcessIds = ledning/stöd bands without FLOW. Append bands: modelId + support/management/coreProcessIds, omit detailModelIds/chain. Do NOT invent overview BOs.

- Parametrar: repositoryId*, languageId*, title*, detailModelIds, chain, lockBosToDetailScope, sideLoops, parallelTracks, layout, permissionGroup, owner, group, modelId
- Grundverktyg för: –
- IMS-körningar: 1 anrop

### `create_process_model`

Create a process/swimlane model in the locked target repository.

- Parametrar: repositoryId*, title*, languageId*, modelType, permissionGroup, owner, group, body
- Grundverktyg för: model
- IMS-körningar: 13 anrop

### `create_repository`

Create a new 2c8 repository with its languages and the description type Beskrivning/Description for every model and symbol, in one call. Use for sandboxes such as 'Utveckling MCP'. When write scope is unlocked and auto-lock is enabled, locks mutating tools to the new repositoryId.

- Parametrar: name*, languages*, template, owner, directory, colorScheme, body
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `delete_breakdown`

Remove a broken-down-from link from a DETAIL model (not the model itself). Requires writes, not ALLOW_DELETES. Get breakdownId via get_breakdowns / get_navigation_tree.

- Parametrar: repositoryId*, modelId*, breakdownId*
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `delete_canvas_edge`

Delete canvas edge(s) by edgeId (corrective edit). Use to remove illegal activity→activity / BO→BO FLOW or wrong relations. edgeId from describe_process outgoing[].edgeId. Does NOT require TWO_C8_ALLOW_DELETES.

- Parametrar: repositoryId*, modelId*, edgeIds*
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `delete_canvas_vertex`

Remove vertex/vertices from the model canvas (symbol stays in repo). Delete attached edges first if needed. Corrective edit — not the same as delete_model.

- Parametrar: repositoryId*, modelId*, vertexIds*
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `delete_layer`

Delete a layer from a model by layerTypeId.

- Parametrar: repositoryId*, modelId*, layerTypeId*
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `link_breakdown`

Link a detail process model as breakdown of an overview process symbol. POSTs { symbol: overviewSymbolId } on the detail model. Prefer this over raw create_breakdown.

- Parametrar: repositoryId*, detailModelId*, overviewSymbolId*
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `link_document`

Create/update an MT document and/or attach to a symbol. PRIMARY: documentRootKey + relativePath + title + languageId (+ optional titles map for other languages) — stores a FULL absolute file:/// or https URL. Same absolute URL reuses the existing mt.documents id (no duplicate UUIDs for one file). content/URL is per language like titles: set every active language or secondary GUI languages get empty non-clickable links. Prefer titles:{ [langId]: title } so the same absolute URL is written to all languages in one call. API prefix is NOT a document-root binding; after mass create the user matches paths to roots in the 2c8 UI. createDocumentBody must use absolute languages.*.content. Symbol PATCH: [{ id, source: 'mt.documents' }]. showInPanel defaults to false. Parallel link_document to the same symbolId are queued in MCP (per-symbol mutex) so document-panel merges do not race.

- Parametrar: repositoryId*, symbolId, documentIds, documentRootKey, relativePath, title, languageId, titles, documentTypeIds, type, createDocumentBody, updateDocumentId, updateDocumentBody
- Grundverktyg för: documents
- IMS-körningar: 22 anrop

### `link_documents_to_exclusive_model_symbol`

Attach existing MT documents to a symbol only after proving that it is used exclusively by the approved model. Fails closed if model usage cannot be fully checked.

- Parametrar: repositoryId*, modelId*, symbolId*, documentIds*
- Grundverktyg för: documents
- IMS-körningar: 2 anrop

### `move_canvas_vertices`

Move one or more canvas symbols (PATCH /canvas). Pass vertices[{ vertexId, x, y }]. Attached edges are re-routed in the **same** PATCH (required by 2c8 — moving then update_canvas_edges separately causes 'Control point end must lie within the to-vertex bounds').

- Parametrar: repositoryId*, modelId*, vertices*, reorthogonalizeEdges
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `place_in_swimlane`

Place a symbol at coordinates inside a swimlane (lane owner becomes performer).

- Parametrar: repositoryId*, modelId*, symbolId*, x*, y*
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `retarget_vertex_symbol`

Replace the symbol on a canvas vertex while keeping position and recreating edges. Sends label bounds (incl. default language) on create — avoids 400 Label bounds must be provided. Use when consolidating aliases (e.g. HRM → HR-system). API cannot PATCH vertex.symbol.

- Parametrar: repositoryId*, modelId*, vertexId*, newSymbolId*, languageId*
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `reuse_symbol`

Place an existing symbol UUID on a model canvas (reuse, not duplicate). Uses repository symbolsizes + label placement (inside for activity/process, below for small icons).

- Parametrar: repositoryId*, modelId*, symbolId*, languageId*, title, objectType, x, y
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `run_ims_document_smoke`

Verify a real local source, document reuse and all repository languages using a temporary model and force-created symbol. The tool removes only its own temporary model and symbol and retains the source document. A failed or interrupted result requires inspection before any retry.

- Parametrar: repositoryId*, documentRootKey*, relativePath*, sourceId*, probeId, expectedSourceSha256, expectedSourceFile, title*
- Grundverktyg för: documents
- IMS-körningar: 0 anrop

### `set_activity_controls`

Link a step-specific controlling document above one activity (CONTROLS). Prefer this over create_canvas_edge. Do NOT fan out process-wide policies — those belong on the process via link_document.

- Parametrar: repositoryId*, modelId*, activityVertexId*, controlsSymbolId, languageId*, controlsTitle, edgeType, x, y
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `set_activity_performer`

Link a role/position/organisation as performer of one activity (RACI_RESPONSIBLE). Places under the activity (reuses symbol UUID). Omit x/y to auto-place: first satellite centered, further ones nest to the right (same on spine and side branches). Never one canvas role to multiple activities.

- Parametrar: repositoryId*, modelId*, activityVertexId*, performerSymbolId, languageId*, performerTitle, edgeType, x, y
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `set_activity_used_by`

Link an application or step-specific mall/blankett to one activity (IS_USED_BY). Omit x/y: nests to the RIGHT of an existing role/satellite under that activity (never on top of the role) — same packing on main path and vägval side branches. Prefer over create_canvas_edge. Process-wide docs → link_document on the process symbol.

- Parametrar: repositoryId*, modelId*, activityVertexId*, usedBySymbolId, languageId*, usedByTitle, objectTypeHint, edgeType, x, y
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `set_step_io`

Connect two vertices with a FLOW edge to express input/output between steps.

- Parametrar: repositoryId*, modelId*, fromVertexId*, toVertexId*, languageId*, edgeType
- Grundverktyg för: model
- IMS-körningar: 0 anrop

### `unlink_document`

Remove MT document ID(s) from a symbol documents panel (PATCH remaining refs). Use to undo fan-out or wrong links. Does not delete the mt-document itself.

- Parametrar: repositoryId*, symbolId*, documentIds*
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `update_canvas_edges`

Update edge routing on the canvas (PATCH /canvas). Prefer edges[{ edgeId, reorthogonalize: true }] after move_canvas_vertices. Or pass explicit points[].

- Parametrar: repositoryId*, modelId*, edges*
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `update_model_description`

Create or update a model description

- Parametrar: repositoryId*, modelId*, descriptionTypeId*, body*
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `update_model_version`

Update current model version metadata (PATCH …/versions). Body: MtbModelVersionChangeDto.

- Parametrar: repositoryId*, modelId*, message, workflowState, body
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `update_swimlane_settings`

PATCH canvas.swimlaneSettings on a swimlane model. Pass settings object as returned/expected by GET canvas.

- Parametrar: repositoryId*, modelId*, swimlaneSettings*
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `update_symbol_description`

Create or update a symbol description. For activities: short purpose/why/caveats from sources only — do not restate RACI, documents, or BO in/out (get_methodology topic activity → descriptionGuidance). Skip if sources lack that text.

- Parametrar: repositoryId*, symbolId*, descriptionTypeId*, body*
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `update_titles`

Update model/symbol/edge-label titles (translations). Writes title + rawTitle and sets translated:true (clears GUI globe). Prefer items[] to batch in ONE call. Canvas Ja/Nej labels: items[{ modelId, edgeId, title }] (edgeId from describe_process outgoing[].edgeId).

- Parametrar: repositoryId*, languageId, title, currentTitle, modelId, symbolId, edgeId, titles, items
- Grundverktyg för: model
- IMS-körningar: 31 anrop


## Konfiguration (läs och skriv) (27)

### `check_relation_script`

Check whether a custom relation script compiles, without saving anything. Pass relationId to check a saved relation, or script + actionObject for a new one. Returns compilable and resultType.

- Parametrar: repositoryId*, relationId, script, actionObject
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `create_model_context`

Create a model context: a named set of model versions in this repository. Every model and version is checked first; the backend would otherwise drop unknown ones silently.

- Parametrar: repositoryId*, models*
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `create_relation`

Create a custom relation (saved analysis script). The script is checked first and refused if it does not compile.

- Parametrar: repositoryId*, titles*, actionObject*, script*, columns*, sourceObject
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `delete_description_type`

Permanently delete a description type and the descriptions stored with it. Irreversible.

- Parametrar: repositoryId*, descriptionTypeId*
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `delete_document_root`

Permanently delete a document root. Documents keep their absolute URLs. Irreversible.

- Parametrar: repositoryId*, documentRootId*
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `delete_document_type`

Permanently delete a document type. The backend also deletes it while documents use it; they then lose the type. Irreversible.

- Parametrar: repositoryId*, documentTypeId*
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `delete_matrix`

Permanently delete a matrix. Irreversible — confirm with get_matrix first.

- Parametrar: repositoryId*, matrixId*
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `delete_model_context`

Permanently delete a model context of this repository (refused for another repository's context). Irreversible.

- Parametrar: repositoryId*, modelContextId*
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `delete_relation`

Permanently delete a custom relation. Refused while a matrix refers to it unless force is true. Irreversible — confirm with get_relation first.

- Parametrar: repositoryId*, relationId*, force
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `delete_repository`

Permanently delete the LOCKED repository with everything in it. Requires TWO_C8_ALLOW_REPOSITORY_DELETE=true, a lock on this repository, and confirmName equal to its exact name (ask the user). Refuses templates and the Lite draft repository. Unlocks the write scope afterwards.

- Parametrar: repositoryId*, confirmName*
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `get_canvas_vertex`

Get one canvas vertex (position, size, symbol, label settings, layer).

- Parametrar: repositoryId*, modelId*, vertexId*, fields
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `get_configuration_template`

Get one repository configuration template with its config.

- Parametrar: configurationTemplateId*
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `get_description_type`

Get one description type by UUID (list_description_types lists them all).

- Parametrar: repositoryId*, descriptionTypeId*
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `get_document_root`

Get one document root by UUID (list_document_roots lists them all).

- Parametrar: repositoryId*, documentRootId*
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `get_document_type`

Get one document type by UUID (list_document_types lists them all).

- Parametrar: repositoryId*, documentTypeId*
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `get_model_context`

Get one model context. Fails when the context belongs to another repository.

- Parametrar: repositoryId*, modelContextId*
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `get_timestamp`

Get one repository timestamp.

- Parametrar: repositoryId*, timestampId*
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `list_canvas_vertices`

List the vertices on a model canvas (paged). Use fields (e.g. uuid,x,y,symbol) to keep the answer small. For flow, I/O and RACI prefer get_process_flow.

- Parametrar: repositoryId*, modelId*, fields, startAt, maxResults
- Grundverktyg för: review
- IMS-körningar: 0 anrop

### `list_configuration_templates`

List the server's repository configuration templates (not repository-scoped).

- Parametrar: startAt, maxResults
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `list_model_contexts`

List model contexts (sets of model versions) of a repository. Contexts of other repositories that the backend also returns are left out and counted in hiddenFromOtherRepositories.

- Parametrar: repositoryId*, startAt, maxResults
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `list_timestamps`

List repository timestamps (uuid, type, title, time), e.g. import or export points.

- Parametrar: repositoryId*, startAt, maxResults
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `update_description_type`

Change a description type's titles and/or connectedTo (the object types it applies to). Partial update; dataType and inputType stay as they are.

- Parametrar: repositoryId*, descriptionTypeId*, titles, connectedTo
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `update_document_root`

Change a document root's titles, key or value (partial update). The value is normalised like create_document_root. Existing document links are not rewritten; run verify_document_links afterwards.

- Parametrar: repositoryId*, documentRootId*, titles, key, value
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `update_document_type`

Change the titles of a document type (partial update).

- Parametrar: repositoryId*, documentTypeId*, titles*
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `update_model_context`

Replace the whole model list of a model context (PUT). Pass every model that should remain.

- Parametrar: repositoryId*, modelContextId*, models*
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `update_relation`

Change a custom relation's titles, actionObject, script or columns (partial update). A changed script or actionObject is checked first and refused if it does not compile.

- Parametrar: repositoryId*, relationId*, titles, actionObject, script, columns
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `update_repository`

Rename the repository (PATCH /repositories/{repositoryId}). Only the name can be changed.

- Parametrar: repositoryId*, name*
- Grundverktyg för: –
- IMS-körningar: 0 anrop


## Radera (3)

### `delete_model`

Permanently delete a model (DELETE /repositories/{repositoryId}/models/{modelId}). Requires TWO_C8_ALLOW_DELETES=true. Irreversible — confirm modelId first via find_models / get_repository.

- Parametrar: repositoryId*, modelId*
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `delete_mt_document`

Permanently delete MT document(s) (DELETE …/mt-documents/{documentId}). Same irreversible pattern as delete_symbol. Requires TWO_C8_ALLOW_DELETES=true. Prefer unlink_document first if still attached to a symbol. Confirm ids via search_documents / verify_document_links / get_object_documents.

- Parametrar: repositoryId*, documentId, documentIds
- Grundverktyg för: –
- IMS-körningar: 0 anrop

### `delete_symbol`

Permanently delete symbol(s) (DELETE …/symbols/{symbolId}). Requires TWO_C8_ALLOW_DELETES=true. Irreversible. Not delete_canvas_vertex (canvas-only). Confirm via search_symbols / list_orphan_symbols first.

- Parametrar: repositoryId*, symbolId, symbolIds
- Grundverktyg för: –
- IMS-körningar: 0 anrop
