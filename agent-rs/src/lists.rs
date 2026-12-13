//! Lists that JAIne writes itself from a `list_repository_items` result.
//!
//! A model that copies a long list into its answer can drop, repeat or invent rows. So it
//! only says which rows match and what it judged by; the table is written from the tool's
//! result. When it says nothing, the whole list is shown.

use std::fmt::Write as _;

use serde_json::{Map, Value};

pub const TOOL: &str = "list_repository_items";
/// The word a model starts its selection line with: short, so that it is not misspelled.
const DIRECTIVE: &str = "ROWS";
const CELL_CHARS: usize = 200;
/// Sent with the rows, where a small model reads it just before it answers.
const PRESENTATION: &str = "JAIne shows these rows as a table under your answer. Do not write the rows or their names out, and do not search for more. Answer in one to three sentences and end with one line. When a field's value decides, let JAIne pick the rows: ROWS {\"field\":\"Uppfylls?\",\"equals\":\"Nej\"} or ROWS {\"field\":\"Kategori\",\"contains\":\"ISO 9001\"}. When only your judgement can, give row numbers: ROWS {\"rows\":[2,5]}. For the whole list: ROWS {\"rows\":\"all\"}. When the question also asks what the rows have, such as their models, connections or a field, add it as columns: ROWS {\"rows\":\"all\",\"columns\":[\"models\"]}. If nothing in the rows answers the question, that is the answer: say so and end with ROWS {\"rows\":\"all\",\"noMatch\":true}.";

/// What the instructions say about the tool, when the catalogue has it.
pub const INSTRUCTIONS: &[&str] = &[
    "- List, count or select among roles, applications, requirements, any other object type, processes or linked documents (such as policies or templates) → list_repository_items, one call. Never use search tools for that. For one kind of document (policies, templates, instructions) pass it as documentType, also when you do not know whether that type exists.",
    "After list_repository_items, JAIne itself shows the rows as a table under your answer: never write the rows out. Answer in one to three sentences and end with one line for each list:",
    "ROWS {\"rows\":\"all\"}",
    "To show a selection that a field decides, name the field and the value, and JAIne picks the rows: ROWS {\"field\":\"Uppfylls?\",\"equals\":\"Nej\"} (or \"contains\" for a part of a value). Add \"columns\":[...] for other fields worth showing. Only when no field value can decide it, give the rows by their number n: ROWS {\"rows\":[2,5]}. Use only field names that are in the result. If nothing can answer the question, say so and end with: ROWS {\"rows\":\"all\",\"noMatch\":true}",
];

/// Asks for an answer without the rows, when a model wrote them out with its own remarks.
pub const NO_ROWS: &str = "[JAIne] Not written by the user: do not write the rows out; JAIne shows them as a table, and remarks written by hand beside them can be wrong. Answer again in one to three sentences and end with the ROWS line. When a field's value decides which rows, give it as ROWS {\"field\":\"…\",\"equals\":\"…\"}.";

/// What an earlier table is replaced by in the history a model reads: it must fetch the
/// list again rather than copy it.
pub fn for_history(answer: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    let mut in_table = false;
    for line in answer.lines() {
        if line.starts_with('|') {
            if !in_table {
                out.push("(JAIne showed the rows as a table here.)");
            }
            in_table = true;
        } else {
            in_table = false;
            out.push(line);
        }
    }
    out.join("\n")
}

struct Listing {
    result: Map<String, Value>,
}

/// The lists fetched while one answer is made.
#[derive(Default)]
pub struct Listings(Vec<Listing>);

impl Listings {
    /// Keeps a successful result, and returns it with its rows numbered so that the
    /// model can point at them. Anything else is returned unchanged.
    pub fn take(&mut self, result: String) -> String {
        let Ok(Value::Object(mut object)) = serde_json::from_str(&result) else {
            return result;
        };
        if object.get("complete") != Some(&Value::Bool(true)) {
            return result;
        }
        let Some(Value::Array(items)) = object.get_mut("items") else {
            return result;
        };
        for (at, item) in items.iter_mut().enumerate() {
            if let Value::Object(item) = item {
                item.insert("n".into(), Value::from(at + 1));
            }
        }
        let mut shown = object.clone();
        shown.insert("_presentation".into(), PRESENTATION.into());
        let numbered = Value::Object(shown).to_string();
        // A call made again replaces the first one: the same list, a whole list that was then
        // narrowed to a type, or a type that turned out not to exist.
        self.0.retain(|listing| {
            let earlier = &listing.result;
            if earlier.get("kind") != object.get("kind") {
                return true;
            }
            let narrowed =
                !earlier.contains_key("documentType") && object.contains_key("documentType");
            earlier.get("documentType") != object.get("documentType")
                && !narrowed
                && earlier.get("matchedType") != Some(&Value::Bool(false))
        });
        self.0.push(Listing { result: object });
        numbered
    }

