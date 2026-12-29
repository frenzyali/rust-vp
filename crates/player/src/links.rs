//! Online links (issue 138): checking an address, finding out what is behind it, and reading a
//! channel list. Nothing here goes online unless [`look`] is called, which only
//! [`Player::open_link`](crate::Player::open_link) does.

use std::collections::HashMap;
use std::io::Read;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use crate::Channel;

/// The most that is read of a channel list; the rest of a longer one is left out.
const LIST_MAX_BYTES: usize = 32 * 1024 * 1024;
/// The most channels taken from one list.
const LIST_MAX_CHANNELS: usize = 200_000;
/// How much is read before a text that begins like a list or a stream is taken for a list.
const LOOK_BYTES: usize = 64 * 1024;
/// What libmpv calls itself too, so that a site answers both requests alike.
const USER_AGENT: &str = "libmpv";

/// What a list wants to be sent along when one of its channels is opened.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Headers {
    pub(crate) user_agent: Option<String>,
    pub(crate) referrer: Option<String>,
}

/// A channel list that has been read.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct List {
    pub(crate) channels: Vec<Channel>,
    /// By link, only for the channels that want something.
    pub(crate) headers: HashMap<String, Headers>,
}

/// What is behind a link.
#[derive(Debug, PartialEq)]
pub(crate) enum Found {
    /// Something for libmpv: a video or a stream.
    Media,
    List(List),
    /// What to tell the user.
    Failed(String),
}

/// A look at a link that is under way on its own thread. Dropping it calls it off.
pub(crate) struct Look {
    pub(crate) link: String,
    answer: Receiver<Found>,
    cancelled: Arc<AtomicBool>,
}

impl Look {
    /// The answer, once it is there. Never waits.
    pub(crate) fn poll(&self) -> Option<Found> {
        match self.answer.try_recv() {
            Ok(found) => Some(found),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => {
                Some(Found::Failed(format!("{} could not be opened.", site(&self.link))))
            }
        }
    }
}

impl Drop for Look {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

/// The part after `http://` or `https://`.
fn after_scheme(link: &str) -> Option<&str> {
    ["https://", "http://"].iter().find_map(|scheme| {
        let start = link.get(..scheme.len())?;
        start.eq_ignore_ascii_case(scheme).then(|| &link[scheme.len()..])
    })
}

/// Whether `text` is an address (`something://...`) and not a file.
pub(crate) fn is_address(text: &str) -> bool {
    text.split_once("://").is_some_and(|(scheme, _)| {
        !scheme.is_empty() && scheme.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
    })
}

/// The link without spaces around it, if it is one that may be opened.
pub(crate) fn clean(link: &str) -> Option<&str> {
    let link = link.trim();
    let usable = after_scheme(link).is_some() && !link.chars().any(char::is_control) && site(link) != UNKNOWN_SITE;
    usable.then_some(link)
}

const UNKNOWN_SITE: &str = "The site";

/// The site's name, the only part of a link that is ever shown: the rest can hold a password.
pub(crate) fn site(link: &str) -> &str {
    let rest = after_scheme(link).unwrap_or_default();
    let host = rest.split(['/', '?', '#', '\\']).next().unwrap_or_default();
    let host = host.rsplit('@').next().unwrap_or_default();
    let name = match host.strip_prefix('[').and_then(|v6| v6.split_once(']')) {
        Some((v6, _)) => v6,
        None => host.split(':').next().unwrap_or_default(),
    };
    if name.is_empty() { UNKNOWN_SITE } else { name }
}

/// Finds out on a thread of its own what is behind `link`; `done` is called when the answer is there.
pub(crate) fn look(link: &str, headers: Headers, done: impl FnOnce() + Send + 'static) -> std::io::Result<Look> {
    let (sender, answer) = mpsc::channel();
    let cancelled = Arc::new(AtomicBool::new(false));
    let (address, stop) = (link.to_owned(), Arc::clone(&cancelled));
    std::thread::Builder::new().name("link".to_owned()).spawn(move || {
        let found = ask(&address, &headers, &stop);
        if !stop.load(Ordering::Relaxed) && sender.send(found).is_ok() {
            done();
        }
    })?;
    Ok(Look { link: link.to_owned(), answer, cancelled })
}

fn ask(link: &str, headers: &Headers, cancelled: &AtomicBool) -> Found {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(Duration::from_secs(20)))
        .timeout_global(Some(Duration::from_secs(120)))
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::NativeTls)
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        )
        .user_agent(headers.user_agent.as_deref().unwrap_or(USER_AGENT))
        .build()
        .into();
    let mut request = agent.get(link);
    if let Some(referrer) = &headers.referrer {
        request = request.header("Referer", referrer);
    }
    let mut response = match request.call() {
        Ok(response) => response,
        Err(error) => return Found::Failed(why(site(link), &error)),
    };
    let page = response
        .headers()
        .get("content-type")
        .and_then(|kind| kind.to_str().ok())
        .is_some_and(|kind| kind.trim_start().to_ascii_lowercase().starts_with("text/html"));
    judge(site(link), page, response.body_mut().as_reader(), cancelled)
}

