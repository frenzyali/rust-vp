//! The sleep timer: pause after a while, or when the file ends.
use std::time::{Duration, Instant};

use eframe::egui;

use super::App;
use super::controls::format_time;

/// An entry of the Sleep menu.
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
    At(Instant),
    EndOfFile,
}

impl Sleep {
    pub fn start(choice: SleepChoice, now: Instant) -> Self {
        match choice {
            SleepChoice::Off => Self::Off,
            SleepChoice::Minutes(minutes) => Self::At(now + Duration::from_secs(u64::from(minutes) * 60)),
            SleepChoice::EndOfFile => Self::EndOfFile,
        }
    }

    /// The text of the menu button, with the time left.
    pub fn label(self) -> String {
        match self {
            Self::Off => "Sleep".to_owned(),
            // Rounded up, so that a fresh 15 minute timer reads 15:00.
            Self::At(end) => format!("Sleep {}", format_time(end.saturating_duration_since(Instant::now()).as_secs_f64().ceil())),
            Self::EndOfFile => "Sleep: end of file".to_owned(),
        }
    }
}

impl App {
    /// Pauses when the time is up, and asks to be woken then (nothing else may redraw the window).
    pub(super) fn sleep_tick(&mut self, ctx: &egui::Context) {
        let Sleep::At(end) = self.sleep else { return };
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
        assert_eq!(Sleep::start(SleepChoice::Minutes(15), now), Sleep::At(now + Duration::from_secs(900)));
        assert_eq!(Sleep::start(SleepChoice::EndOfFile, now), Sleep::EndOfFile);
        assert_eq!(Sleep::start(SleepChoice::Minutes(15), Instant::now()).label(), "Sleep 15:00");
    }
}
