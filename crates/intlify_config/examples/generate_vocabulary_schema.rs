// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Developer-only output/freshness entry for the vocabulary artifact schema.

use std::error::Error;
use std::path::Path;
use std::process::ExitCode;

use intlify_dev_support::{settle, Comparison, Mode};

fn run() -> Result<ExitCode, Box<dyn Error>> {
    let Some(mode) = Mode::from_env("generate_vocabulary_schema") else {
        return Ok(ExitCode::FAILURE);
    };
    let schema = intlify_config::schema::intent_surface_class_vocabulary_schema()?;
    let output = intlify_config::schema::format_schema(schema)?;
    let artifact = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("schema/intent-surface-class-vocabulary-v0.schema.json");
    Ok(settle(mode, &artifact, output.as_bytes(), Comparison::Json).into())
}

fn main() -> ExitCode {
    run().unwrap_or_else(|error| {
        eprintln!("error: {error}");
        ExitCode::FAILURE
    })
}
