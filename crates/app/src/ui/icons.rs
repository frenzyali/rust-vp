//! The icons, drawn in code: no picture files and no icon font. Each one is a few lines, arcs and
//! dots on a 24 by 24 grid with a 1.8 wide line that has round ends and corners, so they stay sharp
//! at every screen scale and take the colour they are given.
//!
//! An icon is written as a list of [`Part`]s; lines use the path letters of SVG (`M L H V C A Z` and
//! their small forms). They are turned into points once, the first time any icon is drawn.
use std::f32::consts::{PI, TAU};
use std::sync::LazyLock;

use egui::epaint::{PathShape, PathStroke};
use egui::{Color32, Painter, Pos2, Stroke, pos2, vec2};

/// The width of an icon's lines on the 24 grid.
const LINE: f32 = 1.8;
const GRID: f32 = 24.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Play,
    Pause,
    Previous,
    Next,
    Volume,
    VolumeLow,
    Mute,
    Subtitles,
    Playlist,
    Controls,
    Mini,
    Fullscreen,
    FullscreenExit,
    Open,
    Right,
    Left,
    Up,
    Down,
    Back,
    Check,
    Close,
    Speed,
    Audio,
    Picture,
    Sleep,
    Chapters,
    Repeat,
    RepeatOne,
    Shuffle,
    Camera,
    Update,
    Upload,
    Theme,
    Stop,
    Plus,
    Search,
    Reset,
    Expand,
    Warning,
    Bars,
    File,
    Music,
}

