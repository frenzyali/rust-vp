//! What counts as a media file, and finding the media files inside folders (dropped on the window
//! or given on the command line). Reading a folder can be slow (a network share, thousands of
//! files), so the window does it on a worker thread; the start-up code does it before any window
//! exists.
use std::cmp::Ordering;
use std::path::{Path, PathBuf};

/// File extensions offered first in the open dialog ("All files" is always available too) and
/// picked up from folders.
pub const VIDEO_EXTENSIONS: &[&str] = &[
    "mp4", "mkv", "avi", "mov", "webm", "wmv", "flv", "m4v", "mpg", "mpeg", "ts", "m2ts", "ogv",
    "3gp", "mp3", "flac", "ogg", "wav", "m4a", "opus",
];

/// File extensions of subtitle files (also used to tell a dropped subtitle from a dropped video).
pub const SUBTITLE_EXTENSIONS: &[&str] = &["srt", "ass", "ssa", "sub", "idx", "vtt", "sup"];

/// A folder is searched at most this deep, and at most this many files are taken: a dropped
/// `C:\` must not freeze the app for minutes.
const MAX_DEPTH: usize = 6;
pub const MAX_FILES: usize = 5000;

fn has_extension(path: &Path, list: &[&str]) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| list.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

pub fn is_media_file(path: &Path) -> bool {
    has_extension(path, VIDEO_EXTENSIONS)
}

pub fn is_subtitle_file(path: &Path) -> bool {
    has_extension(path, SUBTITLE_EXTENSIONS)
}

/// The subtitle file that belongs to `video`: same folder, same name apart from the extension
/// (`movie.mkv` + `movie.srt`), or with a language tag in between (`movie.en.srt`). Capitalisation is
/// ignored. An exact name wins over a tagged one; then `.srt` and friends before `.sub`/`.idx`.
///
/// A candidate that is not really a subtitle (an empty file, a broken download) is skipped, so that
/// it cannot make every opening of the video fail.
pub fn find_subtitle(video: &Path) -> Option<PathBuf> {
    let stem = video.file_stem()?.to_string_lossy().to_lowercase();
    let folder = video.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let mut best: Option<((bool, usize, String), PathBuf)> = None;
    for entry in std::fs::read_dir(folder).ok()?.flatten() {
        let path = entry.path();
        if !is_subtitle_file(&path) || !entry.file_type().is_ok_and(|t| t.is_file()) {
            continue;
        }
        let Some(candidate) = path.file_stem().map(|s| s.to_string_lossy().to_lowercase()) else { continue };
        let exact = candidate == stem;
        if !exact && !candidate.strip_prefix(&stem).is_some_and(|rest| rest.starts_with('.')) {
            continue;
        }
        let extension = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        if !readable_subtitle(&path, &extension) {
            continue;
        }
        let rank = SUBTITLE_EXTENSIONS.iter().position(|e| *e == extension).unwrap_or(usize::MAX);
        let key = (!exact, rank, candidate);
        if best.as_ref().is_none_or(|(k, _)| key < *k) {
            best = Some((key, path));
        }
    }
    best.map(|(_, path)| path)
}

/// Whether the start of a text subtitle looks like one (UTF-8 or UTF-16): the time arrows of an `.srt`/`.vtt`
/// or the markers of an `.ass`/`.ssa`. Picture formats (`.sub`, `.idx`, `.sup`) only have to be non-empty.
pub fn looks_like_subtitle(extension: &str, head: &[u8]) -> bool {
    if !matches!(extension, "srt" | "vtt" | "ass" | "ssa") {
        return !head.is_empty();
    }
    let text = if head.starts_with(&[0xFF, 0xFE]) || head.starts_with(&[0xFE, 0xFF]) {
        let little = head.starts_with(&[0xFF, 0xFE]);
        let units: Vec<u16> = (2..head.len().saturating_sub(1))
            .step_by(2)
            .map(|at| if little { u16::from_le_bytes([head[at], head[at + 1]]) } else { u16::from_be_bytes([head[at], head[at + 1]]) })
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(head).into_owned()
    };
    let text = text.to_lowercase();
    text.contains("-->") || text.contains("dialogue:") || text.contains("[script info]") || text.contains("webvtt")
}

/// Reads the first few kilobytes of a subtitle file and asks `looks_like_subtitle`.
fn readable_subtitle(path: &Path, extension: &str) -> bool {
    use std::io::Read;
    let mut head = Vec::new();
    std::fs::File::open(path).and_then(|file| file.take(8192).read_to_end(&mut head)).is_ok() && looks_like_subtitle(extension, &head)
}

