// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! CLI-owned error vocabulary and domain-error projection.
//!
//! This module normalizes argument, configuration, and formatter failures
//! into the stable [`OperationalError`] shape consumed by reporters.
//! Rendering and process stream I/O are owned by `output` and the binary entry
//! point respectively.

use serde::Serialize;
use serde_json::{json, Value};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CliError {
    pub(crate) kind: &'static str,
    pub(crate) code: &'static str,
    pub(crate) message: String,
    pub(crate) details: Option<Value>,
}

impl CliError {
    pub(crate) fn unknown_option(option: &str) -> Self {
        Self {
            kind: "input",
            code: "unknown_cli_option",
            message: format!("Unknown CLI option: {option}"),
            details: Some(json!({ "option": option })),
        }
    }

    pub(crate) fn missing_option_value(option: &'static str) -> Self {
        Self {
            kind: "input",
            code: "missing_cli_option_value",
            message: format!("Missing value for CLI option: {option}"),
            details: Some(json!({ "option": option })),
        }
    }

    pub(crate) fn duplicate_option(option: &'static str) -> Self {
        Self {
            kind: "input",
            code: "duplicate_cli_option",
            message: format!("Duplicate CLI option: {option}"),
            details: Some(json!({ "option": option })),
        }
    }

    pub(crate) fn reporter_not_supported(reporter: &str) -> Self {
        Self {
            kind: "reporter",
            code: "reporter_not_supported",
            message: format!("Reporter is not supported: {reporter}"),
            details: Some(json!({
                "reporter": reporter,
                "supportedReporters": ["text", "json"]
            })),
        }
    }

    pub(crate) fn unknown_command(command: &str) -> Self {
        Self {
            kind: "unsupported",
            code: "unknown_command",
            message: format!("Unknown command: {command} (`intlify --help` lists the commands)"),
            details: Some(json!({ "command": command })),
        }
    }

    pub(crate) fn invalid_argument(message: impl Into<String>, details: Value) -> Self {
        Self {
            kind: "input",
            code: "invalid_cli_argument",
            message: message.into(),
            details: Some(details),
        }
    }
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(crate) struct OperationalError {
    pub(crate) kind: &'static str,
    pub(crate) code: &'static str,
    pub(crate) message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) details: Option<Box<Value>>,
}

impl From<CliError> for OperationalError {
    fn from(error: CliError) -> Self {
        Self {
            kind: error.kind,
            code: error.code,
            message: error.message,
            path: None,
            details: error.details.map(Box::new),
        }
    }
}

impl From<crate::config::ConfigError> for OperationalError {
    fn from(error: crate::config::ConfigError) -> Self {
        Self {
            kind: error.kind,
            code: error.code,
            message: error.message,
            path: error.path,
            details: error.details,
        }
    }
}

impl From<intlify_format::OperationalError> for OperationalError {
    fn from(error: intlify_format::OperationalError) -> Self {
        let details = if error.details.is_empty() {
            None
        } else {
            Some(Box::new(Value::Object(error.details.into_iter().collect())))
        };

        Self {
            kind: error.kind.as_str(),
            code: error.code.as_str(),
            message: error.message,
            path: error.path,
            details,
        }
    }
}
