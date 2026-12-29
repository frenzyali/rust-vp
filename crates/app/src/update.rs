//! "A new version is out": asks GitHub for the newest release, only when the user wants it (the
//! setting, off by default, or the "Check now" button). "Update now" downloads that release's installer
//! and runs it, but only if it is exactly the file GitHub has on record (see `download`).
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};

const LATEST_URL: &str = "https://api.github.com/repos/frenzyali/rust-vp/releases/latest";
const RELEASE_PAGE: &str = "https://github.com/frenzyali/rust-vp/releases/tag/";
const DOWNLOADS: &str = "https://github.com/frenzyali/rust-vp/releases/download/";
/// The installer's name in every release (see installer/rust-vp.iss).
const INSTALLER: &str = "rust-vp-setup.exe";
/// No installer of ours comes near this (0.2.0: 37 MB); a larger one is refused.
const MAX_INSTALLER: u64 = 300 * 1024 * 1024;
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

/// The installer of a release, as GitHub describes it.
#[derive(Debug, PartialEq)]
struct Installer {
    tag: String,
    size: u64,
    /// What GitHub worked out when the file was uploaded.
    sha256: [u8; 32],
}

/// The installer in GitHub's answer; `None` if there is none, or none that can be checked.
fn installer(body: &str) -> Option<Installer> {
    let tag = release_tag(body)?;
    let value: serde_json::Value = serde_json::from_str(body).ok()?;
    let asset = value.get("assets")?.as_array()?.iter().find(|a| a.get("name").and_then(|n| n.as_str()) == Some(INSTALLER))?;
    let size = asset.get("size")?.as_u64().filter(|size| (1..=MAX_INSTALLER).contains(size))?;
    let sha256 = parse_sha256(asset.get("digest")?.as_str()?.strip_prefix("sha256:")?)?;
    Some(Installer { tag, size, sha256 })
}

fn parse_sha256(hex: &str) -> Option<[u8; 32]> {
    if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut sum = [0; 32];
    for (i, byte) in sum.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(sum)
}

/// `body`: how long the answer itself may take, once it has started.
fn agent(body: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(Duration::from_secs(15)))
        .timeout_recv_body(Some(body))
        // Also for the address GitHub sends the download on to.
        .https_only(true)
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::NativeTls)
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        )
        // GitHub refuses requests without a user agent; no version or system in it.
        .user_agent("rust-vp")
        .build()
        .into()
}

fn ask_github() -> Option<String> {
    agent(Duration::from_secs(15)).get(LATEST_URL).call().ok()?.body_mut().read_to_string().ok()
}

/// Asks GitHub for the newest release. Blocks, so call it on a worker thread.
/// `None`: it could not be found out.
pub fn latest() -> Option<String> {
    release_tag(&ask_github()?)
}

/// A download as the window sees it while the worker thread is busy.
#[derive(Default)]
pub struct Progress {
    done: AtomicU64,
    total: AtomicU64,
    cancelled: AtomicBool,
}

