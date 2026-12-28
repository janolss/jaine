//! K07. The run's own catalog of what the drafts name. Every occurrence keeps its
//! wording and passages. The catalog id says which occurrences are one thing.
//! Repository symbols are a separate namespace and never decide local identity.
//!
//! `identity/<key>` is one occurrence: a process, or `<process>/<object>`.
//! `decision/identity/<a:b>` is a judgement about two occurrences.
//! `catalog/member/<key>` changes only when the occurrence changes entry.
//! `catalog/entry/<id>` is the joint record. `binding/<repository>/<id>` is K12's.
use super::{
    proposals::{Inputs, invalidate, latest, put},
    *,
};
use crate::ims_run::proposal::{field, list};
use std::collections::{BTreeMap, BTreeSet};

/// The most entries the model compares one new occurrence with in one question.
const CANDIDATES: usize = 6;

fn norm(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

pub(super) fn index(
    tx: &Transaction,
    run: &str,
    p: &Value,
    leaves: &Inputs,
) -> Result<(), StoreError> {
    let pid = field(p, "processId");
    let activities = list(p, "activities");
    let edges = list(p, "relations");
    let objects = list(p, "objects");
    for (node, is_process) in std::iter::once((p, true)).chain(objects.iter().map(|o| (o, false))) {
        let id = &node["id"];
        let key = if is_process {
            pid.to_owned()
        } else {
            format!("{pid}/{}", field(node, "id"))
        };
        let used: Vec<&Value> = activities
            .iter()
            .filter(|a| {
                is_process
                    || edges.iter().any(|e| {
                        (e["from"] == *id && e["to"] == a["id"])
                            || (e["to"] == *id && e["from"] == a["id"])
                    })
            })
            .collect();
        let owners: BTreeSet<&str> = edges
            .iter()
            .filter(|e| e["type"] == "RACI_RESPONSIBLE" && used.iter().any(|a| a["id"] == e["to"]))
            .filter_map(|e| objects.iter().find(|r| r["id"] == e["from"]))
            .map(|r| field(r, "title"))
            .collect();
        // Passage ids are renumbered by every draft, so they are not kept here.
        let evidence: Vec<_> = list(p, "sources")
            .iter()
            .filter(|s| is_process || list(node, "evidence").contains(&s["id"]))
            .map(|s| {
                json!({"sourceId":s["sourceId"],"textVersion":s["textVersion"],"section":s["section"],
                    "startChar":s["startChar"],"endChar":s["endChar"],"quote":s["quote"]})
            })
            .collect();
        let entry = json!({
            "key":key,"processId":pid,"processTitle":p["title"],
            "type":if is_process { "process" } else { field(node, "type") },
            "title":node["title"],"language":p["language"],"titles":node["titles"],
            "meaning":node["interpretation"],"scope":p["scope"],"statement":node["statement"],
            "documentRef":node["documentRef"],"claimedId":node["catalogId"],
            "activities":used.iter().map(|a| json!({"id":a["id"],"title":a["title"]})).collect::<Vec<_>>(),
            "owners":owners,"evidence":evidence
        });
        // A removed object takes its occurrence with it. A process stays for the run.
        let inputs = if is_process {
            Inputs::new()
        } else {
            let parent = format!("objects/{key}");
            let hash = leaves.get(&parent).ok_or(StoreError::Stale)?.clone();
            Inputs::from([(parent, hash)])
        };
        put(tx, run, &format!("identity/{key}"), &entry, &inputs)?;
    }
    regroup(tx, run)
}

fn shares_passage(a: &Value, b: &Value) -> bool {
    list(a, "evidence").iter().any(|x| {
        list(b, "evidence").iter().any(|y| {
            ["sourceId", "startChar", "quote"]
                .iter()
                .all(|k| x[*k] == y[*k])
        })
    })
}

/// Identity that the sources themselves establish. Everything else is a question.
fn rule(a: &Value, b: &Value) -> Option<&'static str> {
    let kind = field(a, "type");
    let conflicting = |k: &str| !a[k].is_null() && !b[k].is_null() && a[k] != b[k];
    if kind == "process"
        || ["meaning", "scope", "documentRef", "claimedId"]
            .iter()
            .any(|k| conflicting(k))
    {
        return None;
    }
    if kind == "requirement" {
        // Deadline, unit and condition are all part of the sentence.
        return (norm(field(a, "statement")) == norm(field(b, "statement"))
            && shares_passage(a, b))
        .then_some("Same requirement sentence in the same passage");
    }
    let title = norm(field(a, "title"));
    if title != norm(field(b, "title")) {
        return None;
    }
    if shares_passage(a, b) {
        return Some("Same name in the same cited passage");
    }
    let named = |v: &Value| {
        list(v, "evidence")
            .iter()
            .any(|s| norm(field(s, "quote")).contains(&title))
    };
    if matches!(kind, "application" | "role")
        && a["language"] == b["language"]
        && named(a)
        && named(b)
    {
        return Some("Both sources name it");
    }
    (kind == "core_document"
        && a["documentRef"].is_string()
        && a["documentRef"] == b["documentRef"])
        .then_some("Same document reference")
}

