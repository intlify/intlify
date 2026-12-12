// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Write the vocabulary vectors an independent implementation checks.
//!
//! The vectors hold sealed vocabularies with their preimages and semantic
//! digests, edits that keep or change the digest, and artifacts each of 017's
//! reader steps 3 to 6 must refuse. The Node checker recomputes every digest
//! and decides every refusal itself, so a disagreement says whether this crate
//! or the checker is wrong.

use std::path::PathBuf;
use std::process::ExitCode;

use intlify_dev_support::{pretty_json, settle, Comparison, Mode};

const ARTIFACT: &str = "fixtures/vocabulary/vectors.json";

fn main() -> ExitCode {
    let mode = match std::env::args().nth(1).as_deref() {
        None | Some("--check") => Mode::Check,
        Some("--write") => Mode::Write,
        Some(_) => {
            eprintln!("usage: generate_vocabulary_vectors [--check | --write]");
            return ExitCode::FAILURE;
        }
    };
    let document = match intlify_config::vector_support::vocabulary::document() {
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
