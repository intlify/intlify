// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! What is denied only for a moment.
//!
//! On Windows a file that was removed is there still until it is closed, and
//! is denied meanwhile to whoever would open it, as a file they have no right
//! to is. One that another program has open, as Git does to look for changes,
//! may not be replaced until it is closed there. So what is denied is tried
//! again before that is told. Elsewhere a file is there or it is gone.

use std::io;
use std::thread;
use std::time::Duration;

/// How often what is denied is tried.
const TRIES: usize = 40;

/// How long is waited before each try but the first.
const PAUSE: Duration = Duration::from_millis(5);

/// `ERROR_SHARING_VIOLATION`: another has the file open, and does not share it.
pub(super) const IN_USE: i32 = 32;

/// Do `what` with a file, once it is no longer denied only for a moment. A
/// test denies on every system.
pub(super) fn once_allowed<T>(what: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    tried(cfg!(any(windows, test)), what)
}

/// Whether `error` is that a file is denied, for whichever reason.
fn is_denied(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::PermissionDenied || error.raw_os_error() == Some(IN_USE)
}

/// Do `what`, again where it is denied and that `may_pass`.
fn tried<T>(may_pass: bool, mut what: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    for _ in 1..TRIES {
        match what() {
            Err(error) if may_pass && is_denied(&error) => {
                thread::sleep(PAUSE);
            }
            done => return done,
        }
    }
    what()
}

#[cfg(test)]
mod tests {
    use std::io::ErrorKind::{self, NotFound, PermissionDenied};

    use super::*;

    use std::time::Instant;

    /// What comes of something that fails in each of these ways, one after
    /// another, and is done then, and how often it is tried.
    fn failing(may_pass: bool, failures: &[ErrorKind]) -> (Result<(), ErrorKind>, usize) {
        let mut tries = 0;
        let done = tried(may_pass, || {
            tries += 1;
            failures
                .get(tries - 1)
                .map_or(Ok(()), |failure| Err((*failure).into()))
        });
        (done.map_err(|error| error.kind()), tries)
    }

    #[test]
    fn what_is_denied_for_a_moment_is_done_after_it() {
        assert_eq!(failing(true, &[]), (Ok(()), 1));
        assert_eq!(failing(true, &[PermissionDenied; 3]), (Ok(()), 4));
        assert_eq!(
            failing(true, &[PermissionDenied; TRIES - 1]),
            (Ok(()), TRIES)
        );
    }

    #[test]
    fn what_goes_on_being_denied_is_told_as_that() {
        let start = Instant::now();
        assert_eq!(
            failing(true, &[PermissionDenied; TRIES]),
            (Err(PermissionDenied), TRIES)
        );
        // Not sooner than what lasts for a moment ends.
        assert!(start.elapsed() >= Duration::from_millis(190));
    }

    #[test]
    fn what_another_has_open_is_done_once_it_is_closed() {
        let mut tries = 0;
        let done = tried(true, || {
            tries += 1;
            if tries < 3 {
                return Err(io::Error::from_raw_os_error(IN_USE));
            }
            Ok(tries)
        });
        assert_eq!(done.unwrap(), 3);
    }

    #[test]
    fn a_failure_of_another_kind_is_told_at_once() {
        assert_eq!(failing(true, &[NotFound]), (Err(NotFound), 1));
        assert_eq!(
            failing(true, &[PermissionDenied, NotFound]),
            (Err(NotFound), 2)
        );
    }

    #[test]
    fn what_is_denied_where_that_does_not_pass_is_told_at_once() {
        assert_eq!(
            failing(false, &[PermissionDenied]),
            (Err(PermissionDenied), 1)
        );
    }
}