/// What a judgement rested on. A person's decision stands until a name or a
/// requirement changes. A model's answer is asked again when anything it read did.
fn basis(origin: &str, a: &Value, b: &Value) -> String {
    let part = |v: &Value| {
        let mut read = vec![
            v["type"].clone(),
            json!(norm(field(v, "title"))),
            json!(norm(field(v, "statement"))),
        ];
        if origin != "manual" {
            for k in [
                "language",
                "titles",
                "meaning",
                "scope",
                "documentRef",
                "claimedId",
            ] {
                read.push(v[k].clone());
            }
            if v["type"] == "process" {
                read.push(v["owners"].clone());
                read.push(json!(
                    list(v, "activities")
                        .iter()
                        .map(|a| &a["title"])
                        .collect::<Vec<_>>()
                ));
            }
            read.push(json!(
                list(v, "evidence")
                    .iter()
                    .map(|s| (&s["sourceId"], &s["startChar"], &s["quote"]))
                    .collect::<Vec<_>>()
            ));
        }
        read
    };
    let mut both = [json_text(&part(a)), json_text(&part(b))];
    both.sort();
    digest(&json_text(&both))
}

fn pair_node(a: &str, b: &str) -> String {
    format!("decision/identity/{}:{}", a.min(b), a.max(b))
}

/// Names that make two occurrences worth comparing.
fn buckets(v: &Value) -> Vec<(String, String)> {
    let kind = field(v, "type").to_owned();
    let mut out = vec![(kind.clone(), norm(field(v, "title")))];
    if kind == "requirement" && v["statement"].is_string() {
        out.push((kind, format!("statement {}", norm(field(v, "statement")))));
    } else if kind == "process" && list(v, "activities").len() > 1 {
        let mut work: Vec<_> = list(v, "activities")
            .iter()
            .map(|a| norm(field(a, "title")))
            .collect();
        work.sort();
        out.push((kind, format!("work {}", work.join("\n"))));
    }
    out
}

struct Item {
    key: String,
    hash: String,
    v: Value,
}

/// The catalog as it stands, computed from the occurrences and the judgements.
struct Catalog {
    /// In the order the run first saw them.
    items: Vec<Item>,
    judged: BTreeMap<(usize, usize), Value>,
    /// Pairs whose names call for a comparison.
    alike: BTreeSet<(usize, usize)>,
    /// The first member of each item's group.
    group: Vec<usize>,
    /// "Same" judgements that another judgement contradicts.
    contradicted: BTreeSet<(usize, usize)>,
}

fn nodes(
    tx: &Transaction,
    run: &str,
    prefix: &str,
    current: bool,
) -> Result<Vec<String>, StoreError> {
    let mut stmt = tx.prepare(
        "SELECT node FROM ims_results WHERE run_id=?1 AND node LIKE ?2
         GROUP BY node HAVING max(current)=?3 ORDER BY min(rowid)",
    )?;
    let rows = stmt.query_map(params![run, format!("{prefix}%"), current], |r| r.get(0))?;
    rows.map(|r| r.map_err(StoreError::from)).collect()
}

