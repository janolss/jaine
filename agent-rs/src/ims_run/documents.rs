//! Which source file belongs to which symbol of a model just written. The agent says which
//! document belongs to which step; JAIne picks the file and links it. A file that cannot be
//! told apart from another is not linked: no link is better than the wrong one.

use std::collections::{BTreeSet, HashSet};

use serde_json::Value;

use super::inventory::{Flow, FlowDocument};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Kind {
    /// A template, form or checklist: a document symbol below the activity.
    Support,
    /// A policy or guideline: a document symbol above the activity.
    Governing,
    /// How the step is done: linked to the activity itself, without a symbol of its own.
    Instruction,
}

#[derive(Debug, PartialEq)]
pub(super) struct Link {
    pub(super) symbol_id: String,
    pub(super) symbol: String,
    /// The source's name in the manifest: its path in the source folder.
    pub(super) file: String,
}

#[derive(Debug, Default, PartialEq)]
pub(super) struct Plan {
    pub(super) links: Vec<Link>,
    /// What the agent has to decide or add, one line each.
    pub(super) open: Vec<String>,
    /// References for the whole flow that are deliberately not linked, for the run's record.
    pub(super) unlinked: Vec<String>,
}

fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

fn split_extension(path: &str) -> (&str, String) {
    let file = file_name(path);
    match file.rsplit_once('.') {
        Some((stem, ext))
            if (1..=5).contains(&ext.len()) && ext.chars().all(|c| c.is_ascii_alphabetic()) =>
        {
            (stem, ext.to_lowercase())
        }
        _ => (file, String::new()),
    }
}

/// The title of the document in 2c8: the file name without its extension.
pub(super) fn title(path: &str) -> &str {
    split_extension(path).0
}

fn words(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
}

/// Phrases that file names write as an abbreviation.
const ABBREVIATED: &[(&[&str], &str)] = &[
    (&["medicinteknisk", "produkt"], "mtp"),
    (&["medicintekniska", "produkter"], "mtp"),
    (&["nationella", "medicinska", "informationssystem"], "nmi"),
];

fn abbreviated(mut all: Vec<String>) -> Vec<String> {
    for (phrase, short) in ABBREVIATED {
        while let Some(at) = all
            .windows(phrase.len())
            .position(|w| w.iter().zip(*phrase).all(|(word, part)| word == part))
        {
            all.splice(at..at + phrase.len(), [short.to_string()]);
        }
    }
    all
}

/// The kind a document is linked as. Its name decides it where it says what it is; otherwise
/// what the agent gave holds.
pub(super) fn kind_for(name: &str, given: &str) -> &'static str {
    match DocumentType::of(name) {
        DocumentType::Template | DocumentType::Checklist | DocumentType::Form => "support",
        DocumentType::Policy | DocumentType::Guideline => "governing",
        DocumentType::Guidance | DocumentType::Instruction | DocumentType::Procedure => {
            "instruction"
        }
        DocumentType::Other => match given.trim() {
            "governing" => "governing",
            "instruction" => "instruction",
            _ => "support",
        },
    }
}

/// The words that name a document, and the numbers of its version and date.
fn name_of(text: &str) -> (BTreeSet<String>, Vec<u64>) {
    let all: Vec<String> = abbreviated(words(text).collect());
    let number = |word: &str| word.chars().all(|c| c.is_ascii_digit());
    let marker = all.iter().position(|word| {
        word == "ver"
            || word == "version"
            || word
                .strip_prefix('v')
                .is_some_and(|n| !n.is_empty() && number(n))
    });
    let mut end = marker.unwrap_or(all.len());
    // A trailing version or date without a marker. A five digit number names a standard.
    while end > 0 && number(&all[end - 1]) && all[end - 1].len() != 5 {
        end -= 1;
    }
    let version = all[end..]
        .iter()
        .filter_map(|word| word.trim_start_matches('v').parse().ok())
        .collect();
    let key = all[..end]
        .iter()
        .filter(|word| {
            !matches!(
                word.as_str(),
                "mall"
                    | "mallen"
                    | "mallar"
                    | "template"
                    | "för"
                    | "i"
                    | "av"
                    | "på"
                    | "om"
                    | "och"
                    | "en"
                    | "ett"
            )
        })
        // Forms of a word meet: "genomförande" and "genomförandet", "regelverket" and "regelverken".
        .map(|word| word.chars().take(7).collect())
        .collect();
    (key, version)
}

