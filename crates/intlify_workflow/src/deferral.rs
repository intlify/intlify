// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! How much of a project is put off, in words and as JSON.

use serde_json::{json, Value};

use crate::deferred::Deferred;
use crate::scope::Scope;
use crate::text::count;

/// How many places are put off, and in how many files.
pub(crate) fn places(deferred: Deferred) -> String {
    format!(
        "{} in {}",
        count(deferred.places, "place", "places"),
        count(deferred.files, "file", "files")
    )
}

/// How much is put off in the part `scope` of the project, with the verb that
/// follows, as in `3 places in 2 files are`. In a part of one kind of
/// diagnostic, the code of that kind stands for the word "places". In a part
/// that names the one file they are in, the number of files is left out.
pub(crate) fn amount(deferred: Deferred, scope: &Scope) -> String {
    let Deferred { places, files } = deferred;
    let are = if places == 1 { "is" } else { "are" };
    let what = match scope.kind() {
        Some(kind) => format!("{places} {kind}"),
        None => count(places, "place", "places"),
    };
    // The part may be the one file they are in.
    if files == 1 && !scope.within().is_empty() {
        format!("{what} {are}")
    } else {
        format!("{what} in {} {are}", count(files, "file", "files"))
    }
}

/// How much is put off, as JSON.
pub(crate) fn json(deferred: Deferred) -> Value {
    json!({ "count": deferred.places, "files": deferred.files })
}
