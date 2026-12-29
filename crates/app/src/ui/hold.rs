//! The Space key: a quick tap pauses, holding it plays at double speed until it is released.
use std::time::{Duration, Instant};

use super::App;
use super::actions::{Action, speed_label};
use super::icons::Icon;

/// Held longer than this, Space is no longer a tap.
const TAP_TIME: Duration = Duration::from_millis(350);
const HOLD_SPEED: f64 = 2.0;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum Hold {
    #[default]
    Idle,
    /// Space went down at this moment; a tap or a hold, not known yet.
    Waiting(Instant),
    /// Playing fast. `back`: the speed before. `paused`: it was paused before.
    Fast { back: f64, paused: bool },
}

/// What happened to the Space key since the last frame.
#[derive(Debug, Clone, Copy, Default)]
struct SpaceKey {
    /// Pressed now (not the repeats Windows sends while a key is held).
    pressed: bool,
    released: bool,
    /// Down at the end of the frame. Neither down nor released: the window lost the keyboard.
    down: bool,
}

#[derive(Debug, PartialEq)]
enum Step {
    Nothing,
    Tap,
    Start,
    End { back: f64, paused: bool },
}

impl Hold {
    /// `Start` leaves the state for the caller to set: only the player knows the speed before.
    fn step(&mut self, key: SpaceKey, now: Instant) -> Step {
        if key.pressed && *self == Self::Idle {
            *self = Self::Waiting(now);
        }
        match *self {
            Self::Waiting(_) if !key.down => {
                *self = Self::Idle;
                if key.released { Step::Tap } else { Step::Nothing }
            }
            Self::Waiting(since) if now.duration_since(since) >= TAP_TIME => {
                *self = Self::Idle;
                Step::Start
            }
            Self::Fast { back, paused } if !key.down => {
                *self = Self::Idle;
                Step::End { back, paused }
            }
            _ => Step::Nothing,
        }
    }

    /// The speed to remember: never the one that only lasts while the key is held.
    pub fn lasting_speed(self, now: f64) -> f64 {
        if let Self::Fast { back, .. } = self { back } else { now }
    }

    /// Another speed was chosen while the key is held: that one stays.
    pub fn speed_chosen(&mut self) {
        if matches!(self, Self::Fast { .. }) {
            *self = Self::Idle;
        }
    }

    /// Another file starts: the pause belonged to the one before.
    pub fn new_file(&mut self) {
        if let Self::Fast { paused, .. } = self {
            *paused = false;
        }
    }
}

impl App {
    /// Follows the Space key; returns the pause / play of a tap.
    pub(super) fn hold_tick(&mut self, ctx: &egui::Context) -> Option<Action> {
        let typing = ctx.egui_wants_keyboard_input();
        let key = ctx.input(|i| {
            let mut key = SpaceKey { down: i.key_down(egui::Key::Space), ..SpaceKey::default() };
            for event in &i.events {
                if let egui::Event::Key { key: egui::Key::Space, pressed, repeat, modifiers, .. } = event {
                    // As for the other keys: not while typing, nor with Ctrl or Alt.
                    key.pressed |= *pressed && !repeat && !typing && !modifiers.command && !modifiers.alt;
                    key.released |= !pressed;
                }
            }
            key
        });
        match self.hold.step(key, Instant::now()) {
            Step::Nothing => {}
            Step::Tap => return Some(Action::TogglePause),
            Step::Start => self.start_hold(),
            Step::End { back, paused } => self.end_hold(back, paused),
        }
        match self.hold {
            Hold::Idle => {}
            Hold::Waiting(since) => ctx.request_repaint_after(TAP_TIME.saturating_sub(since.elapsed())),
            Hold::Fast { .. } => {
                if let Ok(player) = &self.player {
                    self.extras.say(Icon::Speed, format!("{} speed", speed_label(player.state().speed)));
                }
            }
        }
        None
    }

