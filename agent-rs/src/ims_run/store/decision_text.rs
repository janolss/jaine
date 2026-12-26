//! The words of the plan's own decisions. JAIne writes the title, the question and what yes
//! and no do, so that they are the same in every run; the agent writes only the sections
//! under them. The repository is shown by the run's window and is not repeated here.

pub(super) struct Standard {
    pub(super) title: &'static str,
    pub(super) lead: String,
}

fn lead(question: String, yes: &str, no: &str) -> String {
    format!("{question}\nJa: {yes}\nNej: {no}")
}

/// The title and the question with what yes and no do, for a decision of the plan.
pub(super) fn standard(
    purpose: &str,
    pilot: Option<&str>,
    new_repository: Option<&str>,
) -> Option<Standard> {
    let pilot = pilot.map(str::trim).filter(|p| !p.is_empty());
    let (title, lead) = match purpose {
        "preparation_review" => (
            "Förberedelser",
            // With the pilot named, the yes also lets it be built.
            match (new_repository, pilot) {
                (Some(name), Some(pilot)) => lead(
                    format!(
                        "Godkänner du förberedelserna, att repot {name} skapas och att piloten \"{pilot}\" byggs?"
                    ),
                    "repot skapas och piloten byggs. Inga andra modeller skapas.",
                    "underlaget ändras efter din kommentar och du får frågan igen.",
                ),
                (None, Some(pilot)) => lead(
                    format!("Godkänner du förberedelserna och att piloten \"{pilot}\" byggs?"),
                    "piloten byggs. Inga andra modeller skapas.",
                    "underlaget ändras efter din kommentar och du får frågan igen.",
                ),
                (Some(name), None) => lead(
                    format!("Godkänner du förberedelserna och att repot {name} skapas?"),
                    "repot skapas och piloten planeras.",
                    "underlaget ändras efter din kommentar och du får frågan igen.",
                ),
                (None, None) => lead(
                    "Godkänner du förberedelserna?".into(),
                    "piloten planeras.",
                    "underlaget ändras efter din kommentar och du får frågan igen.",
                ),
            },
        ),
        "pilot_write" => (
            "Skrivmandat för piloten",
            lead(
                match pilot {
                    Some(pilot) => format!("Får piloten \"{pilot}\" byggas?"),
                    None => "Får piloten byggas?".into(),
                },
                "pilotmodellen byggs. Inga andra modeller skapas.",
                "inget skrivs. Förslaget ändras efter din kommentar.",
            ),
        ),
        "pilot_review" => (
            "Granskning av piloten",
            lead(
                match pilot {
                    Some(pilot) => format!(
                        "Godkänner du piloten \"{pilot}\" och att resten av ledningssystemet byggs likadant?"
                    ),
                    None => {
                        "Godkänner du piloten och att resten av ledningssystemet byggs likadant?"
                            .into()
                    }
                },
                "övriga processer och översikter byggs en i taget enligt piloten.",
                "piloten ändras efter din kommentar och du får granska den igen.",
            ),
        ),
        "build_write" => (
            "Skrivmandat för bygget",
            lead(
                "Får resten av ledningssystemet byggas?".into(),
                "övriga processer och översikter byggs en i taget.",
                "inget mer byggs. Planen ändras efter din kommentar.",
            ),
        ),
        "delivery_review" => (
            "Leverans",
            lead(
                "Godkänner du leveransen av ledningssystemet?".into(),
                "körningen avslutas som levererad.",
                "det du anger rättas och du får frågan igen.",
            ),
        ),
        _ => return None,
    };
    Some(Standard { title, lead })
}

/// A section heading: a line that is all bold, such as `**Omfattning**`.
fn heading(line: &str) -> Option<&str> {
    let line = line.trim();
    line.strip_prefix("**")
        .and_then(|rest| rest.strip_suffix("**"))
        .map(str::trim)
        .filter(|inner| !inner.is_empty() && !inner.contains("**"))
}

/// Whether a section only names the repository the run writes to.
fn about_the_repository(name: &str) -> bool {
    let name = name.trim_end_matches(':').trim().to_lowercase();
    name.contains("målrepo")
        || name.contains("mål-repo")
        || name.contains("target repo")
        || matches!(
            name.as_str(),
            "repo" | "repot" | "repository" | "repositoryt"
        )
}

/// The agent's sections: what comes before the first heading (its own question and yes or
/// no) and a section about the repository are left out. A text without headings is kept.
pub(super) fn sections(summary: &str) -> String {
    let lines: Vec<&str> = summary.lines().collect();
    let Some(first) = lines.iter().position(|line| heading(line).is_some()) else {
        return summary.trim().to_owned();
    };
    let mut kept: Vec<&str> = Vec::new();
    let mut skipping = false;
    for line in &lines[first..] {
        if let Some(name) = heading(line) {
            skipping = about_the_repository(name);
        }
        if !skipping {
            kept.push(line);
        }
    }
    kept.join("\n").trim().to_owned()
}

/// The words of a line without bullet, bold or quote marks, in lower case.
fn plain(line: &str) -> String {
    line.replace(['*', '_', '`', '"', '”', '“'], "")
        .trim_start_matches(|c: char| c.is_whitespace() || matches!(c, '-' | '•' | '>' | '#'))
        .to_lowercase()
}

