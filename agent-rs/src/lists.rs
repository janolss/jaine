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

/// The line JAIne writes above its own tables.
fn is_caption(line: &str) -> bool {
    line.strip_prefix("**").is_some_and(|rest| {
        rest.starts_with(|c: char| c.is_ascii_digit())
            && (rest.contains("** – hela listan från 2c8")
                || rest
                    .split_once("**")
                    .is_some_and(|(bold, _)| bold.contains(" av ")))
    })
}

/// How much of earlier tables a later request carries, over all the answers in it.
pub const HISTORY_ROOM: usize = 30_000;

/// An earlier answer as the model gets it again. Each table JAIne wrote becomes plain
/// lines, so that a follow-up can be answered from what was shown without the model taking
/// after the table. `room` is what is left of [`HISTORY_ROOM`]: rows that do not fit are
/// counted instead. Only JAIne's own tables: anything else is part of what was said.
pub fn for_history(answer: &str, room: &mut usize) -> String {
    // A stored answer that was too long ends in a marker, and in half a line before it.
    let kept = answer.strip_suffix(crate::sessions::TRUNCATED);
    let answer = kept.unwrap_or(answer);
    let mut out: Vec<String> = Vec::new();
    let mut in_code = false;
    let mut lines = answer.lines().peekable();
    while let Some(line) = lines.next() {
        if line.trim_start().starts_with("```") {
            in_code = !in_code;
        } else if !in_code && (line.starts_with("| Namn |") || line.starts_with("| Nr | Namn |")) {
            let mut above = out.iter().rev().filter(|line| !line.trim().is_empty());
            let under_caption = match above.next() {
                Some(line)
                    if line.starts_with("Fält som finns:")
                        || line.starts_with("Raderna har inga") =>
                {
                    above.next().is_some_and(|line| is_caption(line))
                }
                Some(line) => is_caption(line),
                None => false,
            };
            if under_caption {
                let headings = cells(line);
                let mut rows = Vec::new();
                while let Some(row) = lines.next_if(|line| line.starts_with('|')) {
                    if !row.starts_with("| --- |") {
                        rows.push(plain_row(&headings, &cells(row)));
                    }
                }
                out.push("(JAIne showed these rows as a table here. They hold only the columns shown; for anything else, or to show a list again, call list_repository_items.)".into());
                // A table that runs into the end of a cut answer goes on past what is kept.
                let cut = kept.is_some() && lines.peek().is_none();
                if cut {
                    rows.pop_if(|_| !answer.ends_with(" |"));
                }
                let total = rows.len();
                for (at, row) in rows.into_iter().enumerate() {
                    let size = row.chars().count() + 1;
                    if size > *room {
                        *room = 0;
                        out.push(format!("({} of the rows are not repeated here; call list_repository_items for them.)", total - at));
                        break;
                    }
                    *room -= size;
                    out.push(row);
                }
                if cut {
                    out.push("(The list is longer than what is kept here; call list_repository_items for all of it.)".into());
                }
                continue;
            }
        }
        out.push(line.to_string());
    }
    if kept.is_some() {
        out.push("(The rest of this answer is not kept.)".into());
    }
    out.join("\n")
}

/// The cells of one of JAIne's table rows, as they were before [`cell`] escaped them.
fn cells(row: &str) -> Vec<String> {
    let row = row.strip_prefix("| ").unwrap_or(row);
    let row = row.strip_suffix(" |").unwrap_or(row);
    row.split(" | ")
        .map(|cell| cell.replace("\\|", "|"))
        .collect()
}

/// A row as one line that names its values, without the empty ones.
fn plain_row(headings: &[String], values: &[String]) -> String {
    let named: Vec<String> = headings
        .iter()
        .zip(values)
        .filter(|(_, value)| !value.is_empty())
        .map(|(heading, value)| format!("{heading}: {value}"))
        .collect();
    format!("- {}", named.join("; "))
}

struct Listing {
    result: Map<String, Value>,
}

/// The lists fetched while one answer is made.
#[derive(Default)]
pub struct Listings {
    lists: Vec<Listing>,
    /// Without the list tool no answer has a selection line, so none is read.
    off: bool,
}

/// Whether the model is offered the list tool.
pub fn offered(tools: &Value) -> bool {
    tools
        .as_array()
        .is_some_and(|tools| tools.iter().any(|tool| tool["function"]["name"] == TOOL))
}

