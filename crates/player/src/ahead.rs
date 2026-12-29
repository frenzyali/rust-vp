//! Reads the film a little ahead of the player, so that a drive that stops answering for a few
//! seconds does not stop the film (issue 137).
//!
//! libmpv can read ahead by itself, but keeps what it read in the program's own memory. This reads
//! the same part of the file and throws it away: the system then has it in its file cache, which
//! is memory nobody else is using at the moment and which the system takes back when somebody
//! does. When libmpv gets to that part, it comes from there and not from the drive.
//!
//! The reading is done by a thread of its own, which is never waited for: a drive that hangs can
//! hold it up for a long time.

use std::fs::File;
use std::io::{ErrorKind, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, PoisonError};

/// How far ahead of the player the file is read: 25 s of a 1080p film with 21 Mbit/s, 7 s of a 4K
/// film with 70 Mbit/s.
const WINDOW: u64 = 64 * 1024 * 1024;

/// How much is read at once. This is all the memory the reading itself needs.
const CHUNK: usize = 256 * 1024;

/// The player has to move this far before the thread is told.
const STEP: u64 = 1024 * 1024;

/// What the thread is to do.
#[derive(Debug, Clone, Default, PartialEq)]
struct Wish {
    /// The file that is playing.
    file: Option<PathBuf>,
    /// Where in the file the player is, in bytes.
    at: u64,
    /// The player is gone.
    quit: bool,
}

type Shared = Arc<(Mutex<Wish>, Condvar)>;

/// The part of the file that has been read.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Done {
    from: u64,
    to: u64,
}

impl Done {
    /// Where to read next for a player at `at`; `None` if enough has been read.
    fn next(&mut self, at: u64) -> Option<u64> {
        if at < self.from || at > self.to {
            // The player jumped, or is faster than the drive: go on from where it is.
            *self = Self { from: at, to: at };
        }
        (self.to < at.saturating_add(WINDOW)).then_some(self.to)
    }
}

/// Reads ahead in the file that is playing. The thread starts with the first file.
#[derive(Debug, Default)]
pub(crate) struct ReadAhead {
    shared: Option<Shared>,
    told: Wish,
    failed: bool,
}

impl ReadAhead {
    /// Says which file is playing and where in it the player is. Cheap; call it every frame.
    pub(crate) fn follow(&mut self, file: Option<&Path>, at: Option<u64>) {
        // Nothing is read before it is known where: that would only get in the player's way.
        let (file, at) = match (file, at) {
            (Some(file), Some(at)) => (Some(file), at),
            _ => (None, 0),
        };
        let same_file = self.told.file.as_deref() == file;
        if same_file && at >= self.told.at && at - self.told.at < STEP {
            return;
        }
        if self.shared.is_none() {
            if file.is_none() || self.failed {
                return;
            }
            self.start();
        }
        let Some(shared) = &self.shared else {
            return;
        };
        self.told.at = at;
        if !same_file {
            self.told.file = file.map(Path::to_path_buf);
        }
        tell(shared, self.told.clone());
    }

    fn start(&mut self) {
        let shared = Shared::default();
        let theirs = Arc::clone(&shared);
        let thread = std::thread::Builder::new()
            .name("read-ahead".to_owned())
            .stack_size(128 * 1024)
            .spawn(move || work(&theirs));
        // Without the thread everything still plays, only without this help.
        self.failed = thread.is_err();
        self.shared = thread.is_ok().then_some(shared);
    }
}

impl Drop for ReadAhead {
    fn drop(&mut self) {
        if let Some(shared) = &self.shared {
            // Not waited for, see the top of this file.
            tell(shared, Wish { quit: true, ..Wish::default() });
        }
    }
}

fn tell(shared: &Shared, wish: Wish) {
    *shared.0.lock().unwrap_or_else(PoisonError::into_inner) = wish;
    shared.1.notify_one();
}

