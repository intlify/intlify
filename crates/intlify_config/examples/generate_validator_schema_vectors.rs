// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Write the validator schema vectors an independent implementation checks.
//!
//! The vectors hold Draft 7 schema documents with what revision `"0"` reads
//! from them, or the failure of each document it refuses. The Node checker
//! reads every document on its own, so a disagreement says which of the two
//! is wrong.

use std::path::PathBuf;
use std::process::ExitCode;

use intlify_dev_support::{pretty_json, settle, Comparison, Mode};

const ARTIFACT: &str = "fixtures/validator-schemas/vectors.json";

fn main() -> ExitCode {
    let mode = match std::env::args().nth(1).as_deref() {
        None | Some("--check") => Mode::Check,
        Some("--write") => Mode::Write,
        Some(_) => {
            eprintln!("usage: generate_validator_schema_vectors [--check | --write]");
            return ExitCode::FAILURE;
        }
    };
    let document = match intlify_config::vector_support::validator_schemas::document() {
        Ok(document) => document,
        Err(error) => {
            eprintln!("the vectors could not be built: {error}");
            return ExitCode::FAILURE;
        }
    };
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(ARTIFACT);
    settle(
        mode,
        &path,
        pretty_json(&document).as_bytes(),
        Comparison::Json,
    )
    .into()
}
