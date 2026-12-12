// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Write the validator value vectors an independent implementation checks.
//!
//! The vectors hold the exact readings revision `"0"`'s Draft 7 validator
//! makes of numbers, JSON values, URI references, and JSON Pointers. The Node
//! checker recomputes every one with an implementation of its own, so a
//! disagreement says which of the two is wrong.

use std::path::PathBuf;
use std::process::ExitCode;

use intlify_dev_support::{pretty_json, settle, Comparison, Mode};

const ARTIFACT: &str = "fixtures/validator-values/vectors.json";

fn main() -> ExitCode {
    let mode = match std::env::args().nth(1).as_deref() {
        None | Some("--check") => Mode::Check,
        Some("--write") => Mode::Write,
        Some(_) => {
            eprintln!("usage: generate_validator_value_vectors [--check | --write]");
            return ExitCode::FAILURE;
        }
    };
    let document = match intlify_config::vector_support::validator_values::document() {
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
