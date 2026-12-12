// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Write the pattern vectors an independent implementation checks.
//!
//! The vectors hold the regular expressions revision `"0"` compiles for Draft
//! 7's `pattern`, with the strings each matches and does not, and the patterns
//! it refuses with their failures. The Node checker compiles every one with
//! JavaScript's own `RegExp`, so a disagreement says whether this crate or the
//! subset's boundary is wrong.

use std::path::PathBuf;
use std::process::ExitCode;

use intlify_dev_support::{pretty_json, settle, Comparison, Mode};

const ARTIFACT: &str = "fixtures/pattern/vectors.json";

fn main() -> ExitCode {
    let mode = match std::env::args().nth(1).as_deref() {
        None | Some("--check") => Mode::Check,
        Some("--write") => Mode::Write,
        Some(_) => {
            eprintln!("usage: generate_pattern_vectors [--check | --write]");
            return ExitCode::FAILURE;
        }
    };
    let document = match intlify_config::vector_support::pattern::document() {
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
