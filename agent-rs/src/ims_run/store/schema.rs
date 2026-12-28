use super::*;

pub(super) const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS runs (
  run_id TEXT PRIMARY KEY,
  project_id TEXT NOT NULL,
  state TEXT NOT NULL,
  revision INTEGER NOT NULL,
  event_seq INTEGER NOT NULL,
  step TEXT,
  instruction_version TEXT NOT NULL,
  source_manifest_id TEXT NOT NULL,
  agent TEXT NOT NULL DEFAULT '{}',
  repository_id TEXT,
  pending_decision TEXT,
  mandate TEXT,
  last_checkpoint TEXT,
  stop_info TEXT,
  forked_from TEXT,
  worker_epoch INTEGER NOT NULL DEFAULT 0,
  create_key TEXT,
  create_hash TEXT,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS runs_create_key ON runs(project_id, create_key) WHERE create_key IS NOT NULL;
CREATE INDEX IF NOT EXISTS runs_summary ON runs(project_id,created_at,run_id);
CREATE INDEX IF NOT EXISTS runs_project ON runs(project_id, created_at);
CREATE TABLE IF NOT EXISTS events (
  run_id TEXT NOT NULL,
  seq INTEGER NOT NULL,
  at INTEGER NOT NULL,
  kind TEXT NOT NULL,
  level TEXT NOT NULL,
  message TEXT NOT NULL,
  data TEXT NOT NULL,
  PRIMARY KEY (run_id, seq)
);
CREATE INDEX IF NOT EXISTS events_inference ON events(run_id, seq)
  WHERE kind IN ('provider.waiting','provider.activity','provider.finished');
-- Explicitly requiring a fresh target is independent of the model and its chat history.
CREATE TABLE IF NOT EXISTS new_repository_targets (
    run_id TEXT PRIMARY KEY,
    name TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS provisions (
    run_id TEXT PRIMARY KEY,
    request TEXT NOT NULL,
    sent INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS phase_tools (
    run_id TEXT NOT NULL,
    phase TEXT NOT NULL,
    name TEXT NOT NULL,
    UNIQUE (run_id, phase, name)
);
CREATE TABLE IF NOT EXISTS run_languages (
    run_id TEXT PRIMARY KEY,
    languages TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS inventory_manifest (
    run_id TEXT NOT NULL, source_id TEXT NOT NULL, name TEXT NOT NULL,
    status TEXT NOT NULL, excluded_reason TEXT, PRIMARY KEY(run_id,source_id)
);
CREATE TABLE IF NOT EXISTS source_progress (
    run_id TEXT NOT NULL,
    source_id TEXT NOT NULL,
    upto INTEGER NOT NULL,
    complete INTEGER NOT NULL,
    failed INTEGER NOT NULL,
    UNIQUE (run_id, source_id)
);
CREATE TABLE IF NOT EXISTS flow_inventory (
    run_id TEXT NOT NULL,
    source_id TEXT NOT NULL,
    name TEXT NOT NULL,
    flows TEXT NOT NULL,
    no_flows TEXT NOT NULL,
    UNIQUE (run_id, source_id)
);
CREATE TABLE IF NOT EXISTS source_reads (
    run_id TEXT NOT NULL,
    source_id TEXT NOT NULL,
    name TEXT NOT NULL,
    UNIQUE (run_id, source_id)
);
CREATE TABLE IF NOT EXISTS information_needs (
    run_id TEXT NOT NULL,
    need_id TEXT NOT NULL,
    title TEXT NOT NULL,
    kind TEXT NOT NULL,
    status TEXT NOT NULL,
    criticality TEXT NOT NULL,
    scopes TEXT NOT NULL,
    reason TEXT NOT NULL,
    evidence TEXT NOT NULL,
    registry TEXT NOT NULL,
    searches INTEGER NOT NULL DEFAULT 0,
    UNIQUE (run_id, need_id)
);
CREATE TABLE IF NOT EXISTS work_items (
    run_id TEXT NOT NULL,
    item_id TEXT NOT NULL,
    position INTEGER NOT NULL,
    kind TEXT NOT NULL,
    name TEXT NOT NULL,
    parent TEXT,
    band TEXT,
    status TEXT NOT NULL,
    model_id TEXT,
    form TEXT,
    UNIQUE (run_id, item_id)
);
CREATE TABLE IF NOT EXISTS source_searches (
    run_id TEXT NOT NULL,
    query TEXT NOT NULL,
    registry TEXT NOT NULL,
    matches INTEGER NOT NULL,
    repeats INTEGER NOT NULL DEFAULT 0,
    UNIQUE (run_id, query, registry)
);
CREATE TABLE IF NOT EXISTS tool_results (
    run_id TEXT NOT NULL,
    result_id TEXT PRIMARY KEY,
    tool TEXT NOT NULL,
    content TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS transcripts (
    run_id TEXT PRIMARY KEY,
    prefix TEXT NOT NULL,
    messages TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS token_samples (
    provider TEXT NOT NULL,
    model TEXT NOT NULL,
    bytes INTEGER NOT NULL,
    tokens INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS prompt_fingerprints (
    run_id TEXT PRIMARY KEY,
    data TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS commands (
  run_id TEXT NOT NULL,
  idem_key TEXT NOT NULL,
  hash TEXT NOT NULL,
  result TEXT NOT NULL,
  at INTEGER NOT NULL,
  PRIMARY KEY (run_id, idem_key)
);
CREATE TABLE IF NOT EXISTS operations (
  op_id TEXT PRIMARY KEY,
  run_id TEXT NOT NULL,
  seq INTEGER NOT NULL,
  epoch INTEGER NOT NULL,
  tool TEXT NOT NULL,
  class TEXT NOT NULL,
  repository_id TEXT NOT NULL,
  target TEXT,
  args_digest TEXT NOT NULL,
  summary TEXT NOT NULL,
  state TEXT NOT NULL,
  evidence TEXT,
  intent_at INTEGER NOT NULL,
  finished_at INTEGER,
  touches TEXT
);
CREATE INDEX IF NOT EXISTS operations_run ON operations(run_id, seq);
CREATE TABLE IF NOT EXISTS decisions (
  decision_id TEXT PRIMARY KEY,
  run_id TEXT NOT NULL,
  request TEXT NOT NULL,
  evidence_revision INTEGER NOT NULL,
  status TEXT NOT NULL,
  note TEXT,
  requested_at INTEGER NOT NULL,
  resolved_at INTEGER
);
CREATE TABLE IF NOT EXISTS checkpoints (
  checkpoint_id TEXT PRIMARY KEY,
  run_id TEXT NOT NULL,
  label TEXT NOT NULL,
  event_seq INTEGER NOT NULL,
  last_op_seq INTEGER NOT NULL,
  manifest_id TEXT NOT NULL,
  instruction_version TEXT NOT NULL,
  snapshot TEXT NOT NULL,
  verified INTEGER NOT NULL,
  at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS artifacts (
  artifact_id TEXT PRIMARY KEY,
  run_id TEXT NOT NULL,
  name TEXT NOT NULL,
  kind TEXT NOT NULL,
  version INTEGER NOT NULL,
  content TEXT NOT NULL,
  source_refs TEXT NOT NULL,
  at INTEGER NOT NULL,
  UNIQUE (run_id, name, version)
);
-- Structured proposals are immutable artifacts. A result points to its exact
-- inputs. Superseding a result never removes its previous evidence or decision.
CREATE TABLE IF NOT EXISTS ims_detail_runs (
 run_id TEXT PRIMARY KEY, version INTEGER NOT NULL
);
-- Every answer behind a detail draft, under a hash of its exact question. An
-- interrupted draft reads the finished ones back and asks only for the rest.
CREATE TABLE IF NOT EXISTS ims_detail_answers (
 run_id TEXT NOT NULL, process TEXT NOT NULL, revision INTEGER NOT NULL,
 stage TEXT NOT NULL, question TEXT NOT NULL, attempt INTEGER NOT NULL,
 asked TEXT NOT NULL, answer TEXT NOT NULL, faults TEXT NOT NULL,
 done INTEGER NOT NULL, at INTEGER NOT NULL,
 PRIMARY KEY(run_id,process,revision,question,attempt)
);
CREATE TABLE IF NOT EXISTS ims_results (
 run_id TEXT NOT NULL, node TEXT NOT NULL, version INTEGER NOT NULL,
 fingerprint TEXT NOT NULL, payload TEXT NOT NULL, inputs TEXT NOT NULL,
 current INTEGER NOT NULL, PRIMARY KEY(run_id,node,version)
);
CREATE UNIQUE INDEX IF NOT EXISTS ims_current ON ims_results(run_id,node) WHERE current=1;
CREATE TABLE IF NOT EXISTS ims_links (
 run_id TEXT NOT NULL, parent TEXT NOT NULL, child TEXT NOT NULL,
 PRIMARY KEY(run_id,parent,child)
);
CREATE INDEX IF NOT EXISTS ims_child ON ims_links(run_id,child);
CREATE TABLE IF NOT EXISTS models (
  run_id TEXT NOT NULL,
  model_id TEXT NOT NULL,
  title TEXT NOT NULL,
  verified INTEGER NOT NULL,
  PRIMARY KEY (run_id, model_id)
);
CREATE TABLE IF NOT EXISTS plan_evidence (
  run_id TEXT NOT NULL,
  item_id TEXT NOT NULL,
  artifact_id TEXT NOT NULL,
  PRIMARY KEY (run_id, item_id)
);
CREATE TABLE IF NOT EXISTS pilot_scope (
  run_id TEXT PRIMARY KEY,
  title TEXT NOT NULL,
  create_op TEXT,
  model_id TEXT
);
CREATE TABLE IF NOT EXISTS model_reviews (
  run_id TEXT NOT NULL,
  model_id TEXT NOT NULL,
  write_seq INTEGER NOT NULL,
  error_count INTEGER NOT NULL,
  warning_count INTEGER NOT NULL,
  reviewed_at INTEGER NOT NULL,
  overview_kind TEXT,
  PRIMARY KEY (run_id, model_id)
);
CREATE TABLE IF NOT EXISTS translation_reviews (
  run_id TEXT NOT NULL,
  model_id TEXT NOT NULL,
  write_seq INTEGER NOT NULL,
  passed INTEGER NOT NULL,
  symbol_ids TEXT NOT NULL,
  unchanged TEXT NOT NULL,
  PRIMARY KEY (run_id, model_id)
);
CREATE TABLE IF NOT EXISTS document_reviews (
  run_id TEXT PRIMARY KEY,
  write_seq INTEGER NOT NULL,
  passed INTEGER NOT NULL,
  document_count INTEGER NOT NULL,
  language_count INTEGER NOT NULL,
  reviewed_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS coverage_reviews (
  run_id TEXT PRIMARY KEY,
  write_seq INTEGER NOT NULL,
  root_model_id TEXT NOT NULL,
  register_artifact_id TEXT NOT NULL,
  build_artifact_id TEXT NOT NULL,
  expected_count INTEGER NOT NULL,
  matched_models TEXT NOT NULL,
  passed INTEGER NOT NULL,
  reviewed_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS navigation_reviews (
  run_id TEXT PRIMARY KEY,
  write_seq INTEGER NOT NULL,
  root_model_id TEXT NOT NULL,
  reachable_models TEXT NOT NULL,
  reviewed_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS delivery_approvals (
  run_id TEXT PRIMARY KEY,
  decision_id TEXT NOT NULL,
  write_seq INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS run_messages (
  run_id TEXT NOT NULL,
  seq INTEGER NOT NULL,
  idem_key TEXT NOT NULL,
  text TEXT NOT NULL,
  at INTEGER NOT NULL,
  delivered INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY (run_id, seq),
  UNIQUE (run_id, idem_key)
);
CREATE TABLE IF NOT EXISTS redo_deletes (
  run_id TEXT NOT NULL,
  model_id TEXT NOT NULL,
  title TEXT NOT NULL,
  PRIMARY KEY (run_id, model_id)
);
CREATE TABLE IF NOT EXISTS reservations (
  repository_id TEXT PRIMARY KEY,
  run_id TEXT NOT NULL,
  at INTEGER NOT NULL
);
";

/// Adds what an older run store lacks.
pub(super) fn migrate(conn: &Connection) -> Result<(), StoreError> {
    let has_touches: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('operations') WHERE name='touches')",
        [],
        |r| r.get(0),
    )?;
    if !has_touches {
        conn.execute_batch("ALTER TABLE operations ADD COLUMN touches TEXT")?;
    }
    for (table, column) in [("work_items", "form"), ("model_reviews", "overview_kind")] {
        let present: bool = conn.query_row(
            &format!(
                "SELECT EXISTS(SELECT 1 FROM pragma_table_info('{table}') WHERE name='{column}')"
            ),
            [],
            |r| r.get(0),
        )?;
        if !present {
            conn.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {column} TEXT"))?;
        }
    }
    Ok(())
}
