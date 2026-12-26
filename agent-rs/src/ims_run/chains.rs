//! How the processes of an area hang together. The documents are written apart and seldom call a
//! handover by the same words, and a detail flow built from its own document cannot see its
//! neighbours. So before any is built, JAIne asks about each area and writes the answer into the
//! register: what each flow takes in and gives out, which of them run beside the chain, and so
//! whether the area is a flow map.
//!
//! One answer alone is unreliable, and leans on the order the flows are listed in. So the same
//! question is asked several times with the flows in another order each time, and only the
//! handovers that most answers hold are kept. A second question names what they hand over.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use serde_json::{Map, Value, json};

use super::inventory::{Flow, Inventoried};
use super::structured::{Questions, Request};
use crate::provider::{LlmProvider, Message};

/// How many times the chains of an area are asked for.
const ROUNDS: u64 = 5;
/// How many of those answers must hold a handover for it to be kept.
const AGREE: usize = 3;
/// The room an answer has: without a limit the model can go on for an hour.
const MAX_OUTPUT: u64 = 4_000;
/// The longest one question may take.
const TIMEOUT: Duration = Duration::from_secs(180);

const HEAD: &str = "Nedan står flödena i ett område, med vad vart och ett startar och slutar med. Uppgifterna är hämtade ur olika dokument, så samma sak kan heta olika.\n\n";
const ASK_CHAINS: &str = "Skriv kedjorna: de följder av flöden där arbetet går vidare från ett till nästa, i ordning. Bedöm vad saken är, inte orden. Ett gemensamt ämne räcker inte.\nDet som går vidare är oftast en artefakt eller informationsmängd, till exempel ett dokument, ett beslut eller ett ärende, men kan också vara det som själva arbetet gäller: en vara, en leverans, en patient eller en person.\n\"object\" är en kort, konkret benämning på det.\nFlöden som inte hör till någon följd (stöd vid sidan av, fristående arbete, särskilda fall) lämnar du utanför.\nSvara med enbart JSON: {\"chains\":[[\"id\",\"id\",\"id\"]]}\n\n";
const ASK_NAMES: &str = "Nedan står flödena i ett område och därefter överlämningar mellan dem. Ge varje överlämning namnet på det som lämnas över: den konkreta artefakten, informationsmängden eller saken, två till fem ord. Aldrig ett allmänt ord som underlag, information, resultat eller beroenden.\nSvara med enbart JSON med ett namn per överlämning.\n\n";

const ASK_CORE: &str = "Nedan står organisationens kärnprocesser, med vad var och en startar och slutar med. Uppgifterna är hämtade ur olika dokument, så samma sak kan heta olika.\n\nKärnprocesserna bildar normalt en kedja från kundens behov till det levererade: det en process slutar med är det nästa startar med. Bedöm vad saken är, inte orden.\nSkriv kedjorna: de följder där arbetet går vidare från en process till nästa, i ordning.\nSvara med enbart JSON: {\"chains\":[[\"id\",\"id\",\"id\"]]}\n\n";
const ASK_CORE_NAMES: &str = "Nedan står organisationens kärnprocesser och därefter punkterna i deras kedja: vad som startar den, vad varje process lämnar till nästa och vad som kommer ut i slutet. Ge varje punkt namnet på ett enda affärsobjekt: den sak som går vidare, ett till tre ord. Ingen uppräkning, inget semikolon eller snedstreck, ingen beskrivning av vad som har hänt. Står det flera saker, välj den som hela kedjan handlar om just där.\nSvara med enbart JSON med ett namn per punkt.\n\n";

fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

fn entries(register: &Value) -> &[Value] {
    register["processes"].as_array().map_or(&[], Vec::as_slice)
}

fn entry<'a>(register: &'a Value, id: &str) -> Option<&'a Value> {
    entries(register).iter().find(|p| text(p, "id") == Some(id))
}

/// The detail flows directly under this overview that were inventoried.
fn children<'a>(register: &'a Value, id: &str) -> Vec<&'a Value> {
    entries(register)
        .iter()
        .filter(|p| {
            text(p, "parent") == Some(id)
                && text(p, "kind") == Some("detail")
                && text(p, "flowId").is_some()
        })
        .collect()
}

