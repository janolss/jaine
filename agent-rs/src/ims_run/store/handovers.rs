//! K08. Handovers checked against the detail drafts.
//!
//! `card/<process>` is what a draft takes in and gives out, computed once per saved draft.
//! `handover/<link>` is one answer: about a pair of processes the register connects, or about
//! a link the drafts themselves suggest. `finding/handover/<id>` is what a built model lacked.
//!
//! The register only says where to look. It neither names the object nor settles the handover,
//! and nothing here changes it.
use super::{
    proposals::{Inputs, latest, put},
    *,
};
use crate::ims_run::proposal::{field, list};
use std::collections::{BTreeMap, BTreeSet};

/// The most deliveries from unconnected processes one receiver is asked about.
const SEARCHED: usize = 12;
/// Shorter process names turn up in any sentence.
const NAMED_AT_LEAST: usize = 8;

fn norm(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn names(node: &Value) -> Vec<String> {
    let mut out: Vec<String> = std::iter::once(field(node, "title").to_owned())
        .chain(
            node["titles"]
                .as_object()
                .into_iter()
                .flatten()
                .filter_map(|(_, t)| t.as_str().map(str::to_owned)),
        )
        .collect();
    out.retain(|n| !n.is_empty());
    out.dedup();
    out
}

fn named(object: &Value, wanted: &str) -> bool {
    list(object, "names")
        .iter()
        .filter_map(Value::as_str)
        .any(|n| norm(n) == norm(wanted))
}

/// What one process takes over and hands on. An input is an object no activity of the process
/// makes, the same rule modelM8 applies to a built model.
pub(crate) fn card(p: &Value) -> Value {
    let relations: Vec<&Value> = list(p, "relations")
        .iter()
        .filter(|r| r["type"] == "FLOW")
        .collect();
    let activity = |id: &Value| list(p, "activities").iter().find(|a| a["id"] == *id);
    let gateway = |id: &Value| list(p, "gateways").iter().any(|g| g["id"] == *id);
    // An activity right after a choice makes its result only on that path.
    let conditional = |id: &Value| {
        relations
            .iter()
            .any(|r| r["to"] == *id && gateway(&r["from"]))
    };
    let (mut takes, mut gives) = (vec![], vec![]);
    for object in list(p, "objects")
        .iter()
        .filter(|o| o["type"] == "businessObject")
    {
        let id = &object["id"];
        let makers: Vec<&Value> = relations
            .iter()
            .filter(|r| r["to"] == *id && activity(&r["from"]).is_some())
            .map(|r| &r["from"])
            .collect();
        let users: Vec<&Value> = relations
            .iter()
            .filter(|r| r["from"] == *id && (activity(&r["to"]).is_some() || gateway(&r["to"])))
            .map(|r| &r["to"])
            .collect();
        let quotes: Vec<String> = list(p, "sources")
            .iter()
            .filter(|s| list(object, "evidence").contains(&s["id"]))
            .take(2)
            .map(|s| field(s, "quote").chars().take(300).collect())
            .collect();
        let entry = |activities: &[&Value]| {
            json!({"id":id,"title":object["title"],"names":names(object),"quotes":quotes,
                "activities":activities.iter().filter_map(|a| activity(a)).map(|a| a["title"].clone()).collect::<Vec<_>>()})
        };
        if makers.is_empty() {
            if !users.is_empty() {
                takes.push(entry(&users));
            }
        } else {
            let mut made = entry(&makers);
            made["final"] = json!(users.is_empty());
            made["conditional"] = json!(makers.iter().all(|a| conditional(a)));
            gives.push(made);
        }
    }
    json!({"processId":p["processId"],"title":p["title"],"names":names(p),
        "language":p["language"],"revision":p["revision"],"takes":takes,"gives":gives})
}

pub(super) fn index(tx: &Transaction, run: &str, p: &Value) -> Result<(), StoreError> {
    let node = format!("card/{}", field(p, "processId"));
    put(tx, run, &node, &card(p), &Inputs::new())?;
    Ok(())
}

/// A handover decided early, as the register holds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Decided {
    pub from: String,
    pub to: String,
    pub object: String,
}

