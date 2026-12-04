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

const USAGE: &str =
    "usage: generate_measurement_schema <plan|case|evidence|evaluation|report|traceability> [--check|--write]";

fn run() -> Result<(), Box<dyn Error>> {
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
    match &args[1..] {
        [] => io::stdout().lock().write_all(output.as_bytes())?,
        [flag] if flag == "--check" => {
            if std::fs::read(artifact)? != output.as_bytes() {
                return Err(format!("{name} is stale; regenerate it with --write").into());
            }
        }
        [flag] if flag == "--write" => std::fs::write(artifact, output.as_bytes())?,
        _ => return Err(USAGE.into()),
    }
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}