/// What kind of document a source file is, from its name.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) enum DocumentType {
    Template,
    Checklist,
    Form,
    Policy,
    Guideline,
    Guidance,
    Instruction,
    Procedure,
    Other,
}

impl DocumentType {
    /// The first word of the file name that names a kind, else template by folder or format.
    pub(super) fn of(path: &str) -> Self {
        words(split_extension(path).0)
            .find_map(|word| match word.as_str() {
                "mall" | "mallen" | "mallar" | "template" => Some(Self::Template),
                "checklista" | "checklist" => Some(Self::Checklist),
                "blankett" | "formulär" | "form" => Some(Self::Form),
                "policy" => Some(Self::Policy),
                "riktlinje" | "riktlinjer" | "guideline" => Some(Self::Guideline),
                "anvisning" | "anvisningar" => Some(Self::Guidance),
                "instruktion" | "instruction" => Some(Self::Instruction),
                "rutin" | "rutinbeskrivning" | "procedure" => Some(Self::Procedure),
                _ => None,
            })
            .unwrap_or_else(|| {
                if super::inventory::deferred(path) {
                    Self::Template
                } else {
                    Self::Other
                }
            })
    }

    fn names(self) -> [&'static str; 4] {
        match self {
            Self::Template => ["Mall", "Template", "Mallar", "Templates"],
            Self::Checklist => ["Checklista", "Checklist", "Checklistor", "Checklists"],
            Self::Form => ["Blankett", "Form", "Blanketter", "Forms"],
            Self::Policy => ["Policy", "Policy", "Policys", "Policies"],
            Self::Guideline => ["Riktlinje", "Guideline", "Riktlinjer", "Guidelines"],
            Self::Guidance => ["Anvisning", "Guidance", "Anvisningar", "Guidance"],
            Self::Instruction => [
                "Instruktion",
                "Instruction",
                "Instruktioner",
                "Instructions",
            ],
            Self::Procedure => ["Rutin", "Procedure", "Rutiner", "Procedures"],
            Self::Other => [
                "Övrigt dokument",
                "Other document",
                "Övriga dokument",
                "Other documents",
            ],
        }
    }

    /// The name of the document type, in Swedish or English.
    pub(super) fn name(self, swedish: bool) -> &'static str {
        self.names()[usize::from(!swedish)]
    }

    /// The name of the saved list of the documents of the type.
    pub(super) fn list_name(self, swedish: bool) -> &'static str {
        self.names()[2 + usize::from(!swedish)]
    }
}

/// The title of a file's document: its name, with the format when another file of the
/// folder has the same name, so that the two are not taken for duplicates.
pub(super) fn title_among(path: &str, files: &[String]) -> String {
    let stem = title(path).to_lowercase();
    let twins = files
        .iter()
        .filter(|file| !archived(file) && title(file).to_lowercase() == stem)
        .count();
    let extension = split_extension(path).1;
    if twins > 1 && !extension.is_empty() {
        format!("{} ({extension})", title(path))
    } else {
        title(path).to_owned()
    }
}

pub(super) fn archived(path: &str) -> bool {
    path.rsplit(['/', '\\']).skip(1).any(|folder| {
        matches!(
            folder.trim().to_lowercase().as_str(),
            "arkiv" | "archive" | "archived" | "ersatta"
        )
    })
}

