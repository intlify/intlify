// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! What the CLI's unit tests share: a temporary root that removes itself.

use std::ops::Deref;
use std::path::Path;

use tempfile::{Builder, TempDir};

/// A temporary directory that is removed when the test drops it, even when
/// an assertion fails first.
pub(crate) struct TempRoot(TempDir);

impl TempRoot {
    /// Create an empty directory whose name starts with `intlify-cli-<name>-`.
    pub(crate) fn new(name: &str) -> Self {
        Self(
            Builder::new()
                .prefix(&format!("intlify-cli-{name}-"))
                .tempdir()
                .expect("a temporary root"),
        )
    }
}

impl Deref for TempRoot {
    type Target = Path;

    fn deref(&self) -> &Path {
        self.0.path()
    }
}
