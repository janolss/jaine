//! Prepare and persist localized fields before review. Cache each field independently.
use super::{
    engine::Job,
    proposal::{field, list},
    store::proposals::DetailAnswer,
    structured::{Questions, Request, supported},
};
use crate::provider::{LlmProvider, Message};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::time::Duration;

/// How many times a text is asked for before the original stands.
const ATTEMPTS: u64 = 3;

/// The headings a description is built with (`detail_steps::describe`).
const HEADINGS: [(&str, &str); 3] = [
    ("Görs när:", "Done when:"),
    ("Så går det till:", "How it is done:"),
    ("Att följa:", "To follow:"),
];

const RULES: &str = "Translate from {from} to {to}. Return one string per input line, in order. Context is not part of the text. Preserve numbers, units, identifiers, quoted citations and names of systems, standards, laws and documents. Use plain working language.";
/// A line as its fixed beginning, already in the other language, and what is left to translate.
fn split(line: &str, to_english: bool) -> (String, &str) {
    for (sv, en) in HEADINGS {
        let (from, to) = if to_english { (sv, en) } else { (en, sv) };
        if let Some(rest) = line.strip_prefix(from) {
            let rest = rest.trim();
            return (
                format!("{to}{}", if rest.is_empty() { "" } else { " " }),
                rest,
            );
        }
    }
    match line.strip_prefix("- ") {
        Some(rest) => ("- ".into(), rest.trim()),
        None => (String::new(), line.trim()),
    }
}