/// Whether the text speaks of an answer that no button has. `yes_no`: the buttons are yes and
/// no, so those words are theirs; otherwise the buttons have labels of their own.
pub(crate) fn names_an_answer(text: &str, yes_no: bool) -> bool {
    let text = plain(text);
    let words: Vec<&str> = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    let other = words
        .iter()
        .any(|word| *word == "antingen" || *word == "either" || word.starts_with("alternativ"))
        || words
            .windows(2)
            .any(|pair| matches!(pair[0], "option" | "val") && pair[1].len() == 1);
    let yes_or_no = words
        .iter()
        .any(|word| matches!(*word, "ja" | "nej" | "yes"))
        || words.windows(2).any(|pair| pair == ["if", "no"])
        || [
            "om du godkänner",
            "om du inte godkänner",
            "om du avvisar",
            "if you approve",
            "if you decline",
            "if you reject",
        ]
        .iter()
        .any(|phrase| text.contains(phrase));
    other || (!yes_no && yes_or_no)
}

/// Whether a line is one way among several: `A) …`, `(b) …`, `1. Ja …`.
fn is_listed_choice(line: &str) -> bool {
    let line = line.trim_start_matches('(');
    let mut chars = line.chars();
    matches!(
        (chars.next(), chars.next()),
        (Some('a'..='d'), Some(')' | ':'))
    )
}

/// The agent's text without the answers that no button has, so that the text never presents
/// other ways to go on than the buttons do.
pub(crate) fn without_other_answers(text: &str, yes_no: bool) -> String {
    let mut kept: Vec<String> = Vec::new();
    let mut skipping = false;
    for line in text.replace("\\n", "\n").lines() {
        let words = plain(line);
        if let Some(name) = heading(line) {
            let name = name.to_lowercase();
            skipping = names_an_answer(&name, yes_no)
                || name.starts_with("val")
                || name.contains("choice");
            if skipping {
                continue;
            }
        }
        if skipping || is_listed_choice(&words) {
            continue;
        }
        // A line that starts with an answer is about it to its end.
        let start: String = words.chars().take(24).collect();
        if !words.is_empty() && names_an_answer(&start, yes_no) {
            continue;
        }
        let rest: String = line
            .split_inclusive(". ")
            .flat_map(|part| part.split_inclusive("? "))
            .filter(|sentence| !names_an_answer(sentence, yes_no))
            .collect();
        if !rest.trim().is_empty() || line.trim().is_empty() {
            kept.push(rest.trim_end().to_owned());
        }
    }
    let mut out = kept.join("\n");
    while out.contains("\n\n\n") {
        out = out.replace("\n\n\n", "\n\n");
    }
    out.trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_agent_keeps_its_sections_and_jaine_asks_the_question() {
        let summary = "Får jag bygga resten med det godkända pilotmandatet?\n\nOm du godkänner: allt byggs.\n\n**Omfattning**\n- 33 detaljflöden\n\n**Målrepo**\n- T7-5 (ny, tomt)\n\n**Vad som inte skapas nu**\n- Inget annat";
        assert_eq!(
            sections(summary),
            "**Omfattning**\n- 33 detaljflöden\n\n**Vad som inte skapas nu**\n- Inget annat"
        );
        let build = standard("build_write", None, None).unwrap();
        assert_eq!(build.title, "Skrivmandat för bygget");
        assert!(
            build
                .lead
                .starts_with("Får resten av ledningssystemet byggas?\nJa: ")
        );
        assert!(!build.lead.contains("mandat"));
        let pilot = standard("pilot_write", Some("Genomföra försäljning"), None).unwrap();
        assert!(
            pilot
                .lead
                .starts_with("Får piloten \"Genomföra försäljning\" byggas?")
        );
        let preparation = standard("preparation_review", None, Some("T7-6")).unwrap();
        assert!(preparation.lead.contains("att repot T7-6 skapas"));
        let both = standard("preparation_review", Some("Sälja uppdrag"), Some("T7-6")).unwrap();
        assert!(both.lead.starts_with(
            "Godkänner du förberedelserna, att repot T7-6 skapas och att piloten \"Sälja uppdrag\" byggs?\nJa: repot skapas och piloten byggs."
        ));
        assert!(standard("unknown", None, None).is_none());
    }

    #[test]
    fn a_text_without_sections_is_kept() {
        assert_eq!(sections("  Bara en rad.  "), "Bara en rad.");
        assert_eq!(sections("Fråga?\n\n**Repo:**\n- T7-5"), "");
    }

    #[test]
    fn the_text_presents_no_other_answers_than_the_buttons() {
        let summary = "Kartan stämmer inte med modellerna.\n\n**Omfattning**\n- Registret säger en sak\n\n**Om ja** (rekommenderat): kartan byggs; registret lämnas.\n**Om nej**: modellerna justeras.\n\n**Alternativ**\n- Följ modellerna\n- Följ registret\n\n**Underlag**\n- Sales Practice. Alternativ A är enklast.\n- A) följ registret\nSvara ja eller nej.";
        assert_eq!(
            without_other_answers(summary, false),
            "Kartan stämmer inte med modellerna.\n\n**Omfattning**\n- Registret säger en sak\n\n**Underlag**\n- Sales Practice."
        );
        // With yes and no on the buttons those words stay; other ways do not.
        let asked =
            "Ska kartan byggas?\nJa: den byggs.\nNej: inget skrivs.\nAlternativ B: något annat.";
        assert_eq!(
            without_other_answers(asked, true),
            "Ska kartan byggas?\nJa: den byggs.\nNej: inget skrivs."
        );
    }
}
