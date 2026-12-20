// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The experimental commands' JSON reports.
//!
//! With `--reporter json`, a command writes one JSON document on standard
//! output, on one line, in the envelope the command line's other JSON
//! reports use: `schemaVersion`, `command`, `version`, `projectRoot`,
//! `summary`, `results`, `diagnostics` and `errors`, in that order. A
//! diagnostic keeps its structure (severity, code, what it is about, what it
//! means, how to fix it, and its place), and a stopped identity update lists
//! each command that settles it as its words.

use std::path::Path;

use serde_json::{json, Value};

use crate::build::BuildFailure;
use crate::config::ConfigFailure;
use crate::identity::{settlement, Choice, Explained, IdentityFailure, Settle, Unestablished};
use crate::place::Place;
use crate::scaffold::ScaffoldFailure;
use crate::sync::SyncError;

/// The version of the envelope.
const SCHEMA_VERSION: &str = "0";

/// One report: what ran, where, and what it did or found.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Report {
    /// The command, as `identity update`.
    pub(crate) command: String,
    /// The project root, absolute and with `/` between its parts.
    pub(crate) root: String,
    /// What the command did, its `status` first.
    pub(crate) summary: Value,
    /// What it made or changed.
    pub(crate) results: Vec<Value>,
    /// The diagnostics it gave, blocking or not.
    pub(crate) diagnostics: Vec<Value>,
    /// Why it stopped, if it did.
    pub(crate) errors: Vec<Value>,
}

impl Report {
    /// An empty report of `command`, run for the project rooted at `root`.
    pub(crate) fn new(command: &str, root: &Path) -> Self {
        let root = std::path::absolute(root).unwrap_or_else(|_| root.to_path_buf());
        Self {
            command: command.to_owned(),
            root: root.display().to_string().replace('\\', "/"),
            summary: json!({ "status": "ok" }),
            results: Vec::new(),
            diagnostics: Vec::new(),
            errors: Vec::new(),
        }
    }

    /// The report as one line of JSON, with its line break.
    pub(crate) fn line(&self) -> String {
        let document = json!({
            "schemaVersion": SCHEMA_VERSION,
            "command": self.command,
            "version": env!("CARGO_PKG_VERSION"),
            "projectRoot": self.root,
            "summary": self.summary,
            "results": self.results,
            "diagnostics": self.diagnostics,
            "errors": self.errors,
        });
        format!("{document}\n")
    }
}

/// A place: the file below the project root, the line and the column from
/// 1, and the shortened source text there.
pub(crate) fn place(place: &Place) -> Value {
    json!({
        "path": place.path,
        "line": place.line,
        "column": place.column,
        "text": place.text,
    })
}

/// A diagnostic of `severity` at `at`: its code and explanation when it is
/// a code, and else its sentence as the message.
pub(crate) fn diagnostic(
    severity: &str,
    at: &Place,
    reason: &str,
    explained: Option<&Explained>,
) -> Value {
    match explained {
        Some(explained) => json!({
            "severity": severity,
            "code": reason,
            "about": explained.about,
            "message": explained.meaning,
            "fix": explained.fix,
            "place": place(at),
        }),
        None => json!({
            "severity": severity,
            "code": null,
            "about": null,
            "message": reason,
            "fix": null,
            "place": place(at),
        }),
    }
}

/// An error of `kind` and `code`, with its sentence and, when it has them,
/// its details.
fn error(kind: &str, code: &str, message: &str, details: Option<Value>) -> Value {
    let mut error = json!({ "kind": kind, "code": code, "message": message });
    if let Some(details) = details {
        error["details"] = details;
    }
    error
}

/// A usage error: the arguments do not make a command.
pub(crate) fn usage_error(message: &str) -> Value {
    error("usage", "invalid_arguments", message, None)
}

