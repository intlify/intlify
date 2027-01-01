// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! What the workflow's unit tests share.

use std::path::{Path, PathBuf};

use crate::deferred::{Deferrable, Deferral, Record};
use crate::identity::{Blocking, Explained, Retired, Warning};
use crate::place::{Former, Place};
use crate::project::state_dir;
use crate::release::digest;

/// A project configuration with one `web-app` profile, which requests and
/// sources English.
pub(crate) const CONFIG: &str = r#"{
  "schemaVersion": "0",
  "profiles": {
    "web-app": {
      "projectId": "storefront",
      "selectionScope": "storefront.web",
      "requestedLocales": ["en"],
      "defaultRequestedLocale": "en",
      "defaultSourceLocale": "en",
      "policies": {},
      "targetProfiles": {},
      "deploymentGroups": {}
    }
  }
}
"#;

/// Where a message was, at `location` in a file that is still read.
pub(crate) fn former(location: &str) -> Former {
    Former {
        location: location.to_owned(),
        is_read: true,
    }
}

/// The ID `id`, retired from `place`.
pub(crate) fn retired_at(id: &str, place: &Place) -> Retired {
    Retired {
        id: id.to_owned(),
        was: former(&place.location()),
        text: place.text.clone(),
    }
}

/// A diagnostic of `code`, explained, at `line` of the file at `path`, that
/// stops a command.
pub(crate) fn blocking(code: &str, path: &str, line: usize) -> Blocking {
    Blocking {
        place: Place {
            path: path.to_owned(),
            line,
            column: 1,
            text: "'a'".to_owned(),
        },
        reason: code.to_owned(),
        explained: Some(Explained {
            about: None,
            meaning: format!("It is {code}."),
            fix: "Fix it.".to_owned(),
        }),
    }
}

/// As [`blocking`], for one that a command warns of.
pub(crate) fn warning(code: &str, path: &str, line: usize) -> Warning {
    let Blocking {
        place,
        reason,
        explained,
    } = blocking(code, path, line);
    Warning {
        place,
        reason,
        explained,
    }
}

/// What the author of a project put off: each of `places`, and as many more of
/// each path in `gone` as it says, which the sources hold no more.
pub(crate) fn put_off(places: Vec<Warning>, gone: &[(&str, usize)]) -> Deferral {
    put_off_with(places, gone, &[])
}

/// The same, and as many more of each path in `unread` as it says, whose file
/// cannot be read.
pub(crate) fn put_off_with(
    places: Vec<Warning>,
    gone: &[(&str, usize)],
    unread: &[(&str, usize)],
) -> Deferral {
    let mut record = Record::default();
    for (path, count) in gone.iter().chain(unread) {
        let there = vec![Deferrable::of_page("Gone"); *count];
        record.add(path, &there, |_| true);
    }
    let unread = unread.iter().map(|(path, _)| ((*path).to_owned(), None));
    Deferral::new(record, places, &unread.collect())
}

/// Make `record` that of the project at `root`.
pub(crate) fn write_record(record: &Record, root: &Path) {
    let before = Record::read(root).unwrap();
    assert_eq!(before.replaced_by(record, root), Ok(true));
}

/// Where the registry of the project at `root` keeps its copy of the source
/// unit named `unit`.
pub(crate) fn copy_of(root: &Path, unit: &str) -> PathBuf {
    let digest = digest(unit.as_bytes());
    let digits = digest.trim_start_matches("sha256:");
    state_dir(root).join(format!("sources/{}.txt", &digits[..32]))
}