#[derive(Clone, Debug)]
pub(crate) struct Link {
    pub id: String,
    pub from: String,
    pub to: String,
    pub object: String,
    pub give: Option<Value>,
    pub take: Option<Value>,
    pub basis: BTreeSet<&'static str>,
    pub faults: Vec<&'static str>,
}

impl Link {
    /// Two processes the register connects, before anyone has said what passes between them.
    fn pair(&self) -> bool {
        self.basis.contains("register") && self.give.is_none() && self.take.is_none()
    }

    /// A receiver asked where its unexplained inputs come from.
    fn search(&self) -> bool {
        self.basis.contains("search") && self.from.is_empty()
    }
}

fn link_id(from: &str, give: &str, to: &str, take: &str, object: &str) -> String {
    digest(&json_text(&(from, give, to, take, norm(object))))[..16].to_owned()
}

/// What the catalog knows about the business objects: the entry of each `process/object`, and
/// the pairs whose identity is still open.
#[derive(Default)]
pub(crate) struct Identities {
    pub entry: BTreeMap<String, String>,
    pub open: BTreeSet<(String, String)>,
}

/// The links worth looking at, found from the cards alone. Only pairs that share an entry, a
/// name in the sources or an earlier decision are compared, never every process with every.
pub(crate) fn candidates(cards: &[Value], ids: &Identities, decided: &[Decided]) -> Vec<Link> {
    let by_id: BTreeMap<&str, &Value> = cards.iter().map(|c| (field(c, "processId"), c)).collect();
    let key = |card: &Value, o: &Value| format!("{}/{}", field(card, "processId"), field(o, "id"));
    let mut takers: BTreeMap<&str, Vec<(&Value, &Value)>> = BTreeMap::new();
    for card in cards {
        for take in list(card, "takes") {
            if let Some(entry) = ids.entry.get(&key(card, take)) {
                takers.entry(entry).or_default().push((card, take));
            }
        }
    }
    let mut out: BTreeMap<String, Link> = BTreeMap::new();
    // A pair in the register is asked about as a whole, whatever its objects are called.
    let mut registered: BTreeMap<(&str, &str), Vec<&str>> = BTreeMap::new();
    for d in decided {
        registered
            .entry((&d.from, &d.to))
            .or_default()
            .push(&d.object);
    }
    for (&(from, to), labels) in &registered {
        add(
            &mut out,
            (from, to, &labels.join(", ")),
            None,
            None,
            "register",
        );
    }
    for sender in cards {
        let from = field(sender, "processId");
        for give in list(sender, "gives") {
            let own = key(sender, give);
            let mut matched = BTreeSet::new();
            let found = ids.entry.get(&own).and_then(|e| takers.get(e.as_str()));
            for (receiver, take) in found.into_iter().flatten() {
                let to = field(receiver, "processId");
                if to == from || registered.contains_key(&(from, to)) {
                    continue;
                }
                matched.insert(to);
                join(&mut out, from, to, give, take, "catalog");
            }
            for receiver in cards {
                let to = field(receiver, "processId");
                if to == from || matched.contains(to) || registered.contains_key(&(from, to)) {
                    continue;
                }
                // The same name while nobody can yet say whether it is the same thing.
                let open = list(receiver, "takes").iter().find(|take| {
                    let other = key(receiver, take);
                    ids.open.contains(&(own.clone(), other.clone()))
                        || ids.open.contains(&(other, own.clone()))
                });
                if let Some(take) = open {
                    join(&mut out, from, to, give, take, "identity-open");
                    continue;
                }
                let called = list(receiver, "names")
                    .iter()
                    .filter_map(Value::as_str)
                    .map(norm)
                    .filter(|n| n.chars().count() >= NAMED_AT_LEAST)
                    .any(|n| {
                        list(give, "quotes")
                            .iter()
                            .filter_map(Value::as_str)
                            .any(|q| norm(q).contains(&n))
                    });
                if called && !out.values().any(|l| l.from == from && l.to == to) {
                    let title = field(give, "title");
                    add(
                        &mut out,
                        (from, to, title),
                        Some(give),
                        None,
                        "named-in-source",
                    );
                }
            }
        }
    }
    let mut out: Vec<Link> = out.into_values().collect();
    for link in &mut out {
        link.faults = faults(
            link,
            by_id.get(link.from.as_str()),
            by_id.get(link.to.as_str()),
            ids,
        );
    }
    out.sort_by(|a, b| (&a.from, &a.to, &a.object).cmp(&(&b.from, &b.to, &b.object)));
    out
}