impl Listings {
    pub fn new(offered: bool) -> Self {
        Self {
            off: !offered,
            ..Self::default()
        }
    }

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
        // A call made again replaces the first one, as does one after a type that turned out
        // not to exist. Lists with different filters answer different things.
        self.lists.retain(|listing| {
            let earlier = &listing.result;
            earlier.get("kind") != object.get("kind")
                || (earlier.get("documentType") != object.get("documentType")
                    && earlier.get("matchedType") != Some(&Value::Bool(false)))
        });
        self.lists.push(Listing { result: object });
        numbered
    }

    /// The answer as the user gets it: the model's words without its selection lines,
    /// followed by the tables.
    pub fn finish(&self, reply: &str) -> String {
        if self.off {
            return reply.to_string();
        }
        if self.lists.is_empty() {
            // A selection line without a list means nothing to the reader.
            return if has_directive(reply, true) {
                split_directives(reply, true).0
            } else {
                reply.to_string()
            };
        }
        let (mut text, mut selections) = split_directives(reply, false);
        // One selection for several lists of a kind is about the one fetched last.
        let last_of_one_kind = self.lists.len() > 1
            && selections.len() == 1
            && self
                .lists
                .iter()
                .all(|list| list.result.get("kind") == self.lists[0].result.get("kind"));
        for (at, listing) in self.lists.iter().enumerate() {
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
            let chosen = chosen.filter(|_| !last_of_one_kind || at + 1 == self.lists.len());
            let mut selection = match chosen {
                Some(position) => selections.remove(position),
                None => Map::new(),
            };
            // A model often writes the rows out as well. The table says the same.
            if self.lists.len() == 1 {
                written_rows(&mut text, &listing.result, &mut selection);
            }
            if !text.is_empty() {
                text.push_str("\n\n");
            }
            if self.lists.len() > 1 {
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

/// Where a selection begins in a line: the word followed by its JSON object. A strict
/// reading, for when no list was fetched, also wants an object that selects something.
fn directive_at(line: &str, strict: bool) -> Option<usize> {
    line.match_indices(DIRECTIVE).map(|(at, _)| at).find(|&at| {
        let rest = line[at + DIRECTIVE.len()..].trim_start();
        !line[..at].ends_with(|c: char| c.is_alphanumeric())
            && rest.starts_with('{')
            && (!strict
                || selection_in(rest).is_some_and(|selection| {
                    ["rows", "field", "noMatch"]
                        .iter()
                        .any(|key| selection.contains_key(*key))
                }))
    })
}

fn selection_in(text: &str) -> Option<Map<String, Value>> {
    let open = text.find('{')?;
    match serde_json::Deserializer::from_str(&text[open..])
        .into_iter::<Value>()
        .next()
    {
        Some(Ok(Value::Object(selection))) => Some(selection),
        _ => None,
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Line {
    Text,
    Selection,
    /// A code fence around nothing but selections.
    Fence,
}

/// Which lines are selections. A code block is one only if it holds nothing else.
fn classify(lines: &[&str], strict: bool) -> Vec<Line> {
    let fence =
        |line: &str| line.trim_start().starts_with("```") && directive_at(line, strict).is_none();
    let alone = |line: &str| {
        directive_at(line, strict).is_some_and(|at| line[..at].trim_matches(['`', ' ']).is_empty())
    };
    let mut kinds = vec![Line::Text; lines.len()];
    let mut at = 0;
    while at < lines.len() {
        if !fence(lines[at]) {
            if directive_at(lines[at], strict).is_some() {
                kinds[at] = Line::Selection;
            }
            at += 1;
            continue;
        }
        let close = (at + 1..lines.len()).find(|&next| lines[next].trim_start().starts_with("```"));
        let end = close.unwrap_or(lines.len());
        let inside: Vec<usize> = (at + 1..end)
            .filter(|&line| !lines[line].trim().is_empty())
            .collect();
        let only_selections = !inside.is_empty() && inside.iter().all(|&line| alone(lines[line]));
        // A closing fence left over after a selection, with nothing that it opens.
        let stray =
            close.is_none() && inside.is_empty() && at > 0 && kinds[at - 1] == Line::Selection;
        if only_selections || stray {
            kinds[at] = Line::Fence;
            for line in inside {
                kinds[line] = Line::Selection;
            }
            if let Some(close) = close {
                kinds[close] = Line::Fence;
            }
        }
        at = end + 1;
    }
    kinds
}

fn has_directive(reply: &str, strict: bool) -> bool {
    classify(&reply.lines().collect::<Vec<_>>(), strict).contains(&Line::Selection)
}

/// A model that writes a selection without having fetched a list is asked for the call.
pub const CALL_FIRST: &str = "[JAIne] Not written by the user: you wrote a ROWS line but have not called list_repository_items for this message, so there is no table and nothing has been looked up. Call list_repository_items now, then answer.";

impl Listings {
    /// Whether the answer writes rows out with words of its own beside their names, which
    /// the table cannot take the place of.
    pub fn retells_rows(&self, reply: &str) -> bool {
        if self.lists.is_empty() || has_directive(reply, false) {
            return false;
        }
        let titles: Vec<String> = self
            .lists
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
        (!self.lists.is_empty()).then(|| {
            self.finish("Modellen kom inte fram till ett svar. Det här hämtades från 2c8.")
        })
    }

    pub fn lacks_call(&self, reply: &str) -> bool {
        !self.off && self.lists.is_empty() && has_directive(reply, true)
    }
}

/// The text of a draft that is still being written, without a selection line begun.
pub fn visible(draft: &str, lists: bool) -> &str {
    if !lists {
        return draft;
    }
    // The fence that is open, and whether its block holds anything but a selection.
    let (mut fence, mut code) = (None, false);
    let mut start = 0;
    let mut cut = None;
    for line in draft.split_inclusive('\n') {
        let word = line.find("ROWS {");
        if line.trim_start().starts_with("```") && word.is_none() {
            fence = if fence.is_some() { None } else { Some(start) };
            code = false;
        } else if let Some(at) = word
            && !(fence.is_some() && code)
        {
            cut = Some(fence.unwrap_or(start + at));
            break;
        } else if !line.trim().is_empty() {
            code = fence.is_some();
        }
        start += line.len();
    }
    // The word itself may be half written, at the start of the last line.
    let cut = cut.or_else(|| {
        let at = draft.rfind('\n').map_or(0, |at| at + 1);
        let last = draft[at..].trim_start_matches(['`', ' ']);
        (!(fence.is_some() && code) && last.len() > 1 && "ROWS {".starts_with(last)).then_some(at)
    });
    match cut {
        Some(cut) => draft[..cut].trim_end_matches(['`', ' ', '\n']),
        None => draft,
    }
}

fn split_directives(reply: &str, strict: bool) -> (String, Vec<Map<String, Value>>) {
    let lines: Vec<&str> = reply.lines().collect();
    let mut kept = Vec::new();
    let mut selections = Vec::new();
    for (line, kind) in lines.iter().zip(classify(&lines, strict)) {
        match (kind, directive_at(line, strict)) {
            (Line::Selection, Some(at)) => {
                selections.extend(selection_in(&line[at + DIRECTIVE.len()..]));
                let before = line[..at].trim_end_matches(['`', ' ']);
                if !before.is_empty() {
                    kept.push(before);
                }
            }
            (Line::Fence, _) => {}
            _ => kept.push(line),
        }
    }
    (kept.join("\n").trim().to_string(), selections)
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
    // Names in a code block or diagram are part of it.
    if lines
        .iter()
        .any(|line| line.trim_start().starts_with("```"))
    {
        return;
    }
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
        None if rows.len() < titles.len()
            && !["rows", "equals", "contains"]
                .iter()
                .any(|key| selection.contains_key(*key)) =>
        {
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

/// Text that stays in its own cell. Nothing is cut: what was asked for is shown whole.
fn cell(text: &str) -> String {
    let one_line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    one_line.replace('|', "\\|")
}

/// A document's address, whole. A web address can be opened; any other, such as a file
/// path, is shown exactly as 2c8 holds it.
fn link_cell(link: &str) -> String {
    let lower = link.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        let target = link
            .replace(' ', "%20")
            .replace('(', "%28")
            .replace(')', "%29")
            .replace('[', "%5B")
            .replace(']', "%5D")
            .replace('|', "%7C");
        format!("[{target}]({target})")
    } else {
        link.replace(['\r', '\n'], " ").replace('|', "\\|")
    }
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
        listings.take(documents());
        assert_eq!(listings.lists.len(), 1);
        // A type that turned out not to exist is replaced by what was fetched instead.
        let unknown = json!({"kind": "documents", "complete": true, "documentType": "x",
            "matchedType": false, "items": []});
        let mut listings = listed(unknown.to_string());
        listings.take(documents());
        assert_eq!(listings.lists.len(), 1);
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
    }

    #[test]
    fn a_follow_up_still_has_the_rows_that_were_shown() {
        let answer = "Svar.\n\n**2 krav** – hela listan från 2c8\n\n| Nr | Namn | Kopplingar |\n| --- | --- | --- |\n| 1 | A \\| B | nginx, Loggning |\n| 2 | C |  |\n\nMer.";
        let mut room = HISTORY_ROOM;
        let again = for_history(answer, &mut room);
        assert!(again.starts_with("Svar.\n\n**2 krav** – hela listan från 2c8\n\n(JAIne showed"));
        assert!(again.ends_with(
            "\n- Nr: 1; Namn: A | B; Kopplingar: nginx, Loggning\n- Nr: 2; Namn: C\n\nMer."
        ));
        assert!(!again.contains("| ---"));

        let mut room = 60;
        let short = for_history(answer, &mut room);
        assert!(short.contains("- Nr: 1;") && !short.contains("- Nr: 2;"));
        assert!(short.contains("(1 of the rows are not repeated here"));
        assert_eq!(room, 0);

        let own = "| Namn |\n| --- |\n| A |";
        assert_eq!(for_history(own, &mut room), own);
    }

    #[test]
    fn a_list_cut_off_in_the_history_is_said_to_be_incomplete() {
        let rows: String = (1..900).map(|n| format!("\n| Krav nummer {n} |")).collect();
        let answer = format!("**899 krav** – hela listan från 2c8\n\n| Namn |\n| --- |{rows}");
        let stored = crate::sessions::trim_content(&answer);
        assert!(stored.len() < answer.len());
        let again = for_history(&stored, &mut HISTORY_ROOM.clone());
        assert!(again.contains("- Namn: Krav nummer 1\n"));
        assert!(again.contains("The list is longer than what is kept here"));
        assert!(!again.contains("truncated"), "{again}");
        // Every row passed on is a whole one.
        let last = again.lines().rfind(|line| line.starts_with("- ")).unwrap();
        let number: usize = last.rsplit(' ').next().unwrap().parse().unwrap();
        assert!(
            stored.contains(&format!("| Krav nummer {number} |")),
            "{last}"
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
            answer.contains(
                "| Policy A | Policy | [https://x/a%20%281%29.pdf](https://x/a%20%281%29.pdf) |"
            ),
            "{answer}"
        );
        assert!(
            answer.contains("| Mall B | Avtal, Mall | file:///srv/x/Mall%20f%C3%B6r%20b.docx |"),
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
        assert_eq!(visible("Klart.\nROWS {\"rows\"", true), "Klart.");
        assert_eq!(visible("Klart.\nROW", true), "Klart.");
        assert_eq!(visible("ROWS are many.", true), "ROWS are many.");
        assert_eq!(visible("Klart.", true), "Klart.");
    }

    #[test]
    fn an_explicit_whole_list_is_not_narrowed_by_names_written_before_it() {
        let answer = listed(requirements())
            .finish("Alla krav:\n- Loggning\n- Utan märkning\nROWS {\"rows\":\"all\"}");
        assert!(
            answer.contains("**3 krav** – hela listan från 2c8"),
            "{answer}"
        );
    }

    #[test]
    fn a_whole_list_and_a_filtered_one_are_both_shown() {
        let mut listings = listed(documents());
        let mut typed: Value = serde_json::from_str(&documents()).unwrap();
        typed["documentType"] = "Policy".into();
        typed["items"].as_array_mut().unwrap().truncate(1);
        listings.take(typed.to_string());
        let answer = listings.finish("Här.\nROWS {\"rows\":[1]}");
        assert!(answer.contains("**2 dokument** – hela listan"), "{answer}");
        assert!(answer.contains("dokument av typen Policy"), "{answer}");
    }

    #[test]
    fn code_is_left_as_written() {
        let code = "Så här:\n```sql\nSELECT 1;\nROWS {\"rows\":\"all\"}\n```\n```\n| a |\n```";
        for listings in [Listings::new(false), Listings::new(true)] {
            assert!(!listings.lacks_call(code));
            assert_eq!(listings.finish(code), code);
        }
        let literal = "Raden ROWS {…} väljer rader.";
        assert_eq!(Listings::new(true).finish(literal), literal);
        assert_eq!(
            Listings::new(false).finish("ROWS {\"rows\":[1]}"),
            "ROWS {\"rows\":[1]}"
        );
        assert_eq!(visible(code, true), code);
        assert_eq!(visible("ROWS {", false), "ROWS {");
        assert_eq!(for_history(code, &mut HISTORY_ROOM.clone()), code);
        let own = "| Namn | Värde |\n| --- | --- |\n| a | 1 |";
        assert_eq!(for_history(own, &mut HISTORY_ROOM.clone()), own);
        let written = listed(requirements()).finish("Här.");
        let again = for_history(&written, &mut HISTORY_ROOM.clone());
        assert!(
            !again.lines().any(|line| line.starts_with('|')),
            "{written}"
        );
    }
}