fn load(tx: &Transaction, run: &str) -> Result<Catalog, StoreError> {
    let mut items = vec![];
    for node in nodes(tx, run, "identity/", true)? {
        let found = latest(tx, run, &node)?.ok_or(StoreError::Stale)?;
        items.push(Item {
            key: field(&found.payload, "key").to_owned(),
            hash: found.fingerprint,
            v: found.payload,
        });
    }
    let index: BTreeMap<&str, usize> = items
        .iter()
        .enumerate()
        .map(|(i, item)| (item.key.as_str(), i))
        .collect();
    let mut named: BTreeMap<(String, String), Vec<usize>> = BTreeMap::new();
    for (i, item) in items.iter().enumerate() {
        for bucket in buckets(&item.v) {
            named.entry(bucket).or_default().push(i);
        }
    }
    let mut alike = BTreeSet::new();
    let mut judged = BTreeMap::new();
    for found in named.values() {
        for (n, &j) in found.iter().enumerate() {
            for &i in &found[..n] {
                alike.insert((i, j));
                if let Some(reason) = rule(&items[i].v, &items[j].v) {
                    judged.insert(
                        (i, j),
                        json!({"choice":"same","reason":reason,"origin":"rule"}),
                    );
                }
            }
        }
    }
    // Current judgements come first, so they win over a remapped older one.
    for node in nodes(tx, run, "decision/identity/", true)?
        .into_iter()
        .chain(nodes(tx, run, "decision/identity/", false)?)
    {
        let mut record = latest(tx, run, &node)?.ok_or(StoreError::Stale)?.payload;
        let manual = record["origin"] == "manual";
        // A new draft may number the same object anew. A person's decision follows it.
        let find = |key: &str| -> Result<Option<usize>, StoreError> {
            if let Some(&i) = index.get(key) {
                return Ok(Some(i));
            }
            let Some(old) = latest(tx, run, &format!("identity/{key}"))?.filter(|_| manual) else {
                return Ok(None);
            };
            Ok(items.iter().position(|item| {
                ["processId", "type"]
                    .iter()
                    .all(|k| item.v[*k] == old.payload[*k])
                    && ["title", "statement"]
                        .iter()
                        .all(|k| norm(field(&item.v, k)) == norm(field(&old.payload, k)))
            }))
        };
        let (Some(a), Some(b)) = (
            find(field(&record, "left"))?,
            find(field(&record, "right"))?,
        ) else {
            continue;
        };
        let (i, j) = (a.min(b), a.max(b));
        if let Some(split) = record["splitOff"].as_str()
            && let Some(found) = find(split)?
        {
            record["splitOff"] = json!(items[found].key);
        }
        if i == j
            || record["basis"] != basis(field(&record, "origin"), &items[i].v, &items[j].v)
            || judged
                .get(&(i, j))
                .is_some_and(|r| r["origin"] != "rule" || !manual)
        {
            continue;
        }
        judged.insert((i, j), record);
    }

    let mut group: Vec<usize> = (0..items.len()).collect();
    let mut contradicted = BTreeSet::new();
    let rank = |origin: &str| match origin {
        "manual" => 0,
        "rule" => 1,
        _ => 2,
    };
    let mut joins: Vec<_> = judged
        .iter()
        .filter(|(_, r)| r["choice"] == "same")
        .map(|(&(i, j), r)| (rank(field(r, "origin")), j, i))
        .collect();
    joins.sort_unstable();
    for (rank, j, i) in joins {
        let (a, b) = (group[i], group[j]);
        if a == b {
            continue;
        }
        // Two groups with a contrary judgement between any members stay apart.
        // Only another person's decision can hold back a person's "same".
        let contrary = judged.iter().any(|(&(x, y), r)| {
            r["choice"] != "same"
                && (rank != 0 || r["origin"] == "manual")
                && ((group[x] == a && group[y] == b) || (group[x] == b && group[y] == a))
        });
        if contrary {
            contradicted.insert((i, j));
            continue;
        }
        for root in group.iter_mut() {
            if *root == a.max(b) {
                *root = a.min(b);
            }
        }
    }
    Ok(Catalog {
        items,
        judged,
        alike,
        group,
        contradicted,
    })
}