fn find<'a>(card: Option<&'a Value>, side: &str, object: &str) -> Option<&'a Value> {
    list(card?, side).iter().find(|o| named(o, object))
}

/// Adds the basis to the link `(from, to, object)` between these two objects.
fn add(
    out: &mut BTreeMap<String, Link>,
    (from, to, object): (&str, &str, &str),
    give: Option<&Value>,
    take: Option<&Value>,
    basis: &'static str,
) {
    let part = |o: Option<&Value>| o.map_or("", |o| field(o, "id")).to_owned();
    let id = link_id(from, &part(give), to, &part(take), object);
    out.entry(id.clone())
        .or_insert_with(|| Link {
            id,
            from: from.into(),
            to: to.into(),
            object: object.into(),
            give: give.cloned(),
            take: take.cloned(),
            basis: BTreeSet::new(),
            faults: vec![],
        })
        .basis
        .insert(basis);
}

/// Adds the basis to the link these two objects already have, or makes the link.
fn join(
    out: &mut BTreeMap<String, Link>,
    from: &str,
    to: &str,
    give: &Value,
    take: &Value,
    basis: &'static str,
) {
    let same = out.values_mut().find(|l| {
        l.from == from
            && l.to == to
            && l.give.as_ref().is_some_and(|g| g["id"] == give["id"])
            && l.take.as_ref().is_some_and(|t| t["id"] == take["id"])
    });
    match same {
        Some(link) => {
            link.basis.insert(basis);
        }
        None => add(
            out,
            (from, to, field(give, "title")),
            Some(give),
            Some(take),
            basis,
        ),
    }
}

/// The one condition for a handover, for the drafts and the map alike: the sender makes the
/// object, the receiver takes it in from outside, and both mean the same thing.
fn faults(
    link: &Link,
    sender: Option<&&Value>,
    receiver: Option<&&Value>,
    ids: &Identities,
) -> Vec<&'static str> {
    let mut out = vec![];
    let (Some(a), Some(b)) = (sender, receiver) else {
        return vec!["not-drafted"];
    };
    // A draft that names no input and no output at all says nothing about handovers.
    if [a, b]
        .iter()
        .any(|c| list(c, "takes").is_empty() && list(c, "gives").is_empty())
    {
        return vec!["draft-has-no-flow"];
    }
    if link.pair() {
        if list(a, "gives").is_empty() {
            out.push("sender-delivers-nothing");
        }
        if list(b, "takes").is_empty() {
            out.push("receiver-takes-nothing");
        }
        return out;
    }
    if link.give.is_none() {
        out.push("sender-does-not-make-it");
    }
    if link.take.is_none() {
        let made =
            receiver.is_some_and(|c| list(c, "gives").iter().any(|o| named(o, &link.object)));
        out.push(if made {
            "receiver-makes-it-itself"
        } else {
            "receiver-has-no-such-input"
        });
    }
    if let (Some(give), Some(take)) = (&link.give, &link.take) {
        // One handover is one business object: the map and the read-back look for one name.
        let shared = list(give, "names")
            .iter()
            .filter_map(Value::as_str)
            .any(|n| named(take, n));
        if !shared {
            out.push("named-differently");
        }
        let own = format!("{}/{}", link.from, field(give, "id"));
        let other = format!("{}/{}", link.to, field(take, "id"));
        match (ids.entry.get(&own), ids.entry.get(&other)) {
            (Some(a), Some(b)) if a == b => {}
            _ => out.push(if link.basis.contains("identity-open") {
                "identity-open"
            } else {
                "two-different-objects"
            }),
        }
    }
    out
}

/// What the model is asked about one link.
#[derive(Debug)]
pub(crate) struct Question {
    pub id: String,
    pub language: String,
    pub input: Value,
    /// For a question that names matches: the deliveries (process, object) and inputs behind
    /// the numbers.
    pub pair: Option<Numbered>,
    basis: String,
}

pub(crate) type Numbered = (Vec<(String, String)>, Vec<String>);

