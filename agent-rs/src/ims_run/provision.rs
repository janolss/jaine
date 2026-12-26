//! Creating a run's target repository. The agent can only ask for it in a decision;
//! JAIne creates it after the user approved that exact name and those languages.
//! Creating a repository grants no mandate to write in it.

use std::time::Duration;

use serde_json::{Value, json};
use uuid::Uuid;

use super::NewRepository;
use super::gate::{Backend, BackendError};
use super::store::Store;

/// The most repositories one listing returns. A full page cannot prove a name free.
const PAGE: usize = 200;
pub(super) const MAX_NAME: usize = 160;

pub(super) fn valid_locale(code: &str) -> bool {
    written_like_a_locale(code)
        && regions(&code[..2]).is_none_or(|known| known.contains(&&code[3..]))
}

fn written_like_a_locale(code: &str) -> bool {
    let bytes = code.as_bytes();
    bytes.len() == 5
        && bytes[2] == b'_'
        && bytes[..2].iter().all(u8::is_ascii_lowercase)
        && bytes[3..].iter().all(u8::is_ascii_uppercase)
}

/// The countries 2c8 has a language in, for the languages JAIne names. A language and a
/// country that do not go together, such as en_SE, make 2c8 refuse the new repository.
fn regions(language: &str) -> Option<&'static [&'static str]> {
    Some(match language {
        "sv" => &["SE", "FI"],
        "en" => &["GB", "US", "AU", "CA", "IE", "NZ", "ZA", "IN", "SG"],
        "nb" => &["NO"],
        "da" => &["DK"],
        "fi" => &["FI"],
        "de" => &["DE", "AT", "CH", "LU"],
        _ => return None,
    })
}

/// A language the agent wrote with `-` instead of `_` is the same language.
pub(super) fn normalized_locale(code: &str) -> String {
    code.trim().replace('-', "_")
}

/// Names the value that is wrong, so the agent does not have to guess which one.
pub(super) fn locale_error(code: &str) -> String {
    if written_like_a_locale(code)
        && let Some(known) = regions(&code[..2])
    {
        let codes: Vec<String> = known
            .iter()
            .take(2)
            .map(|region| format!("{}_{region}", &code[..2]))
            .collect();
        return format!(
            "\"{code}\" is not a language 2c8 has: {} is written {}. Use the language's own country, not the organisation's",
            language_name(code),
            codes.join(" or ")
        );
    }
    let hint = if code.len() == 2 && code.bytes().all(|b| b.is_ascii_lowercase()) {
        " (the language alone is not enough: add a region, for example en_GB or en_US)"
    } else {
        ""
    };
    format!(
        "\"{code}\" is not a language code{hint}. A language is written like sv_SE: two lowercase letters, an underscore, two uppercase letters"
    )
}

fn language_name(code: &str) -> &str {
    match code.get(..2) {
        Some("sv") => "Svenska",
        Some("en") => "English",
        Some("nb") => "Norsk",
        Some("da") => "Dansk",
        Some("fi") => "Suomi",
        Some("de") => "Deutsch",
        _ => code,
    }
}

/// The agent's `newRepository` argument.
pub(super) fn parse(value: &Value) -> Result<NewRepository, String> {
    let text = |key: &str| {
        value
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|t| !t.is_empty())
    };
    let name = text("name").ok_or("newRepository needs a name")?;
    if name.chars().count() > MAX_NAME || name.chars().any(char::is_control) {
        return Err("the repository name is not usable".into());
    }
    let primary = text("primaryLocale")
        .map(normalized_locale)
        .ok_or("newRepository needs primaryLocale, for example sv_SE")?;
    let secondary = text("secondaryLocale").map(normalized_locale);
    for code in std::iter::once(&primary).chain(secondary.as_ref()) {
        if !valid_locale(code) {
            return Err(locale_error(code));
        }
    }
    Ok(NewRepository {
        name: name.to_owned(),
        secondary_locale: secondary.filter(|code| *code != primary),
        primary_locale: primary,
    })
}

fn row_id(row: &Value) -> Option<String> {
    row.get("uuid")
        .or_else(|| row.get("id"))
        .and_then(Value::as_str)
        .and_then(|id| Uuid::parse_str(id).ok())
        .map(|id| id.to_string())
}

/// The ids of the repositories that have this name, compared without case.
pub(super) async fn named<B: Backend>(
    backend: &B,
    name: &str,
    timeout: Duration,
) -> Result<Vec<String>, String> {
    let rows = repositories(backend, timeout).await?;
    let wanted = name.trim().to_lowercase();
    let found: Vec<String> = rows
        .iter()
        .filter(|row| {
            row.get("name")
                .and_then(Value::as_str)
                .is_some_and(|n| n.trim().to_lowercase() == wanted)
        })
        .filter_map(row_id)
        .collect();
    if found.is_empty() && rows.len() >= PAGE {
        return Err("there are too many repositories to tell whether the name is free".into());
    }
    Ok(found)
}