impl Catalog {
    fn index(&self, key: &str) -> Result<usize, StoreError> {
        self.items
            .iter()
            .position(|item| item.key == key)
            .ok_or_else(|| StoreError::Invalid(format!("unknown catalog key {key}")))
    }

    fn groups(&self) -> BTreeMap<usize, Vec<usize>> {
        let mut out: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for (i, &root) in self.group.iter().enumerate() {
            out.entry(root).or_default().push(i);
        }
        out
    }

    /// Group pairs that look alike and that nobody has judged.
    fn open(&self) -> BTreeSet<(usize, usize)> {
        let ordered = |a: usize, b: usize| (a.min(b), a.max(b));
        let judged: BTreeSet<_> = self
            .judged
            .keys()
            .map(|&(i, j)| ordered(self.group[i], self.group[j]))
            .collect();
        self.alike
            .iter()
            .map(|&(i, j)| ordered(self.group[i], self.group[j]))
            .filter(|&(a, b)| a != b && !judged.contains(&(a, b)))
            .collect()
    }
}

fn distinct<'a>(values: impl Iterator<Item = &'a str>, limit: usize) -> Vec<&'a str> {
    let mut seen = BTreeSet::new();
    values
        .filter(|v| !v.is_empty() && seen.insert(*v))
        .take(limit)
        .collect()
}

/// What the model reads about one group: short, with its own passages.
fn describe(members: &[&Value]) -> Value {
    let first = members[0];
    let quotes = distinct(
        members
            .iter()
            .flat_map(|v| list(v, "evidence"))
            .map(|s| field(s, "quote")),
        3,
    );
    let mut out = json!({
        "title":first["title"],"statement":first["statement"],"interpretation":first["meaning"],
        "scope":first["scope"],
        "processes":distinct(members.iter().map(|v| field(v, "processTitle")), 6),
        "activities":distinct(members.iter().flat_map(|v| list(v, "activities")).map(|a| field(a, "title")), 8),
        "responsible":distinct(members.iter().flat_map(|v| list(v, "owners")).filter_map(Value::as_str), 6),
        "passages":quotes.iter().map(|q| q.chars().take(300).collect::<String>()).collect::<Vec<_>>()
    });
    if let Some(out) = out.as_object_mut() {
        out.retain(|_, v| !v.is_null() && v.as_array().is_none_or(|a| !a.is_empty()));
    }
    out
}