/// Orders names the way people expect: `Episode 2` before `Episode 10`, ignoring capitalisation.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let number = |it: &mut std::iter::Peekable<std::str::Chars<'_>>| {
                    let mut digits = String::new();
                    while let Some(c) = it.peek().copied().filter(char::is_ascii_digit) {
                        digits.push(c);
                        it.next();
                    }
                    digits.trim_start_matches('0').to_owned()
                };
                let (na, nb) = (number(&mut a), number(&mut b));
                // More digits = a bigger number (the leading zeros are gone).
                let order = na.len().cmp(&nb.len()).then_with(|| na.cmp(&nb));
                if order != Ordering::Equal {
                    return order;
                }
            }
            (Some(x), Some(y)) => {
                let order = x.to_lowercase().cmp(y.to_lowercase());
                if order != Ordering::Equal {
                    return order;
                }
                a.next();
                b.next();
            }
        }
    }
}

fn name_of(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// What two files of one series share: the name up to its first number, with `.`, `_` and `-` read
/// as spaces and capitals ignored. `None` for a name without a number (a film, say).
fn series_key(path: &Path) -> Option<String> {
    let stem = path.file_stem()?.to_string_lossy().to_lowercase().replace(['.', '_', '-'], " ");
    let number = stem.find(|c: char| c.is_ascii_digit())?;
    Some(stem[..number].split_whitespace().collect::<Vec<_>>().join(" "))
}

/// The episode after `current`: the next media file of its folder in natural name order, if it is
/// named like `current` up to the first number. `None` at the last one. Reads the folder, so call
/// it from a worker thread.
pub fn next_in_folder(current: &Path) -> Option<PathBuf> {
    let series = series_key(current)?;
    let name = name_of(current);
    let stem = current.file_stem()?.to_ascii_lowercase();
    let folder = current.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    // The plain comparison breaks ties (`7` and `007`), so that no file is skipped.
    let order = |a: &str, b: &str| natural_cmp(a, b).then_with(|| a.cmp(b));
    let next = std::fs::read_dir(folder)
        .ok()?
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|t| t.is_file()))
        .map(|entry| entry.path())
        // The same name with another extension is the same episode again.
        .filter(|path| is_media_file(path) && path.file_stem().is_none_or(|s| s.to_ascii_lowercase() != stem))
        .filter(|path| order(&name_of(path), &name) == Ordering::Greater)
        .min_by(|a, b| order(&name_of(a), &name_of(b)))?;
    (series_key(&next) == Some(series)).then_some(next)
}

/// The media files inside `folders` (and their subfolders), each folder's files first, in natural
/// name order. Unreadable folders are skipped. Stops at [`MAX_FILES`].
pub fn scan_folders(folders: &[PathBuf]) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut folders = folders.to_vec();
    folders.sort_by(|a, b| natural_cmp(&name_of(a), &name_of(b)));
    for folder in &folders {
        walk(folder, 0, &mut found);
    }
    found
}