/// One piece of an icon.
enum Part {
    /// A line along a path.
    Line(&'static str),
    /// A heavier line (the "playing now" bars).
    Thick(&'static str, f32),
    /// A filled shape with the line around it. It must not have dents (see [`Part::Fill`]).
    Solid(&'static str),
    /// A filled shape without a line around it; no dents either: egui fills by fanning out from
    /// the first corner.
    Fill(&'static str),
    /// The outline of a rectangle with round corners: left, top, width, height, corner.
    Frame(f32, f32, f32, f32, f32),
    /// The same, filled.
    Block(f32, f32, f32, f32, f32),
    /// The outline of a circle: centre and radius.
    Ring(f32, f32, f32),
    /// A filled circle.
    Dot(f32, f32, f32),
}

use Part::{Block, Dot, Fill, Frame, Line, Ring, Solid, Thick};

/// The loudspeaker shared by the three sound icons: its outline, and its inside as two shapes without dents.
const SPEAKER: [Part; 3] = [Line("M4 9.6v4.8h3.2l4.3 3.6V6L7.2 9.6z"), Fill("M4 9.6v4.8h3.2V9.6z"), Fill("M7.2 9.6v4.8l4.3 3.6V6z")];
const REPEAT: [Part; 4] = [
    Line("M16.8 3.8l3 3-3 3"),
    Line("M4.2 11.4v-.6a4 4 0 0 1 4-4h11.4"),
    Line("M7.2 20.2l-3-3 3-3"),
    Line("M19.8 12.6v.6a4 4 0 0 1-4 4H4.4"),
];

impl Icon {
    fn parts(self) -> Vec<Part> {
        match self {
            Self::Play => vec![Solid("M8.6 5.6l10 6.4-10 6.4z")],
            Self::Pause => vec![Block(6.6, 5.4, 3.6, 13.2, 1.0), Block(13.8, 5.4, 3.6, 13.2, 1.0)],
            Self::Previous => vec![Solid("M18 6.6l-8.2 5.4 8.2 5.4z"), Line("M6.4 6v12")],
            Self::Next => vec![Solid("M6 6.6l8.2 5.4L6 17.4z"), Line("M17.6 6v12")],
            Self::Volume => {
                let mut parts = Vec::from(SPEAKER);
                parts.extend([Line("M15.2 9.2a4 4 0 0 1 0 5.6"), Line("M17.9 6.6a7.6 7.6 0 0 1 0 10.8")]);
                parts
            }
            Self::VolumeLow => {
                let mut parts = Vec::from(SPEAKER);
                parts.push(Line("M15.2 9.2a4 4 0 0 1 0 5.6"));
                parts
            }
            Self::Mute => {
                let mut parts = Vec::from(SPEAKER);
                parts.push(Line("M15.6 9.6l4.8 4.8M20.4 9.6l-4.8 4.8"));
                parts
            }
            Self::Subtitles => vec![Frame(3.0, 5.0, 18.0, 14.0, 3.0), Line("M7 11.2h2.6M12.2 11.2H17M7 15h5.4M15 15h2")],
            Self::Playlist => vec![Line("M4 7h12M4 12h8M4 17h8"), Solid("M15.6 13.4l5 3-5 3z")],
            Self::Controls => vec![
                Line("M4 7h8.4M17 7h3M4 12h2.6M11.2 12H20M4 17h9.4M18 17h2"),
                Ring(14.7, 7.0, 2.1),
                Ring(8.9, 12.0, 2.1),
                Ring(15.7, 17.0, 2.1),
            ],
            Self::Mini => vec![Frame(3.0, 5.0, 18.0, 14.0, 3.0), Block(11.6, 11.4, 6.6, 4.8, 1.2)],
            Self::Fullscreen => vec![Line(
                "M4 9V6.5A2.5 2.5 0 0 1 6.5 4H9M15 4h2.5A2.5 2.5 0 0 1 20 6.5V9M20 15v2.5a2.5 2.5 0 0 1-2.5 2.5H15M9 20H6.5A2.5 2.5 0 0 1 4 17.5V15",
            )],
            Self::FullscreenExit => vec![Line(
                "M9 4v2.5A2.5 2.5 0 0 1 6.5 9H4M20 9h-2.5A2.5 2.5 0 0 1 15 6.5V4M15 20v-2.5a2.5 2.5 0 0 1 2.5-2.5H20M4 15h2.5A2.5 2.5 0 0 1 9 17.5V20",
            )],
            Self::Open => vec![Line(
                "M3.5 8a2.2 2.2 0 0 1 2.2-2.2h3.2c.6 0 1.2.3 1.6.7l1 1.1c.4.5 1 .7 1.6.7h5.2a2.2 2.2 0 0 1 2.2 2.2v5.8a2.2 2.2 0 0 1-2.2 2.2H5.7a2.2 2.2 0 0 1-2.2-2.2z",
            )],
            Self::Right => vec![Line("M9.5 6.5l5.5 5.5-5.5 5.5")],
            Self::Left => vec![Line("M14.5 6.5L9 12l5.5 5.5")],
            Self::Up => vec![Line("M6.5 14.5l5.5-5.5 5.5 5.5")],
            Self::Down => vec![Line("M6.5 9.5l5.5 5.5 5.5-5.5")],
            Self::Back => vec![Line("M19 12H5.5M11 6.5L5.5 12l5.5 5.5")],
            Self::Check => vec![Line("M5.5 12.5l4.3 4.3L18.5 8")],
            Self::Close => vec![Line("M6.5 6.5l11 11M17.5 6.5l-11 11")],
            Self::Speed => vec![Line("M5.4 17.2a8.2 8.2 0 1 1 13.2 0"), Line("M12 13.2l3.4-4.4"), Dot(12.0, 13.2, 1.3)],
            Self::Audio => vec![Line("M4.5 10.2v3.6M8.25 7v10M12 9.2v5.6M15.75 5v14M19.5 10.2v3.6")],
            Self::Picture => vec![Frame(3.0, 5.0, 18.0, 14.0, 3.0), Line("M7.4 12.2V9.4h2.8M16.6 11.8v2.8h-2.8")],
            Self::Sleep => vec![Line("M19.6 14.3A8 8 0 0 1 9.7 4.4a8 8 0 1 0 9.9 9.9z")],
            Self::Chapters => vec![Line("M9 7h11M9 12h11M9 17h11"), Dot(4.8, 7.0, 1.1), Dot(4.8, 12.0, 1.1), Dot(4.8, 17.0, 1.1)],
            Self::Repeat => Vec::from(REPEAT),
            Self::RepeatOne => {
                let mut parts = Vec::from(REPEAT);
                parts.push(Line("M11.1 10.7l1.4-1v4.7"));
                parts
            }
            Self::Shuffle => vec![
                Line("M4 7.2h2.6c2 0 3.3 1 4.3 2.7l2.2 3.8c1 1.7 2.3 2.7 4.3 2.7H20"),
                Line("M4 16.4h2.6c1.3 0 2.3-.4 3.1-1.2M14.3 8.8c.8-.9 1.8-1.4 3.1-1.4H20"),
                Line("M17.6 4.8L20 7.3l-2.4 2.4M17.6 14l2.4 2.4-2.4 2.4"),
            ],
            Self::Camera => vec![
                Line("M4 9a2.2 2.2 0 0 1 2.2-2.2h1.5l1.3-1.9h6l1.3 1.9h1.5A2.2 2.2 0 0 1 20 9v7.8a2.2 2.2 0 0 1-2.2 2.2H6.2A2.2 2.2 0 0 1 4 16.8z"),
                Ring(12.0, 12.8, 3.2),
            ],
            Self::Update => vec![Line("M12 4.5v10M7.6 10.3l4.4 4.4 4.4-4.4M5 19.5h14")],
            Self::Upload => vec![Line("M12 15V5M7.6 9.4L12 5l4.4 4.4M5 19.5h14")],
            Self::Theme => vec![Ring(12.0, 12.0, 8.0), Fill("M12 4a8 8 0 0 1 0 16z")],
            Self::Stop => vec![Block(6.5, 6.5, 11.0, 11.0, 2.0)],
            Self::Plus => vec![Line("M12 5.5v13M5.5 12h13")],
            Self::Search => vec![Ring(11.0, 11.0, 6.0), Line("M19.5 19.5l-4.2-4.2")],
            Self::Reset => vec![Line("M5.2 8.4A7.8 7.8 0 1 1 4.2 12"), Line("M4.6 4.3v4.3h4.3")],
            Self::Expand => vec![Line("M14 5h5v5M19 5l-6 6M10 19H5v-5M5 19l6-6")],
            Self::Warning => vec![Line("M12 4.8l8.3 14.2H3.7z"), Line("M12 10.2v4.2"), Dot(12.0, 16.9, 1.0)],
            Self::Bars => vec![Thick("M6 18.5v-6M12 18.5v-12M18 18.5v-8", 2.6)],
            Self::File => vec![
                Line("M6.5 4.5h7l4 4v10.8a1.2 1.2 0 0 1-1.2 1.2H6.5a1.2 1.2 0 0 1-1.2-1.2V5.7a1.2 1.2 0 0 1 1.2-1.2z"),
                Line("M13.5 4.5v4h4"),
            ],
            Self::Music => vec![Line("M9.5 17.5V6.2l9-1.7v11.3"), Ring(7.2, 17.5, 2.3), Ring(16.2, 15.8, 2.3)],
        }
    }
}

/// A run of points on the grid, ready to be painted.
#[derive(Debug, Clone, PartialEq)]
struct Run {
    points: Vec<[f32; 2]>,
    closed: bool,
    filled: bool,
    /// Line width on the grid; 0 for a fill without an outline.
    line: f32,
    /// Corners (and open ends) that get a round dot, so that the line looks drawn with a round pen.
    dots: Vec<usize>,
}

/// Every icon as runs of points, in the order of the enum. Made once.
static RUNS: LazyLock<Vec<Vec<Run>>> = LazyLock::new(|| ALL.iter().map(|icon| runs_of(&icon.parts())).collect());

/// Every icon, in the order of the enum (which is also its number).
pub const ALL: [Icon; 42] = [
    Icon::Play,
    Icon::Pause,
    Icon::Previous,
    Icon::Next,
    Icon::Volume,
    Icon::VolumeLow,
    Icon::Mute,
    Icon::Subtitles,
    Icon::Playlist,
    Icon::Controls,
    Icon::Mini,
    Icon::Fullscreen,
    Icon::FullscreenExit,
    Icon::Open,
    Icon::Right,
    Icon::Left,
    Icon::Up,
    Icon::Down,
    Icon::Back,
    Icon::Check,
    Icon::Close,
    Icon::Speed,
    Icon::Audio,
    Icon::Picture,
    Icon::Sleep,
    Icon::Chapters,
    Icon::Repeat,
    Icon::RepeatOne,
    Icon::Shuffle,
    Icon::Camera,
    Icon::Update,
    Icon::Upload,
    Icon::Theme,
    Icon::Stop,
    Icon::Plus,
    Icon::Search,
    Icon::Reset,
    Icon::Expand,
    Icon::Warning,
    Icon::Bars,
    Icon::File,
    Icon::Music,
];

fn runs_of(parts: &[Part]) -> Vec<Run> {
    let mut runs = Vec::new();
    for part in parts {
        match *part {
            Line(path) => runs.extend(path_runs(path).into_iter().map(|(points, closed)| run(points, closed, false, LINE))),
            Thick(path, width) => runs.extend(path_runs(path).into_iter().map(|(points, closed)| run(points, closed, false, width))),
            Solid(path) => runs.extend(path_runs(path).into_iter().map(|(points, _)| run(points, true, true, LINE))),
            Fill(path) => runs.extend(path_runs(path).into_iter().map(|(points, _)| run(points, true, true, 0.0))),
            Frame(x, y, w, h, r) => runs.push(run(rounded(x, y, w, h, r), true, false, LINE)),
            Block(x, y, w, h, r) => runs.push(run(rounded(x, y, w, h, r), true, true, 0.0)),
            Ring(x, y, r) => runs.push(run(circle(x, y, r), true, false, LINE)),
            Dot(x, y, r) => runs.push(run(circle(x, y, r), true, true, 0.0)),
        }
    }
    runs
}

fn run(mut points: Vec<[f32; 2]>, closed: bool, filled: bool, line: f32) -> Run {
    // A closed run must not repeat its first point at the end.
    if closed && points.len() > 1 && points.first() == points.last() {
        points.pop();
    }
    let count = points.len();
    let mut dots = Vec::new();
    if line > 0.0 && count > 1 {
        let turn_at = |index: usize| {
            let before = points[(index + count - 1) % count];
            let (here, after) = (points[index], points[(index + 1) % count]);
            let (a, b) = (vec2(here[0] - before[0], here[1] - before[1]), vec2(after[0] - here[0], after[1] - here[1]));
            let lengths = a.length() * b.length();
            if lengths <= f32::EPSILON { 0.0 } else { (a.dot(b) / lengths).clamp(-1.0, 1.0).acos() }
        };
        for index in 0..count {
            let is_end = !closed && (index == 0 || index + 1 == count);
            // A bend of more than 30 degrees is a corner; less is one step of a curve.
            if is_end || turn_at(index) > PI / 6.0 {
                dots.push(index);
            }
        }
    }
    Run { points, closed, filled, line, dots }
}

fn circle(x: f32, y: f32, r: f32) -> Vec<[f32; 2]> {
    let steps = 28;
    (0..steps).map(|step| step as f32 / steps as f32 * TAU).map(|angle| [x + r * angle.cos(), y + r * angle.sin()]).collect()
}

fn rounded(x: f32, y: f32, w: f32, h: f32, r: f32) -> Vec<[f32; 2]> {
    let r = r.min(w / 2.0).min(h / 2.0);
    // Each corner: its centre and the angle its quarter circle starts at.
    let corners = [(x + w - r, y + r, -PI / 2.0), (x + w - r, y + h - r, 0.0), (x + r, y + h - r, PI / 2.0), (x + r, y + r, PI)];
    let steps = 6;
    let mut points = Vec::new();
    for (cx, cy, start) in corners {
        for step in 0..=steps {
            let angle = start + PI / 2.0 * step as f32 / steps as f32;
            points.push([cx + r * angle.cos(), cy + r * angle.sin()]);
        }
    }
    points
}

/// Reads the numbers and letters of a path.
struct Reader<'a> {
    rest: &'a [u8],
}

impl Reader<'_> {
    fn skip_space(&mut self) {
        while let [b' ' | b',', after @ ..] = self.rest {
            self.rest = after;
        }
    }

    /// The next command letter, if a letter is next.
    fn letter(&mut self) -> Option<u8> {
        self.skip_space();
        let (&first, after) = self.rest.split_first()?;
        first.is_ascii_alphabetic().then(|| {
            self.rest = after;
            first
        })
    }

    /// The next number: `12`, `-4.8`, `.6`. A second dot or a minus sign ends it (`1.4-.9` is two numbers).
    fn number(&mut self) -> Option<f32> {
        self.skip_space();
        let mut length = 0;
        let mut dot = false;
        for (index, &byte) in self.rest.iter().enumerate() {
            let fits = match byte {
                b'-' => index == 0,
                b'.' if !dot => {
                    dot = true;
                    true
                }
                b'0'..=b'9' => true,
                _ => false,
            };
            if !fits {
                break;
            }
            length = index + 1;
        }
        let (text, after) = self.rest.split_at(length);
        let value = std::str::from_utf8(text).ok()?.parse().ok()?;
        self.rest = after;
        Some(value)
    }

    /// One of the two 0-or-1 switches of an arc; they may be written without a space after them.
    fn flag(&mut self) -> Option<bool> {
        self.skip_space();
        let (&first, after) = self.rest.split_first()?;
        let value = match first {
            b'0' => false,
            b'1' => true,
            _ => return None,
        };
        self.rest = after;
        Some(value)
    }
}

/// Turns a path into runs of points (and whether each run is closed). Curves become short straight
/// steps. What cannot be read ends the path there: the icons are ours and checked by a test.
fn path_runs(path: &str) -> Vec<(Vec<[f32; 2]>, bool)> {
    let mut reader = Reader { rest: path.as_bytes() };
    let mut runs: Vec<(Vec<[f32; 2]>, bool)> = Vec::new();
    let mut at = [0.0_f32, 0.0];
    let mut command = b'M';
    loop {
        if let Some(letter) = reader.letter() {
            command = letter;
            if matches!(letter, b'Z' | b'z') {
                if let Some((points, closed)) = runs.last_mut() {
                    *closed = true;
                    at = points[0];
                }
                continue;
            }
        }
        let relative = command.is_ascii_lowercase();
        let base = if relative { at } else { [0.0, 0.0] };
        let mut next = match command.to_ascii_uppercase() {
            b'M' | b'L' => {
                let (Some(x), Some(y)) = (reader.number(), reader.number()) else { break };
                vec![[base[0] + x, base[1] + y]]
            }
            b'H' => {
                let Some(x) = reader.number() else { break };
                vec![[base[0] + x, at[1]]]
            }
            b'V' => {
                let Some(y) = reader.number() else { break };
                vec![[at[0], base[1] + y]]
            }
            b'C' => {
                let mut numbers = [0.0; 6];
                if numbers.iter_mut().any(|slot| reader.number().map(|value| *slot = value).is_none()) {
                    break;
                }
                let point = |index: usize| [base[0] + numbers[index], base[1] + numbers[index + 1]];
                curve(at, point(0), point(2), point(4))
            }
            b'A' => {
                let (Some(rx), Some(ry), Some(_tilt)) = (reader.number(), reader.number(), reader.number()) else { break };
                let (Some(large), Some(sweep)) = (reader.flag(), reader.flag()) else { break };
                let (Some(x), Some(y)) = (reader.number(), reader.number()) else { break };
                arc(at, [base[0] + x, base[1] + y], rx.max(ry), large, sweep)
            }
            _ => break,
        };
        let Some(&end) = next.last() else { break };
        if command.eq_ignore_ascii_case(&b'M') {
            runs.push((std::mem::take(&mut next), false));
            // More pairs after a move are lines.
            command = if relative { b'l' } else { b'L' };
        } else if let Some((points, _)) = runs.last_mut() {
            points.append(&mut next);
        }
        at = end;
    }
    runs.retain(|(points, _)| points.len() > 1);
    runs
}

/// A cubic curve from `from` to `to` as eight straight steps (without `from` itself).
fn curve(from: [f32; 2], c1: [f32; 2], c2: [f32; 2], to: [f32; 2]) -> Vec<[f32; 2]> {
    let steps = 8;
    (1..=steps)
        .map(|step| {
            let t = step as f32 / steps as f32;
            let u = 1.0 - t;
            let mix = |axis: usize| u * u * u * from[axis] + 3.0 * u * u * t * c1[axis] + 3.0 * u * t * t * c2[axis] + t * t * t * to[axis];
            [mix(0), mix(1)]
        })
        .collect()
}

/// A piece of a circle of radius `r` from `from` to `to` (without `from` itself). `large`: the long
/// way round; `sweep`: clockwise on the screen. A radius too small to reach is made just large enough.
fn arc(from: [f32; 2], to: [f32; 2], r: f32, large: bool, sweep: bool) -> Vec<[f32; 2]> {
    let (dx, dy) = ((to[0] - from[0]) / 2.0, (to[1] - from[1]) / 2.0);
    let half = (dx * dx + dy * dy).sqrt();
    if half <= f32::EPSILON || r <= f32::EPSILON {
        return vec![to];
    }
    let r = r.max(half);
    // The centre lies on the line through the middle, at a right angle to the chord.
    let away = (r * r - half * half).max(0.0).sqrt();
    let side = if large == sweep { -1.0 } else { 1.0 };
    let (mx, my) = ((from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0);
    let (cx, cy) = (mx + side * away * -dy / half, my + side * away * dx / half);
    let start = (from[1] - cy).atan2(from[0] - cx);
    let mut turn = (to[1] - cy).atan2(to[0] - cx) - start;
    if sweep && turn < 0.0 {
        turn += TAU;
    } else if !sweep && turn > 0.0 {
        turn -= TAU;
    }
    let steps = ((turn.abs() / (PI / 10.0)).ceil() as usize).max(2);
    let mut points: Vec<[f32; 2]> = (1..steps)
        .map(|step| start + turn * step as f32 / steps as f32)
        .map(|angle| [cx + r * angle.cos(), cy + r * angle.sin()])
        .collect();
    points.push(to);
    points
}

/// Paints `icon` in a square of `size` points around `center`.
pub fn paint(painter: &Painter, icon: Icon, center: Pos2, size: f32, color: Color32) {
    let scale = size / GRID;
    let origin = center - vec2(size, size) / 2.0;
    let place = |point: &[f32; 2]| pos2(origin.x + point[0] * scale, origin.y + point[1] * scale);
    let Some(runs) = RUNS.get(icon as usize) else { return };
    for run in runs {
        let points: Vec<Pos2> = run.points.iter().map(place).collect();
        let width = run.line * scale;
        for &index in &run.dots {
            painter.circle_filled(points[index], width / 2.0, color);
        }
        let stroke = if width > 0.0 { PathStroke::new(width, color) } else { PathStroke::NONE };
        painter.add(PathShape { points, closed: run.closed, fill: if run.filled { color } else { Color32::TRANSPARENT }, stroke });
    }
}

/// A plain dot or ring in the colours given (the swatch of a theme): not an icon, but drawn the same way.
pub fn swatch(painter: &Painter, center: Pos2, outer: Color32, ring: Color32, inner: Color32) {
    painter.circle(center, 10.0, outer, Stroke::new(1.0, ring));
    painter.circle_filled(center, 5.0, inner);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_reads_and_stays_on_the_grid() {
        assert_eq!(RUNS.len(), ALL.len());
        for (number, icon) in ALL.iter().enumerate() {
            assert_eq!(*icon as usize, number, "{icon:?} is not at its place in ALL");
            let runs = &RUNS[number];
            assert!(!runs.is_empty(), "{icon:?} has nothing to draw");
            for run in runs {
                assert!(run.points.len() > 1, "{icon:?}");
                for point in &run.points {
                    assert!(point.iter().all(|v| v.is_finite() && (0.0..=GRID).contains(v)), "{icon:?}: {point:?} is off the grid");
                }
            }
        }
    }

    #[test]
    fn a_path_is_read_like_svg_reads_it() {
        let runs = path_runs("M4 7h12M4 12h8");
        assert_eq!(runs, [(vec![[4.0, 7.0], [16.0, 7.0]], false), (vec![[4.0, 12.0], [12.0, 12.0]], false)]);
        // Numbers that run into each other, a closed shape, small letters.
        let runs = path_runs("M8.6 5.6l10 6.4-10 6.4z");
        assert_eq!(runs.len(), 1);
        assert!(runs[0].1);
        let ends: Vec<[f32; 2]> = runs[0].0.iter().map(|p| [(p[0] * 10.0).round() / 10.0, (p[1] * 10.0).round() / 10.0]).collect();
        assert_eq!(ends, [[8.6, 5.6], [18.6, 12.0], [8.6, 18.4]]);
        assert_eq!(path_runs("M1 1l1.4-.9v4.7")[0].0.len(), 3);
    }

    #[test]
    fn an_arc_ends_where_it_says_and_keeps_its_radius() {
        // A half circle of radius 8 from the top to the bottom, clockwise: it passes the right side.
        let points = arc([12.0, 4.0], [12.0, 20.0], 8.0, false, true);
        assert_eq!(points.last(), Some(&[12.0, 20.0]));
        assert!(points.iter().all(|p| (((p[0] - 12.0).powi(2) + (p[1] - 12.0).powi(2)).sqrt() - 8.0).abs() < 0.01));
        assert!(points.iter().any(|p| p[0] > 19.9), "it goes round the right-hand side");
        // The other way round passes the left side.
        assert!(arc([12.0, 4.0], [12.0, 20.0], 8.0, false, false).iter().any(|p| p[0] < 4.1));
    }

    #[test]
    fn corners_and_ends_get_round_dots() {
        let chevron = run(vec![[9.5, 6.5], [15.0, 12.0], [9.5, 17.5]], false, false, LINE);
        assert_eq!(chevron.dots, [0, 1, 2], "both ends and the corner");
        let ring = run(circle(12.0, 12.0, 8.0), true, false, LINE);
        assert!(ring.dots.is_empty(), "a curve has no corners");
    }
}