/// The thread. The lock is never held while the drive is read.
fn work(shared: &Shared) {
    let (lock, news) = &**shared;
    let mut path: Option<PathBuf> = None;
    // `None` also when the file is on the network or cannot be read any more; it is not tried again.
    let mut file: Option<File> = None;
    let mut done = Done::default();
    let mut end: Option<u64> = None;
    let mut buffer = Vec::new();
    loop {
        let (changed, next) = {
            let mut wish = lock.lock().unwrap_or_else(PoisonError::into_inner);
            loop {
                if wish.quit {
                    return;
                }
                if wish.file != path {
                    break (Some(wish.file.clone()), None);
                }
                if file.is_some()
                    && let Some(next) = done.next(wish.at).filter(|&next| end.is_none_or(|end| next < end))
                {
                    break (None, Some(next));
                }
                wish = news.wait(wish).unwrap_or_else(PoisonError::into_inner);
            }
        };
        if let Some(new) = changed {
            // The old file is closed first: an open one cannot be deleted on Windows.
            drop(file.take());
            // Asked here and not in `follow`: a drive in trouble may take long to answer that, too.
            let near = new.as_deref().filter(|new| !on_the_network(new));
            file = near.and_then(|near| File::open(near).ok());
            path = new;
            done = Done::default();
            end = None;
        }
        if let (Some(open), Some(next)) = (&mut file, next) {
            buffer.resize(CHUNK, 0);
            match open.seek(SeekFrom::Start(next)).and_then(|_| open.read(&mut buffer)) {
                Ok(0) => end = Some(next),
                Ok(read) => done.to = next + read as u64,
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(_) => file = None,
            }
        }
    }
}

/// Whether the file is on another computer. libmpv reads far ahead by itself there, and whether the
/// system keeps what was read is up to the other computer: the film might be fetched twice.
#[cfg(windows)]
fn on_the_network(file: &Path) -> bool {
    use std::path::{Component, Prefix};

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetDriveTypeW(root: *const u16) -> u32;
    }
    const DRIVE_REMOTE: u32 = 4;

    let Some(Component::Prefix(prefix)) = file.components().next() else {
        return false;
    };
    match prefix.kind() {
        Prefix::UNC(..) | Prefix::VerbatimUNC(..) => true,
        Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => {
            let root = [u16::from(letter), u16::from(b':'), u16::from(b'\\'), 0];
            // SAFETY: `root` is a NUL-terminated string that outlives the call.
            unsafe { GetDriveTypeW(root.as_ptr()) == DRIVE_REMOTE }
        }
        _ => false,
    }
}

#[cfg(not(windows))]
fn on_the_network(_file: &Path) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reading_goes_on_until_the_window_is_full() {
        let mut done = Done::default();
        assert_eq!(done.next(0), Some(0));
        done.to = WINDOW;
        assert_eq!(done.next(0), None, "enough has been read");
        assert_eq!(done.next(STEP), Some(WINDOW), "the player moved on");
    }

    #[test]
    fn a_jump_starts_again_at_the_player() {
        let mut done = Done { from: 1000, to: 5000 };
        assert_eq!(done.next(2000), Some(5000), "still inside: nothing is read twice");
        assert_eq!(done.next(9000), Some(9000), "ahead of everything read so far");
        assert_eq!(done.next(10), Some(10), "back before it");
        assert_eq!(done, Done { from: 10, to: 10 });
    }

    #[test]
    fn nothing_starts_without_a_file_and_a_place_in_it() {
        let mut ahead = ReadAhead::default();
        ahead.follow(None, None);
        ahead.follow(Some(Path::new("film.mkv")), None);
        assert!(ahead.shared.is_none());
    }

    #[test]
    fn a_file_is_read_let_go_and_a_missing_one_does_no_harm() {
        let path = std::env::temp_dir().join(format!("rust-vp-ahead-{}", std::process::id()));
        std::fs::write(&path, vec![7; 3 * CHUNK]).expect("a test file");
        let mut ahead = ReadAhead::default();
        ahead.follow(Some(Path::new("/does/not/exist.mkv")), Some(0));
        ahead.follow(Some(&path), Some(0));
        ahead.follow(None, None);
        assert_eq!(ahead.told, Wish::default());
        std::fs::remove_file(&path).expect("the file can be deleted");
    }
}