/// Members, joint records and stable ids for the groups as they now are.
fn regroup(tx: &Transaction, run: &str) -> Result<(), StoreError> {
    let catalog = load(tx, run)?;
    let mut previous = vec![];
    for item in &catalog.items {
        previous.push(
            latest(tx, run, &format!("catalog/member/{}", item.key))?
                .map(|m| field(&m.payload, "catalogId").to_owned()),
        );
    }
    // A regenerated draft may number its objects anew.
    let mut retired = vec![];
    for node in nodes(tx, run, "catalog/member/", false)? {
        retired.push(latest(tx, run, &node)?.ok_or(StoreError::Stale)?.payload);
    }
    let split: BTreeSet<&str> = catalog
        .judged
        .values()
        .filter_map(|r| r["splitOff"].as_str())
        .collect();
    let mut groups: Vec<_> = catalog.groups().into_values().collect();
    // The larger rest keeps the id when something is detached from it.
    groups.sort_by_key(|g| {
        (
            g.iter()
                .any(|&i| split.contains(catalog.items[i].key.as_str())),
            std::cmp::Reverse(g.len()),
            g[0],
        )
    });
    let mut claimed = BTreeSet::new();
    let mut entries = BTreeSet::new();
    for group in groups {
        let mut votes: BTreeMap<&str, usize> = BTreeMap::new();
        for id in group.iter().filter_map(|&i| previous[i].as_deref()) {
            *votes.entry(id).or_default() += 1;
        }
        let mut wanted: Vec<_> = votes.into_iter().collect();
        wanted.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
        let inherited = group.iter().flat_map(|&i| {
            let v = &catalog.items[i].v;
            retired.iter().filter(move |old| {
                ["processId", "type"].iter().all(|k| old[*k] == v[*k])
                    && norm(field(old, "title")) == norm(field(v, "title"))
                    && norm(field(old, "statement")) == norm(field(v, "statement"))
            })
        });
        let mut id = wanted
            .into_iter()
            .map(|(id, _)| id)
            .chain(inherited.map(|old| field(old, "catalogId")))
            .find(|id| !claimed.contains(*id))
            .map(str::to_owned);
        let mut salt = 0;
        while id.as_ref().is_none_or(|id| claimed.contains(id)) {
            id = Some(digest(&json_text(&(
                run,
                &catalog.items[group[0]].key,
                salt,
            ))));
            salt += 1;
        }
        let id = id.unwrap_or_default();
        claimed.insert(id.clone());

        let mut inputs = Inputs::new();
        for &i in &group {
            let item = &catalog.items[i];
            let node = format!("identity/{}", item.key);
            let own = Inputs::from([(node.clone(), item.hash.clone())]);
            let member = json!({"key":item.key,"catalogId":id,"processId":item.v["processId"],
                "type":item.v["type"],"title":item.v["title"],"statement":item.v["statement"]});
            put(
                tx,
                run,
                &format!("catalog/member/{}", item.key),
                &member,
                &own,
            )?;
            inputs.extend(own);
        }
        let members: Vec<&Value> = group.iter().map(|&i| &catalog.items[i].v).collect();
        let mut names: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        for v in &members {
            names
                .entry(field(v, "language"))
                .or_default()
                .insert(field(v, "title"));
            for (language, title) in v["titles"].as_object().into_iter().flatten() {
                if let Some(title) = title.as_str() {
                    names.entry(language).or_default().insert(title);
                }
            }
        }
        let activities: Vec<_> = members
            .iter()
            .flat_map(|v| {
                list(v, "activities")
                    .iter()
                    .map(|a| json!({"processId":v["processId"],"id":a["id"],"title":a["title"]}))
            })
            .collect();
        let entry = json!({
            "catalogId":id,"type":members[0]["type"],"title":members[0]["title"],
            "description":members.iter().map(|v| &v["meaning"]).find(|m| m.is_string()),
            "aliases":distinct(members.iter().map(|v| field(v, "title")), usize::MAX),
            "names":names,
            "statements":distinct(members.iter().map(|v| field(v, "statement")), usize::MAX),
            "members":members,"activities":activities
        });
        let node = format!("catalog/entry/{id}");
        put(tx, run, &node, &entry, &inputs)?;
        entries.insert(node);
    }
    for node in nodes(tx, run, "catalog/entry/", true)? {
        if !entries.contains(&node) {
            invalidate(tx, run, &node)?;
        }
    }
    Ok(())
}

fn record(
    tx: &Transaction,
    run: &str,
    a: &Item,
    b: &Item,
    mut record: Value,
) -> Result<(), StoreError> {
    record["left"] = json!(a.key);
    record["right"] = json!(b.key);
    record["basis"] = json!(basis(field(&record, "origin"), &a.v, &b.v));
    let inputs = Inputs::from([
        (format!("identity/{}", a.key), a.hash.clone()),
        (format!("identity/{}", b.key), b.hash.clone()),
    ]);
    put(tx, run, &pair_node(&a.key, &b.key), &record, &inputs)?;
    Ok(())
}