/// Puts the translated lines back where the ones they stand for were.
fn joined(text: &str, to_english: bool, lines: &[String]) -> String {
    let mut next = lines.iter();
    text.lines()
        .map(|line| match split(line, to_english) {
            (start, "") => start,
            (start, _) => format!("{start}{}", next.next().map_or("", |l| l.trim())),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn faults(lines: &[&str], said: &[String]) -> Vec<String> {
    if said.len() != lines.len() {
        return vec![format!("give {} lines, one for each line", lines.len())];
    }
    let mut out = Vec::new();
    for (line, new) in lines.iter().zip(said) {
        if new.trim().is_empty() || new.contains('\n') {
            out.push(format!("one line is missing or broken: {line}"));
        // One or two words can be a name, which is the same in both languages.
        } else if line
            .split(|c: char| !c.is_ascii_digit())
            .filter(|v| !v.is_empty())
            .ne(new
                .split(|c: char| !c.is_ascii_digit())
                .filter(|v| !v.is_empty()))
        {
            out.push("number changed".into());
        } else if new.trim() == *line
            && line.split_whitespace().count() > 2
            && !line.chars().any(|c| c.is_ascii_digit())
            && !line.starts_with('"')
        {
            out.push(format!("this line is not translated: {line}"));
        }
    }
    out
}

fn named(locale: &str) -> &str {
    match locale.split(['_', '-']).next().unwrap_or(locale) {
        "sv" => "Swedish",
        "en" => "English",
        "nb" | "no" => "Norwegian",
        "da" => "Danish",
        "fi" => "Finnish",
        "de" => "German",
        _ => locale,
    }
}

fn in_swedish(locale: &str) -> &str {
    match named(locale) {
        "Swedish" => "svenska",
        "English" => "engelska",
        "Norwegian" => "norska",
        "Danish" => "danska",
        "Finnish" => "finska",
        "German" => "tyska",
        other => other,
    }
}

struct Field {
    path: String,
    context: String,
    text: String,
    naming: Naming,
}

#[derive(Clone, Copy, PartialEq)]
enum Naming {
    /// The name of a document or a system: the same in every language, never translated.
    Kept,
    /// A role or a requirement can be a name. The answer decides.
    Perhaps,
    Words,
}

const SWEDISH_TITLE_RULE: &str = "For Swedish process and activity titles, begin with a verb in infinitive without 'att'. Write 'Sälja' and 'Förbereda', never 'Sälj' or 'Förbered'.";
const SWEDISH_TITLE_VERSION: &str = "swedish-infinitive-v1";

type TitleCheck<'a> = dyn Fn(
        Vec<Value>,
        String,
    )
        -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Vec<Value>, ()>> + Send + 'a>>
    + Sync
    + 'a;

fn verb_faults(issues: &[Value], title: &str, kind: &str) -> Vec<String> {
    issues
        .iter()
        .filter(|issue| {
            issue["rule"] == "title-verb-form"
                && issue["title"] == title
                && issue["objectType"] == kind
        })
        .map(|issue| field(issue, "hint").to_owned())
        .collect()
}

impl Field {
    fn verb_kind(&self, locale: &str) -> Option<&'static str> {
        if !locale.starts_with("sv") {
            return None;
        }
        if self.path == "/titles" {
            Some("process")
        } else if self.path.starts_with("/activities/") && self.path.ends_with("/titles") {
            Some("activity")
        } else {
            None
        }
    }

    /// The faults of an answer. A name may stand as it is.
    fn faults(&self, lines: &[&str], said: &[String]) -> Vec<String> {
        let same = said.len() == lines.len() && lines.iter().zip(said).all(|(l, s)| s.trim() == *l);
        if self.naming == Naming::Perhaps && same {
            return vec![];
        }
        faults(lines, said)
    }

    /// The translation, or nothing when it has yet to be made. What is a name is never missing
    /// but can have been translated by mistake.
    fn wants(&self, p: &Value, locale: &str) -> bool {
        p.pointer(&self.path).is_none_or(|v| {
            let said = field(v, locale).trim();
            said.is_empty() || (self.naming == Naming::Kept && said != self.text.trim())
        })
    }

    /// The text to translate, line by line, without the headings the code translates itself.
    fn lines(&self, fixed_headings: bool, english: bool) -> Vec<&str> {
        self.text
            .lines()
            .map(|line| {
                if fixed_headings {
                    split(line, english).1
                } else {
                    line.trim()
                }
            })
            .filter(|l| !l.is_empty())
            .collect()
    }

    fn put_together(&self, fixed_headings: bool, english: bool, said: &[String]) -> String {
        if fixed_headings {
            return joined(&self.text, english, said);
        }
        let mut lines = said.iter();
        self.text
            .lines()
            .map(|l| {
                if l.trim().is_empty() {
                    ""
                } else {
                    lines.next().map(String::as_str).unwrap_or_default()
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// The lines that hold, with the original in place of each one that does not.
fn mended(lines: &[&str], said: &[String]) -> Vec<String> {
    lines
        .iter()
        .enumerate()
        .map(|(i, line)| match said.get(i) {
            Some(new) if faults(&[line], std::slice::from_ref(new)).is_empty() => new.clone(),
            _ => (*line).to_owned(),
        })
        .collect()
}

fn fields(p: &Value) -> Vec<Field> {
    let mut all = vec![Field {
        path: "/titles".into(),
        context: "process".into(),
        text: field(p, "title").into(),
        naming: Naming::Words,
    }];
    for group in ["activities", "objects", "gateways", "relations"] {
        for (i, n) in list(p, group).iter().enumerate() {
            for name in ["title", "description", "condition"] {
                let text = field(n, name);
                if text.trim().is_empty() {
                    continue;
                }
                all.push(Field {
                    path: format!("/{group}/{i}/{name}s"),
                    context: format!(
                        "{group} {} {} {name} {}",
                        field(n, "type"),
                        field(n, "id"),
                        if name == "description" {
                            field(n, "title")
                        } else {
                            ""
                        }
                    ),
                    text: text.into(),
                    naming: match (group, name, field(n, "type")) {
                        ("objects", "title", "core_document" | "application") => Naming::Kept,
                        ("objects", "title", "role" | "requirement") => Naming::Perhaps,
                        _ => Naming::Words,
                    },
                })
            }
        }
    }
    all
}

/// What an object or an activity is to 2c8, which holds one symbol per type and name.
fn symbol_of(p: &Value, path: &str) -> Option<(String, String)> {
    let node = path.strip_suffix("/titles")?;
    let kind = if node.starts_with("/activities/") {
        "activity"
    } else if node.starts_with("/objects/") {
        field(p.pointer(node)?, "type")
    } else {
        return None;
    };
    let title = field(p.pointer(node)?, "title").trim().to_lowercase();
    (!title.is_empty()).then(|| (kind.to_owned(), title))
}

/// The names other processes already carry in a language. The first one wins: its symbol is the
/// one in 2c8, and a second translation of the same name made the read back of a drawing fail.
fn settled_names(others: &[Value], locale: &str) -> HashMap<(String, String), String> {
    let mut names = HashMap::new();
    for p in others {
        for f in fields(p) {
            let said = p
                .pointer(&f.path)
                .map(|titles| field(titles, locale).trim())
                .unwrap_or_default();
            if let Some(symbol) = symbol_of(p, &f.path)
                && !said.is_empty()
            {
                names.entry(symbol).or_insert_with(|| said.to_owned());
            }
        }
    }
    names
}

pub(super) fn incomplete(store: &super::store::Store, run: &str, id: &str) -> bool {
    let Ok(Some((_, p))) = store.active_proposal(run, id) else {
        return true;
    };
    let Ok(languages) = store.decided_languages(run) else {
        return true;
    };
    missing(&p, &languages)
}

pub(super) fn missing(p: &Value, languages: &[String]) -> bool {
    if languages.is_empty() {
        return false;
    }
    let fields = fields(p);
    languages.iter().any(|locale| {
        !super::languages::same_language(locale, field(p, "language"))
            && fields.iter().any(|f| f.wants(p, locale))
    })
}

/// The texts that rightly are the same in every language, as modelM8 reads them back: names of
/// documents and systems, and what JAIne kept because it could not be translated.
pub(super) fn unchanged(p: &Value) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for f in fields(p) {
        let same = p
            .pointer(&f.path)
            .and_then(Value::as_object)
            .is_some_and(|said| said.values().any(|v| v.as_str() == Some(f.text.as_str())));
        if f.naming == Naming::Kept || same {
            let plain: Vec<&str> = f
                .text
                .lines()
                .flat_map(|l| l.strip_prefix("- ").unwrap_or(l).split_whitespace())
                .collect();
            out.push(plain.join(" "));
        }
    }
    out.sort();
    out.dedup();
    out
}

#[cfg(test)]
pub(super) async fn prepare<P: LlmProvider>(
    job: &Job,
    provider: &P,
    process: &str,
) -> Result<(), String> {
    prepare_with_check(job, provider, process, None).await
}

pub(super) async fn prepare_checked<P: LlmProvider, B: super::gate::Backend>(
    job: &Job,
    provider: &P,
    backend: &B,
    timeout: Duration,
    process: &str,
) -> Result<(), String> {
    let check = |titles,
                 language: String|
     -> std::pin::Pin<Box<dyn std::future::Future<Output = _> + Send + '_>> {
        Box::pin(async move { super::names::check(backend, titles, &language, timeout).await })
    };
    prepare_with_check(job, provider, process, Some(&check)).await
}

async fn prepare_with_check<P: LlmProvider>(
    job: &Job,
    provider: &P,
    process: &str,
    check: Option<&TitleCheck<'_>>,
) -> Result<(), String> {
    let err = |e: super::StoreError| e.to_string();
    let run = &job.run_id;
    let view = job.store.view(run).map_err(err)?.ok_or("run not found")?;
    let (state, p) = job
        .store
        .active_proposal(run, process)
        .map_err(err)?
        .ok_or("missing proposal")?;
    let own = field(&p, "language");
    let others: Vec<String> = job
        .store
        .decided_languages(run)
        .map_err(err)?
        .into_iter()
        .filter(|l| !super::languages::same_language(l, own))
        .collect();
    if others.is_empty() {
        return Ok(());
    }
    let mut next = p.clone();
    let all = fields(&p);
    let _ = job.store.activity(
        run,
        job.epoch,
        "step.progress",
        &format!("Förbereder språk för {}", field(&p, "title")),
        json!({"processId":process}),
    );
    let q = Questions {
        provider,
        job,
        agent: &view.agent,
        role: "design",
    };
    let meta = tokio::time::timeout(
        Duration::from_secs(3),
        provider.reasoning_metadata(&view.agent.model),
    )
    .await
    .unwrap_or_default();
    // Without any reasoning "handover form" became an overtime form.
    let effort = super::detail::small_question_effort(
        supported(view.agent.effort_for(q.role), &meta),
        &meta,
    );
    for locale in &others {
        let rules = RULES
            .replace("{from}", named(own))
            .replace("{to}", named(locale));
        let checked = async |titles: Vec<Value>| {
            if titles.is_empty() {
                return Ok(Vec::new());
            }
            match check {
                Some(check) => check(titles, locale.clone()).await.map_err(|_| {
                    format!(
                        "Namnkontrollen för {} är otillgänglig ({locale})",
                        field(&p, "title")
                    )
                }),
                None => Ok(Vec::new()),
            }
        };
        let existing = all
            .iter()
            .filter_map(|f| {
                let kind = f.verb_kind(locale)?;
                let title = p.pointer(&f.path)?.get(locale)?.as_str()?;
                (!title.trim().is_empty()).then(|| json!({"title":title,"objectType":kind}))
            })
            .collect();
        let existing_issues = checked(existing).await?;
        let settled = settled_names(
            &job.store.other_proposals(run, process).map_err(err)?,
            locale,
        );
        let mut pending = Vec::new();
        let mut put = |f: &Field, text: String| {
            let (path, key) = f.path.rsplit_once('/').unwrap();
            next.pointer_mut(path).unwrap()[key][locale.as_str()] = json!(text)
        };
        for f in &all {
            if f.naming == Naming::Kept {
                put(f, f.text.clone());
                continue;
            }
            if let Some(text) = symbol_of(&p, &f.path).and_then(|s| settled.get(&s)) {
                put(f, text.clone());
                continue;
            }
            let verb_kind = f.verb_kind(locale);
            let key = if let Some(kind) = verb_kind {
                super::store::digest(
                    &json!([
                        own,
                        locale,
                        rules,
                        SWEDISH_TITLE_VERSION,
                        kind,
                        f.context,
                        f.text
                    ])
                    .to_string(),
                )
            } else {
                super::store::digest(&json!([own, locale, rules, f.context, f.text]).to_string())
            };
            if let Some((answer, _)) = job
                .store
                .detail_answer(run, process, 0, &key)
                .map_err(err)?
                && let Some(text) = answer["text"].as_str()
            {
                put(f, text.into());
            } else if verb_kind.is_some_and(|kind| {
                p.pointer(&f.path)
                    .and_then(|titles| titles.get(locale))
                    .and_then(Value::as_str)
                    .is_some_and(|title| {
                        !title.trim().is_empty()
                            && verb_faults(&existing_issues, title, kind).is_empty()
                    })
            }) {
                continue;
            } else {
                pending.push((f, key));
            }
        }
        // Keep successful fields even if a neighbour needs a retry.
        // Preserve the order and cache successes before trying the next part.
        if pending.is_empty() {
            continue;
        }
        let cutoff = job
            .store
            .translation_cutoff(run, process, state.version, locale)
            .map_err(err)?;
        let size = cutoff.map_or(8, |n| (n / 2).clamp(1, 8));
        let mut batches: std::collections::VecDeque<_> = pending
            .chunks(size)
            .map(|part| (part.to_vec(), cutoff.is_some()))
            .collect();
        let fallback = list(&meta, "supportedReasoningEfforts")
            .iter()
            .any(|v| v == "off")
            .then_some("off");
        let english = locale.starts_with("en");
        let fixed_headings = english || locale.starts_with("sv");
        let keep = |f: &Field, key: &str, attempt: u64, text: &str, wrong: &[String], done| {
            job.store
                .keep_detail_answer(
                    run,
                    job.epoch,
                    DetailAnswer {
                        process,
                        revision: state.version,
                        stage: "translated",
                        question: key,
                        attempt: attempt as i64,
                        asked: &json!({"context":f.context,"text":f.text,"locale":locale}),
                        answer: &json!({"text":text}),
                        faults: wrong,
                        done,
                    },
                )
                .map_err(err)
        };
        'batch: while let Some((mut missing, reduced)) = batches.pop_front() {
            // The latest answer to each text that did not hold, and what is wrong with it.
            let mut last: std::collections::HashMap<String, (Vec<String>, Vec<String>)> =
                std::collections::HashMap::new();
            for attempt in 1..=ATTEMPTS {
                if missing.is_empty() {
                    break;
                }
                if job.cancel.is_cancelled() {
                    return Err("cancelled".into());
                }
                let lines: Vec<Vec<&str>> = missing
                    .iter()
                    .map(|(f, _)| f.lines(fixed_headings, english))
                    .collect();
                let input: Vec<Value> = missing
                    .iter()
                    .zip(&lines)
                    .flat_map(|((f, _), texts)| {
                        texts
                            .iter()
                            .map(move |line| json!({"context":f.context,"line":line,"rule":f.verb_kind(locale).map(|_| SWEDISH_TITLE_RULE)}))
                    })
                    .collect();
                let corrections: Vec<_> = missing
                    .iter()
                    .filter_map(|(f, key)| {
                        let kind = f.verb_kind(locale)?;
                        let existing = p
                            .pointer(&f.path)
                            .and_then(|titles| titles.get(locale))
                            .and_then(Value::as_str);
                        let faults =
                            last.get(key)
                                .map(|(_, faults)| faults.clone())
                                .or_else(|| {
                                    existing.map(|title| verb_faults(&existing_issues, title, kind))
                                })?;
                        (!faults.is_empty()).then(|| json!({"context":f.context,"faults":faults}))
                    })
                    .collect();
                let schema = json!({"type":"object","additionalProperties":false,"required":["lines"],
                    "properties":{"lines":{"type":"array","minItems":input.len(),"maxItems":input.len(),"items":{"type":"string"}}}});
                let messages = [
                    Message::new(
                        "system",
                        if missing.iter().any(|(f, _)| f.verb_kind(locale).is_some()) {
                            format!("{rules} {SWEDISH_TITLE_RULE}")
                        } else {
                            rules.clone()
                        },
                    ),
                    Message::new(
                        "user",
                        json!({"lines":input,"corrections":corrections}).to_string(),
                    ),
                ];
                let reply = q.ask(Request{
                    messages:&messages,schema:&schema,max_output:super::budget::REPLY_TOKENS,
                    temperature:Some(if attempt==1{0.0}else{0.2}),
                    timeout:q.provider.inference_timeout(),task:"translate",attempt,
                    effort:if reduced {fallback.or(effort)} else {effort},
                    scope:json!({"processId":process,"revision":state.version,"language":locale,"fields":missing.len(),"reduced":reduced})
                }).await;
                let reply = match reply {
                    Ok(reply) => reply,
                    Err(error) if error == "truncated" => {
                        if missing.len() > 1 {
                            let right = missing.split_off(missing.len() / 2);
                            batches.push_front((right, true));
                        } else if reduced || fallback.is_none() || effort == fallback {
                            last.entry(missing[0].1.clone())
                                .or_default()
                                .1
                                .push("the answer was cut off".into());
                            break;
                        }
                        batches.push_front((missing, true));
                        job.store
                            .activity(
                                run,
                                job.epoch,
                                "step.progress",
                                &format!("Delar upp översättningen för {}", field(&p, "title")),
                                json!({"processId":process,"language":locale}),
                            )
                            .map_err(err)?;
                        continue 'batch;
                    }
                    Err(error) => return Err(error),
                };
                let answer = serde_json::from_str::<Value>(&reply.content).unwrap_or_default();
                let said = list(&answer, "lines");
                if said.len() != input.len() {
                    continue;
                }
                let mut offset = 0;
                let candidates = missing
                    .iter()
                    .zip(&lines)
                    .filter_map(|((f, _), original)| {
                        let start = offset;
                        offset += original.len();
                        let kind = f.verb_kind(locale)?;
                        let title = said.get(start)?.as_str()?.trim();
                        (!title.is_empty()).then(|| json!({"title":title,"objectType":kind}))
                    })
                    .collect();
                let issues = checked(candidates).await?;
                let mut offset = 0;
                let mut retry = Vec::new();
                for ((f, key), original) in missing.iter().zip(lines) {
                    let translated: Vec<_> = said[offset..offset + original.len()]
                        .iter()
                        .map(|v| v.as_str().unwrap_or_default().to_owned())
                        .collect();
                    offset += original.len();
                    let mut wrong = f.faults(&original, &translated);
                    if let Some(kind) = f.verb_kind(locale)
                        && let Some(title) = translated.first()
                    {
                        wrong.extend(verb_faults(&issues, title.trim(), kind));
                    }
                    if !wrong.is_empty() {
                        keep(f, key, attempt, &translated.join("\n"), &wrong, false)?;
                        last.insert(key.clone(), (translated, wrong));
                        retry.push((*f, key.clone()));
                        continue;
                    }
                    let text = f.put_together(fixed_headings, english, &translated);
                    keep(f, key, attempt, &text, &[], true)?;
                    put(f, text);
                }
                missing = retry;
            }
            // An answer of the wrong length says nothing about which text it was: ask in smaller parts.
            if missing.len() > 1 && missing.iter().all(|(_, key)| !last.contains_key(key)) {
                let right = missing.split_off(missing.len() / 2);
                batches.push_front((right, reduced));
                batches.push_front((missing, reduced));
                continue;
            }
            // A text never stops the run: what could not be translated stands as it was written.
            for (f, key) in missing {
                let (said, mut wrong) = last.remove(&key).unwrap_or_default();
                if wrong.is_empty() {
                    wrong.push("no usable answer".into());
                }
                let source = f.lines(fixed_headings, english);
                let lines = if f.verb_kind(locale).is_some() {
                    source.into_iter().map(str::to_owned).collect()
                } else {
                    mended(&source, &said)
                };
                let text = f.put_together(fixed_headings, english, &lines);
                keep(f, &key, ATTEMPTS + 1, &text, &wrong, true)?;
                let shown = f.text.lines().next().unwrap_or_default();
                job.store
                    .activity(
                        run,
                        job.epoch,
                        "translation.kept",
                        &format!(
                            "”{shown}” i {} kunde inte översättas till {} och står kvar som i originalet.",
                            field(&p, "title"),
                            in_swedish(locale)
                        ),
                        json!({"processId":process,"language":locale,"text":f.text,"faults":wrong}),
                    )
                    .map_err(err)?;
                put(f, text);
            }
        }
    }
    if next != p {
        next["revision"] = json!(state.version + 1);
        job.store
            .save_proposal(&job.data, run, job.epoch, &next)
            .map_err(err)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_name_in_two_processes_has_one_translation() {
        let one = |said: &str| {
            json!({"title":"P","objects":[{"id":said,"type":"businessObject","title":"Assignment",
                "titles":{"sv_SE":said}}]})
        };
        let names = settled_names(&[one("Uppdrag"), one("Tilldelning")], "sv_SE");
        let symbol = symbol_of(&one(""), "/objects/0/titles").unwrap();
        assert_eq!(names[&symbol], "Uppdrag");
        // Another type is another symbol, and a process title is nobody's.
        let mut role = one("");
        role["objects"][0]["type"] = json!("role");
        assert!(!names.contains_key(&symbol_of(&role, "/objects/0/titles").unwrap()));
        assert_eq!(symbol_of(&role, "/titles"), None);
    }

    #[test]
    fn the_code_keeps_the_headings_and_the_list() {
        let text = "Done when: new hire\n\nHow it is done:\n- receive equipment (employee)\n- sign\n\nTo follow:\n- GDPR";
        let lines: Vec<&str> = text
            .lines()
            .map(|l| split(l, false).1)
            .filter(|l| !l.is_empty())
            .collect();
        assert_eq!(
            lines,
            ["new hire", "receive equipment (employee)", "sign", "GDPR"]
        );
        let said = [
            "nyanställning",
            "ta emot utrustning (medarbetare)",
            "skriv under",
            "GDPR",
        ]
        .map(str::to_owned);
        assert!(faults(&lines, &said).is_empty());
        assert_eq!(
            joined(text, false, &said),
            "Görs när: nyanställning\n\nSå går det till:\n- ta emot utrustning (medarbetare)\n- skriv under\n\nAtt följa:\n- GDPR"
        );
    }

    #[test]
    fn translation_context_distinguishes_roles_and_conditions() {
        let mut p = json!({"language":"sv_SE","title":"Start","titles":{"en_GB":"Start"},"objects":[{"id":"r","type":"role","title":"Kund"},{"id":"o","type":"businessObject","title":"Kund"}],"relations":[{"id":"c","condition":"Vid behov"}]});
        let all = fields(&p);
        assert_ne!(all[1].context, all[2].context);
        assert_eq!(all[3].path, "/relations/0/conditions");
        assert!(missing(&p, &["en_GB".into()]));
        p["objects"][0]["titles"] = json!({"en_GB":"Customer"});
        p["objects"][1]["titles"] = json!({"en_GB":"Customer record"});
        p["relations"][0]["conditions"] = json!({"en_GB":"When necessary"});
        assert!(!missing(&p, &["en_GB".into()]));
        assert!(!faults(&["10 dagar"], &["12 days".into()]).is_empty());
    }

    #[test]
    fn names_stay_and_are_told_to_the_review() {
        let object = |id: &str, kind: &str, title: &str, said: &str| json!({"id":id,"type":kind,"title":title,"titles":{"sv_SE":said}});
        let mut p = json!({"language":"en_GB","title":"Sell","titles":{"sv_SE":"Sälja"},
            "activities":[{"id":"a1","title":"Plan","titles":{"sv_SE":"Planera"},
                "description":"Follow the R&D rule\n- twice","descriptions":{"sv_SE":"Follow the R&D rule\n- twice"}}],
            "objects":[
                object("d", "core_document", "TechSeed AM Bingo", "TechSeed AM-bingo"),
                object("r", "role", "Account Manager / Sales", "Account Manager / Sales"),
                object("o", "businessObject", "Plan", "Plan för året")]});
        let sv = ["sv_SE".to_owned()];
        assert!(missing(&p, &sv), "a document's name was translated");
        p["objects"][0]["titles"]["sv_SE"] = json!("TechSeed AM Bingo");
        assert!(!missing(&p, &sv));
        assert_eq!(
            unchanged(&p),
            [
                "Account Manager / Sales",
                "Follow the R&D rule twice",
                "TechSeed AM Bingo"
            ]
        );
        let all = fields(&p);
        let of = |title: &str| all.iter().find(|f| f.text == title).unwrap();
        let same = |title: &str| of(title).faults(&[title], &[title.to_owned()]).is_empty();
        assert!(same("Account Manager / Sales"));
        assert!(!faults(&["Go through the plan"], &["Go through the plan".into()]).is_empty());
        assert_eq!(
            mended(
                &["Go through the plan", "10 days", "Sign"],
                &[
                    "Go through the plan".into(),
                    "12 dagar".into(),
                    "Skriv under".into()
                ]
            ),
            ["Go through the plan", "10 days", "Skriv under"]
        );
        assert_eq!(mended(&["a", "b"], &[]), ["a", "b"]);
    }

    #[test]
    fn a_line_left_as_it_was_is_asked_again() {
        let same = ["update the inventory list".to_owned()];
        assert_eq!(faults(&["update the inventory list"], &same).len(), 1);
        assert_eq!(faults(&["a", "b"], &same).len(), 1);
    }
}
