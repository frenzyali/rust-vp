//! One key frame of a film, as a tiny film of its own.
//!
//! A seek-bar preview needs a single picture. libmpv, given the whole film, unpacks the pictures
//! after it as well, because the video decoder only hands over the first one once it is sure that
//! none of the later ones belongs before it. For a 4K film each unpacked picture takes 12 to 30
//! megabytes, and up to eight of them were in memory for one preview.
//!
//! So the key frame is cut out of the file, still compressed, and libmpv gets a film that has
//! nothing else in it. Right after the first picture it reaches the end, and the decoder hands
//! over what it has. Everything the decoder needs to know about the video (its format, colours,
//! proportions) is copied unchanged from the film's own header.
//!
//! This works for Matroska and WebM files with an index. For anything else, and for anything
//! unusual, [`film_of_key_frame`] returns `None`, and the preview is made from the whole film.

use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;

use crate::hevc;

// The parts ("elements") of a Matroska file that matter here, by their ids.
const EBML: u32 = 0x1A45_DFA3;
const SEGMENT: u32 = 0x1853_8067;
const SEEK_HEAD: u32 = 0x114D_9B74;
const SEEK: u32 = 0x4DBB;
const SEEK_ID: u32 = 0x53AB;
const SEEK_POSITION: u32 = 0x53AC;
const INFO: u32 = 0x1549_A966;
const TIMESTAMP_SCALE: u32 = 0x002A_D7B1;
const TRACKS: u32 = 0x1654_AE6B;
const TRACK_ENTRY: u32 = 0xAE;
const TRACK_NUMBER: u32 = 0xD7;
const TRACK_TYPE: u32 = 0x83;
const CHAPTERS: u32 = 0x1043_A770;
const EDITION_ENTRY: u32 = 0x45B9;
const EDITION_FLAG_ORDERED: u32 = 0x45DD;
const CUES: u32 = 0x1C53_BB6B;
const CUE_POINT: u32 = 0xBB;
const CUE_TIME: u32 = 0xB3;
const CUE_TRACK_POSITIONS: u32 = 0xB7;
const CUE_TRACK: u32 = 0xF7;
const CUE_CLUSTER_POSITION: u32 = 0xF1;
const CUE_RELATIVE_POSITION: u32 = 0xF0;
const CLUSTER: u32 = 0x1F43_B675;
const TIMESTAMP: u32 = 0xE7;
const SIMPLE_BLOCK: u32 = 0xA3;
const BLOCK_GROUP: u32 = 0xA0;
const BLOCK: u32 = 0xA1;
const REFERENCE_BLOCK: u32 = 0xFB;
const CODEC_ID: u32 = 0x86;
const CODEC_PRIVATE: u32 = 0x63A2;
const CONTENT_ENCODINGS: u32 = 0x6D80;

/// The track type of video.
const VIDEO: u64 = 1;
/// Nanoseconds per timestamp step, unless the file says otherwise.
const DEFAULT_SCALE: u64 = 1_000_000;
/// libmpv looks this many seconds past the moment asked for, to forgive rounding; so does this.
const FORGIVENESS: f64 = 0.005;
/// Nothing larger than this is read into memory: a damaged file can claim any size.
const LARGEST_PART: u64 = 64 << 20;
/// How many parts are looked at in a row before giving up on a file.
const MOST_PARTS: usize = 20_000;

/// The key frame that a jump to `seconds` lands on, as a film of its own, or `None` if it cannot
/// be cut out of this file.
pub(crate) fn film_of_key_frame(path: &Path, seconds: f64) -> Option<Vec<u8>> {
    cut_out(File::open(path).ok()?, seconds)
}

