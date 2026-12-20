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
}
