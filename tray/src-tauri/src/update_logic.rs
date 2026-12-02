//! The decisions of the update check that do not need the Tauri runtime: version
//! comparison, which URLs may be opened, the texts, and when to look.

use std::time::{Duration, Instant};

/// The first check is made this long after the app has started.
pub const INITIAL_DELAY: Duration = Duration::from_secs(30);
/// And then this often.
pub const CHECK_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);

/// Only URLs under this prefix are opened, so that nothing a server says can send the
/// user somewhere else.
pub const RELEASES_PREFIX: &str = "https://github.com/janolss/jaine/releases/";
/// The page that is opened when an update cannot be installed by the app.
pub const RELEASES_LATEST_PAGE: &str = "https://github.com/janolss/jaine/releases/latest";

/// What `plugins.updater.pubkey` in `tauri.conf.json` holds until a human has generated the
/// real key (`npm run tauri signer generate`, see the README). Release builds refuse it.
pub const PLACEHOLDER_PUBKEY: &str = "REPLACE_WITH_JAINE_UPDATER_PUBLIC_KEY";

pub fn pubkey_is_placeholder(pubkey: &str) -> bool {
    let pubkey = pubkey.trim();
    pubkey.is_empty() || pubkey == PLACEHOLDER_PUBKEY
}

/// `major.minor.patch` with an optional leading `v`; a pre-release or build suffix is
/// ignored, because the update manifest only names releases.
pub fn parse_version(raw: &str) -> Option<(u64, u64, u64)> {
    let core = raw.trim().trim_start_matches('v');
    let core = core.split(['-', '+']).next()?;
    let mut parts = core.split('.').map(|part| part.parse::<u64>().ok());
    let version = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(version)
}

/// Whether `latest` is newer than `current`. Anything that is not a version is not newer,
/// and older versions are never offered (the stored sessions of a newer agent cannot be
/// read by an older one).
pub fn is_newer(latest: &str, current: &str) -> bool {
    match (parse_version(latest), parse_version(current)) {
        (Some(latest), Some(current)) => latest > current,
        _ => false,
    }
}

pub fn is_allowed_release_url(url: &str) -> bool {
    url.starts_with(RELEASES_PREFIX)
        && !url.contains("..")
        && !url.chars().any(|c| c.is_whitespace() || c == '\\')
}

fn bare(version: &str) -> &str {
    version.trim().trim_start_matches('v')
}

/// The menu row once the update is downloaded and its signature is verified.
pub fn ready_label(version: &str) -> String {
    format!("Starta om och uppdatera till v{}", bare(version))
}

/// The menu row when the app cannot get or install the update itself.
pub fn fallback_label(version: &str) -> String {
    format!("Ny version v{} – öppna release-sidan", bare(version))
}

pub fn notification_text(version: &str, ready: bool) -> String {
    if ready {
        format!(
            "JAIne v{} är nedladdad. Välj \"Starta om och uppdatera\" i menyn.",
            bare(version)
        )
    } else {
        format!(
            "JAIne v{} finns, men kunde inte hämtas automatiskt. Öppna release-sidan i menyn.",
            bare(version)
        )
    }
}