fn cut_out(file: impl Read + Seek, seconds: f64) -> Option<Vec<u8>> {
    let mut film = Film {
        file: BufReader::new(file),
        at: 0,
    };
    let header = film.element(0)?;
    if header.id != EBML {
        return None;
    }
    let segment = film.element(header.end()?)?;
    if segment.id != SEGMENT {
        return None;
    }
    let parts = film.parts(segment.start)?;
    if let Some(chapters) = parts.chapters
        && plays_in_another_order(&film.contents(chapters)?)
    {
        return None;
    }
    let info = film.contents(parts.info?)?;
    let scale = child(&info, TIMESTAMP_SCALE).map_or(Some(DEFAULT_SCALE), number)?;
    if scale == 0 {
        return None;
    }
    let tracks = film.contents(parts.tracks?)?;
    let (track, entry) = only_video_track(&tracks)?;

    // Moments are counted from the start of the film, which need not be at zero.
    let first_cluster = film.element(parts.first_cluster?)?;
    let film_start = film.timestamp_of(first_cluster)?.0;
    let target = (seconds.max(0.0) + FORGIVENESS) * 1e9 / scale as f64 + film_start as f64;

    let cues = film.contents(parts.cues?)?;
    let cue = cue_before(&cues, track, target)?;
    let cluster = film.element(segment.start.checked_add(cue.cluster)?)?;
    let (cluster_time, mut block) = film.key_frame(cluster, track, &cue)?;
    let mut entry = entry.to_vec();
    if let Some(changed) = without_other_pictures(&entry, &block) {
        (entry, block) = changed;
    }

    let mut tiny = film.read(0, header.end()?)?;
    let mut inside = Vec::with_capacity(block.len() + entry.len() + 128);
    put(&mut inside, INFO, &with(TIMESTAMP_SCALE, &scale.to_be_bytes()));
    put(&mut inside, TRACKS, &with(TRACK_ENTRY, &entry));
    let mut only_cluster = with(TIMESTAMP, &cluster_time.to_be_bytes());
    put(&mut only_cluster, SIMPLE_BLOCK, &block);
    put(&mut inside, CLUSTER, &only_cluster);
    put(&mut tiny, SEGMENT, &inside);
    Some(tiny)
}

/// Where an element's contents are in the file.
#[derive(Clone, Copy)]
struct Element {
    id: u32,
    start: u64,
    /// `None` if the file does not say (allowed for the segment and for clusters).
    len: Option<u64>,
}

impl Element {
    fn end(&self) -> Option<u64> {
        self.start.checked_add(self.len?)
    }
}

/// Where the parts of the film are.
#[derive(Default)]
struct Parts {
    info: Option<Element>,
    tracks: Option<Element>,
    chapters: Option<Element>,
    cues: Option<Element>,
    first_cluster: Option<u64>,
}

impl Parts {
    fn slot(&mut self, id: u32) -> Option<&mut Option<Element>> {
        match id {
            INFO => Some(&mut self.info),
            TRACKS => Some(&mut self.tracks),
            CHAPTERS => Some(&mut self.chapters),
            CUES => Some(&mut self.cues),
            _ => None,
        }
    }
}

/// An entry of the film's index.
struct Cue {
    time: u64,
    /// Where the cluster is, counted from the start of the segment's contents.
    cluster: u64,
    /// Where the block is, counted from the start of the cluster's contents.
    block: Option<u64>,
}

/// The film's file, read in small pieces.
struct Film<F> {
    file: BufReader<F>,
    at: u64,
}

impl<F: Read + Seek> Film<F> {
    /// `len` bytes from position `at`.
    fn read(&mut self, at: u64, len: u64) -> Option<Vec<u8>> {
        if len > LARGEST_PART {
            return None;
        }
        self.go_to(at)?;
        let mut bytes = Vec::new();
        let read = (&mut self.file).take(len).read_to_end(&mut bytes).ok()?;
        self.at += read as u64;
        (read as u64 == len).then_some(bytes)
    }

    fn go_to(&mut self, at: u64) -> Option<()> {
        // A short way is gone without dropping what has already been read from the disk.
        match i64::try_from(i128::from(at) - i128::from(self.at)) {
            Ok(way) => self.file.seek_relative(way).ok()?,
            Err(_) => drop(self.file.seek(SeekFrom::Start(at)).ok()?),
        }
        self.at = at;
        Some(())
    }

    /// The element that begins at position `at`.
    fn element(&mut self, at: u64) -> Option<Element> {
        self.go_to(at)?;
        let mut bytes = Vec::with_capacity(12);
        let read = (&mut self.file).take(12).read_to_end(&mut bytes).ok()?;
        self.at += read as u64;
        let (id, len, used) = element_header(&bytes)?;
        Some(Element {
            id,
            start: at.checked_add(used as u64)?,
            len,
        })
    }

    fn contents(&mut self, element: Element) -> Option<Vec<u8>> {
        self.read(element.start, element.len?)
    }