/// The overviews still to be asked about. One that has its answer keeps it, so that what the
/// user corrects is not judged again.
pub(super) fn open_areas(register: &Value) -> Vec<String> {
    entries(register)
        .iter()
        .filter(|p| {
            text(p, "level") != Some("L0")
                && text(p, "kind") != Some("detail")
                && p.get("handovers").is_none()
        })
        .filter_map(|p| text(p, "id"))
        .filter(|id| children(register, id).len() > 1)
        .map(str::to_owned)
        .collect()
}

fn flow<'a>(inventory: &'a [Inventoried], id: &str) -> Option<(&'a str, &'a Flow)> {
    inventory.iter().find_map(|source| {
        source
            .flows
            .iter()
            .find(|flow| flow.id == id)
            .map(|flow| (source.name.as_str(), flow))
    })
}

/// The flows may be described in another language than the management system is written in.
/// The model follows this best when it comes last, after a list under the register's names.
const NAME_LANGUAGE: &str = "Flödenas beskrivningar kan vara på ett annat språk än processnamnen. Namnen du ger ska in i en processkarta där allt skrivs på processnamnens språk: översätt, kopiera inte.";

/// One flow of an area as the model reads it.
struct Card<'a> {
    id: &'a str,
    /// The name the register gives it, in the language of the management system.
    name: &'a str,
    flow: &'a Flow,
}

fn cards<'a>(register: &'a Value, inventory: &'a [Inventoried], area: &str) -> Vec<Card<'a>> {
    children(register, area)
        .into_iter()
        .filter_map(|child| {
            let flow = text(child, "flowId").and_then(|f| flow(inventory, f))?.1;
            Some(Card {
                id: text(child, "id")?,
                name: text(child, "name").unwrap_or(&flow.name),
                flow,
            })
        })
        .collect()
}