/// A template is opened to be filled in, so an editable file is preferred; the others are
/// read, so a PDF is.
fn format_rank(extension: &str, kind: Kind) -> u8 {
    let editable = matches!(
        extension,
        "docx" | "dotx" | "doc" | "dot" | "xlsx" | "xltx" | "xls" | "pptx" | "potx"
    );
    match (kind, extension == "pdf", editable) {
        (Kind::Support, _, true) => 2,
        (Kind::Support, true, _) => 1,
        (_, true, _) => 2,
        (_, _, true) => 1,
        _ => 0,
    }
}

/// The one file a reference means, in its newest version; `None` when no file or several
/// different documents answer to it.
pub(super) fn find_file<'a>(reference: &str, kind: Kind, files: &'a [String]) -> Option<&'a str> {
    let (wanted, _) = name_of(split_extension(reference).0);
    if wanted.is_empty() {
        return None;
    }
    let named: Vec<(&str, BTreeSet<String>, Vec<u64>)> = files
        .iter()
        .filter(|file| !archived(file))
        .map(|file| {
            let (key, version) = name_of(split_extension(file).0);
            (file.as_str(), key, version)
        })
        .collect();
    let mut found: Vec<_> = named.iter().filter(|(_, key, _)| *key == wanted).collect();
    if found.is_empty() {
        found = named
            .iter()
            .filter(|(file, key, _)| {
                wanted.is_subset(key)
                    && (wanted.len() > 1
                        // One word says enough only for a template among the templates.
                        || (kind == Kind::Support
                            && wanted.iter().all(|word| word.chars().count() >= 4)
                            && super::inventory::deferred(file)))
            })
            .collect();
    }
    // A symbol may be named more fully than the template it stands for.
    if found.is_empty() && kind == Kind::Support {
        found = named
            .iter()
            .filter(|(file, key, _)| {
                key.len() > 1 && key.is_subset(&wanted) && super::inventory::deferred(file)
            })
            .collect();
    }
    if found
        .iter()
        .map(|(_, key, _)| key)
        .collect::<HashSet<_>>()
        .len()
        != 1
    {
        return None;
    }
    found
        .into_iter()
        .max_by_key(|(file, _, version)| {
            (version.clone(), format_rank(&split_extension(file).1, kind))
        })
        .map(|(file, _, _)| *file)
}

struct Placed<'a> {
    title: &'a str,
    symbol_id: &'a str,
    object_type: &'a str,
    place: &'a str,
}

fn placed(written: &Value) -> Vec<Placed<'_>> {
    written
        .pointer("/data/placed")
        .or_else(|| written.get("placed"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|p| {
            Some(Placed {
                title: p["title"].as_str()?,
                symbol_id: p["symbolId"].as_str()?,
                object_type: p["objectType"].as_str()?,
                place: p["kind"].as_str().unwrap_or_default(),
            })
        })
        .collect()
}

/// The words of a step or a title, cut so that their forms meet: "upprättas" and "Upprätta".
fn stems(text: &str) -> HashSet<String> {
    words(text)
        .filter(|word| {
            word.chars().count() > 2
                && !matches!(
                    word.as_str(),
                    "och"
                        | "eller"
                        | "att"
                        | "som"
                        | "med"
                        | "för"
                        | "till"
                        | "den"
                        | "det"
                        | "the"
                        | "and"
                )
        })
        .map(|word| word.chars().take(5).collect())
        .collect()
}

/// The activity a step of the inventoried flow became: the one whose title shares the most
/// words with it. Most words of the shorter of the two must be shared, so that the step
/// "Testa" finds "Testa systemkrav", and no other activity may do as well.
fn activity_of<'a, 'b>(step: &str, activities: &'b [&'a Placed<'a>]) -> Option<&'b Placed<'a>> {
    // What a step says in parentheses explains it; the activity is named after the rest.
    let head = step.split('(').next().unwrap_or(step);
    let step = stems(head);
    let mut scored: Vec<(f64, &Placed)> = activities
        .iter()
        .map(|activity| {
            let title = stems(activity.title);
            let shared = title.intersection(&step).count();
            let shorter = title.len().min(step.len()).max(1);
            // Between two that share as much, the one with fewer other words is nearer.
            let nearness = shared as f64 / title.len().max(step.len()).max(1) as f64;
            (
                if shared as f64 / shorter as f64 >= 0.6 {
                    nearness
                } else {
                    0.0
                },
                *activity,
            )
        })
        .filter(|(score, _)| *score > 0.0)
        .collect();
    scored.sort_by(|a, b| b.0.total_cmp(&a.0));
    match scored.as_slice() {
        [(score, activity), rest @ ..]
            if rest
                .iter()
                .all(|(other, a)| other < score || a.symbol_id == activity.symbol_id) =>
        {
            Some(activity)
        }
        _ => None,
    }
}