fn walk(dir: &Path, depth: usize, found: &mut Vec<PathBuf>) {
    if depth > MAX_DEPTH || found.len() >= MAX_FILES {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let (mut files, mut subfolders) = (Vec::new(), Vec::new());
    for entry in entries.flatten() {
        let path = entry.path();
        // `file_type` does not follow links, so a link that points back up cannot make a loop.
        match entry.file_type() {
            Ok(t) if t.is_dir() => subfolders.push(path),
            Ok(t) if t.is_file() && is_media_file(&path) => files.push(path),
            _ => {}
        }
    }
    files.sort_by(|a, b| natural_cmp(&name_of(a), &name_of(b)));
    subfolders.sort_by(|a, b| natural_cmp(&name_of(a), &name_of(b)));
    for file in files {
        if found.len() >= MAX_FILES {
            return;
        }
        found.push(file);
    }
    for sub in subfolders {
        walk(&sub, depth + 1, found);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(paths: &[PathBuf], root: &Path) -> Vec<String> {
        paths.iter().map(|p| p.strip_prefix(root).unwrap_or(p).to_string_lossy().replace('\\', "/")).collect()
    }

    fn make(root: &Path, files: &[&str]) {
        for f in files {
            let path = root.join(f);
            std::fs::create_dir_all(path.parent().expect("has a parent")).expect("create dirs");
            std::fs::write(path, b"x").expect("write");
        }
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rust-vp-media-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create the temp dir");
        dir
    }

    #[test]
    fn extensions_are_recognised_in_any_case() {
        assert!(is_media_file(Path::new("a/Movie.MKV")));
        assert!(!is_media_file(Path::new("notes.txt")));
        assert!(!is_media_file(Path::new("mkv")));
        assert!(is_subtitle_file(Path::new("movie.SRT")));
        assert!(is_subtitle_file(Path::new("movie.idx")));
        assert!(!is_subtitle_file(Path::new("movie.mkv")));
    }

    #[test]
    fn natural_order_puts_2_before_10_and_ignores_case() {
        let mut v = vec!["Episode 10.mkv", "episode 2.mkv", "Episode 1.mkv", "Episode 02b.mkv"];
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(v, ["Episode 1.mkv", "episode 2.mkv", "Episode 02b.mkv", "Episode 10.mkv"]);
        assert_eq!(natural_cmp("a", "A"), Ordering::Equal);
        assert_eq!(natural_cmp("a9", "a10"), Ordering::Less);
        assert_eq!(natural_cmp("", "a"), Ordering::Less);
        assert_eq!(natural_cmp("007", "7"), Ordering::Equal);
    }

    #[test]
    fn a_folder_gives_its_media_files_in_natural_order_then_its_subfolders() {
        let dir = temp("scan");
        make(&dir, &["show/Episode 10.mkv", "show/Episode 2.mkv", "show/readme.txt", "show/cover.jpg", "show/extras/Bonus 1.mp4", "show/Episode 1.mkv"]);
        let found = scan_folders(&[dir.join("show")]);
        assert_eq!(names(&found, &dir), ["show/Episode 1.mkv", "show/Episode 2.mkv", "show/Episode 10.mkv", "show/extras/Bonus 1.mp4"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn several_folders_are_taken_in_name_order_and_a_missing_one_is_skipped() {
        let dir = temp("several");
        make(&dir, &["b/two.mp4", "a/one.mp4"]);
        let found = scan_folders(&[dir.join("b"), dir.join("nope"), dir.join("a")]);
        assert_eq!(names(&found, &dir), ["a/one.mp4", "b/two.mp4"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn it_stops_at_the_limit_and_at_the_depth_limit() {
        let dir = temp("limits");
        let deep = "d1/d2/d3/d4/d5/d6/d7/d8/too_deep.mkv";
        make(&dir, &[deep, "d1/shallow.mkv"]);
        let found = scan_folders(std::slice::from_ref(&dir));
        assert_eq!(names(&found, &dir), ["d1/shallow.mkv"], "deeper than the limit is not visited");
        let many = temp("many");
        let list: Vec<String> = (0..(MAX_FILES + 50)).map(|i| format!("f{i:05}.mkv")).collect();
        make(&many, &list.iter().map(String::as_str).collect::<Vec<_>>());
        assert_eq!(scan_folders(std::slice::from_ref(&many)).len(), MAX_FILES);
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&many);
    }

    #[test]
    fn the_next_episode_is_the_next_file_of_the_same_series() {
        let dir = temp("episodes");
        make(&dir, &["Show.S01E02.mkv", "Show.S01E02.mp4", "Show.S01E02.srt", "Show.S01E09.mp4", "Show.S01E10 - End.mkv", "show_s01e11.mkv", "Zebra 1.mkv", "film.mkv"]);
        let next = |v: &str| next_in_folder(&dir.join(v)).map(|p| name_of(&p));
        assert_eq!(next("Show.S01E02.mkv").as_deref(), Some("Show.S01E09.mp4"));
        assert_eq!(next("Show.S01E09.mp4").as_deref(), Some("Show.S01E10 - End.mkv"), "10 comes after 9");
        assert_eq!(next("Show.S01E10 - End.mkv").as_deref(), Some("show_s01e11.mkv"), "other separators, same series");
        assert_eq!(next("show_s01e11.mkv"), None, "another series does not follow");
        assert_eq!(next("Zebra 1.mkv"), None, "the last file of the folder");
        assert_eq!(next("film.mkv"), None, "a name without a number");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_broken_subtitle_beside_the_video_is_skipped() {
        let dir = temp("broken");
        make(&dir, &["m.mkv", "m.EN.srt", "m.srt"]);
        std::fs::write(dir.join("m.EN.srt"), "").expect("an empty file");
        let good = "1\n00:00:01,000 --> 00:00:02,000\nHi\n";
        let name = |v: &str| find_subtitle(&dir.join(v)).and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()));
        assert_eq!(name("m.mkv"), None, "only broken or junk files: nothing is taken (and nothing fails)");
        std::fs::write(dir.join("m.srt"), good).expect("a good file");
        assert_eq!(name("m.mkv").as_deref(), Some("m.srt"), "the good one is taken although the broken one is named closer");
        assert!(looks_like_subtitle("srt", good.as_bytes()));
        assert!(!looks_like_subtitle("srt", b"<html>"));
        assert!(!looks_like_subtitle("srt", b""));
        assert!(looks_like_subtitle("sub", &[1, 2, 3]));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn it_finds_the_subtitle_that_belongs_to_a_video() {
        let dir = temp("subs");
        make(&dir, &["a.mkv", "a.srt", "a.en.srt", "b.mkv", "b.EN.ASS", "c.mkv", "other.srt", "ab.srt"]);
        // The subtitle files must hold something that looks like a subtitle to be taken.
        for name in ["a.srt", "a.en.srt", "b.EN.ASS", "other.srt", "ab.srt"] {
            std::fs::write(dir.join(name), "1\n00:00:01,000 --> 00:00:02,000\nHello\n[Script Info]\nDialogue: x\n").expect("write subtitle");
        }
        let name = |v: &str| find_subtitle(&dir.join(v)).and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()));
        assert_eq!(name("a.mkv").as_deref(), Some("a.srt"), "exact name wins over a language-tagged one");
        assert_eq!(name("b.mkv").as_deref(), Some("b.EN.ASS"), "language tag and capitalisation are fine");
        assert_eq!(name("c.mkv"), None, "other videos' subtitles are not taken");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
