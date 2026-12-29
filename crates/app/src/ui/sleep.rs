//! The sleep timer: pause after a while, or when the file ends.
use std::time::{Duration, Instant};

use super::App;
use super::bar::format_time;

/// An entry of the Sleep timer page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SleepChoice {
    Off,
    Minutes(u32),
    EndOfFile,
}

impl SleepChoice {
    pub const ALL: [Self; 6] =
        [Self::Off, Self::Minutes(15), Self::Minutes(30), Self::Minutes(60), Self::Minutes(90), Self::EndOfFile];

    pub fn label(self) -> String {
        match self {
            Self::Off => "Off".to_owned(),
            Self::Minutes(minutes) => format!("{minutes} minutes"),
            Self::EndOfFile => "End of this file".to_owned(),
        }
    }
}

/// The running timer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sleep {
    Off,
    /// Pauses at `end`; `minutes` is what was chosen, so the page can tick that entry.
    At { end: Instant, minutes: u32 },
    EndOfFile,
}

impl Sleep {
    pub fn start(choice: SleepChoice, now: Instant) -> Self {
        match choice {
            SleepChoice::Off => Self::Off,
            SleepChoice::Minutes(minutes) => Self::At { end: now + Duration::from_secs(u64::from(minutes) * 60), minutes },
            SleepChoice::EndOfFile => Self::EndOfFile,
        }
    }

    /// The entry of the page this timer came from.
    pub fn choice(self) -> SleepChoice {
        match self {
            Self::Off => SleepChoice::Off,
            Self::At { minutes, .. } => SleepChoice::Minutes(minutes),
            Self::EndOfFile => SleepChoice::EndOfFile,
        }
    }

    /// The time left as `14:32`; `None` when no clock is running.
    pub fn left(self, now: Instant) -> Option<String> {
        match self {
            // Rounded up, so that a fresh 15 minute timer reads 15:00.
            Self::At { end, .. } => Some(format_time(end.saturating_duration_since(now).as_secs_f64().ceil())),
            Self::Off | Self::EndOfFile => None,
        }
    }

    /// What the Sleep tile says.
    pub fn summary(self, now: Instant) -> String {
        match self {
            Self::Off => "Off".to_owned(),
            Self::At { .. } => format!("{} left", self.left(now).unwrap_or_default()),
            Self::EndOfFile => "End of file".to_owned(),
        }
    }
}

impl App {
    /// Pauses when the time is up, and asks to be woken then (nothing else may redraw the window).
    pub(super) fn sleep_tick(&mut self, ctx: &egui::Context) {
        let Sleep::At { end, .. } = self.sleep else { return };
        let left = end.saturating_duration_since(Instant::now());
        if !left.is_zero() {
            // Once a second, for the countdown.
            ctx.request_repaint_after(left.min(Duration::from_secs(1)));
            return;
        }
        self.sleep = Sleep::Off;
        // A next episode still being looked for must not start now.
        self.next_episode = None;
        if let Ok(player) = &mut self.player
            && player.state().file.is_some()
        {
            player.pause();
        }
        self.remember_position(true);
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::{Sleep, SleepChoice};
    use std::time::{Duration, Instant};

    #[test]
    fn a_choice_starts_the_matching_timer() {
        let now = Instant::now();
        assert_eq!(Sleep::start(SleepChoice::Off, now), Sleep::Off);
        let quarter = Sleep::start(SleepChoice::Minutes(15), now);
        assert_eq!(quarter, Sleep::At { end: now + Duration::from_secs(900), minutes: 15 });
        assert_eq!(Sleep::start(SleepChoice::EndOfFile, now), Sleep::EndOfFile);
        assert_eq!(quarter.left(now).as_deref(), Some("15:00"));
        assert_eq!(quarter.summary(now + Duration::from_secs(28)), "14:32 left");
        assert_eq!(quarter.choice(), SleepChoice::Minutes(15));
        assert_eq!(Sleep::Off.summary(now), "Off");
        assert_eq!(Sleep::EndOfFile.left(now), None);
    }
}