type Search = (Vec<Value>, Vec<(String, Value)>);

struct Loaded {
    cards: Vec<Value>,
    links: Vec<Link>,
    /// Register pairs and searches: one question each, answered with matches.
    sources: Vec<Link>,
    /// Which of them named each match link, and what was said about it.
    found: BTreeMap<String, (usize, Value)>,
    /// The inputs each search asks about, and the deliveries it may name.
    searched: BTreeMap<String, Search>,
}

impl Loaded {
    fn card(&self, id: &str) -> Option<&Value> {
        self.cards.iter().find(|c| c["processId"] == id)
    }
}

fn side(card: &Value, object: &Value) -> Value {
    json!({"process":card["title"],"activities":object["activities"],"object":object["title"],
        "passages":object["quotes"],"onlyOnOnePath":object["conditional"]})
}

fn ask(id: &str, asker: &Value, input: Value, pair: Option<Numbered>) -> Question {
    Question {
        id: id.into(),
        language: field(asker, "language").into(),
        basis: digest(&json_text(&input)),
        input,
        pair,
    }
}

fn words(object: &Value, process: &str) -> BTreeSet<String> {
    let mut text = format!("{} {process}", field(object, "title"));
    for quote in list(object, "quotes").iter().filter_map(Value::as_str) {
        text.push(' ');
        text.push_str(quote);
    }
    // The first letters stand in for the word, so that inflections meet.
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() > 4)
        .map(|w| w.chars().take(6).collect())
        .collect()
}

fn numbered(rows: &[(&Value, &Value)]) -> Vec<Value> {
    rows.iter()
        .enumerate()
        .map(|(n, (card, o))| {
            json!({"n":n,"process":card["title"],"object":o["title"],"activities":o["activities"],
                "passages":o["quotes"],"onlyOnOnePath":o["conditional"],"endResult":o["final"]})
        })
        .collect()
}

fn question(loaded: &Loaded, link: &Link) -> Option<Question> {
    let receiver = loaded.card(&link.to)?;
    if link.pair() || link.search() {
        if !link.faults.is_empty() {
            return None;
        }
        let (takes, gives): (Vec<&Value>, Vec<(&Value, &Value)>) = if link.search() {
            let (takes, gives) = loaded.searched.get(&link.id)?;
            let gives = gives
                .iter()
                .filter_map(|(from, o)| Some((loaded.card(from)?, o)))
                .collect();
            (takes.iter().collect(), gives)
        } else {
            let sender = loaded.card(&link.from)?;
            let gives = list(sender, "gives").iter().map(|o| (sender, o)).collect();
            (list(receiver, "takes").iter().collect(), gives)
        };
        let receives: Vec<_> = takes.iter().map(|o| (receiver, *o)).collect();
        let input = json!({"delivers":numbered(&gives),
            "receiver":{"process":receiver["title"],"receives":numbered(&receives)}});
        let ids = (
            gives
                .iter()
                .map(|(card, o)| (field(card, "processId").into(), field(o, "id").into()))
                .collect(),
            takes.iter().map(|o| field(o, "id").to_owned()).collect(),
        );
        return Some(ask(&link.id, receiver, input, Some(ids)));
    }
    let sender = loaded.card(&link.from)?;
    let input = json!({"object":link.object,
        "sender":side(sender, link.give.as_ref()?),
        "receiver":side(receiver, link.take.as_ref()?)});
    Some(ask(&link.id, sender, input, None))
}

/// The links one answer about a register pair or a search names.
fn matched(loaded: &Loaded, source: &Link, record: &Value) -> Vec<(Link, Value)> {
    let object = |process: &str, side: &str, id: &Value| {
        list(loaded.card(process)?, side)
            .iter()
            .find(|o| o["id"] == *id)
            .cloned()
    };
    let basis = if source.search() {
        "search"
    } else {
        "register"
    };
    list(record, "matches")
        .iter()
        .filter_map(|m| {
            let from = m["from"].as_str()?;
            let give = object(from, "gives", &m["give"])?;
            let take = object(&source.to, "takes", &m["take"])?;
            let name = field(&give, "title").to_owned();
            let link = Link {
                id: link_id(
                    from,
                    field(&give, "id"),
                    &source.to,
                    field(&take, "id"),
                    &name,
                ),
                from: from.into(),
                to: source.to.clone(),
                object: name,
                give: Some(give),
                take: Some(take),
                basis: BTreeSet::from([basis]),
                faults: vec![],
            };
            Some((link, m.clone()))
        })
        .collect()
}

