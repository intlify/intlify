// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! What the workflow's unit tests share.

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