    /// The answer as the user gets it: the model's words without its selection lines,
    /// followed by the tables.
    pub fn finish(&self, reply: &str) -> String {
        if self.0.is_empty() {
            // A selection line without a list means nothing to the reader.
            return split_directives(reply).0;
        }
        let (mut text, mut selections) = split_directives(reply);
        for (at, listing) in self.0.iter().enumerate() {
            // A selection names its list, or follows the order of the calls.
            let named = selections.iter().position(|selection| {
                selection.get("kind").is_some()
                    && selection.get("kind") == listing.result.get("kind")
            });
            let chosen = named.or_else(|| {
                selections
                    .iter()
                    .position(|selection| selection.get("kind").is_none())
            });
            let mut selection = match chosen {
                Some(position) => selections.remove(position),
                None => Map::new(),
            };
            // A model often writes the rows out as well. The table says the same.
            if self.0.len() == 1 {
                written_rows(&mut text, &listing.result, &mut selection);
            }
            if !text.is_empty() {
                text.push_str("\n\n");
            }
            if self.0.len() > 1 {
                let mut title = capitalised(&kind_name(&listing.result, at));
                if let Some(wanted) = listing.result.get("documentType").and_then(Value::as_str) {
                    let _ = write!(title, " av typen {}", cell(wanted));
                }
                let _ = writeln!(text, "### {title}");
            }
            text.push_str(&table(&listing.result, &selection));
        }
        text
    }
}

/// Where a selection begins in a line: the word followed by its JSON object.
fn directive_at(line: &str) -> Option<usize> {
    line.match_indices(DIRECTIVE).map(|(at, _)| at).find(|&at| {
        !line[..at].ends_with(|c: char| c.is_alphanumeric())
            && line[at + DIRECTIVE.len()..].trim_start().starts_with('{')
    })
}

/// A model that writes a selection without having fetched a list is asked for the call.
pub const CALL_FIRST: &str = "[JAIne] Not written by the user: you wrote a ROWS line but have not called list_repository_items for this message, so there is no table and nothing has been looked up. Call list_repository_items now, then answer.";

impl Listings {
    /// Whether the answer writes rows out with words of its own beside their names, which
    /// the table cannot take the place of.
    pub fn retells_rows(&self, reply: &str) -> bool {
        if self.0.is_empty() || reply.lines().any(|line| directive_at(line).is_some()) {
            return false;
        }
        let titles: Vec<String> = self
            .0
            .iter()
            .filter_map(|listing| listing.result.get("items").and_then(Value::as_array))
            .flatten()
            .filter_map(|item| item.get("title").and_then(Value::as_str))
            .map(str::to_lowercase)
            .collect();
        let retold = reply
            .lines()
            .filter(|line| {
                let line = line.trim().trim_start_matches(['-', '*', '•', ' ']);
                let line = line.replace("**", "").to_lowercase();
                titles.iter().any(|title| {
                    line.strip_prefix(title.as_str()).is_some_and(|rest| {
                        [" (", ":", " -", " –"]
                            .iter()
                            .any(|more| rest.starts_with(more))
                    })
                })
            })
            .count();
        retold >= 3
    }

    /// What can still be given when the model never settled on an answer.
    pub fn unanswered(&self) -> Option<String> {
        (!self.0.is_empty()).then(|| {
            self.finish("Modellen kom inte fram till ett svar. Det här hämtades från 2c8.")
        })
    }

    pub fn lacks_call(&self, reply: &str) -> bool {
        self.0.is_empty() && reply.lines().any(|line| directive_at(line).is_some())
    }
}