/// One occurrence and the earlier entries it may be the same as.
pub(crate) struct Question {
    pub(crate) key: String,
    pub(crate) kind: String,
    pub(crate) language: String,
    pub(crate) item: Value,
    pub(crate) candidates: Vec<(String, Value)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Answer {
    /// The position in `candidates`.
    Same(usize),
    NoneOfThem,
    Unsure,
}

fn required(reason: &str) -> Result<&str, StoreError> {
    let reason = reason.trim();
    if reason.is_empty() || reason.len() > 4096 {
        return Err(StoreError::Invalid("a reason is required".into()));
    }
    Ok(reason)
}

fn decided(left: &str, right: &str, choice: &str) -> NewEvent {
    ev(
        "catalog.decision",
        Level::Info,
        "Identitetsbedömning sparad",
        json!({"left":left,"right":right,"choice":choice}),
    )
}

impl Store {
    /// Entries shared by several occurrences, processes to build once and open cases.
    pub(crate) fn catalog(&self, run: &str) -> Result<Value, StoreError> {
        self.tx(|tx| {
            let catalog = load(tx, run)?;
            let mut shared = vec![];
            let mut processes = vec![];
            let groups = catalog.groups();
            for group in groups.values() {
                let first = &catalog.items[group[0]];
                let id = latest(tx, run, &format!("catalog/member/{}", first.key))?
                    .map(|m| m.payload["catalogId"].clone());
                let keys: Vec<_> = group.iter().map(|&i| &catalog.items[i].key).collect();
                let row = json!({"catalogId":id,"type":first.v["type"],"title":first.v["title"],"members":keys});
                if first.v["type"] == "process" {
                    processes.push(json!({"catalogId":row["catalogId"],"title":row["title"],
                        "build":first.key,"drafts":row["members"]}));
                }
                if group.len() > 1 {
                    shared.push(row);
                }
            }
            let pending: Vec<_> = catalog
                .judged
                .iter()
                .filter(|&(pair, r)| {
                    r["choice"] == "uncertain" || catalog.contradicted.contains(pair)
                })
                .map(|(&(i, j), r)| {
                    json!({"left":catalog.items[i].key,"right":catalog.items[j].key,
                        "title":catalog.items[i].v["title"],"type":catalog.items[i].v["type"],
                        "choice":r["choice"],"reason":r["reason"],"origin":r["origin"]})
                })
                .collect();
            Ok(json!({"entries":groups.len(),"shared":shared,"processes":processes,
                "pendingK10":pending,"unjudged":catalog.open().len()}))
        })
    }

    /// The catalog entry of every business object, and the pairs still open.
    pub(crate) fn handover_identities(
        &self,
        run: &str,
    ) -> Result<super::handovers::Identities, StoreError> {
        self.tx(|tx| {
            let catalog = load(tx, run)?;
            let mut out = super::handovers::Identities::default();
            for item in &catalog.items {
                if item.v["type"] != "businessObject" {
                    continue;
                }
                if let Some(m) = latest(tx, run, &format!("catalog/member/{}", item.key))? {
                    out.entry
                        .insert(item.key.clone(), field(&m.payload, "catalogId").into());
                }
            }
            let pending = catalog
                .judged
                .iter()
                .filter(|&(pair, r)| {
                    r["choice"] == "uncertain" || catalog.contradicted.contains(pair)
                })
                .map(|(&pair, _)| pair)
                .chain(catalog.open());
            for (i, j) in pending {
                let key = |i: usize| catalog.items[i].key.clone();
                out.open.insert((key(i), key(j)));
            }
            Ok(out)
        })
    }

    /// The model found that one process receives what another delivers: one thing under two
    /// names. A person's "different" stands.
    pub(crate) fn join_handed_over(
        &self,
        run: &str,
        epoch: i64,
        left: &str,
        right: &str,
        reason: &str,
    ) -> Result<(), StoreError> {
        let reason: String = reason.trim().chars().take(600).collect();
        self.owned(run, epoch, &[RunState::Running], |tx, _| {
            let catalog = load(tx, run)?;
            let (i, j) = (catalog.index(left)?, catalog.index(right)?);
            let apart = catalog.judged.iter().any(|(&(a, b), r)| {
                r["origin"] == "manual"
                    && r["choice"] == "different"
                    && [
                        (catalog.group[i], catalog.group[j]),
                        (catalog.group[j], catalog.group[i]),
                    ]
                    .contains(&(catalog.group[a], catalog.group[b]))
            });
            if catalog.group[i] == catalog.group[j] || apart {
                return Ok(((), vec![]));
            }
            record(
                tx,
                run,
                &catalog.items[i],
                &catalog.items[j],
                json!({"choice":"same","reason":reason,"origin":"model"}),
            )?;
            regroup(tx, run)?;
            Ok(((), vec![decided(left, right, "same")]))
        })
        .map(|r| r.0)
    }