/// Lists what one source named. Returns whether it named anything.
fn add_matches(
    tx: &Transaction,
    run: &str,
    loaded: &mut Loaded,
    at: usize,
    ids: &Identities,
) -> Result<bool, StoreError> {
    let source = loaded.sources[at].clone();
    let record = latest(tx, run, &format!("handover/{}", source.id))?.map(|r| r.payload);
    let found = record
        .filter(|_| source.faults.is_empty())
        .map(|r| matched(loaded, &source, &r))
        .unwrap_or_default();
    let any = !found.is_empty();
    for (mut link, said) in found {
        if loaded.links.iter().any(|l| l.id == link.id) {
            continue;
        }
        link.faults = faults(
            &link,
            loaded.card(&link.from).as_ref(),
            loaded.card(&link.to).as_ref(),
            ids,
        );
        loaded.found.insert(link.id.clone(), (at, said));
        loaded.links.push(link);
    }
    Ok(any)
}

/// One search per receiver with inputs that neither the register nor the catalog explains:
/// the end results of unconnected processes that share the most words with them.
fn searches(loaded: &mut Loaded, decided: &[Decided]) {
    let explained: BTreeSet<(String, String)> = loaded
        .links
        .iter()
        .filter(|l| !l.basis.contains("search"))
        .filter_map(|l| Some((l.to.clone(), field(l.take.as_ref()?, "id").to_owned())))
        .collect();
    let mut found = vec![];
    for receiver in &loaded.cards {
        let to = field(receiver, "processId");
        let takes: Vec<Value> = list(receiver, "takes")
            .iter()
            .filter(|t| !explained.contains(&(to.to_owned(), field(t, "id").to_owned())))
            .cloned()
            .collect();
        if takes.is_empty() {
            continue;
        }
        let wanted: BTreeSet<String> = takes.iter().flat_map(|t| words(t, "")).collect();
        let mut gives: Vec<(usize, String, Value)> = vec![];
        for sender in &loaded.cards {
            let from = field(sender, "processId");
            if from == to || decided.iter().any(|d| d.from == from && d.to == to) {
                continue;
            }
            for give in list(sender, "gives").iter().filter(|g| g["final"] == true) {
                let shared = words(give, field(sender, "title"))
                    .intersection(&wanted)
                    .count();
                gives.push((shared, from.to_owned(), give.clone()));
            }
        }
        gives.sort_by(|a, b| (b.0, &a.1, field(&a.2, "id")).cmp(&(a.0, &b.1, field(&b.2, "id"))));
        gives.truncate(SEARCHED);
        if !gives.is_empty() {
            let gives = gives.into_iter().map(|(_, from, o)| (from, o)).collect();
            found.push((to.to_owned(), takes, gives));
        }
    }
    for (to, takes, gives) in found {
        let id = digest(&json_text(&("search", &to)))[..16].to_owned();
        loaded.searched.insert(id.clone(), (takes, gives));
        loaded.sources.push(Link {
            id,
            from: String::new(),
            to,
            object: String::new(),
            give: None,
            take: None,
            basis: BTreeSet::from(["search"]),
            faults: vec![],
        });
    }
}