/// The text of a draft that is still being written, without a selection line begun.
pub fn visible(draft: &str) -> &str {
    let line = draft.rfind('\n').map_or(0, |at| at + 1);
    let cut = draft.find("ROWS {").unwrap_or_else(|| {
        // The word itself may be half written, at the start of a line.
        let last = draft[line..].trim_start_matches(['`', ' ']);
        if last.len() > 1 && "ROWS {".starts_with(last) {
            line
        } else {
            draft.len()
        }
    });
    if cut == draft.len() {
        return draft;
    }
    draft[..cut].trim_end_matches(['`', ' ', '\n'])
}

fn split_directives(reply: &str) -> (String, Vec<Map<String, Value>>) {
    let mut kept = Vec::new();
    let mut selections = Vec::new();
    for line in reply.lines() {
        let Some(at) = directive_at(line) else {
            kept.push(line);
            continue;
        };
        let rest = &line[at + DIRECTIVE.len()..];
        if let Some(open) = rest.find('{')
            && let Some(Ok(Value::Object(selection))) =
                serde_json::Deserializer::from_str(&rest[open..])
                    .into_iter::<Value>()
                    .next()
        {
            selections.push(selection);
        }
        let before = line[..at].trim_end_matches(['`', ' ']);
        if !before.is_empty() {
            kept.push(before);
        }
    }
    // Code fences left around a selection line.
    let mut text = kept.join("\n");
    for fence in ["```json\n```", "```text\n```", "```\n```"] {
        text = text.replace(fence, "");
    }
    let mut text = text.trim().to_string();
    while let Some(rest) = text.strip_suffix("```")
        && text.matches("```").count() % 2 == 1
    {
        text = rest.trim_end().to_string();
    }
    (text, selections)
}

/// The bare text of a list line: "- **Name**" or "3. Name" gives "Name".
fn list_entry(line: &str) -> Option<&str> {
    let line = line.trim_start();
    let entry = line
        .strip_prefix("- ")
        .or_else(|| line.strip_prefix("* "))
        .or_else(|| line.strip_prefix("• "))
        .or_else(|| {
            let rest = line.trim_start_matches(|c: char| c.is_ascii_digit());
            (rest.len() < line.len())
                .then(|| rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") ")))
                .flatten()
        })?;
    Some(entry.trim().trim_matches(['*', '`']).trim())
}

/// Takes out lines that are the name of a row and nothing else, since the table says the
/// same. Without a selection they are the selection. A list that says more stays, and so
/// does everything when a line among the names is something else.
fn written_rows(
    text: &mut String,
    result: &Map<String, Value>,
    selection: &mut Map<String, Value>,
) {
    let titles: Vec<String> = result
        .get("items")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|item| {
            item.get("title")
                .map(text_of)
                .unwrap_or_default()
                .to_lowercase()
        })
        .collect();
    let row_of = |line: &str| {
        let whole = line.trim().trim_matches(['*', '`']).trim().to_lowercase();
        let entry = list_entry(line).map(str::to_lowercase);
        titles.iter().position(|title| {
            !title.is_empty() && (*title == whole || Some(title) == entry.as_ref())
        })
    };
    let lines: Vec<&str> = text.lines().collect();
    let written: Vec<(usize, usize)> = lines
        .iter()
        .enumerate()
        .filter_map(|(at, line)| Some((at, row_of(line)? + 1)))
        .collect();
    let (Some(&(first, _)), Some(&(last, _))) = (written.first(), written.last()) else {
        return;
    };
    let other = |at: usize| !lines[at].trim().is_empty() && row_of(lines[at]).is_none();
    let outside_list = lines
        .iter()
        .enumerate()
        .any(|(at, line)| list_entry(line).is_some() && row_of(lines[at]).is_none());
    if written.len() < 2 || (first..=last).any(other) || outside_list {
        return;
    }
    let mut rows: Vec<usize> = written.iter().map(|&(_, row)| row).collect();
    rows.sort_unstable();
    rows.dedup();
    match selection.get("rows").and_then(Value::as_array) {
        Some(chosen) => {
            let chosen: Vec<u64> = chosen.iter().filter_map(Value::as_u64).collect();
            if rows.iter().any(|&row| !chosen.contains(&(row as u64))) {
                return;
            }
        }
        None if rows.len() < titles.len() => {
            selection.insert("rows".into(), rows.into());
        }
        None => {}
    }
    let kept: Vec<&str> = lines
        .iter()
        .enumerate()
        .filter(|(at, _)| !(first..=last).contains(at))
        .map(|(_, line)| *line)
        .collect();
    let mut kept = kept.join("\n").trim().to_string();
    while kept.contains("\n\n\n") {
        kept = kept.replace("\n\n\n", "\n\n");
    }
    *text = kept;
}