    /// The next open question, leaving out occurrences that got no answer just now.
    pub(crate) fn catalog_question(
        &self,
        run: &str,
        skip: &BTreeSet<String>,
    ) -> Result<Option<Question>, StoreError> {
        self.tx(|tx| {
            let catalog = load(tx, run)?;
            let open = catalog.open();
            let groups = catalog.groups();
            let describe = |root: usize| {
                describe(
                    &groups[&root]
                        .iter()
                        .map(|&i| &catalog.items[i].v)
                        .collect::<Vec<_>>(),
                )
            };
            for &root in groups.keys() {
                let first = &catalog.items[root];
                let candidates: Vec<_> = open
                    .iter()
                    .filter(|&&(_, later)| later == root)
                    .take(CANDIDATES)
                    .map(|&(earlier, _)| (catalog.items[earlier].key.clone(), describe(earlier)))
                    .collect();
                if candidates.is_empty() || skip.contains(&first.key) {
                    continue;
                }
                return Ok(Some(Question {
                    key: first.key.clone(),
                    kind: field(&first.v, "type").into(),
                    language: field(&first.v, "language").into(),
                    item: describe(root),
                    candidates,
                }));
            }
            Ok(None)
        })
    }

    /// Store the model's answer for every entry it was asked to compare with.
    pub(crate) fn judge_identity(
        &self,
        run: &str,
        epoch: i64,
        question: &Question,
        answer: Answer,
        reason: &str,
    ) -> Result<(), StoreError> {
        let reason: String = reason.trim().chars().take(600).collect();
        self.owned(run, epoch, &[RunState::Running], |tx, _| {
            let catalog = load(tx, run)?;
            let item = &catalog.items[catalog.index(&question.key)?];
            let mut events = vec![];
            for (n, (key, _)) in question.candidates.iter().enumerate() {
                let other = &catalog.items[catalog.index(key)?];
                let mut reason = reason.clone();
                let choice = match answer {
                    Answer::Unsure => "uncertain",
                    // Differently worded requirements are a person's call.
                    Answer::Same(same)
                        if same == n
                            && question.kind == "requirement"
                            && norm(field(&item.v, "statement"))
                                != norm(field(&other.v, "statement")) =>
                    {
                        reason = format!("The requirement sentences differ. {reason}");
                        "uncertain"
                    }
                    Answer::Same(same) if same == n => "same",
                    _ => "different",
                };
                record(
                    tx,
                    run,
                    other,
                    item,
                    json!({"choice":choice,"reason":reason,"origin":"model"}),
                )?;
                if choice != "different" {
                    events.push(decided(&other.key, &item.key, choice));
                }
            }
            regroup(tx, run)?;
            Ok(((), events))
        })
        .map(|r| r.0)
    }

    /// A person's decision. Also how an earlier one is taken back.
    pub(crate) fn decide_identity(
        &self,
        run: &str,
        epoch: i64,
        left: &str,
        right: &str,
        choice: &str,
        reason: &str,
    ) -> Result<(), StoreError> {
        let reason = required(reason)?;
        let choice = match choice {
            "same" => "same",
            "different" => "different",
            "unsure" => "uncertain",
            _ => {
                return Err(StoreError::Invalid(
                    "choice: same, different or unsure".into(),
                ));
            }
        };
        self.owned(run, epoch, &[RunState::Running], |tx, _| {
            let catalog = load(tx, run)?;
            let a = &catalog.items[catalog.index(left)?];
            let b = &catalog.items[catalog.index(right)?];
            if a.key == b.key || a.v["type"] != b.v["type"] {
                return Err(StoreError::Invalid(
                    "only two different occurrences of the same type can be compared".into(),
                ));
            }
            record(
                tx,
                run,
                a,
                b,
                json!({"choice":choice,"reason":reason,"origin":"manual"}),
            )?;
            regroup(tx, run)?;
            Ok(((), vec![decided(left, right, choice)]))
        })
        .map(|r| r.0)
    }