/// Reads as much of the answer as it takes to know what it is, and all of a channel list.
fn judge(site: &str, page: bool, mut from: impl Read, cancelled: &AtomicBool) -> Found {
    let mut bytes = Vec::new();
    let mut chunk = [0u8; 16 * 1024];
    let mut is_list = false;
    loop {
        if cancelled.load(Ordering::Relaxed) {
            return Found::Media; // nobody is waiting for it any more
        }
        let read = match from.read(&mut chunk) {
            Ok(read) => read,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            // Media is libmpv's to judge, and it makes its own connection.
            Err(_) if !is_list => return Found::Media,
            Err(_) => return Found::Failed(format!("The channel list from {site} could not be read to its end.")),
        };
        bytes.extend_from_slice(&chunk[..read]);
        let ended = read == 0;
        if !is_list {
            match kind(&bytes, ended || bytes.len() >= LOOK_BYTES) {
                Kind::Unclear => {}
                Kind::List => is_list = true,
                Kind::Page => return Found::Failed(web_page(site)),
                // Some sites call everything a web page, so the label counts only for text.
                Kind::Other if page && !bytes.contains(&0) => return Found::Failed(web_page(site)),
                Kind::Stream | Kind::Other => return Found::Media,
            }
        }
        if ended || bytes.len() >= LIST_MAX_BYTES {
            break;
        }
    }
    let list = read_list(&String::from_utf8_lossy(&bytes));
    if list.channels.is_empty() {
        return Found::Failed(format!("The channel list from {site} has no channels the player can open."));
    }
    Found::List(list)
}

fn web_page(site: &str) -> String {
    format!("This link to {site} is a web page, not a video. Try a link that leads straight to the video or stream.")
}

#[derive(Debug, PartialEq)]
enum Kind {
    /// More has to be read.
    Unclear,
    /// A stream in pieces (HLS), which looks much like a list.
    Stream,
    List,
    Page,
    Other,
}

/// What a text that begins with `bytes` is. `last`: there is no more, or no more will be read.
fn kind(bytes: &[u8], last: bool) -> Kind {
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes).trim_ascii_start();
    let begins = |word: &str| bytes.get(..word.len()).is_some_and(|start| start.eq_ignore_ascii_case(word.as_bytes()));
    if begins("<!doctype html") || begins("<html") {
        return Kind::Page;
    }
    if !begins("#EXTM3U") && !begins("#EXTINF") {
        return if bytes.len() < 14 && !last { Kind::Unclear } else { Kind::Other };
    }
    // The last line may be cut off, so it only counts when nothing follows.
    let whole = if last { bytes.len() } else { bytes.iter().rposition(|b| *b == b'\n').unwrap_or(0) };
    for line in bytes[..whole].split(|b| *b == b'\n').map(<[u8]>::trim_ascii) {
        if line.starts_with(b"#EXT-X-") {
            return Kind::Stream;
        }
        if !line.is_empty() && !line.starts_with(b"#") {
            return Kind::List; // the first address, and no sign of a stream before it
        }
    }
    if last { Kind::List } else { Kind::Unclear }
}