fn kind_name(result: &Map<String, Value>, at: usize) -> String {
    let kind = result.get("kind").and_then(Value::as_str).unwrap_or("");
    match kind {
        "documents" => "dokument".into(),
        "processes" => "processer".into(),
        "models" => "modeller".into(),
        "ROLE" => "roller".into(),
        "APPLICATION" => "applikationer".into(),
        "REQUIREMENT" => "krav".into(),
        "ACTIVITY" => "aktiviteter".into(),
        "BUSINESS_OBJECT" => "verksamhetsobjekt".into(),
        "CORE_DOCUMENT" => "dokumentsymboler".into(),
        "FORUM" => "forum".into(),
        "INDICATOR" => "indikatorer".into(),
        "INTERESTED_PARTY" => "intressenter".into(),
        "ORGANISATION" => "organisationer".into(),
        "POSITION" => "befattningar".into(),
        "PROCESS" => "processobjekt".into(),
        "PROJECT" => "projekt".into(),
        "RISK" => "risker".into(),
        "TARGET" => "mål".into(),
        "" => format!("lista {}", at + 1),
        other => format!("objekt av typen {}", other.to_lowercase().replace('_', " ")),
    }
}

/// A column's heading: the field's own name, or the Swedish one for what every row can have.
fn heading(column: &str) -> String {
    match column.to_lowercase().as_str() {
        "models" => "Modeller".into(),
        "connections" => "Kopplingar".into(),
        "linkedfrom" => "Länkad från".into(),
        "modeltype" => "Modelltyp".into(),
        _ => capitalised(column),
    }
}

fn capitalised(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

fn text_of(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(text) => text.clone(),
        Value::Array(values) => values
            .iter()
            .map(|value| match value {
                // A connection is named by what it leads to.
                Value::Object(link) => link.get("title").map(text_of).unwrap_or_default(),
                other => text_of(other),
            })
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join(", "),
        other => other.to_string(),
    }
}

/// Text that stays in its own cell.
fn cell(text: &str) -> String {
    let one_line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let short = match one_line.char_indices().nth(CELL_CHARS) {
        Some((end, _)) => format!("{}…", &one_line[..end]),
        None => one_line,
    };
    short.replace('|', "\\|")
}

fn link_cell(link: &str) -> String {
    let lower = link.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        let target = link
            .replace(' ', "%20")
            .replace('(', "%28")
            .replace(')', "%29")
            .replace('|', "%7C");
        format!("[öppna]({target})")
    } else if lower.starts_with("file:") {
        // A web page cannot open a file link; the file's name says what it is.
        let name = link
            .trim_end_matches('/')
            .rsplit('/')
            .next()
            .unwrap_or(link);
        cell(&percent_decoded(name))
    } else {
        cell(link)
    }
}

fn percent_decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let code = (bytes[at] == b'%')
            .then(|| text.get(at + 1..at + 3))
            .flatten()
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        match code {
            Some(byte) => {
                out.push(byte);
                at += 3;
            }
            None => {
                out.push(bytes[at]);
                at += 1;
            }
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| text.to_string())
}

/// The value a column or the judged field has on a row.
fn value_of<'a>(item: &'a Map<String, Value>, name: &str) -> Option<&'a Value> {
    let found = item
        .get("fields")
        .and_then(Value::as_object)
        .and_then(|fields| fields.get(name))
        .or_else(|| {
            let key = match name.to_lowercase().as_str() {
                "typ" | "type" | "dokumenttyp" | "documenttype" | "documenttypes" => {
                    if item.contains_key("documentTypes") {
                        "documentTypes"
                    } else {
                        "modelType"
                    }
                }
                "namn" | "name" | "titel" | "title" => "title",
                "modelltyp" | "modeltype" => "modelType",
                "modeller" | "models" => "models",
                "kopplingar" | "connections" => "connections",
                "länk" | "link" => "link",
                "länkad från" | "linkedfrom" => "linkedFrom",
                _ => return None,
            };
            item.get(key)
        })?;
    (!text_of(found).is_empty()).then_some(found)
}

