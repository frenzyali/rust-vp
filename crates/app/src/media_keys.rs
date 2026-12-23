//! The media keys of a keyboard or headset, also while another window is in front or ours is
//! minimised, through Windows' System Media Transport Controls. Unlike a global hotkey this lets
//! Windows decide which program gets a key, so a music app keeps working, and it fills the media
//! box Windows shows (file name, playing or paused). Elsewhere than Windows it does nothing.

/// A media key, as Windows reports it.
#[cfg_attr(not(windows), allow(dead_code))] // only Windows reports them
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Key {
    Play,
    Pause,
    Stop,
    Next,
    Previous,
}

/// What Windows is told: the file's name and whether it is playing. `None` = nothing is loaded,
/// and the keys are left to other programs.
#[derive(Clone, PartialEq, Eq)]
pub struct NowPlaying {
    pub title: String,
    pub playing: bool,
}

#[cfg(windows)]
pub use win::MediaKeys;

#[cfg(windows)]
mod win {
    use std::sync::mpsc::{self, Receiver};

    use eframe::egui;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Foundation::TypedEventHandler;
    use windows::Media::{
        MediaPlaybackStatus, MediaPlaybackType, SystemMediaTransportControls,
        SystemMediaTransportControlsButton as Button,
        SystemMediaTransportControlsButtonPressedEventArgs as Pressed,
    };
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::WinRT::ISystemMediaTransportControlsInterop;
    use windows::core::{HSTRING, Ref};

    use super::{Key, NowPlaying};

    pub struct MediaKeys {
        controls: SystemMediaTransportControls,
        keys: Receiver<Key>,
        shown: Option<NowPlaying>,
    }

    impl MediaKeys {
        /// `None` when Windows does not offer the controls: the app then works as before.
        /// A pressed key repaints `ctx`, which wakes the app even while it is minimised.
        pub fn new(window: &impl HasWindowHandle, ctx: egui::Context) -> Option<Self> {
            let RawWindowHandle::Win32(handle) = window.window_handle().ok()?.as_raw() else { return None };
            Self::attach(HWND(handle.hwnd.get() as *mut _), ctx).ok()
        }

        fn attach(window: HWND, ctx: egui::Context) -> windows::core::Result<Self> {
            let interop = windows::core::factory::<SystemMediaTransportControls, ISystemMediaTransportControlsInterop>()?;
            // SAFETY: `window` is the handle of our own window, which exists for as long as the app.
            let controls: SystemMediaTransportControls = unsafe { interop.GetForWindow(window)? };
            let (tx, keys) = mpsc::channel();
            controls.ButtonPressed(&TypedEventHandler::new(move |_, args: Ref<Pressed>| {
                let key = match args.ok()?.Button()? {
                    Button::Play => Key::Play,
                    Button::Pause => Key::Pause,
                    Button::Stop => Key::Stop,
                    Button::Next => Key::Next,
                    Button::Previous => Key::Previous,
                    _ => return Ok(()),
                };
                // This runs on a Windows thread: the app picks the key up on its own.
                if tx.send(key).is_ok() {
                    ctx.request_repaint();
                }
                Ok(())
            }))?;
            controls.SetIsPlayEnabled(true)?;
            controls.SetIsPauseEnabled(true)?;
            controls.SetIsStopEnabled(true)?;
            controls.SetIsNextEnabled(true)?;
            controls.SetIsPreviousEnabled(true)?;
            controls.SetIsEnabled(false)?;
            Ok(Self { controls, keys, shown: None })
        }

        /// The keys pressed since the last call.
        pub fn pressed(&self) -> Vec<Key> {
            self.keys.try_iter().collect()
        }

        /// Cheap to call often: Windows is only told about changes.
        pub fn show(&mut self, now: Option<NowPlaying>) {
            if self.shown != now && self.update(now.as_ref()).is_ok() {
                self.shown = now;
            }
        }

        fn update(&self, now: Option<&NowPlaying>) -> windows::core::Result<()> {
            let display = self.controls.DisplayUpdater()?;
            let Some(now) = now else {
                display.ClearAll()?;
                display.Update()?;
                self.controls.SetPlaybackStatus(MediaPlaybackStatus::Closed)?;
                return self.controls.SetIsEnabled(false);
            };
            self.controls.SetIsEnabled(true)?;
            self.controls.SetPlaybackStatus(if now.playing {
                MediaPlaybackStatus::Playing
            } else {
                MediaPlaybackStatus::Paused
            })?;
            display.SetType(MediaPlaybackType::Video)?;
            display.VideoProperties()?.SetTitle(&HSTRING::from(&now.title))?;
            display.Update()
        }
    }
}

#[cfg(not(windows))]
pub struct MediaKeys;

#[cfg(not(windows))]
impl MediaKeys {
    pub fn new<W>(_window: &W, _ctx: eframe::egui::Context) -> Option<Self> {
        None
    }

    pub fn pressed(&self) -> Vec<Key> {
        Vec::new()
    }

    pub fn show(&mut self, _now: Option<NowPlaying>) {}
}