/// Whether the repository is still in 2c8.
pub(super) async fn exists<B: Backend>(
    backend: &B,
    id: &str,
    timeout: Duration,
) -> Result<bool, String> {
    let rows = repositories(backend, timeout).await?;
    let found = rows.iter().filter_map(row_id).any(|row| row == id);
    if !found && rows.len() >= PAGE {
        return Err("there are too many repositories to tell whether it is gone".into());
    }
    Ok(found)
}

pub(super) async fn verify_target<B: Backend>(
    backend: &B,
    id: &str,
    expected: &str,
    timeout: Duration,
) -> Result<(), String> {
    let rows = repositories(backend, timeout)
        .await
        .map_err(|_| "Repolistan kunde inte hämtas.".to_owned())?;
    let actual = rows
        .iter()
        .find(|row| row_id(row).as_deref() == Some(id))
        .and_then(|row| row["name"].as_str())
        .ok_or_else(|| format!("Repot ”{expected}” hittas inte."))?;
    if actual.trim() != expected.trim() {
        return Err(format!(
            "Repot ”{expected}” heter nu ”{actual}”. Byt tillbaka och välj Fortsätt, eller starta i nytt repo."
        ));
    }
    Ok(())
}

async fn repositories<B: Backend>(backend: &B, timeout: Duration) -> Result<Vec<Value>, String> {
    const FAILED: &str = "the repository list could not be read";
    let list = tokio::time::timeout(
        timeout,
        backend.call(
            "list_repositories",
            json!({"maxResults": PAGE.to_string(), "projection": "SIMPLE"}),
        ),
    )
    .await
    .map_err(|_| FAILED)?
    .map_err(|_| FAILED)?;
    let rows = crate::simple_web::first_array(&list).ok_or(FAILED)?;
    Ok(rows)
}

fn created_id(value: &Value) -> Option<String> {
    [
        "/data/uuid",
        "/data/id",
        "/data/repository/uuid",
        "/data/repositoryId",
        "/repositoryId",
        "/uuid",
    ]
    .iter()
    .find_map(|path| value.pointer(path).and_then(Value::as_str))
    .and_then(|id| Uuid::parse_str(id).ok())
    .map(|id| id.to_string())
}

/// `create_repository` makes the description type in the same call. A repository found
/// after a lost or failed answer is used only if it is there.
async fn described<B: Backend>(backend: &B, id: &str, timeout: Duration) -> bool {
    let listed = tokio::time::timeout(
        timeout,
        backend.call("list_description_types", json!({"repositoryId": id})),
    )
    .await;
    let Ok(Ok(listed)) = listed else { return false };
    ["/data/data", "/data"]
        .iter()
        .find_map(|path| listed.pointer(path).and_then(Value::as_array))
        .into_iter()
        .flatten()
        .filter_map(|entry| entry["titles"].as_object())
        .flat_map(|titles| titles.values())
        .any(|title| matches!(title["title"].as_str(), Some("Beskrivning" | "Description")))
}

/// What the worker does after trying to carry out an approved creation.
pub(super) enum Provisioned {
    /// Nothing was approved.
    Nothing,
    /// The run goes on; the text tells the agent what happened.
    Continue(String),
    /// The run cannot go on; the text tells the user why.
    Block(String),
}