    /// The key's release is not heard once another window has the keyboard, or this one is minimised.
    pub(super) fn hold_focus_check(&mut self, ctx: &egui::Context) {
        if let Hold::Fast { back, paused } = self.hold
            && !ctx.input(|i| i.raw.focused)
        {
            self.hold = Hold::Idle;
            self.end_hold(back, paused);
        }
    }

    fn start_hold(&mut self) {
        let Ok(player) = &mut self.player else { return };
        let st = player.state();
        if st.file.is_none() {
            return;
        }
        self.hold = Hold::Fast { back: st.speed, paused: st.paused };
        // Someone already watching at 3x must not be slowed down.
        player.set_speed(st.speed.max(HOLD_SPEED));
        if st.paused {
            player.play();
        }
    }

    fn end_hold(&mut self, back: f64, paused: bool) {
        self.extras.quiet();
        let Ok(player) = &mut self.player else { return };
        player.set_speed(back);
        if paused && player.state().file.is_some() {
            player.pause();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Hold, SpaceKey, Step, TAP_TIME};
    use std::time::{Duration, Instant};

    const PRESS: SpaceKey = SpaceKey { pressed: true, released: false, down: true };
    const HELD: SpaceKey = SpaceKey { pressed: false, released: false, down: true };
    const RELEASE: SpaceKey = SpaceKey { pressed: false, released: true, down: false };
    const FOCUS_LOST: SpaceKey = SpaceKey { pressed: false, released: false, down: false };

    #[test]
    fn a_quick_tap_pauses_once() {
        let now = Instant::now();
        let mut hold = Hold::default();
        assert_eq!(hold.step(PRESS, now), Step::Nothing);
        assert_eq!(hold.step(HELD, now + Duration::from_millis(100)), Step::Nothing);
        assert_eq!(hold.step(RELEASE, now + Duration::from_millis(120)), Step::Tap);
        assert_eq!(hold.step(FOCUS_LOST, now + TAP_TIME * 2), Step::Nothing);
    }

    #[test]
    fn a_tap_within_one_frame_still_counts() {
        let key = SpaceKey { pressed: true, released: true, down: false };
        assert_eq!(Hold::default().step(key, Instant::now()), Step::Tap);
    }

    #[test]
    fn holding_starts_once_and_releasing_goes_back_without_a_pause() {
        let now = Instant::now();
        let mut hold = Hold::default();
        hold.step(PRESS, now);
        assert_eq!(hold.step(HELD, now + TAP_TIME), Step::Start);
        hold = Hold::Fast { back: 1.25, paused: false };
        assert_eq!(hold.step(HELD, now + TAP_TIME * 2), Step::Nothing);
        assert_eq!(hold.step(RELEASE, now + TAP_TIME * 3), Step::End { back: 1.25, paused: false });
        assert_eq!(hold, Hold::Idle);
    }

    #[test]
    fn losing_the_keyboard_ends_a_hold_but_is_not_a_tap() {
        let now = Instant::now();
        let mut hold = Hold::default();
        hold.step(PRESS, now);
        assert_eq!(hold.step(FOCUS_LOST, now), Step::Nothing);
        assert_eq!(hold, Hold::Idle);
        hold = Hold::Fast { back: 1.0, paused: true };
        assert_eq!(hold.step(FOCUS_LOST, now), Step::End { back: 1.0, paused: true });
    }

    #[test]
    fn the_held_speed_is_not_remembered_but_a_chosen_one_is() {
        let mut hold = Hold::Fast { back: 1.5, paused: false };
        assert_eq!(hold.lasting_speed(2.0), 1.5);
        hold.speed_chosen();
        assert_eq!(hold.lasting_speed(3.0), 3.0);
        assert_eq!(hold.step(RELEASE, Instant::now()), Step::Nothing, "the chosen speed stays");
    }

    #[test]
    fn a_file_that_starts_during_a_hold_is_not_paused_by_the_release() {
        let mut hold = Hold::Fast { back: 1.0, paused: true };
        hold.new_file();
        assert_eq!(hold.step(RELEASE, Instant::now()), Step::End { back: 1.0, paused: false });
    }
}