/// Whether a check is due. Nothing is looked up while the user has turned it off, and
/// turning it on again checks at the next opportunity.
pub fn check_is_due(enabled: bool, now: Instant, due: Instant) -> bool {
    enabled && now >= due
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_parsed_and_compared_by_number() {
        assert_eq!(parse_version("v0.5.0"), Some((0, 5, 0)));
        assert_eq!(parse_version("1.12.3"), Some((1, 12, 3)));
        assert_eq!(parse_version("1.2.3-rc.1+b"), Some((1, 2, 3)));
        assert_eq!(parse_version("1.2"), None);
        assert_eq!(parse_version("1.2.3.4"), None);
        assert_eq!(parse_version("latest"), None);
        assert!(is_newer("0.10.0", "0.9.9"));
        assert!(is_newer("v1.0.0", "0.5.0"));
        assert!(!is_newer("0.5.0", "0.5.0"));
        assert!(!is_newer("0.4.9", "0.5.0"));
        assert!(!is_newer("garbage", "0.5.0"));
        assert!(!is_newer("0.6.0", "garbage"));
    }

    #[test]
    fn only_release_pages_of_the_repository_are_opened() {
        assert!(is_allowed_release_url(RELEASES_LATEST_PAGE));
        assert!(is_allowed_release_url(
            "https://github.com/janolss/jaine/releases/tag/v0.6.0"
        ));
        for url in [
            "https://github.com/janolss/jaine/releases",
            "https://github.com/janolss/jaine/issues/1",
            "https://github.com/janolss/jaine/releases/../../evil/x",
            "https://github.com.evil.example/janolss/jaine/releases/latest",
            "http://github.com/janolss/jaine/releases/latest",
            "https://github.com/janolss/jaine-evil/releases/latest",
            "https://github.com/janolss/jaine/releases/x y",
            "file:///etc/passwd",
            "",
        ] {
            assert!(!is_allowed_release_url(url), "{url}");
        }
    }

    #[test]
    fn the_texts_name_the_version() {
        assert_eq!(ready_label("0.6.0"), "Starta om och uppdatera till v0.6.0");
        assert_eq!(ready_label("v0.6.0"), "Starta om och uppdatera till v0.6.0");
        assert_eq!(
            fallback_label("0.6.0"),
            "Ny version v0.6.0 – öppna release-sidan"
        );
        assert!(notification_text("0.6.0", true).contains("v0.6.0"));
        assert!(notification_text("0.6.0", false).contains("release-sidan"));
    }

    #[test]
    fn nothing_is_checked_while_updates_are_off() {
        let now = Instant::now();
        let later = now + Duration::from_secs(1);
        assert!(check_is_due(true, later, now));
        assert!(check_is_due(true, now, now));
        assert!(!check_is_due(true, now, later));
        assert!(!check_is_due(false, later, now));
    }

    #[test]
    fn the_placeholder_key_is_recognised() {
        assert!(pubkey_is_placeholder(PLACEHOLDER_PUBKEY));
        assert!(pubkey_is_placeholder(" "));
        assert!(!pubkey_is_placeholder(
            "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWdu"
        ));
    }

    fn conf() -> serde_json::Value {
        serde_json::from_str(include_str!("../tauri.conf.json")).unwrap()
    }

    /// Release builds set `JAINE_RELEASE_BUILD=1` (the tray CI does for tag builds); the
    /// real public key must then be in `tauri.conf.json`.
    #[test]
    fn a_release_build_needs_the_real_updater_key() {
        let conf = conf();
        let key = conf["plugins"]["updater"]["pubkey"].as_str().unwrap();
        if std::env::var_os("JAINE_RELEASE_BUILD").is_some() {
            assert!(
                !pubkey_is_placeholder(key),
                "plugins.updater.pubkey in tauri.conf.json is still the placeholder; \
                 generate the key with `npm run tauri signer generate` (tray/README.md)"
            );
        }
    }

    #[test]
    fn the_updater_is_configured_for_the_release_page() {
        let conf = conf();
        let updater = &conf["plugins"]["updater"];
        assert_eq!(
            updater["endpoints"][0],
            "https://github.com/janolss/jaine/releases/latest/download/latest.json"
        );
        assert_eq!(updater["windows"]["installMode"], "passive");
        let both: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.updater.conf.json")).unwrap();
        assert_eq!(both["bundle"]["createUpdaterArtifacts"], true);
        assert!(conf["bundle"]["createUpdaterArtifacts"].is_null());
    }

    #[test]
    fn the_app_version_is_the_one_of_the_cargo_package() {
        assert_eq!(conf()["version"], env!("CARGO_PKG_VERSION"));
        let package: serde_json::Value =
            serde_json::from_str(include_str!("../../package.json")).unwrap();
        assert_eq!(package["version"], env!("CARGO_PKG_VERSION"));
    }
}
