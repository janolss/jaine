//! The languages an approved decision settled for a run. From then on every step that
//! touches the target repository checks that it has all of them, however many they are,
//! with the first one as its default.

use std::time::Duration;

use serde_json::{Value, json};

use super::gate::Backend;

const PAGE: usize = 200;

/// The language behind a code such as `sv_SE` or a name such as `Svenska`. 2c8 tells a
/// repository's languages by name, so the country of a code cannot be compared.
fn key(label: &str) -> String {
    let label = label.trim().to_lowercase();
    let known = match label.as_str() {
        "svenska" | "swedish" => "sv",
        "english" | "engelska" => "en",
        "norsk" | "norska" | "norwegian" | "nb" | "nn" | "no" => "nb",
        "dansk" | "danska" | "danish" => "da",
        "suomi" | "finska" | "finnish" => "fi",
        "deutsch" | "tyska" | "german" => "de",
        "français" | "franska" | "french" => "fr",
        "español" | "spanska" | "spanish" => "es",
        _ => "",
    };
    if !known.is_empty() {
        return known.to_owned();
    }
    match label.split_once(['_', '-']) {
        Some((language, _)) if language.len() == 2 => key(language),
        _ => label,
    }
}

fn keys(row: &Value) -> Vec<String> {
    match row {
        Value::String(label) => vec![key(label)],
        row => ["locale", "code", "iso", "name", "title"]
            .iter()
            .filter_map(|field| row[*field].as_str())
            .map(key)
            .collect(),
    }
}

/// Whether two lists of decided languages say the same, the default first.
pub(super) fn same(a: &[String], b: &[String]) -> bool {
    let all = |list: &[String]| {
        list.iter()
            .map(|l| key(l))
            .collect::<std::collections::BTreeSet<_>>()
    };
    all(a) == all(b) && a.first().map(|l| key(l)) == b.first().map(|l| key(l))
}

/// Whether two labels, such as `sv_SE` and `Svenska`, name the same language.
pub(super) fn same_language(a: &str, b: &str) -> bool {
    key(a) == key(b)
}

/// What the repository's language rows lack of the decided languages.
pub(super) fn check(decided: &[String], rows: &[Value]) -> Result<(), String> {
    let missing: Vec<&str> = decided
        .iter()
        .filter(|want| !rows.iter().any(|row| keys(row).contains(&key(want))))
        .map(String::as_str)
        .collect();
    if !missing.is_empty() {
        return Err(format!(
            "Repot saknar språken {}. Beslutade: {}.",
            missing.join(", "),
            decided.join(", ")
        ));
    }
    let default = rows
        .iter()
        .find(|row| row["defaultLanguage"] == true || row["default"] == true);
    match (decided.first(), default) {
        (Some(first), Some(row)) if !keys(row).contains(&key(first)) => {
            Err(format!("Repots huvudspråk är inte {first}."))
        }
        (Some(_), None) => Err("Repots huvudspråk kan inte kontrolleras.".to_string()),
        _ => Ok(()),
    }
}

/// Reads all of the repository's languages. A repository that cannot be read gives an error.
pub(super) async fn rows<B: Backend>(
    backend: &B,
    repository: &str,
    timeout: Duration,
) -> Result<Vec<Value>, String> {
    const UNREAD: &str = "Repots språk kunde inte läsas.";
    let mut rows: Vec<Value> = Vec::new();
    loop {
        let args = json!({"repositoryId": repository, "startAt": rows.len(), "maxResults": PAGE});
        let read = tokio::time::timeout(timeout, backend.call("list_languages", args))
            .await
            .map_err(|_| UNREAD)?
            .map_err(|_| UNREAD)?;
        let page = crate::simple_web::first_array(&read).ok_or(UNREAD)?;
        let total = read
            .get("total")
            .or_else(|| read.pointer("/data/total"))
            .and_then(Value::as_u64);
        let more = !page.is_empty()
            && total.is_some_and(|total| ((rows.len() + page.len()) as u64) < total);
        rows.extend(page.iter().cloned());
        if !more {
            return Ok(rows);
        }
    }
}

/// Reads all of the repository's languages and checks them. A repository that cannot be
/// read does not pass.
pub(super) async fn verify<B: Backend>(
    backend: &B,
    repository: &str,
    decided: &[String],
    timeout: Duration,
) -> Result<(), String> {
    if decided.is_empty() {
        return Ok(());
    }
    check(decided, &rows(backend, repository, timeout).await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn every_decided_language_has_to_be_there_with_the_first_as_default() {
        let repository = vec![
            json!({"name": "English", "defaultLanguage": true, "iso": null}),
            json!({"name": "Svenska"}),
        ];
        assert!(check(&list(&["en_US", "sv_SE"]), &repository).is_ok());
        assert!(
            check(&list(&["en_US", "sv_SE", "de_DE"]), &repository)
                .unwrap_err()
                .contains("de_DE")
        );
        assert!(
            check(&list(&["sv_SE", "en_US"]), &repository)
                .unwrap_err()
                .contains("huvudspråk")
        );
        assert!(
            check(
                &list(&["sv_SE", "en_US"]),
                &[json!({"name": "Svenska", "defaultLanguage": true})]
            )
            .unwrap_err()
            .contains("en_US")
        );
        assert!(same(
            &list(&["sv_SE", "en_US", "fi_FI"]),
            &list(&["sv_SE", "fi_FI", "en_GB"])
        ));
        assert!(!same(&list(&["sv_SE", "en_US"]), &list(&["sv_SE"])));
        assert!(!same(
            &list(&["sv_SE", "en_US"]),
            &list(&["en_US", "sv_SE"])
        ));
    }
}