    /// Finds the parts of the film: first those before the first cluster, then those that the
    /// table of contents points to.
    fn parts(&mut self, segment_start: u64) -> Option<Parts> {
        let mut parts = Parts::default();
        let mut table = Vec::new();
        let mut at = segment_start;
        for _ in 0..MOST_PARTS {
            let Some(element) = self.element(at) else {
                break;
            };
            if element.id == CLUSTER {
                parts.first_cluster = Some(at);
                break;
            }
            if element.id == SEEK_HEAD {
                table.extend(table_of_contents(&self.contents(element)?));
            } else if let Some(slot) = parts.slot(element.id) {
                *slot = Some(element);
            }
            at = element.end()?;
        }
        for (id, position) in table {
            if let Some(slot) = parts.slot(id)
                && slot.is_none()
            {
                let element = self.element(segment_start.checked_add(position)?)?;
                if element.id != id {
                    return None;
                }
                *slot = Some(element);
            }
        }
        Some(parts)
    }

    /// The timestamp of a cluster, and where the element after it begins.
    fn timestamp_of(&mut self, cluster: Element) -> Option<(u64, u64)> {
        if cluster.id != CLUSTER {
            return None;
        }
        let mut at = cluster.start;
        // It is the first element, or nearly so: only checksums and padding may come before it.
        for _ in 0..4 {
            let element = self.element(at)?;
            at = element.end()?;
            if element.id == TIMESTAMP {
                return Some((number(&self.contents(element)?)?, at));
            }
        }
        None
    }

    /// The cluster's timestamp and the key frame that `cue` points to, as a simple block.
    fn key_frame(&mut self, cluster: Element, track: u64, cue: &Cue) -> Option<(u64, Vec<u8>)> {
        let (cluster_time, mut at) = self.timestamp_of(cluster)?;
        if let Some(block) = cue.block {
            at = cluster.start.checked_add(block)?;
        }
        for _ in 0..MOST_PARTS {
            let element = self.element(at)?;
            let (block, is_key) = match element.id {
                SIMPLE_BLOCK => (Some(element), None),
                BLOCK_GROUP => self.block_of_group(element)?,
                // The next cluster: the key frame is not where the index says.
                CLUSTER | CUES => return None,
                _ => (None, None),
            };
            if let Some(block) = block {
                let head = self.read(block.start, block.len?.min(12))?;
                let (number, used) = variable_number(&head)?;
                let [high, low, flags] = *head.get(used..used + 3)? else {
                    return None;
                };
                let time = i64::try_from(cluster_time)
                    .ok()?
                    .checked_add(i64::from(i16::from_be_bytes([high, low])))?;
                let is_key = is_key.unwrap_or(flags & 0x80 != 0);
                if number == track && is_key && u64::try_from(time).is_ok_and(|t| t >= cue.time) {
                    // Several frames in one block: not something video does.
                    if flags & 0x06 != 0 {
                        return None;
                    }
                    let mut bytes = self.contents(block)?;
                    *bytes.get_mut(used + 2)? |= 0x80;
                    return Some((cluster_time, bytes));
                }
            }
            at = element.end()?;
        }
        None
    }

    /// The block in a block group, and whether it is a key frame: one that refers to no other.
    fn block_of_group(&mut self, group: Element) -> Option<(Option<Element>, Option<bool>)> {
        let (mut block, mut is_key) = (None, true);
        let mut at = group.start;
        while at < group.end()? {
            let element = self.element(at)?;
            match element.id {
                BLOCK => block = Some(element),
                REFERENCE_BLOCK => is_key = false,
                _ => {}
            }
            at = element.end()?;
        }
        Some((block, Some(is_key)))
    }
}

/// The index entry that a jump to `target` uses: the last one that is not after it.
fn cue_before(cues: &[u8], track: u64, target: f64) -> Option<Cue> {
    let mut best: Option<Cue> = None;
    for (_, point) in children(cues).filter(|(id, _)| *id == CUE_POINT) {
        let time = number(child(point, CUE_TIME)?)?;
        if time as f64 > target || best.as_ref().is_some_and(|best| best.time >= time) {
            continue;
        }
        for (_, place) in children(point).filter(|(id, _)| *id == CUE_TRACK_POSITIONS) {
            if number(child(place, CUE_TRACK)?)? == track {
                best = Some(Cue {
                    time,
                    cluster: number(child(place, CUE_CLUSTER_POSITION)?)?,
                    block: child(place, CUE_RELATIVE_POSITION).and_then(number),
                });
            }
        }
    }
    best
}

