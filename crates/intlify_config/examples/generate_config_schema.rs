// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Developer-only schema output/freshness entry, not CLI discovery or migration.

use std::error::Error;
use std::path::Path;
use std::process::ExitCode;

use intlify_dev_support::{settle, Comparison, Mode};

fn run() -> Result<ExitCode, Box<dyn Error>> {
    let Some(mode) = Mode::from_env("generate_config_schema") else {
        return Ok(ExitCode::FAILURE);
    };
    let output = intlify_config::schema::format_schema(
        intlify_config::schema::project_profile_config_schema()?,
    )?;
    let artifact =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("schema/project-profile-config-v0.schema.json");
    Ok(settle(mode, &artifact, output.as_bytes(), Comparison::Bytes).into())
}

fn main() -> ExitCode {
    run().unwrap_or_else(|error| {
        eprintln!("error: {error}");
        ExitCode::FAILURE
    })
}
