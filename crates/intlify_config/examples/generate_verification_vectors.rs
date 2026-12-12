// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Write the Resource Limit Policy Verification Input vectors an independent
//! implementation checks.
//!
//! The vectors hold sealed inputs with their preimages and semantic digests,
//! edits that keep or change the digest, and raw inputs under stated bounds
//! and an assertion, each admitted or refused at the first of 015's boundary
//! checks it fails. The Node checker recomputes every digest and decides every
//! outcome itself, so a disagreement says whether this crate or the checker
//! is wrong.

use std::path::PathBuf;
use std::process::ExitCode;

use intlify_dev_support::{pretty_json, settle, Comparison, Mode};

const ARTIFACT: &str = "fixtures/verification/vectors.json";

fn main() -> ExitCode {
    let mode = match std::env::args().nth(1).as_deref() {
        None | Some("--check") => Mode::Check,
        Some("--write") => Mode::Write,
        Some(_) => {
            eprintln!("usage: generate_verification_vectors [--check | --write]");
            return ExitCode::FAILURE;
        }
    };
    let document = match intlify_config::vector_support::verification::document() {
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