/// The links for a model just written, from what was placed on it, the documents its flow
/// refers to and the files of the source folder.
pub(super) fn plan(written: &Value, flow: Option<&Flow>, files: &[String]) -> Plan {
    let placed = placed(written);
    let documents: &[FlowDocument] = flow.map_or(&[], |flow| &flow.documents);
    let mut plan = Plan::default();
    let mut seen = HashSet::new();
    let mut drawn: HashSet<&str> = HashSet::new();
    let mut link = |plan: &mut Plan, symbol: &Placed, file: &str| {
        if seen.insert((symbol.symbol_id.to_owned(), file.to_owned())) {
            plan.links.push(Link {
                symbol_id: symbol.symbol_id.to_owned(),
                symbol: symbol.title.to_owned(),
                file: file.to_owned(),
            });
        }
    };

    for symbol in placed.iter().filter(|p| p.object_type == "core_document") {
        let kind = if symbol.place == "controlledBy" {
            Kind::Governing
        } else {
            Kind::Support
        };
        let (name, _) = name_of(symbol.title);
        let referred: Vec<&FlowDocument> = documents
            .iter()
            .filter(|document| document.kind != "instruction")
            .filter(|document| {
                let (other, _) = name_of(&document.name);
                !name.is_empty() && (name.is_subset(&other) || other.is_subset(&name))
            })
            .collect();
        drawn.extend(referred.iter().map(|document| document.name.as_str()));
        let file = find_file(symbol.title, kind, files).or_else(|| match referred.as_slice() {
            [one] => find_file(&one.name, kind, files),
            _ => None,
        });
        match file {
            Some(file) => link(&mut plan, symbol, file),
            None => plan.open.push(format!(
                "No single source file for the document \"{}\" (symbolId {}).",
                symbol.title, symbol.symbol_id
            )),
        }
    }

    let activities: Vec<&Placed> = placed
        .iter()
        .filter(|p| p.object_type == "activity")
        .collect();
    let process = placed.iter().find(|p| p.object_type == "process");
    for document in documents {
        let kind = match document.kind.as_str() {
            "instruction" => Kind::Instruction,
            "governing" => Kind::Governing,
            _ => Kind::Support,
        };
        // Without a step only a policy or guideline is linked, to the process itself. The
        // rest are mostly lists of related documents, which would bury the model in links.
        if document.step.is_empty() {
            if drawn.contains(document.name.as_str()) {
                continue;
            }
            match (kind, find_file(&document.name, kind, files), process) {
                (Kind::Governing, Some(file), Some(symbol)) => link(&mut plan, symbol, file),
                _ => plan.unlinked.push(document.name.clone()),
            }
            continue;
        }
        if kind != Kind::Instruction {
            if !drawn.contains(document.name.as_str()) {
                plan.open.push(format!(
                    "The source refers to \"{}\" at the step \"{}\" but it is not on the model: add it with {} and link_document if it belongs to a step.",
                    document.name,
                    document.step,
                    if kind == Kind::Governing {
                        "set_activity_controls"
                    } else {
                        "set_activity_used_by"
                    }
                ));
            }
            continue;
        }
        let Some(file) = find_file(&document.name, kind, files) else {
            plan.open.push(format!(
                "No single source file for the instruction \"{}\".",
                document.name
            ));
            continue;
        };
        match activity_of(&document.step, &activities) {
            Some(symbol) => link(&mut plan, symbol, file),
            None => plan.open.push(format!(
                "Link the instruction with relativePath {} to the activity that does the step \"{}\".",
                serde_json::json!(file),
                document.step
            )),
        }
    }
    plan
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn files() -> Vec<String> {
        [
            "Utveckla/Mall GSPR checklista ver 1.0 20230101.docx",
            "Utveckla/Mall GSPR checklista ver 1.1 20240101.docx",
            "Utveckla/Mall GSPR checklista ver 1.1 20240101.pdf",
            "Arkiv/Mall GSPR checklista ver 2.0.docx",
            "Stöd/Policy Informationssäkerhet v1.0 2025-10-30.docx",
            "Stöd/Policy Informationssäkerhet v1.0 2025-10-30.pdf",
            "Stöd/Instruktion Klassning v1.1.pdf",
            "Stöd/Mall Avtal kund.docx",
            "Stöd/Mall Avtal leverantör.docx",
            "Stöd/Mall för säkerhetsmeddelande FSN ver 1.0.docx",
        ]
        .map(String::from)
        .into()
    }

    #[test]
    fn a_reference_means_the_newest_version_in_the_format_of_its_kind() {
        let files = files();
        for reference in ["GSPR", "Mall GSPR checklista", "GSPR checklista"] {
            assert_eq!(
                find_file(reference, Kind::Support, &files),
                Some("Utveckla/Mall GSPR checklista ver 1.1 20240101.docx"),
                "{reference}"
            );
        }
        assert_eq!(
            find_file("Policy Informationssäkerhet", Kind::Governing, &files),
            Some("Stöd/Policy Informationssäkerhet v1.0 2025-10-30.pdf")
        );
    }

    #[test]
    fn a_symbol_may_say_more_than_the_name_of_its_template() {
        assert_eq!(
            find_file(
                "Säkerhetsmeddelande till marknaden – FSN",
                Kind::Support,
                &files()
            ),
            Some("Stöd/Mall för säkerhetsmeddelande FSN ver 1.0.docx")
        );
    }

    #[test]
    fn a_file_name_gives_the_type_and_twins_keep_their_format_in_the_title() {
        let of = |name: &str| DocumentType::of(name).name(true);
        assert_eq!(of("Stöd/Mall GSPR checklista v1.docx"), "Mall");
        assert_eq!(of("Stöd/Anvisning Krav.pdf"), "Anvisning");
        assert_eq!(of("Mallar/Intyg.docx"), "Mall");
        assert_eq!(of("Stöd/Delegationsordning.pdf"), "Övrigt dokument");
        let files = files();
        assert_eq!(
            title_among(
                "Stöd/Policy Informationssäkerhet v1.0 2025-10-30.pdf",
                &files
            ),
            "Policy Informationssäkerhet v1.0 2025-10-30 (pdf)"
        );
        assert_eq!(
            title_among("Stöd/Instruktion Klassning v1.1.pdf", &files),
            "Instruktion Klassning v1.1"
        );
    }

    #[test]
    fn the_name_decides_the_kind_and_abbreviations_are_understood() {
        assert_eq!(kind_for("Anvisning Krav", "governing"), "instruction");
        assert_eq!(kind_for("Mall Testrapport", "instruction"), "support");
        assert_eq!(kind_for("Policy Säkerhet", "support"), "governing");
        assert_eq!(kind_for("Delegationsordningen", "governing"), "governing");
        let files = ["a/Anvisning Produktframtagning MTP v1.1 2025-11-26.pdf".to_owned()];
        assert_eq!(
            find_file(
                "Anvisning Produktframtagning medicinteknisk produkt",
                Kind::Instruction,
                &files
            ),
            Some(files[0].as_str())
        );
    }

    #[test]
    fn small_words_and_word_endings_do_not_hide_a_file() {
        let files = [
            "m/Instruktion för genomförandet av riskanalys ver 1 91 20240604.pdf".to_owned(),
            "m/Anvisning Dokumenthantering Ineras ledningssystem v3.2 2026-04-20.pdf".to_owned(),
            "m/Instruktion Revision enligt medicintekniska regelverken v3.0 2025-11-20.pdf"
                .to_owned(),
        ];
        let found = |name: &str| find_file(name, Kind::Instruction, &files);
        assert_eq!(
            found("Instruktion Genomförande av riskanalys"),
            Some(files[0].as_str())
        );
        assert_eq!(
            found("Anvisning Dokumenthantering i Ineras ledningssystem"),
            Some(files[1].as_str())
        );
        assert_eq!(
            found("Instruktion Revision enligt medicintekniska regelverket"),
            Some(files[2].as_str())
        );
        assert_eq!(found("Instruktion Revision av ekonomi"), None);
    }

    #[test]
    fn a_short_step_finds_its_activity_unless_two_could_be_it() {
        let activity = |title: &'static str, id: &'static str| Placed {
            title,
            symbol_id: id,
            object_type: "activity",
            place: "",
        };
        let all = [
            activity("Testa systemkrav", "t"),
            activity("Analysera behov", "a"),
            activity("Analysera risker", "r"),
        ];
        let activities: Vec<&Placed> = all.iter().collect();
        let found = |step: &str| activity_of(step, &activities).map(|a| a.symbol_id);
        assert_eq!(found("Testa (inom systemtest)"), Some("t"));
        assert_eq!(found("Analysera risker"), Some("r"));
        assert_eq!(found("Analysera"), None);
        assert_eq!(found("Frysa"), None);
    }

    #[test]
    fn nothing_is_linked_when_the_file_cannot_be_told() {
        let files = files();
        assert_eq!(find_file("Avtal", Kind::Support, &files), None);
        assert_eq!(find_file("Riskanalys", Kind::Support, &files), None);
        assert_eq!(find_file("Klassning", Kind::Governing, &files), None);
        assert_eq!(find_file("", Kind::Support, &files), None);
    }

    #[test]
    fn documents_go_to_their_symbols_and_instructions_to_the_activity() {
        let written = json!({"data": {"placed": [
            {"title": "Säkerställa produktkrav", "objectType": "process", "symbolId": "p"},
            {"title": "Klassificera information", "objectType": "activity", "symbolId": "a1"},
            {"title": "Säkerställa GSPR", "objectType": "activity", "symbolId": "a2"},
            {"title": "GSPR", "objectType": "core_document", "symbolId": "d1", "kind": "usedBy"},
        ]}});
        let document = |name: &str, step: &str, kind: &str| FlowDocument {
            name: name.into(),
            step: step.into(),
            kind: kind.into(),
        };
        let flow = Flow {
            id: "f".into(),
            name: "Krav".into(),
            start: "a".into(),
            end: "b".into(),
            steps: vec![],
            roles: vec![],
            section: String::new(),
            documents: vec![
                document("Mall GSPR checklista", "Säkerställa GSPR", "support"),
                document(
                    "Instruktion Klassning",
                    "Klassificera information enligt instruktionen",
                    "instruction",
                ),
                document("Policy Informationssäkerhet", "", "governing"),
                document("Instruktion Klassning", "Något helt annat", "instruction"),
                document("Instruktion Klassning", "", "instruction"),
            ],
        };
        let plan = plan(&written, Some(&flow), &files());
        let linked: Vec<(&str, &str)> = plan
            .links
            .iter()
            .map(|l| (l.symbol_id.as_str(), title(&l.file)))
            .collect();
        assert_eq!(
            linked,
            [
                ("d1", "Mall GSPR checklista ver 1.1 20240101"),
                ("a1", "Instruktion Klassning v1.1"),
                ("p", "Policy Informationssäkerhet v1.0 2025-10-30"),
            ]
        );
        assert_eq!(plan.open.len(), 1, "{:?}", plan.open);
        assert!(plan.open[0].contains("Något helt annat"));
        assert_eq!(plan.unlinked, ["Instruktion Klassning"]);
    }
}
