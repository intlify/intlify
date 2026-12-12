// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Developer-only output/freshness entry for the vocabulary artifact schema.

use std::env;
use std::error::Error;
use std::io::{self, Write};
use std::path::Path;
use std::process::ExitCode;

use intlify_dev_support::{settle, Comparison, Mode};

fn run() -> Result<ExitCode, Box<dyn Error>> {
    let args = env::args_os().skip(1).collect::<Vec<_>>();
    let schema = intlify_config::schema::intent_surface_class_vocabulary_schema()?;
    let output = intlify_config::schema::format_schema(schema)?;
    let artifact = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("schema/intent-surface-class-vocabulary-v0.schema.json");
    let mode = match args.as_slice() {
        [] => {
            io::stdout().lock().write_all(output.as_bytes())?;
            return Ok(ExitCode::SUCCESS);
        }
        [flag] if flag == "--check" => Mode::Check,
        [flag] if flag == "--write" => Mode::Write,
        _ => return Err("usage: generate_vocabulary_schema [--check | --write]".into()),
    };
    Ok(settle(mode, &artifact, output.as_bytes(), Comparison::Json).into())
}

fn main() -> ExitCode {
    run().unwrap_or_else(|error| {
        eprintln!("error: {error}");
        ExitCode::FAILURE
    })
}