fn load(
    tx: &Transaction,
    run: &str,
    ids: &Identities,
    decided: &[Decided],
) -> Result<Loaded, StoreError> {
    let mut stmt = tx.prepare(
        "SELECT node FROM ims_results WHERE run_id=?1 AND node LIKE 'card/%' AND current=1
         ORDER BY node",
    )?;
    let nodes = stmt
        .query_map(params![run], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    let mut cards = vec![];
    for node in nodes {
        cards.push(latest(tx, run, &node)?.ok_or(StoreError::Stale)?.payload);
    }
    let (sources, links): (Vec<Link>, Vec<Link>) = candidates(&cards, ids, decided)
        .into_iter()
        .partition(Link::pair);
    let mut loaded = Loaded {
        cards,
        links,
        sources,
        found: BTreeMap::new(),
        searched: BTreeMap::new(),
    };
    // A pair with named matches is listed as those matches, otherwise as a question.
    for at in 0..loaded.sources.len() {
        if !add_matches(tx, run, &mut loaded, at, ids)? {
            let pair = loaded.sources[at].clone();
            loaded.links.push(pair);
        }
    }
    // A search that names nothing is not listed: an input may come from outside.
    let first = loaded.sources.len();
    searches(&mut loaded, decided);
    for at in first..loaded.sources.len() {
        add_matches(tx, run, &mut loaded, at, ids)?;
    }
    loaded
        .links
        .sort_by(|a, b| (&a.from, &a.to, &a.object).cmp(&(&b.from, &b.to, &b.object)));
    Ok(loaded)
}

fn stored(tx: &Transaction, run: &str, id: &str) -> Result<Option<Value>, StoreError> {
    Ok(latest(tx, run, &format!("handover/{id}"))?.map(|r| r.payload))
}

fn current(loaded: &Loaded, link: &Link, record: Option<&Value>) -> bool {
    record.is_some_and(|r| question(loaded, link).is_some_and(|q| r["basis"] == q.basis.as_str()))
}

/// Status of one link, and the answer it rests on. A judged link whose two sides have changed
/// is judged again, and one that was a handover stays listed until that answer is there.
fn status(
    tx: &Transaction,
    run: &str,
    loaded: &Loaded,
    link: &Link,
) -> Result<(&'static str, Option<Value>), StoreError> {
    // A match has no record of its own unless the user decided it.
    let (record, fresh) = match (stored(tx, run, &link.id)?, loaded.found.get(&link.id)) {
        (Some(record), _) if !link.pair() => {
            let fresh = current(loaded, link, Some(&record));
            (Some(record), fresh)
        }
        (_, Some((at, said))) => {
            let source = &loaded.sources[*at];
            let answer = stored(tx, run, &source.id)?;
            (Some(said.clone()), current(loaded, source, answer.as_ref()))
        }
        (record, None) => {
            let fresh = current(loaded, link, record.as_ref());
            (record, fresh)
        }
    };
    let choice = record.as_ref().map(|r| field(r, "choice").to_owned());
    let manual = record.as_ref().is_some_and(|r| r["origin"] == "manual");
    let status = if manual && fresh && choice.as_deref() == Some("no") {
        "none"
    } else if matches!(
        link.faults.as_slice(),
        ["not-drafted"] | ["draft-has-no-flow"]
    ) {
        "waiting"
    } else if !link.faults.is_empty() {
        "open"
    } else {
        match (fresh, choice.as_deref()) {
            (true, Some("yes")) => "accepted",
            // The register connects them, so finding nothing is a question, not a no.
            (true, Some("no")) if !link.pair() => "none",
            (true, _) => "open",
            (false, Some("yes")) => "recheck",
            (false, _) => "unjudged",
        }
    };
    Ok((status, record.filter(|_| fresh)))
}

impl Store {
    /// Every link with its status, the handovers a map may show and what was found wrong.
    pub(crate) fn handovers(
        &self,
        run: &str,
        ids: &Identities,
        decided: &[Decided],
    ) -> Result<Value, StoreError> {
        self.tx(|tx| {
            let loaded = load(tx, run, ids, decided)?;
            let (mut links, mut map) = (vec![], vec![]);
            let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
            for link in &loaded.links {
                let (status, record) = status(tx, run, &loaded, link)?;
                *counts.entry(status).or_default() += 1;
                if status == "accepted" || status == "recheck" {
                    map.push(json!({"from":link.from,"to":link.to,"object":link.object}));
                }
                let version = |id: &str| {
                    loaded
                        .cards
                        .iter()
                        .find(|c| c["processId"] == id)
                        .map(|c| c["revision"].clone())
                };
                let identity = |side: &str, o: &Option<Value>| {
                    o.as_ref().map(|o| format!("{side}/{}", field(o, "id")))
                };
                links.push(json!({"link":link.id,"from":link.from,"to":link.to,
                    "object":link.object,"status":status,"basis":link.basis,
                    "faults":link.faults,
                    "reason":record.as_ref().map(|r| r["reason"].clone()),
                    "answer":record.as_ref().map(|r| r["choice"].clone()),
                    "fromVersion":version(&link.from),"toVersion":version(&link.to),
                    "fromObject":link.give.as_ref().map(|g| g["id"].clone()),
                    "toObject":link.take.as_ref().map(|t| t["id"].clone()),
                    "fromKey":identity(&link.from, &link.give),
                    "toKey":identity(&link.to, &link.take),
                    "passages":link.give.iter().chain(&link.take)
                        .flat_map(|o| list(o, "quotes").to_vec()).collect::<Vec<_>>()}));
            }
            let mut stmt = tx.prepare(
                "SELECT node FROM ims_results WHERE run_id=?1 AND node LIKE 'finding/handover/%'
                 AND current=1 ORDER BY node",
            )?;
            let nodes = stmt
                .query_map(params![run], |r| r.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            let mut findings = vec![];
            for node in nodes {
                findings.push(latest(tx, run, &node)?.ok_or(StoreError::Stale)?.payload);
            }
            Ok(
                json!({"processes":loaded.cards.len(),"links":links,"handovers":map,
                "counts":counts,"readBackFindings":findings}),
            )
        })
    }

    /// The next link to ask about, leaving out those that got no answer just now.
    pub(crate) fn handover_question(
        &self,
        run: &str,
        ids: &Identities,
        decided: &[Decided],
        skip: &BTreeSet<String>,
    ) -> Result<Option<Question>, StoreError> {
        self.tx(|tx| {
            let loaded = load(tx, run, ids, decided)?;
            for pair in &loaded.sources {
                let record = stored(tx, run, &pair.id)?;
                if skip.contains(&pair.id) || current(&loaded, pair, record.as_ref()) {
                    continue;
                }
                if let Some(asked) = question(&loaded, pair) {
                    return Ok(Some(asked));
                }
            }
            for link in &loaded.links {
                if skip.contains(&link.id) || link.pair() || loaded.found.contains_key(&link.id) {
                    continue;
                }
                if matches!(status(tx, run, &loaded, link)?.0, "unjudged" | "recheck") {
                    return Ok(question(&loaded, link));
                }
            }
            Ok(None)
        })
    }

    /// Records that matched inputs now carry the delivery's name, so that the questions
    /// already answered are not asked again because of it.
    pub(crate) fn settle_names(
        &self,
        run: &str,
        epoch: i64,
        ids: &Identities,
        decided: &[Decided],
        answered: &[String],
    ) -> Result<(), StoreError> {
        self.owned(run, epoch, &[RunState::Running], |tx, _| {
            let loaded = load(tx, run, ids, decided)?;
            for source in loaded.sources.iter().filter(|s| answered.contains(&s.id)) {
                let (Some(mut record), Some(asked)) =
                    (stored(tx, run, &source.id)?, question(&loaded, source))
                else {
                    continue;
                };
                record["basis"] = json!(asked.basis);
                let node = format!("handover/{}", source.id);
                put(tx, run, &node, &record, &Inputs::new())?;
            }
            Ok(((), vec![]))
        })
        .map(|r| r.0)
    }

    /// The questions whose stored answer still stands.
    pub(crate) fn answered_handovers(
        &self,
        run: &str,
        ids: &Identities,
        decided: &[Decided],
    ) -> Result<Vec<String>, StoreError> {
        self.tx(|tx| {
            let loaded = load(tx, run, ids, decided)?;
            let mut out = vec![];
            for source in &loaded.sources {
                let record = stored(tx, run, &source.id)?;
                if current(&loaded, source, record.as_ref()) {
                    out.push(source.id.clone());
                }
            }
            Ok(out)
        })
    }

    /// The answer about a register pair or a search: which delivery is which input, by number.
    pub(crate) fn judge_pair(
        &self,
        run: &str,
        epoch: i64,
        asked: &Question,
        matches: &[(usize, usize, String, String)],
        reason: &str,
    ) -> Result<(), StoreError> {
        let short = |text: &str| text.trim().chars().take(600).collect::<String>();
        let Some((gives, takes)) = &asked.pair else {
            return Err(StoreError::Invalid("not a register pair".into()));
        };
        let found: Vec<_> = matches
            .iter()
            .filter_map(|(give, take, choice, reason)| {
                let (from, give) = gives.get(*give)?;
                Some(
                    json!({"from":from,"give":give,"take":takes.get(*take)?,"choice":choice,
                    "origin":"model","reason":short(reason)}),
                )
            })
            .collect();
        let choice = if found.is_empty() { "no" } else { "matched" };
        let record = json!({"choice":choice,"origin":"model","basis":asked.basis,
            "reason":short(reason),"matches":found});
        self.owned(run, epoch, &[RunState::Running], |tx, _| {
            put(
                tx,
                run,
                &format!("handover/{}", asked.id),
                &record,
                &Inputs::new(),
            )?;
            let event = ev(
                "handover.decision",
                Level::Info,
                "Överlämning bedömd",
                json!({"link":asked.id,"matches":list(&record, "matches").len()}),
            );
            Ok(((), vec![event]))
        })
        .map(|r| r.0)
    }

    pub(crate) fn judge_handover(
        &self,
        run: &str,
        epoch: i64,
        asked: &Question,
        choice: &str,
        reason: &str,
    ) -> Result<(), StoreError> {
        let record = json!({"choice":choice,"origin":"model","basis":asked.basis,
            "reason":reason.trim().chars().take(600).collect::<String>()});
        self.owned(run, epoch, &[RunState::Running], |tx, _| {
            put(
                tx,
                run,
                &format!("handover/{}", asked.id),
                &record,
                &Inputs::new(),
            )?;
            let event = ev(
                "handover.decision",
                Level::Info,
                "Överlämning bedömd",
                json!({"link":asked.id,"choice":choice}),
            );
            Ok(((), vec![event]))
        })
        .map(|r| r.0)
    }

    /// The user's own answer about one link.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn decide_handover(
        &self,
        run: &str,
        epoch: i64,
        ids: &Identities,
        decided: &[Decided],
        id: &str,
        choice: &str,
        reason: &str,
    ) -> Result<(), StoreError> {
        let reason = reason.trim();
        if reason.is_empty() || reason.len() > 4096 {
            return Err(StoreError::Invalid("a reason is required".into()));
        }
        if !matches!(choice, "yes" | "no" | "unsure") {
            return Err(StoreError::Invalid("choice: yes, no or unsure".into()));
        }
        self.owned(run, epoch, &[RunState::Running], |tx, _| {
            let loaded = load(tx, run, ids, decided)?;
            let link = loaded
                .links
                .iter()
                .find(|l| l.id == id)
                .ok_or_else(|| StoreError::Invalid(format!("unknown link {id}")))?;
            let asked = question(&loaded, link).ok_or_else(|| {
                StoreError::Invalid(format!(
                    "the drafts do not carry this link: {}",
                    link.faults.join(", ")
                ))
            })?;
            let record =
                json!({"choice":choice,"origin":"manual","basis":asked.basis,"reason":reason});
            put(tx, run, &format!("handover/{id}"), &record, &Inputs::new())?;
            let event = ev(
                "handover.decision",
                Level::Info,
                "Överlämning beslutad",
                json!({"link":id,"choice":choice,"origin":"manual"}),
            );
            Ok(((), vec![event]))
        })
        .map(|r| r.0)
    }

    /// A built model lacked a decided handover. Kept with the process, object and model, also
    /// after the register has been changed to follow the model.
    pub(crate) fn note_handover_finding(
        &self,
        run: &str,
        epoch: i64,
        process: &str,
        takes: bool,
        object: &str,
        model: &str,
    ) -> Result<(), StoreError> {
        let finding = json!({"code":"missing-in-model","process":process,
            "side":if takes { "takes" } else { "gives" },"object":object,"modelId":model});
        let node = format!(
            "finding/handover/{}",
            &digest(&json_text(&(process, takes, norm(object))))[..16]
        );
        self.owned(run, epoch, &[RunState::Running], |tx, _| {
            put(tx, run, &node, &finding, &Inputs::new())?;
            let event = ev(
                "handover.finding",
                Level::Error,
                "Överlämning saknas i modellen",
                finding.clone(),
            );
            Ok(((), vec![event]))
        })
        .map(|r| r.0)
    }
}

#[cfg(test)]
#[path = "handovers_tests.rs"]
mod tests;