fn fields_there_are(result: &Map<String, Value>, total: usize) -> Vec<String> {
    result
        .get("fields")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|field| {
            let name = field.get("field")?.as_str()?;
            let with = field.get("rowsWithValue")?.as_u64()?;
            Some(format!("{} ({with} av {total})", cell(name)))
        })
        .collect()
}

/// The rows where a field has, or holds, one of the wanted values.
fn matching(items: &[&Map<String, Value>], selection: &Map<String, Value>) -> Option<Matched> {
    let field = selection.get("field").and_then(Value::as_str)?;
    let (whole, wanted) = match (selection.get("equals"), selection.get("contains")) {
        (Some(wanted), _) => (true, wanted),
        (None, Some(wanted)) => (false, wanted),
        _ => return None,
    };
    if !items.iter().any(|item| value_of(item, field).is_some()) {
        return None;
    }
    let wanted: Vec<String> = match wanted {
        Value::Array(values) => values.iter().map(text_of).collect(),
        value => vec![text_of(value)],
    };
    let lower: Vec<String> = wanted.iter().map(|w| w.trim().to_lowercase()).collect();
    let fits = |value: &Value| {
        let value = text_of(value).trim().to_lowercase();
        lower.iter().any(|w| {
            if whole {
                value == *w
            } else {
                value.contains(w.as_str())
            }
        })
    };
    let rows = items
        .iter()
        .enumerate()
        .filter(|(_, item)| match value_of(item, field) {
            // A document with several types has each of them.
            Some(value @ Value::Array(values)) => values.iter().any(&fits) || fits(value),
            Some(value) => fits(value),
            None => false,
        })
        .map(|(at, _)| at)
        .collect();
    let sign = if whole { "=" } else { "innehåller" };
    Some(Matched {
        rows,
        rule: format!(
            "{} {sign} ”{}”",
            cell(field),
            cell(&wanted.join("” eller ”"))
        ),
    })
}

struct Matched {
    rows: Vec<usize>,
    rule: String,
}