/// Why the configuration cannot be used.
pub(crate) fn config_error(failure: &ConfigFailure) -> Value {
    let message = failure.to_string();
    let (code, details) = match failure {
        ConfigFailure::Read(..) => ("config_unreadable", None),
        ConfigFailure::NotAFile(_) => ("config_not_a_file", None),
        ConfigFailure::TooLarge(_) => ("config_too_large", None),
        ConfigFailure::NotJson(_) => ("config_not_json", None),
        ConfigFailure::Shape(problems) => ("config_invalid", Some(json!({ "problems": problems }))),
        ConfigFailure::ProfileRequired(ids) => {
            ("profile_required", Some(json!({ "profiles": ids })))
        }
        ConfigFailure::UnknownProfile(id, ids) => (
            "unknown_profile",
            Some(json!({ "profile": id, "profiles": ids })),
        ),
    };
    error("config", code, &message, details)
}

/// Why an identity operation stopped, and the diagnostics that stopped it:
/// a stopped update lists what is not established and each command that
/// settles it, with `options` and the `choices` it took as the report's.
pub(crate) fn identity_error(
    failure: &IdentityFailure,
    options: &[String],
    choices: &[Choice],
) -> (Value, Vec<Value>) {
    let message = failure.report_with(options, choices);
    let code = match failure {
        IdentityFailure::Uninitialized(_) => "registry_absent",
        IdentityFailure::AlreadyInitialized(_) => "registry_exists",
        IdentityFailure::Occupied(_) => "registry_occupied",
        IdentityFailure::State(_) => "registry_unreadable",
        IdentityFailure::Registry(_) => "registry_not_admitted",
        IdentityFailure::Update(_) => "update_not_admitted",
        IdentityFailure::Inventory(_) => "inventory_not_admitted",
        IdentityFailure::RetainedSources(_) => "sources_not_retained",
        IdentityFailure::Restore(_) => "registry_does_not_fit",
        IdentityFailure::Capture(_) => "sources_not_captured",
        IdentityFailure::Analysis(_) => "analysis_failed",
        IdentityFailure::Blocked(..) => "blocking_diagnostics",
        IdentityFailure::Derive(..) => "edit_not_derived",
        IdentityFailure::Host(_) => "host_refused",
        IdentityFailure::Choice(_) => "choice_not_taken",
        IdentityFailure::Unresolved(_) => "identity_choice_required",
    };
    let diagnostics = match failure {
        IdentityFailure::Blocked(items, warnings) => items
            .iter()
            .map(|item| diagnostic("error", &item.place, &item.reason, item.explained.as_ref()))
            .chain(warnings.iter().map(|warning| {
                diagnostic(
                    "warning",
                    &warning.place,
                    &warning.reason,
                    warning.explained.as_ref(),
                )
            }))
            .collect(),
        _ => Vec::new(),
    };
    let details = match failure {
        IdentityFailure::Unresolved(items) => Some(unresolved(items, options, choices)),
        _ => None,
    };
    (error("identity", code, &message, details), diagnostics)
}

/// What a stopped update did not establish, and how to settle it.
fn unresolved(items: &[Unestablished], options: &[String], choices: &[Choice]) -> Value {
    let declarations: Vec<Value> = items
        .iter()
        .filter_map(|item| match item {
            Unestablished::Declaration(at, reason, candidates) => Some(json!({
                "place": place(at),
                "reason": reason,
                "candidates": candidates
                    .iter()
                    .map(|candidate| json!({
                        "id": candidate.id,
                        "text": candidate.text,
                        "removedFrom": candidate.removed,
                    }))
                    .collect::<Vec<_>>(),
            })),
            Unestablished::Entry(..) => None,
        })
        .collect();
    let ids: Vec<Value> = items
        .iter()
        .filter_map(|item| match item {
            Unestablished::Entry(id, reason) => Some(json!({ "id": id, "reason": reason })),
            Unestablished::Declaration(..) => None,
        })
        .collect();
    let settle: Vec<Value> = settlement(items, options, choices)
        .unwrap_or_default()
        .into_iter()
        .map(|step| match step {
            Settle::Refused(place) => json!({ "refused": place }),
            Settle::Update(command) => json!({ "run": "update", "command": command }),
            Settle::ConfirmOthers(command) => json!({ "run": "confirm", "command": command }),
            Settle::TooMany(count) => json!({ "tooManyChoices": count }),
            Settle::Keep { command, allocates } => {
                json!({ "run": "keep", "command": command, "allocates": allocates })
            }
            Settle::Choose(command) => json!({
                "run": "choose",
                "command": command,
                "each": ["--continue", "<place>", "--from", "<ID>"],
            }),
            Settle::Allocate { command, .. } => json!({ "run": "allocate", "command": command }),
        })
        .collect();
    json!({ "declarations": declarations, "ids": ids, "settle": settle })
}