/// Carries out an approved creation. A repository with the name that was free before
/// the call was sent is the one this run made, so a lost answer creates no duplicate.
pub(super) async fn carry_out<B: Backend>(
    store: &Store,
    backend: &B,
    run_id: &str,
    epoch: i64,
    timeout: Duration,
) -> Provisioned {
    let (request, sent) = match store.pending_provision(run_id) {
        Ok(Some(pending)) => pending,
        Ok(None) => return Provisioned::Nothing,
        Err(error) => {
            return Provisioned::Block(format!("Repot kunde inte läsas: {error}"));
        }
    };
    let name = request.name.clone();
    let retry = |why: &str| {
        Provisioned::Block(format!(
            "Repot {name} kunde inte skapas: {why}. Välj Fortsätt."
        ))
    };
    let existing = match named(backend, &name, timeout).await {
        Ok(existing) => existing,
        Err(why) => return retry(&why),
    };
    // A name match alone cannot prove ownership after an interrupted creation.
    let strict = match store.view(run_id) {
        Ok(Some(view)) => view.new_repository_name.is_some(),
        _ => return retry("Repot kunde inte kontrolleras"),
    };
    if strict && !existing.is_empty() {
        return Provisioned::Block(format!(
            "Namnet ”{name}” är upptaget av ett annat repo. Starta i nytt repo med annat namn."
        ));
    }
    let bind = |id: &str, note: String| match store.finish_provision(run_id, epoch, id) {
        Ok(None) => Provisioned::Continue(format!(
            "{note} It grants no write permission: request a write decision for it before changing anything."
        )),
        // The preparation the user approved named the pilot: it may be built now.
        Ok(Some(pilot)) => Provisioned::Continue(format!(
            "{note} The user's approval of the preparation also lets the pilot \"{pilot}\" be built in it: build the pilot now. Do not ask for pilot_write."
        )),
        Err(error) => Provisioned::Block(format!(
            "Repot {name} kunde inte kopplas till körningen: {error}"
        )),
    };
    let created = |id: &str| {
        bind(
            id,
            format!(
                "JAIne created the approved repository {name} (id {id}) and bound it to this run."
            ),
        )
    };
    match (existing.as_slice(), sent) {
        ([], _) => {}
        ([id], true) if described(backend, id, timeout).await => return created(id),
        ([_], true) => {
            return Provisioned::Block(format!(
                "Repot {name} saknar beskrivningstypen Beskrivning/Description. Lägg till den och välj Fortsätt."
            ));
        }
        ([id], false) => {
            if let Err(error) = store.drop_provision(run_id, epoch) {
                return retry(&error.to_string());
            }
            return Provisioned::Continue(format!(
                "The repository name {name} is already taken (id {id}), so nothing was created. Ask the user whether to use that repository, or request another name."
            ));
        }
        _ => {
            return Provisioned::Block(format!("Flera repon heter {name}. Välj ett."));
        }
    }
    if let Err(error) = store.mark_provision_sent(run_id, epoch, true) {
        return retry(&error.to_string());
    }
    // Every decided language, the default first.
    let mut decided = store.decided_languages(run_id).unwrap_or_default();
    if decided.is_empty() {
        decided = std::iter::once(request.primary_locale.clone())
            .chain(request.secondary_locale.clone())
            .collect();
    }
    let languages: Vec<Value> = decided
        .iter()
        .enumerate()
        .map(|(index, code)| {
            let mut language = json!({"name": language_name(code), "locale": code});
            if index == 0 {
                language["default"] = json!(true);
            }
            language
        })
        .collect();
    // A sent creation is always awaited.
    let sent = tokio::time::timeout(
        timeout,
        backend.call(
            "create_repository",
            json!({"name": name, "languages": languages}),
        ),
    )
    .await;
    match sent {
        Ok(Ok(result)) => {
            let id = match created_id(&result) {
                Some(id) => Some(id),
                None if strict => {
                    return Provisioned::Block(format!("2c8 gav inget id för ”{name}”."));
                }
                None => named(backend, &name, timeout)
                    .await
                    .ok()
                    .and_then(|ids| ids.into_iter().next()),
            };
            match id {
                Some(id) => created(&id),
                None => Provisioned::Block(format!(
                    "Repot {name} skapades troligen men saknar id. Välj Fortsätt."
                )),
            }
        }
        // A refusal can come after the repository was made; then it is not made again.
        Ok(Err(BackendError::NotSent(why) | BackendError::Rejected(why))) => {
            match named(backend, &name, timeout).await {
                Ok(ids) if ids.is_empty() => {
                    let _ = store.mark_provision_sent(run_id, epoch, false);
                    retry(&why)
                }
                _ => Provisioned::Block(format!(
                    "Repot {name} blev inte komplett: {why}. Åtgärda och välj Fortsätt."
                )),
            }
        }
        Ok(Err(BackendError::Unknown(_))) | Err(_) => Provisioned::Block(format!(
            "Oklart om repot {name} skapades. Välj Fortsätt för att kontrollera."
        )),
    }
}

#[cfg(test)]
mod locale_tests {
    use super::*;

    #[test]
    fn a_language_is_written_with_its_own_country() {
        for code in ["sv_SE", "en_GB", "en_US", "de_CH", "fr_FR"] {
            assert!(valid_locale(code), "{code}");
        }
        for code in ["en_SE", "sv_GB", "en", "en-GB", "en_gb"] {
            assert!(!valid_locale(code), "{code}");
        }
        assert_eq!(
            locale_error("en_SE"),
            "\"en_SE\" is not a language 2c8 has: English is written en_GB or en_US. Use the language's own country, not the organisation's"
        );
        assert!(locale_error("en").contains("add a region"));
    }
}