fn table(result: &Map<String, Value>, selection: &Map<String, Value>) -> String {
    let items: Vec<&Map<String, Value>> = result
        .get("items")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_object)
        .collect();
    let total = items.len();
    let mut name = kind_name(result, 0);
    if let Some(wanted) = result.get("documentType").and_then(Value::as_str) {
        if result.get("matchedType") == Some(&Value::Bool(false)) {
            let types: Vec<String> = result
                .get("documentTypes")
                .and_then(Value::as_object)
                .into_iter()
                .flatten()
                .map(|(name, count)| {
                    let name = if name == "(no type)" {
                        "ingen typ"
                    } else {
                        name
                    };
                    format!("{} ({count})", cell(name))
                })
                .collect();
            return format!(
                "**Inga dokument har typen ”{}”.** Typer som används: {}.",
                cell(wanted),
                types.join(", ")
            );
        }
        name = format!("dokument av typen {}", cell(wanted));
    }
    if total == 0 {
        return format!("**Inga {name} finns i repot.**");
    }

    // A rule is applied here, so that no row's value rests on what a model says it is.
    let matched = matching(&items, selection);
    let given = selection.get("rows").and_then(Value::as_array);
    let rows: Vec<usize> = match given.filter(|_| matched.is_none()) {
        Some(numbers) => {
            let asked = !numbers.is_empty();
            let mut rows: Vec<usize> = numbers
                .iter()
                .filter_map(|n| n.as_u64().or_else(|| n.as_str()?.parse().ok()))
                .filter_map(|n| usize::try_from(n).ok())
                .filter(|n| (1..=total).contains(n))
                .map(|n| n - 1)
                .collect();
            rows.sort_unstable();
            rows.dedup();
            // Numbers that point at nothing select nothing that can be trusted.
            if asked && rows.is_empty() {
                (0..total).collect()
            } else {
                rows
            }
        }
        None => match &matched {
            Some(matched) => matched.rows.clone(),
            None => (0..total).collect(),
        },
    };
    let selected = matched.is_some() || (given.is_some() && rows.len() < total);
    let judged = selection
        .get("field")
        .and_then(Value::as_str)
        .filter(|field| !field.is_empty());

    let mut out = if selected {
        format!("**{} av {total} {name}**", rows.len())
    } else {
        format!("**{total} {name}** – hela listan från 2c8")
    };
    if let Some(field) = judged {
        let missing = items
            .iter()
            .filter(|item| value_of(item, field).is_none())
            .count();
        if missing == total {
            let _ = write!(out, " · inget värde finns i ”{}”", cell(field));
        } else {
            match &matched {
                Some(matched) => {
                    let _ = write!(out, " · urval: {}", matched.rule);
                }
                None => {
                    let _ = write!(out, " · urval på ”{}”", cell(field));
                }
            }
            if missing > 0 {
                let _ = write!(out, " · {missing} saknar värde där");
            }
        }
    }
    if result
        .get("shortened")
        .and_then(Value::as_array)
        .is_some_and(|steps| !steps.is_empty())
    {
        out.push_str(" · långa detaljer är kortade");
    }
    if selection.get("noMatch") == Some(&Value::Bool(true)) {
        let fields = fields_there_are(result, total);
        if fields.is_empty() {
            out.push_str("\n\nRaderna har inga ifyllda fält.");
        } else {
            let _ = write!(out, "\n\nFält som finns: {}.", fields.join(", "));
        }
    }
    if rows.is_empty() {
        return out;
    }

    // Column heading and the name the values are found by.
    let mut columns: Vec<(String, String)> = Vec::new();
    let mut add = |heading: &str, from: &str| {
        let taken = columns
            .iter()
            .any(|(known, _)| known.eq_ignore_ascii_case(heading));
        if !taken && rows.iter().any(|&row| value_of(items[row], from).is_some()) {
            columns.push((heading.to_string(), from.to_string()));
        }
    };
    let documents = result.get("kind").and_then(Value::as_str) == Some("documents");
    if documents {
        add("Typ", "typ");
    }
    if result.get("kind").and_then(Value::as_str) == Some("models") {
        add("Modelltyp", "modelltyp");
    }
    let asked = selection
        .get("columns")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str);
    for column in judged.into_iter().chain(asked) {
        let lower = column.to_lowercase();
        if !["namn", "name", "titel", "title", "typ", "länk", "link"].contains(&lower.as_str()) {
            add(&heading(column), column);
        }
    }
    if documents {
        add("Länk", "länk");
    }

    let numbered = items.iter().any(|item| item.contains_key("referenceId"));
    let mut header = vec!["Namn".to_string()];
    if numbered {
        header.insert(0, "Nr".into());
    }
    header.extend(columns.iter().map(|(heading, _)| cell(heading)));
    let line = |cells: &[String]| format!("| {} |", cells.join(" | "));
    let _ = write!(
        out,
        "\n\n{}\n{}",
        line(&header),
        line(&vec!["---".to_string(); header.len()])
    );
    for row in rows {
        let item = items[row];
        let title = item.get("title").map(text_of).unwrap_or_default();
        let mut cells = vec![if title.is_empty() {
            "(utan namn)".to_string()
        } else {
            cell(&title)
        }];
        if numbered {
            let number = item.get("referenceId").map(text_of).unwrap_or_default();
            cells.insert(0, cell(&number));
        }
        for (_, from) in &columns {
            let value = value_of(item, from).map(text_of).unwrap_or_default();
            cells.push(if from == "länk" {
                link_cell(&value)
            } else {
                cell(&value)
            });
        }
        let _ = write!(out, "\n{}", line(&cells));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn requirements() -> String {
        json!({
            "kind": "REQUIREMENT",
            "total": 3,
            "complete": true,
            "fields": [{"field": "Kategori", "rowsWithValue": 2}],
            "items": [
                {"title": "Loggning", "fields": {"Kategori": "ISO 9001"}},
                {"title": "Spårbarhet | alla", "fields": {"Kategori": "ISO 14001"}},
                {"title": "Utan märkning", "fields": {}},
            ],
            "shortened": [],
        })
        .to_string()
    }

    fn documents() -> String {
        json!({
            "kind": "documents",
            "total": 2,
            "complete": true,
            "fields": [],
            "items": [
                {"title": "Policy A", "documentTypes": ["Policy"], "link": "https://x/a (1).pdf"},
                {"title": "Mall B", "documentTypes": ["Avtal", "Mall"],
                 "link": "file:///srv/x/Mall%20f%C3%B6r%20b.docx"},
            ],
            "shortened": [],
        })
        .to_string()
    }

    fn listed(result: String) -> Listings {
        let mut listings = Listings::default();
        listings.take(result);
        listings
    }

    #[test]
    fn the_model_gets_numbered_rows() {
        let numbered = Listings::default().take(requirements());
        let value: Value = serde_json::from_str(&numbered).unwrap();
        assert_eq!(value["items"][2]["n"], 3);
    }

    #[test]
    fn a_selection_is_shown_with_what_it_rests_on() {
        let answer = listed(requirements())
            .finish("Ett krav hör till ISO 9001.\nROWS {\"rows\":[1,9],\"field\":\"Kategori\"}");
        assert_eq!(
            answer,
            "Ett krav hör till ISO 9001.\n\n**1 av 3 krav** · urval på ”Kategori” · 1 saknar värde där\n\n\
             | Namn | Kategori |\n| --- | --- |\n| Loggning | ISO 9001 |"
        );
    }

    #[test]
    fn without_a_selection_every_row_is_shown() {
        let answer = listed(requirements()).finish("Här är kraven.");
        assert!(
            answer.contains("**3 krav** – hela listan från 2c8"),
            "{answer}"
        );
        assert!(!answer.contains("Fält som finns"), "{answer}");
        assert!(answer.contains("| Spårbarhet \\| alla |"), "{answer}");
        assert!(answer.contains("| Utan märkning |"), "{answer}");
    }

    #[test]
    fn when_nothing_answers_the_fields_there_are_are_named() {
        let answer = listed(requirements()).finish("Vet inte.\nROWS {\"noMatch\":true}");
        assert!(
            answer.contains("Fält som finns: Kategori (2 av 3)."),
            "{answer}"
        );
    }

    #[test]
    fn rows_written_out_are_the_selection_and_are_not_shown_twice() {
        let answer = listed(requirements()).finish("Ett krav:\n\n- **Loggning**\n- Utan märkning");
        assert!(
            answer.starts_with("Ett krav:\n\n**2 av 3 krav**"),
            "{answer}"
        );
        // A list that says more than the names stays as written.
        let kept = "- Loggning – viktigt\n- Utan märkning";
        let answer = listed(requirements()).finish(kept);
        assert!(
            answer.starts_with(&format!("{kept}\n\n**3 krav**")),
            "{answer}"
        );
    }

    #[test]
    fn rows_written_as_bare_lines_beside_a_selection_are_not_shown_twice() {
        let reply = "Två krav:\n\nLoggning\nUtan märkning\n\nROWS {\"rows\":[1,3]}";
        let answer = listed(requirements()).finish(reply);
        assert!(
            answer.starts_with("Två krav:\n\n**2 av 3 krav**"),
            "{answer}"
        );
        // A name that differs keeps the whole text, so nothing the model said is lost.
        let reply = "Loggning\nNågot annat\nUtan märkning\nROWS {\"rows\":[1,3]}";
        let answer = listed(requirements()).finish(reply);
        assert!(
            answer.starts_with("Loggning\nNågot annat\nUtan märkning\n\n**2 av 3 krav**"),
            "{answer}"
        );
    }

    #[test]
    fn a_selection_without_a_list_asks_for_the_call_and_is_not_shown() {
        let listings = Listings::default();
        let reply = "Jag har letat.\n\nROWS {\"rows\":\"all\"}";
        assert!(listings.lacks_call(reply));
        assert_eq!(listings.finish(reply), "Jag har letat.");
        assert!(!listed(requirements()).lacks_call(reply));
    }

    #[test]
    fn a_list_fetched_again_replaces_the_first() {
        let mut listings = listed(documents());
        let narrowed = json!({"kind": "documents", "complete": true, "documentType": "mall",
            "matchedType": true, "items": [{"title": "Mall B"}]});
        listings.take(narrowed.to_string());
        assert_eq!(listings.0.len(), 1);
    }

    #[test]
    fn a_rule_is_applied_to_the_rows_and_not_taken_from_the_model() {
        let answer = listed(requirements())
            .finish("Två.\nROWS {\"field\":\"Kategori\",\"contains\":\"iso\",\"rows\":[3]}");
        assert!(
            answer.contains(
                "**2 av 3 krav** · urval: Kategori innehåller ”iso” · 1 saknar värde där"
            ),
            "{answer}"
        );
        assert!(!answer.contains("Utan märkning"), "{answer}");
        let answer = listed(requirements())
            .finish("Ett.\nROWS {\"field\":\"Kategori\",\"equals\":\"ISO 9001\"}");
        assert!(answer.contains("**1 av 3 krav**"), "{answer}");
        assert!(answer.contains("urval: Kategori = ”ISO 9001”"), "{answer}");
    }

    #[test]
    fn rows_retold_with_remarks_are_noticed_and_old_tables_leave_the_history() {
        let listings = listed(requirements());
        let retold = "- Loggning (Nej)\n- Loggning: ja\n- Utan märkning (Nej)";
        assert!(listings.retells_rows(retold));
        assert!(!listings.retells_rows("- Loggning\n- Utan märkning\n- Loggning"));
        assert_eq!(
            for_history("Svar.\n\n**3 krav**\n\n| Namn |\n| --- |\n| A |"),
            "Svar.\n\n**3 krav**\n\n(JAIne showed the rows as a table here.)"
        );
    }

    #[test]
    fn a_selection_that_cannot_be_applied_hides_nothing() {
        for selection in [
            "{\"field\":\"Finns inte\",\"equals\":\"x\"}",
            "{\"rows\":[17,18]}",
        ] {
            let answer = listed(requirements()).finish(&format!("Se nedan.\nROWS {selection}"));
            assert!(answer.contains("**3 krav** – hela listan"), "{answer}");
        }
        let answer = listed(documents())
            .finish("En.\nROWS {\"field\":\"documentType\",\"equals\":\"Mall\"}");
        assert!(answer.contains("**1 av 2 dokument**"), "{answer}");
    }

    #[test]
    fn a_fenced_selection_leaves_no_fence() {
        let answer = listed(requirements()).finish("Klart.\n\n```\nROWS {\"rows\":[]}\n```");
        assert_eq!(answer, "Klart.\n\n**0 av 3 krav**");
        let answer = listed(requirements()).finish("Klart. ROWS {\"rows\":[]}");
        assert_eq!(answer, "Klart.\n\n**0 av 3 krav**");
    }

    #[test]
    fn documents_show_their_types_and_only_web_links_are_links() {
        let answer = listed(documents()).finish("Två dokument.");
        assert!(answer.contains("| Namn | Typ | Länk |"), "{answer}");
        assert!(
            answer.contains("| Policy A | Policy | [öppna](https://x/a%20%281%29.pdf) |"),
            "{answer}"
        );
        assert!(
            answer.contains("| Mall B | Avtal, Mall | Mall för b.docx |"),
            "{answer}"
        );
    }

    #[test]
    fn a_missing_document_type_names_the_types_there_are() {
        let result = json!({"kind": "documents", "complete": true, "items": [],
            "documentType": "instruktion", "matchedType": false, "documentTypes": {"Policy": 1}});
        assert_eq!(
            listed(result.to_string()).finish("Inga sådana."),
            "Inga sådana.\n\n**Inga dokument har typen ”instruktion”.** Typer som används: Policy (1)."
        );
    }

    #[test]
    fn two_lists_get_a_table_each() {
        let mut listings = listed(requirements());
        listings.take(documents());
        let answer = listings
            .finish("Båda.\nROWS {\"kind\":\"documents\",\"rows\":[2]}\nROWS {\"rows\":[1]}");
        assert!(answer.contains("### Krav\n**1 av 3 krav**"), "{answer}");
        assert!(
            answer.contains("### Dokument\n**1 av 2 dokument**"),
            "{answer}"
        );
    }

    #[test]
    fn errors_and_other_results_are_left_alone() {
        let mut listings = Listings::default();
        let error = json!({"error": "Incomplete listing"}).to_string();
        assert_eq!(listings.take(error.clone()), error);
        assert_eq!(listings.finish("Det gick inte."), "Det gick inte.");
    }

    #[test]
    fn a_draft_hides_the_selection_line() {
        assert_eq!(visible("Klart.\nROWS {\"rows\""), "Klart.");
        assert_eq!(visible("Klart.\nROW"), "Klart.");
        assert_eq!(visible("ROWS are many."), "ROWS are many.");
        assert_eq!(visible("Klart."), "Klart.");
    }
}