/// Reads an IPTV list. Entries that are not `http://` or `https://` are left out.
fn read_list(text: &str) -> List {
    let mut list = List::default();
    let (mut name, mut group, mut headers) = (None, None, Headers::default());
    for line in text.trim_start_matches('\u{feff}').lines().map(str::trim) {
        if let Some(info) = strip_word(line, "#EXTINF:") {
            let title = info.find_unquoted(',').map(|at| info[at + 1..].trim()).filter(|t| !t.is_empty());
            name = title.map(str::to_owned).or_else(|| attribute(info, "tvg-name"));
            group = attribute(info, "group-title").or(group);
        } else if let Some(text) = strip_word(line, "#EXTGRP:") {
            group = plain(text).or(group);
        } else if let Some(option) = strip_word(line, "#EXTVLCOPT:") {
            if let Some(value) = strip_word(option, "http-user-agent=") {
                headers.user_agent = plain(value);
            } else if let Some(value) = strip_word(option, "http-referrer=").or_else(|| strip_word(option, "http-referer=")) {
                headers.referrer = plain(value);
            }
        } else if !line.is_empty() && !line.starts_with('#') {
            let (name, group, headers) = (name.take(), group.take(), std::mem::take(&mut headers));
            let Some(link) = clean(line) else { continue };
            if headers != Headers::default() {
                list.headers.insert(link.to_owned(), headers);
            }
            list.channels.push(Channel {
                name: name.unwrap_or_else(|| site(link).to_owned()),
                link: link.to_owned(),
                group,
            });
            if list.channels.len() >= LIST_MAX_CHANNELS {
                break;
            }
        }
    }
    list
}

/// `text` without spaces around it, if anything is left and it holds nothing but plain characters.
fn plain(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty() && !text.chars().any(char::is_control)).then(|| text.to_owned())
}

fn strip_word<'a>(text: &'a str, word: &str) -> Option<&'a str> {
    let start = text.get(..word.len())?;
    start.eq_ignore_ascii_case(word).then(|| &text[word.len()..])
}

/// The value of `name="value"` in an `#EXTINF` line.
fn attribute(info: &str, name: &str) -> Option<String> {
    let start = info.find(&format!("{name}=\""))? + name.len() + 2;
    let value = &info[start..];
    plain(&value[..value.find('"')?])
}

trait FindUnquoted {
    /// Where `wanted` first stands outside double quotes.
    fn find_unquoted(&self, wanted: char) -> Option<usize>;
}

impl FindUnquoted for str {
    fn find_unquoted(&self, wanted: char) -> Option<usize> {
        let mut quoted = false;
        self.char_indices().find_map(|(at, c)| {
            quoted ^= c == '"';
            (c == wanted && !quoted).then_some(at)
        })
    }
}

/// What to tell the user when a site could not be asked. Never the library's own words: they can
/// hold the whole address.
fn why(site: &str, error: &ureq::Error) -> String {
    match error {
        ureq::Error::StatusCode(401 | 403) => {
            format!("{site} refused the link. It may have expired, or need a user name and password.")
        }
        ureq::Error::StatusCode(404 | 410) => format!("{site} has nothing at this link (any more)."),
        ureq::Error::StatusCode(code) => format!("{site} could not send the video. (error {code})"),
        ureq::Error::Timeout(_) => format!("{site} did not answer in time."),
        ureq::Error::HostNotFound => {
            format!("{site} was not found. Check the link and your internet connection.")
        }
        ureq::Error::Tls(_) | ureq::Error::NativeTls(_) => {
            format!("A secure connection to {site} could not be made.")
        }
        ureq::Error::BadUri(_) | ureq::Error::Http(_) => "This is not a complete link.".to_owned(),
        _ => format!("{site} could not be reached. Check your internet connection."),
    }
}

/// The options for `loadfile`, for one link only. `access-references` lets libmpv follow what a
/// stream names (its pieces); everything opened as a file keeps that off, see `Mpv::create`.
pub(crate) fn load_options(headers: &Headers) -> String {
    // libmpv would read up to 150 MB ahead, and keep 50 MB of what was played.
    let mut options =
        "access-references=yes,network-timeout=20,demuxer-max-bytes=32MiB,demuxer-max-back-bytes=8MiB".to_owned();
    for (name, value) in [("user-agent", &headers.user_agent), ("referrer", &headers.referrer)] {
        if let Some(value) = value {
            // `%length%` in front: the value may hold commas.
            options.push_str(&format!(",{name}=%{}%{value}", value.len()));
        }
    }
    options
}