/// Why `intlify init` wrote nothing.
pub(crate) fn scaffold_error(failure: &ScaffoldFailure) -> (Value, Vec<Value>) {
    let message = failure.to_string();
    let code = match failure {
        ScaffoldFailure::Config(config) => return (config_error(config), Vec::new()),
        ScaffoldFailure::Identity(identity) => return identity_error(identity, &[], &[]),
        ScaffoldFailure::ConfigExists(_) => "config_exists",
        ScaffoldFailure::RegistryExists(_) => "registry_exists",
        ScaffoldFailure::Project(_) => "project_invalid",
        ScaffoldFailure::NoProject(_) => "project_unknown",
        ScaffoldFailure::Locale(_) => "locale_invalid",
        ScaffoldFailure::Markers(_) => "agents_markers_broken",
        ScaffoldFailure::NotAFile(_) => "agents_not_a_file",
        ScaffoldFailure::SameFile(_) => "config_is_agents_file",
        ScaffoldFailure::Io(..) => "io_failed",
    };
    (error("init", code, &message, None), Vec::new())
}

/// Why `intlify sync` or `intlify import` stopped, and the diagnostics
/// that stopped it: a failure of the registry is reported as the identity
/// operations report it, and a refused import lists each item and why.
pub(crate) fn sync_error(failure: &SyncError, options: &[String]) -> (Value, Vec<Value>) {
    let message = failure.to_string();
    let error = match failure {
        SyncError::Build(BuildFailure::Identity(identity)) => {
            return identity_error(identity, options, &[]);
        }
        SyncError::Build(BuildFailure::Unresolved(_)) => {
            error("identity", "identity_update_required", &message, None)
        }
        SyncError::Build(_) => error("build", "build_failed", &message, None),
        SyncError::Store(_) => error("store", "store_unusable", &message, None),
        SyncError::Sync(intlify_sync::SyncFailure::Io(..)) => {
            error("sync", "io_failed", &message, None)
        }
        SyncError::Sync(intlify_sync::SyncFailure::Unreadable(..)) => {
            error("sync", "work_set_unreadable", &message, None)
        }
        SyncError::Sync(intlify_sync::SyncFailure::TooLarge(..)) => {
            error("sync", "work_set_too_large", &message, None)
        }
        SyncError::Sync(intlify_sync::SyncFailure::Rejected(rejections)) => {
            let problems: Vec<Value> = rejections
                .iter()
                .map(|rejection| {
                    let (problem, subject, reason) = match rejection {
                        intlify_sync::Rejection::Missing(subject) => ("missing", subject, None),
                        intlify_sync::Rejection::Unsolicited(subject) => {
                            ("unsolicited", subject, None)
                        }
                        intlify_sync::Rejection::Invalid(subject, failure) => {
                            ("invalid", subject, Some(failure.to_string()))
                        }
                    };
                    json!({
                        "problem": problem,
                        "intentId": subject.requirement.intent_id,
                        "locale": subject.requirement.locale,
                        "place": subject.place,
                        "text": subject.text,
                        "reason": reason,
                    })
                })
                .collect();
            error(
                "import",
                "candidates_rejected",
                &message,
                Some(json!({ "problems": problems })),
            )
        }
    };
    (error, Vec::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at() -> Place {
        Place {
            path: "src/app.ts".to_owned(),
            line: 3,
            column: 25,
            text: "'Team inbox'".to_owned(),
        }
    }

    #[test]
    fn a_report_is_one_line_in_the_envelope_order() {
        // A root under the temporary directory is absolute on every
        // platform; the report writes it with `/` between its parts.
        let root = std::env::temp_dir().join("project");
        let mut report = Report::new("identity update", &root);
        report.summary = json!({ "status": "unchanged" });
        let line = report.line();
        assert!(
            line.ends_with("}\n") && line.matches('\n').count() == 1,
            "{line}"
        );
        let keys: Vec<String> = serde_json::from_str::<Value>(&line)
            .unwrap()
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect();
        assert_eq!(
            keys,
            [
                "schemaVersion",
                "command",
                "version",
                "projectRoot",
                "summary",
                "results",
                "diagnostics",
                "errors"
            ]
        );
        let value: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(value["schemaVersion"], "0");
        assert_eq!(value["command"], "identity update");
        assert_eq!(value["version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(
            value["projectRoot"],
            root.display().to_string().replace('\\', "/")
        );
        assert_eq!(value["summary"], json!({ "status": "unchanged" }));
        let relative = Report::new("sync", Path::new("project"));
        assert!(
            Path::new(&relative.root).is_absolute() && relative.root.ends_with("/project"),
            "{}",
            relative.root
        );
    }

    #[test]
    fn a_diagnostic_keeps_its_structure() {
        let explained = Explained {
            about: Some("$name".to_owned()),
            meaning: "It is missing.".to_owned(),
            fix: "Pass it.".to_owned(),
        };
        assert_eq!(
            diagnostic("error", &at(), "parameter-missing", Some(&explained)),
            json!({
                "severity": "error",
                "code": "parameter-missing",
                "about": "$name",
                "message": "It is missing.",
                "fix": "Pass it.",
                "place": { "path": "src/app.ts", "line": 3, "column": 25, "text": "'Team inbox'" },
            })
        );
        assert_eq!(
            diagnostic("warning", &at(), "the ja translation formats it", None),
            json!({
                "severity": "warning",
                "code": null,
                "about": null,
                "message": "the ja translation formats it",
                "fix": null,
                "place": { "path": "src/app.ts", "line": 3, "column": 25, "text": "'Team inbox'" },
            })
        );
    }

    #[test]
    fn a_configuration_problem_lists_its_problems() {
        let failure = ConfigFailure::Shape(vec!["a".to_owned(), "b".to_owned()]);
        assert_eq!(
            config_error(&failure),
            json!({
                "kind": "config",
                "code": "config_invalid",
                "message": "the configuration has 2 problems:\n  a\n  b",
                "details": { "problems": ["a", "b"] },
            })
        );
        assert_eq!(
            config_error(&ConfigFailure::UnknownProfile(
                "web".to_owned(),
                vec!["app".to_owned()]
            ))["details"],
            json!({ "profile": "web", "profiles": ["app"] })
        );
        assert_eq!(
            config_error(&ConfigFailure::ProfileRequired(vec![
                "a".to_owned(),
                "b".to_owned()
            ]))["code"],
            "profile_required"
        );
    }

    #[test]
    fn a_stopped_update_lists_each_command_that_settles_it_as_words() {
        let items = vec![
            Unestablished::Declaration(
                at(),
                "moved".to_owned(),
                vec![crate::identity::Candidate {
                    id: "0a1b".to_owned(),
                    text: "'Team inbox'".to_owned(),
                    removed: Some("src/app.ts:1:1".to_owned()),
                }],
            ),
            Unestablished::Entry("0a1b".to_owned(), "moved".to_owned()),
        ];
        let (error, diagnostics) = identity_error(&IdentityFailure::Unresolved(items), &[], &[]);
        assert!(diagnostics.is_empty());
        assert_eq!(error["code"], "identity_choice_required");
        assert_eq!(
            error["details"]["declarations"][0]["candidates"][0],
            json!({ "id": "0a1b", "text": "'Team inbox'", "removedFrom": "src/app.ts:1:1" })
        );
        assert_eq!(
            error["details"]["ids"],
            json!([{ "id": "0a1b", "reason": "moved" }])
        );
        assert_eq!(
            error["details"]["settle"],
            json!([
                {
                    "run": "keep",
                    "command": ["intlify", "identity", "confirm", "--continue", "src/app.ts:3:25", "--from", "0a1b"],
                    "allocates": false,
                },
                {
                    "run": "allocate",
                    "command": ["intlify", "identity", "confirm", "--allocate", "src/app.ts:3:25"],
                },
            ])
        );
    }

    #[test]
    fn a_blocked_update_gives_its_diagnostics() {
        let blocking = crate::identity::Blocking {
            place: at(),
            reason: "sink-value-dynamic".to_owned(),
            explained: Some(Explained {
                about: None,
                meaning: "It is computed.".to_owned(),
                fix: "Write a message.".to_owned(),
            }),
        };
        let (error, diagnostics) = identity_error(
            &IdentityFailure::Blocked(vec![blocking], Vec::new()),
            &[],
            &[],
        );
        assert_eq!(error["code"], "blocking_diagnostics");
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0]["code"], "sink-value-dynamic");
        assert_eq!(diagnostics[0]["severity"], "error");
    }

    #[test]
    fn a_usage_error_is_one_of_its_own_kind() {
        assert_eq!(
            usage_error("unknown option --force"),
            json!({ "kind": "usage", "code": "invalid_arguments", "message": "unknown option --force" })
        );
    }

    #[test]
    fn each_failure_has_its_own_code() {
        let path = std::path::PathBuf::from("intlify.config.json");
        for (failure, code) in [
            (
                ConfigFailure::Read(path.clone(), std::io::ErrorKind::NotFound),
                "config_unreadable",
            ),
            (ConfigFailure::NotAFile(path.clone()), "config_not_a_file"),
            (ConfigFailure::TooLarge(path.clone()), "config_too_large"),
            (ConfigFailure::NotJson(path.clone()), "config_not_json"),
        ] {
            let error = config_error(&failure);
            assert_eq!(
                (error["kind"].clone(), error["code"].clone()),
                (json!("config"), json!(code))
            );
            assert!(error.get("details").is_none());
        }
        for (failure, code) in [
            (ScaffoldFailure::ConfigExists(path.clone()), "config_exists"),
            (
                ScaffoldFailure::RegistryExists(path.clone()),
                "registry_exists",
            ),
            (ScaffoldFailure::Project("A".to_owned()), "project_invalid"),
            (ScaffoldFailure::NoProject(path.clone()), "project_unknown"),
            (ScaffoldFailure::Locale("x_y".to_owned()), "locale_invalid"),
            (
                ScaffoldFailure::Markers(path.clone()),
                "agents_markers_broken",
            ),
            (ScaffoldFailure::NotAFile(path.clone()), "agents_not_a_file"),
            (
                ScaffoldFailure::SameFile(path.clone()),
                "config_is_agents_file",
            ),
            (
                ScaffoldFailure::Io(path.clone(), std::io::ErrorKind::Other),
                "io_failed",
            ),
        ] {
            let (error, diagnostics) = scaffold_error(&failure);
            assert_eq!(
                (error["kind"].clone(), error["code"].clone()),
                (json!("init"), json!(code))
            );
            assert!(diagnostics.is_empty());
        }
        let (error, _) = scaffold_error(&ScaffoldFailure::Config(ConfigFailure::NotJson(
            path.clone(),
        )));
        assert_eq!(error["kind"], "config");
        let (error, _) = scaffold_error(&ScaffoldFailure::Identity(
            IdentityFailure::AlreadyInitialized(path.clone()),
        ));
        assert_eq!(
            (error["kind"].clone(), error["code"].clone()),
            (json!("identity"), json!("registry_exists"))
        );
        for (failure, code) in [
            (
                IdentityFailure::Uninitialized(path.clone()),
                "registry_absent",
            ),
            (
                IdentityFailure::AlreadyInitialized(path.clone()),
                "registry_exists",
            ),
            (IdentityFailure::Occupied(path.clone()), "registry_occupied"),
            (
                IdentityFailure::Choice(crate::identity::ChoiceFailure::NoEntry("0a1b".to_owned())),
                "choice_not_taken",
            ),
        ] {
            let (error, diagnostics) = identity_error(&failure, &[], &[]);
            assert_eq!(
                (error["kind"].clone(), error["code"].clone()),
                (json!("identity"), json!(code))
            );
            assert!(diagnostics.is_empty() && error.get("details").is_none());
        }
    }

    #[test]
    fn a_choice_among_candidates_and_a_refused_choice_are_settled_in_words() {
        let candidate = |id: &str| crate::identity::Candidate {
            id: id.to_owned(),
            text: "'a'".to_owned(),
            removed: None,
        };
        let items = vec![Unestablished::Declaration(
            at(),
            "replaced".to_owned(),
            vec![candidate("0a1b"), candidate("2c3d")],
        )];
        let options = ["--profile".to_owned(), "web".to_owned()];
        let (error, _) = identity_error(&IdentityFailure::Unresolved(items.clone()), &options, &[]);
        assert_eq!(
            error["details"]["settle"],
            json!([
                {
                    "run": "choose",
                    "command": ["intlify", "identity", "confirm", "--profile", "web"],
                    "each": ["--continue", "<place>", "--from", "<ID>"],
                },
                {
                    "run": "allocate",
                    "command": ["intlify", "identity", "confirm", "--profile", "web", "--allocate", "src/app.ts:3:25"],
                },
            ])
        );
        let refused = Choice {
            place: "src/app.ts:3:25".to_owned(),
            kind: crate::identity::ChoiceKind::Allocate,
            reason: None,
        };
        let (error, _) = identity_error(&IdentityFailure::Unresolved(items), &[], &[refused]);
        assert_eq!(
            error["details"]["settle"],
            json!([
                { "refused": "src/app.ts:3:25" },
                { "run": "update", "command": ["intlify", "identity", "update"] },
            ])
        );
        let (error, _) = identity_error(
            &IdentityFailure::Unresolved(vec![Unestablished::Entry(
                "0a1b".to_owned(),
                "gone".to_owned(),
            )]),
            &[],
            &[],
        );
        assert_eq!(error["details"]["settle"], json!([]));
        assert_eq!(error["details"]["declarations"], json!([]));
    }

    #[test]
    fn a_failed_build_of_a_sync_is_named_by_what_failed() {
        let (error, diagnostics) = sync_error(
            &SyncError::Build(BuildFailure::Stale("src/app.ts".to_owned())),
            &[],
        );
        assert_eq!(
            (error["kind"].clone(), error["code"].clone()),
            (json!("build"), json!("build_failed"))
        );
        assert!(diagnostics.is_empty());
        let (error, _) = sync_error(&SyncError::Build(BuildFailure::Unresolved(Vec::new())), &[]);
        assert_eq!(error["code"], "identity_update_required");
        let (error, _) = sync_error(
            &SyncError::Build(BuildFailure::Identity(IdentityFailure::Uninitialized(
                std::path::PathBuf::from(".intlify/registry"),
            ))),
            &[],
        );
        assert_eq!(
            (error["kind"].clone(), error["code"].clone()),
            (json!("identity"), json!("registry_absent"))
        );
        // A registry made under other members is made again with the
        // command's own configuration.
        let options = ["--config".to_owned(), "web.json".to_owned()];
        let (error, _) = sync_error(
            &SyncError::Build(BuildFailure::Identity(IdentityFailure::Inventory(
                intlify_authoring::AdmissionFailure::BasisMismatch,
            ))),
            &options,
        );
        assert_eq!(error["code"], "inventory_not_admitted");
        assert!(error["message"]
            .as_str()
            .unwrap()
            .contains("run `intlify identity init --config web.json` and `intlify identity update --config web.json`"));
    }

    #[test]
    fn a_failed_work_set_is_named_by_why_it_failed() {
        let path = std::path::PathBuf::from(".intlify/work-set.json");
        for (failure, code) in [
            (
                intlify_sync::SyncFailure::Io(path.clone(), std::io::ErrorKind::PermissionDenied),
                "io_failed",
            ),
            (
                intlify_sync::SyncFailure::Unreadable(path.clone(), "not JSON".to_owned()),
                "work_set_unreadable",
            ),
            (
                intlify_sync::SyncFailure::TooLarge(path.clone()),
                "work_set_too_large",
            ),
        ] {
            let (error, diagnostics) = sync_error(&SyncError::Sync(failure), &[]);
            assert_eq!(
                (error["kind"].clone(), error["code"].clone()),
                (json!("sync"), json!(code))
            );
            assert!(diagnostics.is_empty());
        }
    }
}