/// The cards listed in `order`, under the short names f1, f2, … which the model cannot mistype.
fn listing(cards: &[Card], order: &[usize], named: for<'a> fn(&Card<'a>) -> &'a str) -> String {
    order
        .iter()
        .enumerate()
        .map(|(at, &card)| {
            let flow = cards[card].flow;
            let name = named(&cards[card]);
            format!(
                "### f{}: {}\nStartar med: {}\nSlutar med: {}",
                at + 1,
                name,
                flow.start,
                flow.end
            )
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// A shuffle that comes out the same every time for the same round.
fn shuffled(length: usize, round: u64) -> Vec<usize> {
    let mut order: Vec<usize> = (0..length).collect();
    let mut state = round;
    let mut next = || {
        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    };
    for last in (1..length).rev() {
        order.swap(last, (next() % (last as u64 + 1)) as usize);
    }
    order
}

fn object_of(properties: Map<String, Value>) -> Value {
    let required: Vec<&String> = properties.keys().collect();
    json!({"type": "object", "required": required, "properties": properties})
}

fn chain_schema(length: usize) -> Value {
    let ids: Vec<String> = (1..=length).map(|n| format!("f{n}")).collect();
    object_of(Map::from_iter([(
        "chains".to_owned(),
        json!({"type": "array", "items": {"type": "array", "items": {"type": "string", "enum": ids}}}),
    )]))
}

async fn ask<P: LlmProvider>(
    provider: &Questions<'_, P>,
    question: String,
    schema: &Value,
    temperature: Option<f64>,
    attempt: u64,
) -> Option<Value> {
    let messages = [Message::new("user", question)];
    let reply = provider
        .ask(Request {
            messages: &messages,
            schema,
            max_output: MAX_OUTPUT,
            temperature,
            timeout: TIMEOUT,
            task: if temperature.is_some() {
                "handoverNames"
            } else {
                "handoverVote"
            },
            attempt,
            effort: Some("off"),
            scope: Value::Null,
        })
        .await
        .ok()?;
    let answer = reply.content.as_str();
    serde_json::from_str(answer.get(answer.find('{')?..=answer.rfind('}')?)?).ok()
}

/// The handovers one answer holds: the neighbours in its chains, as positions among the cards.
fn neighbours(answer: &Value, order: &[usize]) -> Option<BTreeSet<(usize, usize)>> {
    let card = |id: &Value| {
        let at: usize = id.as_str()?.strip_prefix('f')?.parse().ok()?;
        order.get(at.checked_sub(1)?).copied()
    };
    let mut found = BTreeSet::new();
    for chain in answer.get("chains")?.as_array()? {
        let chain = chain.as_array()?;
        for pair in chain.windows(2) {
            if let (Some(from), Some(to)) = (card(&pair[0]), card(&pair[1]))
                && from != to
            {
                found.insert((from, to));
            }
        }
    }
    Some(found)
}

/// The handovers enough answers agree on. Where both directions are, the one more answers hold
/// stays, and neither when they are even.
fn agreed(votes: &BTreeMap<(usize, usize), usize>) -> Vec<(usize, usize)> {
    votes
        .iter()
        .filter(|&(&(from, to), &count)| {
            let back = votes.get(&(to, from)).copied().unwrap_or(0);
            count >= AGREE && (back < AGREE || count > back)
        })
        .map(|(&pair, _)| pair)
        .collect()
}

/// How often the neighbours of `count` cards are the same in the answers to shuffled orders:
/// the pairs enough of them agree on, or nothing when the model did not answer often enough.
async fn agreed_pairs<P: LlmProvider>(
    provider: &Questions<'_, P>,
    cards: &[Card<'_>],
    ask_for: &str,
) -> Option<Vec<(usize, usize)>> {
    let schema = chain_schema(cards.len());
    let mut votes = BTreeMap::new();
    let mut answers = 0;
    for round in 1..=ROUNDS {
        let order = shuffled(cards.len(), round);
        let question = format!(
            "{ask_for}{}",
            listing(cards, &order, |card| card.flow.name.as_str())
        );
        let answer = ask(provider, question, &schema, None, round).await;
        if let Some(found) = answer.and_then(|answer| neighbours(&answer, &order)) {
            answers += 1;
            for pair in found {
                *votes.entry(pair).or_insert(0) += 1;
            }
        } else if round == 1 && answers == 0 {
            // A model that does not answer at all is not asked four times more.
            return None;
        }
    }
    (answers >= AGREE).then(|| agreed(&votes))
}

/// One name for each line, asked for in one question.
async fn names<P: LlmProvider>(
    provider: &Questions<'_, P>,
    ask_for: &str,
    cards: &[Card<'_>],
    keys: &[String],
    lines: &[String],
) -> Option<Value> {
    let listed: Vec<usize> = (0..cards.len()).collect();
    let question = format!(
        "{ask_for}{}\n\n{}\n\n{NAME_LANGUAGE}",
        listing(cards, &listed, |card| card.name),
        lines.join("\n")
    );
    let schema = object_of(
        keys.iter()
            .map(|key| (key.clone(), json!({"type": "string"})))
            .collect(),
    );
    for attempt in 1..=2 {
        let answer = ask(provider, question.clone(), &schema, Some(0.0), attempt).await;
        if answer.is_some() {
            return answer;
        }
    }
    None
}

/// The main process map and its core processes, when the core flow is still to be asked about.
/// A map that already is a flow, or has had its answer, is left as it is.
fn open_core(register: &Value) -> Option<(String, Vec<String>)> {
    let map = entries(register).iter().find(|p| {
        text(p, "level") == Some("L0")
            && text(p, "kind") != Some("flow")
            && p.get("coreAsked").is_none()
    })?;
    let id = text(map, "id")?;
    let core: Vec<String> = entries(register)
        .iter()
        .filter(|p| text(p, "parent") == Some(id) && text(p, "band") == Some("core"))
        .filter_map(|p| text(p, "id").map(str::to_owned))
        .collect();
    (core.len() > 1).then(|| (id.to_owned(), core))
}

/// The order that takes every one of `count` through the pairs, when they form one line.
fn one_line(count: usize, pairs: &[(usize, usize)]) -> Option<Vec<usize>> {
    let start = (0..count).find(|at| pairs.iter().all(|&(_, to)| to != *at))?;
    let mut order = vec![start];
    while order.len() < count {
        let last = order[order.len() - 1];
        let mut next = pairs
            .iter()
            .filter(|&&(from, to)| from == last && !order.contains(&to));
        let &(_, to) = next.next()?;
        if next.next().is_some() {
            return None;
        }
        order.push(to);
    }
    Some(order)
}

/// A core process as one flow: what its own flows start from and end with.
fn whole(register: &Value, inventory: &[Inventoried], id: &str) -> Option<Flow> {
    let own = entry(register, id)?;
    let flows: Vec<&Flow> = std::iter::once(own)
        .chain(
            entries(register)
                .iter()
                .filter(|p| text(p, "parent") == Some(id)),
        )
        .filter_map(|p| flow(inventory, text(p, "flowId")?))
        .map(|(_, flow)| flow)
        .collect();
    let joined = |end: fn(&Flow) -> &str| {
        flows
            .iter()
            .map(|flow| end(flow))
            .collect::<Vec<_>>()
            .join("; ")
    };
    (!flows.is_empty()).then(|| Flow {
        id: id.to_owned(),
        name: text(own, "name").unwrap_or(id).to_owned(),
        start: joined(|flow| &flow.start),
        end: joined(|flow| &flow.end),
        steps: Vec::new(),
        roles: Vec::new(),
        section: String::new(),
        documents: Vec::new(),
    })
}

/// The core flow of the main process map: the order of the core processes and the business
/// objects from what starts it to what comes out of it. No order when they do not form one line,
/// nothing when the model did not answer.
async fn core_flow<P: LlmProvider>(
    provider: &Questions<'_, P>,
    register: &Value,
    inventory: &[Inventoried],
    core: &[String],
) -> Option<Option<(Vec<String>, Vec<String>)>> {
    let flows: Vec<Flow> = core
        .iter()
        .filter_map(|id| whole(register, inventory, id))
        .collect();
    if flows.len() != core.len() {
        return Some(None);
    }
    let cards: Vec<Card<'_>> = flows
        .iter()
        .map(|flow| Card {
            id: &flow.id,
            name: &flow.name,
            flow,
        })
        .collect();
    let pairs = agreed_pairs(provider, &cards, ASK_CORE).await?;
    let Some(order) = one_line(cards.len(), &pairs) else {
        return Some(None);
    };
    let keys: Vec<String> = (0..=order.len()).map(|n| format!("k{n}")).collect();
    let lines: Vec<String> = keys
        .iter()
        .enumerate()
        .map(|(at, key)| {
            let before = at.checked_sub(1).map(|at| cards[order[at]].name);
            let after = order.get(at).map(|&card| cards[card].name);
            match (before, after) {
                (Some(from), Some(to)) => format!("{key}: från {from} till {to}"),
                (None, Some(to)) => format!("{key}: det som startar {to}"),
                (Some(from), None) => format!("{key}: det som kommer ut ur {from}"),
                (None, None) => key.clone(),
            }
        })
        .collect();
    let named = names(provider, ASK_CORE_NAMES, &cards, &keys, &lines).await?;
    let objects: Vec<String> = keys
        .iter()
        .filter_map(|key| text(&named, key))
        .map(|name| capitalized(name.trim()))
        .filter(|name| !name.is_empty())
        .collect();
    (objects.len() == keys.len()).then(|| {
        let order = order.iter().map(|&at| cards[at].id.to_owned()).collect();
        Some((order, objects))
    })
}

/// Makes the main process map a flow map over its core processes, listed in flow order.
fn apply_core(register: &mut Value, map: &str, order: &[String], objects: &[String]) {
    set(register, map, "kind", json!("flow"));
    set(register, map, "objects", json!(objects));
    let Some(processes) = register["processes"].as_array_mut() else {
        return;
    };
    let places: Vec<usize> = (0..processes.len())
        .filter(|&at| order.iter().any(|id| processes[at]["id"] == id.as_str()))
        .collect();
    let in_order: Vec<Value> = order
        .iter()
        .filter_map(|id| processes.iter().find(|p| p["id"] == id.as_str()).cloned())
        .collect();
    for (place, process) in places.into_iter().zip(in_order) {
        processes[place] = process;
    }
}

/// Whether there is anything to ask about.
pub(super) fn has_open(register: &Value) -> bool {
    !open_areas(register).is_empty() || open_core(register).is_some()
}

/// The handovers of one area with what they hand over, or nothing when the model did not answer
/// often enough to tell.
async fn handovers<P: LlmProvider>(
    provider: &Questions<'_, P>,
    cards: &[Card<'_>],
) -> Option<Vec<(String, String, String)>> {
    let pairs = agreed_pairs(provider, cards, &format!("{HEAD}{ASK_CHAINS}")).await?;
    if pairs.is_empty() {
        return Some(Vec::new());
    }
    let keys: Vec<String> = (1..=pairs.len()).map(|n| format!("k{n}")).collect();
    let lines: Vec<String> = keys
        .iter()
        .zip(&pairs)
        .map(|(key, &(from, to))| {
            format!(
                "{key}: f{} -> f{} ({} -> {})",
                from + 1,
                to + 1,
                cards[from].name,
                cards[to].name
            )
        })
        .collect();
    let names = names(provider, ASK_NAMES, cards, &keys, &lines).await?;
    Some(
        keys.iter()
            .zip(pairs)
            .filter_map(|(key, (from, to))| {
                Some((
                    cards[from].id.to_owned(),
                    cards[to].id.to_owned(),
                    text(&names, key)?.trim().to_owned(),
                ))
            })
            .collect(),
    )
}

fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

fn set(register: &mut Value, id: &str, key: &str, value: Value) {
    if let Some(process) = register["processes"]
        .as_array_mut()
        .and_then(|all| all.iter_mut().find(|p| p["id"] == id))
        .and_then(Value::as_object_mut)
    {
        process.insert(key.to_owned(), value);
    }
}

fn children_ids(register: &Value, area: &str) -> Vec<String> {
    children(register, area)
        .into_iter()
        .filter_map(|p| text(p, "id").map(str::to_owned))
        .collect()
}

/// The business objects a flow takes over from others and hands on to others. A flow may have
/// several of each: every handover has its own.
pub(super) fn ends<'a>(register: &'a Value, id: &str) -> (Vec<&'a str>, Vec<&'a str>) {
    let (mut taken, mut given) = (Vec::new(), Vec::new());
    for area in entries(register) {
        for handover in area["handovers"].as_array().into_iter().flatten() {
            let Some(object) = text(handover, "object") else {
                continue;
            };
            if text(handover, "to") == Some(id) && !taken.contains(&object) {
                taken.push(object);
            }
            if text(handover, "from") == Some(id) && !given.contains(&object) {
                given.push(object);
            }
        }
    }
    (taken, given)
}

/// What an area's flow map is drawn from: the models of its flows, and each handover between two
/// of them that are built. `model` answers with the model built for a register id.
pub(super) fn drawing(
    register: &Value,
    area: &str,
    model: &dyn Fn(&str) -> Option<String>,
) -> Option<(Vec<String>, Vec<Value>)> {
    let area = entry(register, area)?;
    let handovers: Vec<Value> = area["handovers"]
        .as_array()?
        .iter()
        .filter_map(|h| {
            Some(json!({
                "fromDetailModelId": model(text(h, "from")?)?,
                "toDetailModelId": model(text(h, "to")?)?,
                "businessObject": text(h, "object")?,
            }))
        })
        .collect();
    if handovers.is_empty() {
        return None;
    }
    let also = area["alsoShows"].as_array().into_iter().flatten();
    let mut models: Vec<String> = Vec::new();
    for id in children(register, text(area, "id")?)
        .into_iter()
        .filter_map(|p| text(p, "id"))
        .chain(also.filter_map(Value::as_str))
    {
        if let Some(found) = model(id).filter(|found| !models.contains(found)) {
            models.push(found);
        }
    }
    Some((models, handovers))
}

/// Writes the handovers between the flows of one area into the register.
fn apply(register: &mut Value, area: &str, found: &[(String, String, String)]) {
    let mut handovers = Vec::new();
    for (from, to, object) in found {
        if object.is_empty() {
            continue;
        }
        // What a flow already gives out keeps its name.
        let object = entry(register, from)
            .and_then(|p| text(p, "output"))
            .map_or_else(|| capitalized(object), str::to_owned);
        handovers.push((from.clone(), to.clone(), object));
    }
    let linked = |id: &String| handovers.iter().any(|(f, t, _)| f == id || t == id);
    let beside: Vec<String> = if handovers.is_empty() {
        Vec::new()
    } else {
        children(register, area)
            .into_iter()
            .filter_map(|p| text(p, "id").map(str::to_owned))
            .filter(|id| !linked(id))
            .collect()
    };
    let kind = if handovers.is_empty() {
        "grouping"
    } else {
        "flow"
    };
    set(register, area, "kind", json!(kind));
    set(register, area, "beside", json!(beside));
    let handovers: Vec<Value> = handovers
        .into_iter()
        .map(|(from, to, object)| json!({"from": from, "to": to, "object": object}))
        .collect();
    set(register, area, "handovers", json!(handovers));
}

/// Asks about every open area, one at a time. An area without enough answers stays as the
/// register has it. The reply is how many areas were settled and how many are left.
pub(super) async fn link<P: LlmProvider>(
    provider: &Questions<'_, P>,
    register: &mut Value,
    inventory: &[Inventoried],
    progress: &(dyn Fn(usize, usize) + Send + Sync),
) -> (usize, usize) {
    let areas = open_areas(register);
    let core = open_core(register);
    let total = areas.len() + usize::from(core.is_some());
    let mut settled = 0;
    // The main flow first: it is what the reader looks for.
    if let Some((map, processes)) = &core {
        progress(1, total);
        let Some(found) = core_flow(provider, register, inventory, processes).await else {
            return (0, total);
        };
        if let Some((order, objects)) = found {
            apply_core(register, map, &order, &objects);
        }
        set(register, map, "coreAsked", json!(true));
        settled += 1;
    }
    for (at, area) in areas.iter().enumerate() {
        progress(at + 1 + usize::from(core.is_some()), total);
        let found = handovers(provider, &cards(register, inventory, area)).await;
        if let Some(found) = found {
            apply(register, area, &found);
            settled += 1;
        } else if at == 0 && core.is_none() {
            break;
        }
    }
    (settled, total - settled)
}

fn arrow(register: &Value, handover: &Value) -> String {
    let name = |key: &str| {
        let id = text(handover, key).unwrap_or("?");
        entry(register, id)
            .and_then(|p| text(p, "name"))
            .unwrap_or(id)
    };
    format!(
        "{} → [{}] → {}",
        name("from"),
        text(handover, "object").unwrap_or("?"),
        name("to")
    )
}

/// One line for each area with its chain, as the user and the builder read it.
pub(super) fn line(register: &Value, area: &Value) -> Option<String> {
    let handovers = area.get("handovers")?.as_array()?;
    let name = |id: &str| {
        entry(register, id)
            .and_then(|p| text(p, "name"))
            .unwrap_or(id)
            .to_owned()
    };
    let title = text(area, "name").unwrap_or("?");
    if handovers.is_empty() {
        return Some(format!("{title}: ingen överlämning, grupperad översikt."));
    }
    let chain: Vec<String> = handovers.iter().map(|h| arrow(register, h)).collect();
    let beside: Vec<String> = area["beside"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(name)
        .collect();
    let beside = if beside.is_empty() {
        String::new()
    } else {
        format!(" Vid sidan av kedjan: {}.", beside.join(", "))
    };
    Some(format!("{title}: {}.{beside}", chain.join("; ")))
}

/// The core flow of the main process map, or that none was found.
fn main_line(register: &Value) -> Option<String> {
    let map = entries(register)
        .iter()
        .find(|p| text(p, "level") == Some("L0"))?;
    let core: Vec<&str> = entries(register)
        .iter()
        .filter(|p| text(p, "parent") == text(map, "id") && text(p, "band") == Some("core"))
        .filter_map(|p| text(p, "name"))
        .collect();
    let objects: Vec<&str> = map["objects"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if text(map, "kind") != Some("flow") || objects.len() != core.len() + 1 {
        return map.get("coreAsked").map(|_| {
            format!(
                "Huvudflödet: kärnprocesserna ({}) bildar ingen entydig kedja, grupperad huvudkarta.",
                core.join(", ")
            )
        });
    }
    let mut out = format!("Huvudflödet: [{}]", objects[0]);
    for (name, object) in core.iter().zip(&objects[1..]) {
        out.push_str(&format!(" → {name} → [{object}]"));
    }
    Some(out + ".")
}

/// The chains of every area that was asked about, for the preparation question.
pub(super) fn summary(register: &Value) -> Option<String> {
    let lines: Vec<String> = main_line(register)
        .into_iter()
        .chain(
            entries(register)
                .iter()
                .filter_map(|area| line(register, area)),
        )
        .map(|line| format!("- {line}"))
        .collect();
    (!lines.is_empty()).then(|| {
        format!(
            "**Hur processerna hänger ihop (säg till om något är fel)**\n{}",
            lines.join("\n")
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn register() -> Value {
        json!({"processes": [
            {"id": "area", "name": "Drifta", "level": "L1", "kind": "grouping"},
            {"id": "inc", "name": "Hantera incidenter", "level": "L2", "kind": "detail", "parent": "area", "flowId": "f-inc"},
            {"id": "prob", "name": "Hantera problem", "level": "L2", "kind": "detail", "parent": "area", "flowId": "f-prob"},
            {"id": "srm", "name": "Hantera förfrågningar", "level": "L2", "kind": "detail", "parent": "area", "flowId": "f-srm"},
            {"id": "chg", "name": "Hantera förändringar", "level": "L2", "kind": "detail", "parent": "other", "flowId": "f-chg"},
        ]})
    }

    fn inventory() -> Vec<Inventoried> {
        ["f-inc", "f-prob", "f-srm", "f-chg"]
            .into_iter()
            .map(|id| Inventoried {
                source_id: id.to_owned(),
                name: id.to_owned(),
                flows: vec![
                    serde_json::from_value(json!({"id": id, "name": id, "start": "s", "end": "e",
                        "steps": ["a"]}))
                    .unwrap(),
                ],
                no_flows: String::new(),
            })
            .collect()
    }

    #[test]
    fn a_question_lists_the_flows_of_one_area_in_the_order_given() {
        let (register, inventory) = (register(), inventory());
        assert_eq!(open_areas(&register), ["area"]);
        let cards = cards(&register, &inventory, "area");
        assert_eq!(
            listing(&cards, &[2, 0], |card| card.flow.name.as_str()),
            "### f1: f-srm\nStartar med: s\nSlutar med: e\n\n### f2: f-inc\nStartar med: s\nSlutar med: e"
        );
        assert_eq!(chain_schema(2)["required"], json!(["chains"]));
    }

    #[test]
    fn the_rounds_list_the_flows_differently() {
        let orders: BTreeSet<Vec<usize>> = (1..=ROUNDS).map(|r| shuffled(8, r)).collect();
        assert_eq!(orders.len(), 5);
        assert_eq!(shuffled(8, 3), shuffled(8, 3));
        for order in orders {
            let mut sorted = order.clone();
            sorted.sort_unstable();
            assert_eq!(sorted, [0, 1, 2, 3, 4, 5, 6, 7]);
        }
        assert!(shuffled(0, 1).is_empty());
    }

    #[test]
    fn a_chain_is_read_back_to_the_cards_and_voted_on() {
        // f1 is the third card, f2 the first, f3 the second.
        let order = [2, 0, 1];
        let found = neighbours(
            &json!({"chains": [["f2", "f3", "f1"], ["f9", "f1"]]}),
            &order,
        );
        assert_eq!(found.unwrap(), BTreeSet::from([(0, 1), (1, 2)]));
        assert!(neighbours(&json!({"handovers": []}), &order).is_none());
        let votes = BTreeMap::from([
            ((0, 1), 5),
            ((1, 2), 2),
            ((2, 3), 3),
            ((3, 2), 3),
            ((4, 5), 4),
            ((5, 4), 3),
        ]);
        assert_eq!(agreed(&votes), [(0, 1), (4, 5)]);
    }

    #[test]
    fn the_core_processes_in_one_line_make_the_main_map_a_flow() {
        assert_eq!(one_line(3, &[(2, 0), (0, 1)]), Some(vec![2, 0, 1]));
        assert_eq!(one_line(3, &[(0, 1)]), None);
        assert_eq!(one_line(3, &[(0, 1), (0, 2)]), None);
        let mut register = json!({"processes": [
            {"id": "l0", "level": "L0", "kind": "grouping"},
            {"id": "del", "name": "Leverera", "level": "L1", "band": "core", "parent": "l0"},
            {"id": "it", "name": "IT", "level": "L1", "band": "support", "parent": "l0"},
            {"id": "sal", "name": "Sälja", "level": "L1", "band": "core", "parent": "l0"},
        ]});
        assert!(has_open(&register));
        apply_core(
            &mut register,
            "l0",
            &["sal".into(), "del".into()],
            &["Kundbehov".into(), "Order".into(), "Leverans".into()],
        );
        assert!(!has_open(&register));
        assert_eq!(register["processes"][1]["id"], "sal");
        assert_eq!(register["processes"][3]["id"], "del");
        assert_eq!(
            main_line(&register).unwrap(),
            "Huvudflödet: [Kundbehov] → Sälja → [Order] → Leverera → [Leverans]."
        );
    }

    #[test]
    fn a_receiver_of_several_handovers_takes_every_object() {
        let mut register = register();
        apply(
            &mut register,
            "area",
            &[
                ("inc".into(), "srm".into(), "avvikelse".into()),
                ("prob".into(), "srm".into(), "lärdom".into()),
                ("inc".into(), "prob".into(), "okänd orsak".into()),
            ],
        );
        assert_eq!(ends(&register, "srm").0, ["Avvikelse", "Lärdom"]);
        assert_eq!(ends(&register, "inc").1, ["Avvikelse", "Okänd orsak"]);
    }

    #[test]
    fn handovers_make_the_area_a_flow_map_with_shared_objects() {
        let mut register = register();
        apply(
            &mut register,
            "area",
            &[(
                "inc".into(),
                "prob".into(),
                "incident med okänd orsak".into(),
            )],
        );
        let area = entry(&register, "area").unwrap();
        assert_eq!(area["kind"], "flow");
        assert_eq!(area["beside"], json!(["srm"]));
        let object = "Incident med okänd orsak";
        assert_eq!(ends(&register, "inc"), (vec![], vec![object]));
        assert_eq!(ends(&register, "prob"), (vec![object], vec![]));
        let (models, handovers) =
            drawing(&register, "area", &|id| Some(format!("m-{id}"))).unwrap();
        assert!(models.contains(&"m-srm".to_owned()));
        assert_eq!(
            handovers,
            [
                json!({"fromDetailModelId": "m-inc", "toDetailModelId": "m-prob", "businessObject": object})
            ]
        );
        assert!(open_areas(&register).is_empty());
        assert_eq!(
            line(&register, area).unwrap(),
            "Drifta: Hantera incidenter → [Incident med okänd orsak] → Hantera problem. Vid sidan av kedjan: Hantera förfrågningar."
        );
        assert!(summary(&register).unwrap().contains("- Drifta: "));
    }

    #[test]
    fn an_area_without_handovers_is_a_grouping() {
        let mut register = register();
        register["processes"][0]["kind"] = json!("flow");
        apply(&mut register, "area", &[]);
        assert_eq!(register["processes"][0]["kind"], "grouping");
    }

    /// Against a real model: the register and inventory of a run, in JAINE_CHAINS_FIXTURE. The
    /// register that comes out is written to JAINE_CHAINS_OUT.
    #[tokio::test]
    #[ignore = "needs a running Ollama and a fixture file"]
    async fn live_areas() {
        let path = std::env::var("JAINE_CHAINS_FIXTURE").unwrap();
        let fixture: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let inventory: Vec<Inventoried> = fixture["inventory"]
            .as_array()
            .unwrap()
            .iter()
            .map(|source| Inventoried {
                source_id: String::new(),
                name: source["name"].as_str().unwrap().to_owned(),
                flows: serde_json::from_value(source["flows"].clone()).unwrap(),
                no_flows: String::new(),
            })
            .collect();
        let mut register = fixture["register"].clone();
        let mut config = crate::config::load().unwrap();
        config.ollama_model = fixture["model"].as_str().unwrap().to_owned();
        let client = crate::ollama::OllamaClient::new(&config)
            .unwrap()
            .with_thinking(Some("medium"));
        let started = std::time::Instant::now();
        let agent = crate::ims_run::AgentChoice {
            model: config.ollama_model.clone(),
            provider: "ollama".into(),
            reasoning_effort: None,
            reasoning_by_phase: Default::default(),
        };
        let job = crate::ims_run::structured::test_job(&agent);
        let questions = Questions {
            provider: &client,
            job: &job,
            agent: &agent,
            role: "design",
        };
        let (settled, left) = link(&questions, &mut register, &inventory, &|at, of| {
            eprintln!("{:>4} s  area {at} of {of}", started.elapsed().as_secs());
        })
        .await;
        eprintln!(
            "{:>4} s  settled {settled}, left {left}",
            started.elapsed().as_secs()
        );
        eprintln!("{}", summary(&register).unwrap_or_default());
        if let Ok(out) = std::env::var("JAINE_CHAINS_OUT") {
            std::fs::write(out, register.to_string()).unwrap();
        }
    }
}