#[cfg(test)]
mod tests {
    use super::*;

    fn judged(text: &[u8]) -> Found {
        judge("a.tv", false, text, &AtomicBool::new(false))
    }

    #[test]
    fn only_web_addresses_are_opened() {
        assert_eq!(clean("  HTTPS://a.tv/x.m3u8 "), Some("HTTPS://a.tv/x.m3u8"));
        for bad in ["", "a.tv/x", "file:///c:/x", "rtsp://a.tv/x", "http://", "http:///x", "http://a.tv/\r\nx", "C:\\x.mp4", "é"] {
            assert_eq!(clean(bad), None, "{bad:?}");
        }
        assert!(is_address("http://a") && is_address("edl://x") && !is_address("C:\\a.mp4") && !is_address("/a b://c"));
    }

    #[test]
    fn only_the_site_is_shown() {
        assert_eq!(site("http://user:pa@ss@a.tv:80/me/secret"), "a.tv");
        assert_eq!(site("https://[::1]:8/x"), "::1");
        assert_eq!(site("https://a.tv?u=me"), "a.tv");
        for error in [ureq::Error::StatusCode(403), ureq::Error::BadUri("http://me:secret@a.tv".into()), ureq::Error::HostNotFound] {
            assert!(!why("a.tv", &error).contains("secret"));
        }
    }

    #[test]
    fn a_list_a_stream_a_page_and_a_video_are_told_apart() {
        let list = b"\xef\xbb\xbf#EXTM3U\r\n#EXTINF:-1,One\r\nhttp://a.tv/1\r\n";
        assert!(matches!(judged(list), Found::List(l) if l.channels.len() == 1));
        assert_eq!(judged(b"#EXTM3U\n#EXT-X-VERSION:3\n#EXTINF:2,\n1.ts\n"), Found::Media);
        assert_eq!(judged(b"\x00\x00\x00\x18ftypmp42......"), Found::Media);
        assert_eq!(judged(b""), Found::Media);
        assert!(matches!(judged(b" <!DOCTYPE HTML><html>"), Found::Failed(why) if why.contains("web page")));
        assert!(matches!(judged(b"#EXTM3U\n#EXTINF:-1,Mine\nC:\\film.mp4\n"), Found::Failed(why) if why.contains("no channels")));
        assert_eq!(kind(b"#EXTM3U\n#EXT-X-VERS", false), Kind::Unclear, "the line is cut off");
        assert_eq!(kind(b"#EXTM", false), Kind::Unclear);
    }

    #[test]
    fn a_list_is_read() {
        let list = read_list(concat!(
            "#EXTM3U url-tvg=\"x\"\n",
            "#EXTINF:-1 tvg-id=\"1\" group-title=\"News, World\",One, the first\n",
            "#EXTVLCOPT:http-user-agent=TV/1, x\n#EXTVLCOPT:http-referrer=http://r.tv/\nhttps://a.tv/1\n",
            "#EXTINF:-1 tvg-name=\"Two\",\n#EXTGRP:Sports\nhttp://a.tv/2\n",
            "#EXTINF:-1,Local\nfile:///c:/secret\n",
            "http://b.tv/3\n",
        ));
        let channel = |name: &str, link: &str, group: Option<&str>| Channel {
            name: name.into(),
            link: link.into(),
            group: group.map(Into::into),
        };
        assert_eq!(
            list.channels,
            [
                channel("One, the first", "https://a.tv/1", Some("News, World")),
                channel("Two", "http://a.tv/2", Some("Sports")),
                channel("b.tv", "http://b.tv/3", None),
            ]
        );
        assert_eq!(list.headers.len(), 1);
        let options = load_options(&list.headers["https://a.tv/1"]);
        assert!(options.ends_with(",user-agent=%7%TV/1, x,referrer=%12%http://r.tv/"), "{options}");
    }
}