impl Progress {
    pub fn percent(&self) -> u64 {
        let total = self.total.load(Ordering::Relaxed).max(1);
        (self.done.load(Ordering::Relaxed) * 100 / total).min(100)
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

/// Whether this copy was put here by our installer. Any other copy (an unpacked zip, a build of your
/// own) would not be replaced by it: the update would land in a second place.
pub fn can_install() -> bool {
    cfg!(windows) && crate::settings::portable_dir().is_none() && std::env::current_exe().is_ok_and(|exe| exe.with_file_name("unins000.exe").is_file())
}

/// Where downloads go: a folder of our own, so that no file lying around (as in Downloads) is
/// beside the installer when it runs.
fn download_root() -> PathBuf {
    std::env::temp_dir().join("rust-vp-update")
}

/// Removes what earlier updates left behind. An installer that is still running stays until next time.
pub fn clean_up() {
    let _ = fs::remove_dir_all(download_root());
}

/// Downloads the newest release's installer and returns where it is. Blocks: worker thread only.
///
/// What makes it the genuine file: the address is fixed to our repository, the connection is HTTPS,
/// the version must be newer than this one (so an old release cannot be passed off as an update), and
/// size and SHA-256 must be those GitHub recorded for the upload. This does not protect against someone
/// who can publish releases in our repository; a signature on the installer would.
pub fn download(progress: &Progress) -> Result<PathBuf, String> {
    let body = ask_github().ok_or("Could not reach GitHub. Is the internet connection working?")?;
    let wanted = installer(&body).ok_or("This release has no installer that can be checked.")?;
    if !is_newer(&wanted.tag) {
        return Err(format!("You have the newest version ({CURRENT})."));
    }
    fetch(&wanted, progress)
}

fn fetch(wanted: &Installer, progress: &Progress) -> Result<PathBuf, String> {
    progress.total.store(wanted.size, Ordering::Relaxed);
    let url = format!("{DOWNLOADS}{}/{INSTALLER}", wanted.tag);
    let mut response = agent(Duration::from_secs(60 * 60)).get(&url).call().map_err(|e| format!("The download did not start ({e})."))?;

    let unique = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let folder = download_root().join(format!("{}-{unique}", std::process::id()));
    let result = save(response.body_mut().as_reader(), &folder, wanted, progress);
    if result.is_err() {
        let _ = fs::remove_dir_all(&folder);
    }
    result
}

/// Writes `from` into the new folder `folder`; an error unless it is exactly the `wanted` file.
fn save(mut from: impl Read, folder: &Path, wanted: &Installer, progress: &Progress) -> Result<PathBuf, String> {
    let disk = |e: io::Error| format!("The download could not be saved ({e}).");
    fs::create_dir_all(download_root()).map_err(disk)?;
    fs::create_dir(folder).map_err(disk)?; // fails if it is already there: it must be empty
    let path = folder.join(INSTALLER);
    let mut file = fs::File::create_new(&path).map_err(disk)?;
    let mut sum = Sha256::new();
    let mut done = 0;
    let mut buffer = vec![0; 64 * 1024];
    loop {
        if progress.cancelled.load(Ordering::Relaxed) {
            return Err("The update was cancelled.".to_owned());
        }
        let count = from.read(&mut buffer).map_err(|e| format!("The download broke off ({e})."))?;
        if count == 0 {
            break;
        }
        done += count as u64;
        if done > wanted.size {
            break;
        }
        sum.update(&buffer[..count]);
        file.write_all(&buffer[..count]).map_err(disk)?;
        progress.done.store(done, Ordering::Relaxed);
    }
    file.sync_all().map_err(disk)?;
    if done != wanted.size || sum.finalize()[..] != wanted.sha256 {
        return Err("The download is not the file that was published, so it was deleted.".to_owned());
    }
    Ok(path)
}

/// Starts a downloaded installer. The app must close right after: the installer replaces its files,
/// showing only a progress window, and starts the new version (`/startapp`, see rust-vp.iss).
pub fn install(installer: &Path) -> io::Result<()> {
    let mut command = std::process::Command::new(installer);
    command.args(["/SILENT", "/NORESTART", "/startapp=1"]);
    if let Some(folder) = installer.parent() {
        command.current_dir(folder);
    }
    command.spawn().map(drop)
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
    use super::{CURRENT, Installer, Progress, download_root, fetch, installer, is_due, is_newer, parse_version, release_tag, save};
    use sha2::{Digest, Sha256};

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

    fn answer(name: &str, size: u64, digest: &str) -> String {
        format!(r#"{{"tag_name":"v9.0.0","assets":[{{"name":"notes.txt"}},{{"name":"{name}","size":{size},"digest":"{digest}"}}]}}"#)
    }

    #[test]
    fn only_an_installer_that_can_be_checked_is_accepted() {
        let good = format!("sha256:{}", "0f".repeat(32));
        let found = installer(&answer("rust-vp-setup.exe", 5, &good));
        assert_eq!(found, Some(Installer { tag: "v9.0.0".into(), size: 5, sha256: [15; 32] }));
        assert_eq!(installer(&answer("other.exe", 5, &good)), None);
        assert_eq!(installer(&answer("rust-vp-setup.exe", 0, &good)), None);
        assert_eq!(installer(&answer("rust-vp-setup.exe", u64::MAX, &good)), None);
        for digest in ["", "sha256:", "sha256:0f", "md5:0f", &format!("sha256:{}", "é".repeat(32)), &format!("sha256:+{}", "0".repeat(63))] {
            assert_eq!(installer(&answer("rust-vp-setup.exe", 5, digest)), None, "{digest}");
        }
        assert_eq!(installer(r#"{"tag_name":"v9.0.0","assets":[{"name":"rust-vp-setup.exe","size":5,"digest":null}]}"#), None);
    }

    #[test]
    fn only_the_published_file_is_kept() {
        let folder = |name: &str| download_root().join(format!("test-{}-{name}", std::process::id()));
        let wanted = Installer { tag: "v9.0.0".into(), size: 5, sha256: Sha256::digest(b"hello").into() };
        let progress = Progress::default();
        let kept = folder("good");
        let path = save(&b"hello"[..], &kept, &wanted, &progress).expect("the right file");
        assert_eq!(std::fs::read(path).expect("saved"), b"hello");
        assert!(save(&b"hello"[..], &kept, &wanted, &progress).is_err(), "a folder that is already there");
        for (name, body) in [("changed", &b"hellO"[..]), ("short", b"hell"), ("long", b"hello!")] {
            assert!(save(body, &folder(name), &wanted, &progress).is_err(), "{name}");
        }
        progress.cancel();
        assert!(save(&b"hello"[..], &folder("cancelled"), &wanted, &progress).is_err());
        for name in ["good", "changed", "short", "long", "cancelled"] {
            let _ = std::fs::remove_dir_all(folder(name));
        }
    }

    /// Run by hand (needs the internet): `cargo test -p rust-vp real_release -- --ignored`
    #[test]
    #[ignore = "downloads 37 MB from GitHub"]
    fn real_release_downloads_and_matches() {
        let wanted = installer(&super::ask_github().expect("GitHub answers")).expect("an installer with a checksum");
        let progress = Progress::default();
        let path = fetch(&wanted, &progress).expect("downloaded");
        assert_eq!(progress.percent(), 100);
        assert_eq!(std::fs::metadata(&path).expect("saved").len(), wanted.size);
        let _ = std::fs::remove_dir_all(path.parent().expect("its folder"));
        let wrong = Installer { sha256: [0; 32], ..wanted };
        assert!(fetch(&wrong, &Progress::default()).is_err());
    }
}