    /// Detach one occurrence from a wrongly joined entry. The others stay together.
    pub(crate) fn split_identity(
        &self,
        run: &str,
        epoch: i64,
        key: &str,
        reason: &str,
    ) -> Result<(), StoreError> {
        let reason = required(reason)?;
        self.owned(run, epoch, &[RunState::Running], |tx, _| {
            let catalog = load(tx, run)?;
            let at = catalog.index(key)?;
            let item = &catalog.items[at];
            let rest: Vec<_> = catalog.groups()[&catalog.group[at]]
                .iter()
                .filter(|&&i| i != at)
                .map(|&i| &catalog.items[i])
                .collect();
            let Some((first, others)) = rest.split_first() else {
                return Err(StoreError::Invalid(
                    "the entry has only one occurrence".into(),
                ));
            };
            for other in &rest {
                record(
                    tx,
                    run,
                    other,
                    item,
                    json!({"choice":"different","reason":reason,"origin":"manual","splitOff":key}),
                )?;
            }
            for other in others {
                record(
                    tx,
                    run,
                    first,
                    other,
                    json!({"choice":"same","reason":reason,"origin":"manual"}),
                )?;
            }
            regroup(tx, run)?;
            Ok(((), vec![decided(key, &first.key, "split")]))
        })
        .map(|r| r.0)
    }

    /// Tie a catalog id to a symbol at publication (K12). The receipt comes
    /// from modelM8's `verify_ims_symbol`, never from the model's arguments.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn bind_catalog(
        &self,
        run: &str,
        epoch: i64,
        key: &str,
        member: &str,
        receipt: &Value,
    ) -> Result<String, StoreError> {
        self.owned(run, epoch, &[RunState::Running], |tx, row| {
            let repo = field(receipt, "repositoryId");
            if row.repository_id.as_deref() != Some(repo)
                || !row
                    .mandate
                    .as_ref()
                    .is_some_and(|m| m.repository_id == repo)
            {
                return Err(StoreError::Invalid(
                    "no write mandate for this repository".into(),
                ));
            }
            let node = format!("catalog/member/{key}");
            let current = latest(tx, run, &node)?
                .filter(|s| s.current && s.fingerprint == member)
                .ok_or(StoreError::Stale)?;
            let id = field(&current.payload, "catalogId");
            let symbol = field(receipt, "symbolId");
            if current.payload["type"] != receipt["objectType"] || Uuid::parse_str(symbol).is_err()
            {
                return Err(StoreError::Invalid("symbol identity mismatch".into()));
            }
            let binding = format!("binding/{repo}/{id}");
            if let Some(old) = latest(tx, run, &binding)?.filter(|s| s.current) {
                if old.payload != *receipt {
                    return Err(StoreError::Invalid("catalog id already bound".into()));
                }
                return Ok((old.fingerprint, vec![]));
            }
            for other in nodes(tx, run, &format!("binding/{repo}/"), true)? {
                let other = latest(tx, run, &other)?.ok_or(StoreError::Stale)?;
                if field(&other.payload, "symbolId").eq_ignore_ascii_case(symbol) {
                    return Err(StoreError::Invalid("symbol already bound".into()));
                }
            }
            let inputs = Inputs::from([(node, current.fingerprint)]);
            let hash = put(tx, run, &binding, receipt, &inputs)?;
            let event = ev(
                "catalog.bound",
                Level::Info,
                "Symbol verifierad",
                json!({"catalogId":id,"receipt":receipt}),
            );
            Ok((hash, vec![event]))
        })
        .map(|r| r.0)
    }
}

#[cfg(test)]
#[path = "catalog_tests.rs"]
mod tests;
