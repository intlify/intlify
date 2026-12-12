// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Developer-only generation of the measurement companion schemas and of the
//! benchmark's traceability document, which the conformance suite's
//! traceability report reads from beside it. No arbitrary destination, input
//! record, discovery, caller-selected schema, or measurement execution.

use std::error::Error;
use std::io::{self, Write};
use std::path::Path;
use std::process::ExitCode;

use intlify_dev_support::{settle, Comparison, Mode};

const USAGE: &str =
    "usage: generate_measurement_schema <plan|case|evidence|evaluation|report|traceability> [--check|--write]";

fn run() -> Result<ExitCode, Box<dyn Error>> {
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    let schema = intlify_config::schema::format_schema;
    let (directory, name, output) = match args.first().and_then(|arg| arg.to_str()) {
        Some("plan") => (
            "schema",
            "measurement-run-plan-v0.schema.json",
            schema(intlify_config::schema::measurement_run_plan_schema()?)?,
        ),
        Some("case") => (
            "schema",
            "measurement-case-identity-v0.schema.json",
            schema(intlify_config::schema::measurement_case_identity_schema()?)?,
        ),
        Some("evidence") => (
            "schema",
            "measurement-evidence-set-v0.schema.json",
            schema(intlify_config::schema::measurement_evidence_set_schema()?)?,
        ),
        Some("evaluation") => (
            "schema",
            "measurement-run-evaluation-v0.schema.json",
            schema(intlify_config::schema::measurement_run_evaluation_schema()?)?,
        ),
        Some("report") => (
            "schema",
            "measurement-structured-report-v0.schema.json",
            schema(intlify_config::schema::measurement_structured_report_schema()?)?,
        ),
        Some("traceability") => (
            "conformance",
            "benchmark-traceability-v0.json",
            intlify_config::measurement::traceability_document()?,
        ),
        _ => return Err(USAGE.into()),
    };
    let artifact = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(directory)
        .join(name);
    let mode = match &args[1..] {
        [] => {
            io::stdout().lock().write_all(output.as_bytes())?;
            return Ok(ExitCode::SUCCESS);
        }
        [flag] if flag == "--check" => Mode::Check,
        [flag] if flag == "--write" => Mode::Write,
        _ => return Err(USAGE.into()),
    };
    Ok(settle(mode, &artifact, output.as_bytes(), Comparison::Bytes).into())
}

fn main() -> ExitCode {
    run().unwrap_or_else(|error| {
        eprintln!("error: {error}");
        ExitCode::FAILURE
    })
}
