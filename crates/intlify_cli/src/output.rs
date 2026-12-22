// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Reporter-neutral command results and reporter-specific serialization.
//!
//! This module owns stable text/JSON error rendering, JSON envelope ordering,
//! schema/version metadata, and logical exit codes. It builds owned output
//! buffers but never writes process stdout or stderr.

use std::path::Path;

use serde::Serialize;
use serde_json::json;

use crate::command::ReservedCommand;
use crate::config::slash_normalize_path;
use crate::error::{CliError, OperationalError};
use crate::schema::OUTPUT_SCHEMA_VERSION;
use crate::version::VERSION;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reporter {
    Text,
    Json,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliRunResult {
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
    /// Whether standard error is written first, which shows where both go
    /// to one place, such as a log.
    pub stderr_first: bool,
}

impl CliRunResult {
    pub fn success(stdout: String) -> Self {
        Self {
            exit_code: 0,
            stdout,
            stderr: String::new(),
            stderr_first: false,
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Envelope<TSummary, TResult> {
    // Field order follows this struct definition; fixture tests rely on it for
    // stable single-line JSON output consumed by tools and agents.
    schema_version: &'static str,
    command: String,
    version: &'static str,
    project_root: String,
    summary: TSummary,
    results: Vec<TResult>,
    errors: Vec<OperationalError>,
}

#[derive(Debug, Serialize)]
struct Summary {
    status: &'static str,
}

pub(crate) fn render_error(
    error: CliError,
    reporter: Reporter,
    command: &str,
    project_root: &Path,
) -> CliRunResult {
    render_operational_error(error.into(), reporter, command, project_root)
}

pub(crate) fn render_reserved_command(
    command: ReservedCommand,
    reporter: Reporter,
    project_root: &Path,
) -> CliRunResult {
    let message = format!(
        "The {} command is reserved but not available in this release.",
        command.name
    );
    let mut details = json!({
        "phase": "3A",
        "requiredPhase": command.required_phase
    });

    if !command.requires.is_empty() {
        details["requires"] = json!(command.requires);
    }

    render_operational_error(
        OperationalError {
            kind: "unsupported",
            code: "command_not_ready",
            message,
            path: None,
            details: Some(Box::new(details)),
        },
        reporter,
        command.name,
        project_root,
    )
}

pub(crate) fn render_operational_error(
    error: OperationalError,
    reporter: Reporter,
    command: &str,
    project_root: &Path,
) -> CliRunResult {
    match reporter {
        Reporter::Text => CliRunResult {
            exit_code: 2,
            stdout: String::new(),
            stderr: format!("error: {}\n", error.message),
            stderr_first: false,
        },
        Reporter::Json => CliRunResult {
            exit_code: 2,
            stdout: format!(
                "{}\n",
                serialize_envelope(command, project_root, vec![error])
            ),
            stderr: String::new(),
            stderr_first: false,
        },
    }
}

fn serialize_envelope(command: &str, project_root: &Path, errors: Vec<OperationalError>) -> String {
    serialize_json_envelope(
        command,
        project_root,
        Summary { status: "error" },
        Vec::<serde_json::Value>::new(),
        errors,
    )
}

pub(crate) fn serialize_json_envelope<TSummary, TResult>(
    command: &str,
    project_root: &Path,
    summary: TSummary,
    results: Vec<TResult>,
    errors: Vec<OperationalError>,
) -> String
where
    TSummary: Serialize,
    TResult: Serialize,
{
    let envelope = Envelope {
        schema_version: OUTPUT_SCHEMA_VERSION,
        command: command.to_owned(),
        version: VERSION,
        project_root: slash_normalize_path(project_root),
        summary,
        results,
        errors,
    };

    serde_json::to_string(&envelope).expect("serializing CLI output envelope should not fail")
}
