//! "A new version is out": asks GitHub for the newest release, only when the user wants it (the
//! setting, off by default, or the "Check now" button). Nothing is downloaded or installed.
use std::time::Duration;

const LATEST_URL: &str = "https://api.github.com/repos/frenzyali/rust-vp/releases/latest";
const RELEASE_PAGE: &str = "https://github.com/frenzyali/rust-vp/releases/tag/";
/// The automatic check runs at most this often (seconds).
const CHECK_EVERY: u64 = 24 * 60 * 60;

/// The version this build is.
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");

/// `v1.2.3` or `1.2.3` as numbers; anything else (other tags, suffixes) is not a version.
pub fn parse_version(tag: &str) -> Option<[u64; 3]> {
    let mut parts = tag.strip_prefix('v').unwrap_or(tag).split('.');
    let mut next = || {
        let part = parts.next()?;
        if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        part.parse::<u64>().ok()
    };
    let version = [next()?, next()?, next()?];
    parts.next().is_none().then_some(version)
}

/// Whether `tag` is a version newer than this build.
pub fn is_newer(tag: &str) -> bool {
    matches!((parse_version(tag), parse_version(CURRENT)), (Some(new), Some(now)) if new > now)
}

/// Whether the automatic check is due (`last` and `now` in seconds since 1970). A clock that was
/// set back counts as due.
pub fn is_due(last: u64, now: u64) -> bool {
    now < last || now - last >= CHECK_EVERY
}

/// The tag of the newest release in GitHub's answer: only `v1.2.3` (not, say, the libmpv mirror).
fn release_tag(body: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(body).ok()?;
    let tag = value.get("tag_name")?.as_str()?;
    (tag.starts_with('v') && parse_version(tag).is_some()).then(|| tag.to_owned())
}

/// Asks GitHub for the newest release. Blocks (up to 15 s), so call it on a worker thread.
/// `None`: it could not be found out.
pub fn latest() -> Option<String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(15)))
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::NativeTls)
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        )
        // GitHub refuses requests without a user agent; no version or system in it.
        .user_agent("rust-vp")
        .build()
        .into();
    let mut response = agent.get(LATEST_URL).call().ok()?;
    release_tag(&response.body_mut().read_to_string().ok()?)
}

/// Opens the release page of `tag` in the browser. The address is built here from a checked
/// version, never taken from the answer.
pub fn open_release_page(tag: &str) -> std::io::Result<()> {
    if parse_version(tag).is_none() {
        return Ok(());
    }
    let opener = if cfg!(windows) { "explorer" } else { "xdg-open" };
    std::process::Command::new(opener).arg(format!("{RELEASE_PAGE}{tag}")).spawn().map(drop)
}

#[cfg(test)]
mod tests {
    use super::{CURRENT, is_due, is_newer, parse_version, release_tag};

    #[test]
    fn versions_compare_as_numbers() {
        assert!(parse_version("v0.10.0") > parse_version("v0.9.9"));
        assert!(is_newer("v999.0.0"));
        assert!(!is_newer(CURRENT));
        assert!(!is_newer("v0.0.1"));
    }

    #[test]
    fn only_plain_versions_are_accepted() {
        for tag in ["libmpv-mirror-2026-12-19-af46702b05", "v1.2", "v1.2.3.4", "v1.2.3-rc1", "v+1.2.3", "v..", ""] {
            assert_eq!(parse_version(tag), None, "{tag}");
        }
        assert_eq!(release_tag(r#"{"tag_name":"v1.2.3"}"#).as_deref(), Some("v1.2.3"));
        assert_eq!(release_tag(r#"{"tag_name":"1.2.3"}"#), None);
        assert_eq!(release_tag(r#"{"message":"Not Found"}"#), None);
        assert_eq!(release_tag("<html>"), None);
    }

    #[test]
    fn once_a_day() {
        assert!(is_due(0, 1_700_000_000));
        assert!(!is_due(1000, 1000 + 86_399));
        assert!(is_due(1000, 1000 + 86_400));
        assert!(is_due(5000, 1000), "the clock was set back");
    }
}
