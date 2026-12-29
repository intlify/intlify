// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! What the workflow's unit tests share.

use std::path::{Path, PathBuf};

use crate::identity::Retired;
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

/// Where the registry of the project at `root` keeps its copy of the source
/// unit named `unit`.
pub(crate) fn copy_of(root: &Path, unit: &str) -> PathBuf {
    let digest = digest(unit.as_bytes());
    let digits = digest.trim_start_matches("sha256:");
    state_dir(root).join(format!("sources/{}.txt", &digits[..32]))
}
