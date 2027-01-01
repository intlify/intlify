// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! What keeps two processes from writing one directory at once, such as that of
//! the state.
//!
//! The lock is the operating system's, so it ends with the process that holds
//! it, however that ends, and leaves nothing behind. Elsewhere than on Windows
//! it is taken on the directory itself. Windows locks no directory, so there a
//! file in it is opened that no other may open, and that is removed when it is
//! closed.
//!
//! A lock that another holds is waited for, but not for long. A process this
//! one starts holds it too, from where it is started until it runs its own
//! program, so a lock may be held for a moment though nothing writes.
//!
//! Some file systems, such as one mounted over a network, have no locks. A
//! write goes on without one there: that nothing else wrote the state is still
//! checked before it is replaced.

use std::fs::File;
use std::io;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

/// The file that is there on Windows while a process writes.
pub(super) const LOCK: &str = "writing.lock";

/// How long another that holds the lock is waited for.
const WAIT: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 2 });

/// How long is waited before the lock is tried again.
const PAUSE: Duration = Duration::from_millis(5);

/// The right to write the files of a directory, until it is dropped.
#[derive(Debug)]
pub struct Lock {
    /// What the lock is on, where the file system has locks.
    _held: Option<File>,
}

impl Lock {
    /// Take the lock on `dir`, unless another goes on holding it: then there is
    /// none to give, after a short wait.
    ///
    /// # Errors
    ///
    /// Returns why `dir` cannot be opened, such as where there is none.
    pub fn take(dir: &Path) -> io::Result<Option<Self>> {
        let end = Instant::now() + WAIT;
        loop {
            let taken = Self::try_take(dir)?;
            if taken.is_some() || Instant::now() >= end {
                return Ok(taken);
            }
            thread::sleep(PAUSE);
        }
    }

    /// Take the lock on `dir`, unless another holds it now.
    #[cfg(not(windows))]
    fn try_take(dir: &Path) -> io::Result<Option<Self>> {
        use std::fs::TryLockError;

        let dir = File::open(dir)?;
        Ok(match dir.try_lock() {
            Ok(()) => Some(Self { _held: Some(dir) }),
            Err(TryLockError::WouldBlock) => None,
            // The file system has no locks.
            Err(TryLockError::Error(_)) => Some(Self { _held: None }),
        })
    }

    /// Take the lock on `dir`, unless another holds it now.
    #[cfg(windows)]
    fn try_take(dir: &Path) -> io::Result<Option<Self>> {
        use std::os::windows::fs::OpenOptionsExt;

        use super::denied::{once_allowed, IN_USE};

        /// `FILE_FLAG_DELETE_ON_CLOSE`.
        const DELETE_ON_CLOSE: u32 = 0x0400_0000;
        /// `FILE_FLAG_OPEN_REPARSE_POINT`: a link itself is opened, and not
        /// what it leads to, which would be removed.
        const NOT_FOLLOWED: u32 = 0x0020_0000;

        let mut options = File::options();
        options
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(0)
            .custom_flags(DELETE_ON_CLOSE | NOT_FOLLOWED);
        once_allowed(|| match options.open(dir.join(LOCK)) {
            Ok(file) => Ok(Some(Self { _held: Some(file) })),
            // Another holds the lock.
            Err(error) if error.raw_os_error() == Some(IN_USE) => Ok(None),
            Err(error) => Err(error),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_holds_the_lock_until_it_is_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let first = Lock::take(dir.path()).unwrap().expect("nothing holds it");
        assert!(Lock::try_take(dir.path()).unwrap().is_none());
        assert!(Lock::take(dir.path()).unwrap().is_none());
        drop(first);
        assert!(Lock::try_take(dir.path()).unwrap().is_some());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn a_lock_held_for_a_moment_is_waited_for() {
        let dir = tempfile::tempdir().unwrap();
        let first = Lock::take(dir.path()).unwrap();
        thread::scope(|scope| {
            let second = scope.spawn(|| Lock::take(dir.path()));
            thread::sleep(PAUSE * 4);
            drop(first);
            assert!(second.join().unwrap().unwrap().is_some());
        });
    }

    /// The link goes when the lock is dropped, as a file there does.
    #[cfg(windows)]
    #[test]
    fn what_a_link_in_the_place_of_the_lock_leads_to_is_left() {
        let dir = tempfile::tempdir().unwrap();
        let (state, file) = (dir.path().join("registry"), dir.path().join("mine.txt"));
        std::fs::create_dir(&state).unwrap();
        std::fs::write(&file, b"mine").unwrap();
        // Windows lets not everyone make a link.
        if std::os::windows::fs::symlink_file(&file, state.join(LOCK)).is_err() {
            return;
        }
        drop(Lock::take(&state).unwrap().expect("nothing holds it"));
        assert_eq!(std::fs::read(&file).unwrap(), b"mine");
        assert_eq!(std::fs::read_dir(&state).unwrap().count(), 0);
    }

    #[test]
    fn a_directory_that_is_not_there_cannot_be_locked() {
        let dir = tempfile::tempdir().unwrap();
        assert!(Lock::take(&dir.path().join("registry")).is_err());
    }
}