/// The number and the description of the film's video track, if there is exactly one.
fn only_video_track(tracks: &[u8]) -> Option<(u64, &[u8])> {
    let mut videos = children(tracks).filter(|(id, entry)| {
        *id == TRACK_ENTRY && child(entry, TRACK_TYPE).and_then(number) == Some(VIDEO)
    });
    let (_, entry) = videos.next()?;
    if videos.next().is_some() {
        return None;
    }
    Some((number(child(entry, TRACK_NUMBER)?)?, entry))
}

/// The track's description and the block, changed so that the decoder does not make room for other
/// pictures (see [`hevc`]). `None` if that is not needed, or not possible.
fn without_other_pictures(entry: &[u8], block: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> {
    // A track whose blocks are packed once more cannot be changed just like that.
    if child(entry, CODEC_ID)? != b"V_MPEGH/ISO/HEVC" || child(entry, CONTENT_ENCODINGS).is_some() {
        return None;
    }
    let (head, picture) = block.split_at_checked(variable_number(block)?.1 + 3)?;
    let (description, picture) = hevc::stand_alone(child(entry, CODEC_PRIVATE)?, picture)?;
    let mut new_entry = Vec::with_capacity(entry.len() + 16);
    for (id, contents) in children(entry) {
        let contents = if id == CODEC_PRIVATE { &description } else { contents };
        put(&mut new_entry, id, contents);
    }
    Some((new_entry, [head, &picture].concat()))
}

/// Whether the chapters tell the player to play the film's parts in an order of their own. Its
/// moments are then not the ones in the index.
fn plays_in_another_order(chapters: &[u8]) -> bool {
    children(chapters)
        .filter(|(id, _)| *id == EDITION_ENTRY)
        .filter_map(|(_, edition)| child(edition, EDITION_FLAG_ORDERED))
        .any(|flag| number(flag) != Some(0))
}

/// The ids and positions listed in a table of contents.
fn table_of_contents(table: &[u8]) -> Vec<(u32, u64)> {
    children(table)
        .filter(|(id, _)| *id == SEEK)
        .filter_map(|(_, entry)| {
            let id = u32::try_from(number(child(entry, SEEK_ID)?)?).ok()?;
            Some((id, number(child(entry, SEEK_POSITION)?)?))
        })
        .collect()
}

/// The elements in `bytes`, one after the other. Stops at the first one that makes no sense.
fn children(bytes: &[u8]) -> impl Iterator<Item = (u32, &[u8])> {
    let mut rest = bytes;
    std::iter::from_fn(move || {
        let (id, len, used) = element_header(rest)?;
        let end = used.checked_add(usize::try_from(len?).ok()?)?;
        let contents = rest.get(used..end)?;
        rest = &rest[end..];
        Some((id, contents))
    })
}

/// The contents of the first element with this id.
fn child(bytes: &[u8], id: u32) -> Option<&[u8]> {
    children(bytes)
        .find(|(found, _)| *found == id)
        .map(|(_, contents)| contents)
}

/// An element's id, the length of its contents (`None`: not known) and the length of this header.
fn element_header(bytes: &[u8]) -> Option<(u32, Option<u64>, usize)> {
    let id_len = bytes.first()?.leading_zeros() as usize + 1;
    if id_len > 4 {
        return None;
    }
    let id = u32::try_from(number(bytes.get(..id_len)?)?).ok()?;
    let (len, used) = variable_number(&bytes[id_len..])?;
    let unknown = (1 << (7 * used)) - 1;
    Some((id, (len != unknown).then_some(len), id_len + used))
}

/// A number whose first byte tells how many bytes it has, and how many that are.
fn variable_number(bytes: &[u8]) -> Option<(u64, usize)> {
    let len = bytes.first()?.leading_zeros() as usize + 1;
    if len > 8 {
        return None;
    }
    let marked = number(bytes.get(..len)?)?;
    Some((marked & !(1 << (7 * len)), len))
}

/// A plain number of up to eight bytes, most significant byte first.
fn number(bytes: &[u8]) -> Option<u64> {
    (bytes.len() <= 8).then(|| bytes.iter().fold(0, |sum, byte| (sum << 8) | u64::from(*byte)))
}

/// Appends an element.
fn put(out: &mut Vec<u8>, id: u32, contents: &[u8]) {
    let id = id.to_be_bytes();
    let skip = id.iter().take_while(|byte| **byte == 0).count();
    out.extend_from_slice(&id[skip..]);
    // The length, always in its longest form.
    out.extend_from_slice(&((contents.len() as u64) | (1 << 56)).to_be_bytes());
    out.extend_from_slice(contents);
}

/// An element by itself.
fn with(id: u32, contents: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(contents.len() + 12);
    put(&mut out, id, contents);
    out
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    fn joined(parts: &[Vec<u8>]) -> Vec<u8> {
        parts.concat()
    }

    fn track(number: u8, kind: u8) -> Vec<u8> {
        with(TRACK_ENTRY, &joined(&[with(TRACK_NUMBER, &[number]), with(TRACK_TYPE, &[kind])]))
    }

    /// A block's contents: track, time after the cluster's, flags, data.
    fn block(track: u8, time: i16, flags: u8, data: &[u8]) -> Vec<u8> {
        [&[0x80 | track], time.to_be_bytes().as_slice(), &[flags], data].concat()
    }

    /// A film with a sound track (1) and a video track (2), with key frames at 100, 2100 and 4150
    /// steps of a millisecond. It starts at 100.
    fn film(tracks: &[Vec<u8>], extra: &[u8]) -> Vec<u8> {
        let clusters = [
            joined(&[
                with(TIMESTAMP, &[100]),
                with(SIMPLE_BLOCK, &block(1, 0, 0x80, b"sound")),
                with(SIMPLE_BLOCK, &block(2, 0, 0x80, b"first")),
                with(SIMPLE_BLOCK, &block(2, 40, 0, b"other")),
            ]),
            joined(&[
                with(TIMESTAMP, &2100_u16.to_be_bytes()),
                with(SIMPLE_BLOCK, &block(2, 0, 0x80, b"second")),
            ]),
            joined(&[
                with(TIMESTAMP, &4100_u16.to_be_bytes()),
                with(SIMPLE_BLOCK, &block(2, 0, 0x80, b"not in the index")),
                with(
                    BLOCK_GROUP,
                    &joined(&[with(BLOCK, &block(2, 40, 0, b"no")), with(REFERENCE_BLOCK, &[1])]),
                ),
                with(BLOCK_GROUP, &with(BLOCK, &block(2, 50, 0, b"third"))),
            ]),
        ];
        let mut inside = joined(&[
            with(INFO, &with(TIMESTAMP_SCALE, &1_000_000_u32.to_be_bytes())),
            with(TRACKS, &joined(tracks)),
            extra.to_vec(),
        ]);
        let mut cues = Vec::new();
        for (cluster, time) in clusters.iter().zip([100_u16, 2100, 4150]) {
            let place = joined(&[
                with(CUE_TRACK, &[2]),
                with(CUE_CLUSTER_POSITION, &(inside.len() as u32).to_be_bytes()),
            ]);
            let point = joined(&[
                with(CUE_TIME, &time.to_be_bytes()),
                with(CUE_TRACK_POSITIONS, &place),
            ]);
            put(&mut cues, CUE_POINT, &point);
            put(&mut inside, CLUSTER, cluster);
        }
        // The index is at the end, and the table of contents, at the start, says where. Its own
        // length moves everything after it.
        let table = |cues_at: usize, cluster_shift: usize| {
            let entry = joined(&[
                with(SEEK_ID, &CUES.to_be_bytes()),
                with(SEEK_POSITION, &((cues_at + cluster_shift) as u32).to_be_bytes()),
            ]);
            with(SEEK_HEAD, &with(SEEK, &entry))
        };
        let shift = table(0, 0).len();
        let mut segment = table(inside.len(), shift);
        // The clusters moved as well: put the difference into the index.
        let mut moved = Vec::new();
        for (_, point) in children(&cues) {
            let place = child(point, CUE_TRACK_POSITIONS).unwrap();
            let at = number(child(place, CUE_CLUSTER_POSITION).unwrap()).unwrap() + shift as u64;
            let place = joined(&[
                with(CUE_TRACK, &[2]),
                with(CUE_CLUSTER_POSITION, &at.to_be_bytes()),
            ]);
            let time = child(point, CUE_TIME).unwrap();
            let point = joined(&[with(CUE_TIME, time), with(CUE_TRACK_POSITIONS, &place)]);
            put(&mut moved, CUE_POINT, &point);
        }
        segment.extend(inside);
        put(&mut segment, CUES, &moved);
        joined(&[with(EBML, b"head"), with(SEGMENT, &segment)])
    }

    fn cut(film: &[u8], seconds: f64) -> Option<Vec<u8>> {
        cut_out(Cursor::new(film), seconds)
    }

    /// The time and data of the only block in a film that was cut out.
    fn only_block(tiny: &[u8]) -> (u64, Vec<u8>) {
        let segment = child(tiny, SEGMENT).unwrap();
        let clusters: Vec<_> = children(segment).filter(|(id, _)| *id == CLUSTER).collect();
        let [(_, cluster)] = clusters[..] else {
            panic!("{} clusters", clusters.len());
        };
        assert_eq!(children(cluster).count(), 2, "a timestamp and one block");
        let block = child(cluster, SIMPLE_BLOCK).unwrap();
        assert_eq!((block[0], block[3]), (0x82, 0x80), "the video track, and a key frame");
        let time = number(child(cluster, TIMESTAMP).unwrap()).unwrap();
        (time + u64::from(block[2]), block[4..].to_vec())
    }

    #[test]
    fn the_key_frame_before_the_moment_is_cut_out() {
        let film = film(&[track(1, 2), track(2, 1)], &[]);
        // Moments count from the start of the film, which is at 100 milliseconds.
        for (seconds, time, data) in [
            (0.0, 100, b"first".as_slice()),
            (1.99, 100, b"first"),
            (1.996, 2100, b"second"),
            (4.04, 2100, b"second"),
            (4.05, 4150, b"third"),
            (999.0, 4150, b"third"),
        ] {
            let tiny = cut(&film, seconds).unwrap();
            assert_eq!(only_block(&tiny), (time, data.to_vec()), "{seconds}");
            let tracks = child(child(&tiny, SEGMENT).unwrap(), TRACKS).unwrap();
            assert_eq!(tracks, track(2, 1), "only the video track, unchanged");
        }
    }

    #[test]
    fn unusual_films_are_left_to_libmpv() {
        let usual = [track(1, 2), track(2, 1)];
        let two_videos = film(&[track(1, 1), track(2, 1)], &[]);
        assert_eq!(cut(&two_videos, 1.0), None);
        let chapters = |ordered| {
            let edition = with(EDITION_ENTRY, &with(EDITION_FLAG_ORDERED, &[ordered]));
            film(&usual, &with(CHAPTERS, &edition))
        };
        assert_eq!(cut(&chapters(1), 1.0), None);
        assert!(cut(&chapters(0), 1.0).is_some());
        assert_eq!(cut(b"not a film at all", 1.0), None);
        assert_eq!(cut(b"", 1.0), None);
        assert_eq!(film_of_key_frame(Path::new("there is no such film.mkv"), 1.0), None);
    }

    #[test]
    fn damaged_films_do_no_harm() {
        let film = film(&[track(1, 2), track(2, 1)], &[]);
        for len in 0..film.len() {
            cut(&film[..len], 3.0);
        }
        for at in 0..film.len() {
            for value in [0, 1, 0x7F, 0xFF] {
                let mut damaged = film.clone();
                damaged[at] = value;
                cut(&damaged, 3.0);
            }
        }
    }

    #[test]
    fn lengths_are_read_as_matroska_writes_them() {
        assert_eq!(element_header(&[0xA3, 0x85]), Some((SIMPLE_BLOCK, Some(5), 2)));
        assert_eq!(element_header(&[0xA3, 0x40, 0x05]), Some((SIMPLE_BLOCK, Some(5), 3)));
        assert_eq!(element_header(&[0x1F, 0x43, 0xB6, 0x75, 0xFF]), Some((CLUSTER, None, 5)));
        assert_eq!(element_header(&[0x00, 0x85]), None);
        assert_eq!(element_header(&[0xA3]), None);
        assert_eq!(element_header(&[]), None);
    }
}
