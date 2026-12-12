// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Write the artifact envelope vectors an independent implementation checks.
//!
//! The vectors hold collection members with what each declares, the tuple it
//! establishes, whether its integrity holds, how its body admission ends, and
//! its canonical bytes, with the digests, spellings, orders, content changes,
//! and references that depend on them. The Node checker decides every one of
//! these from the members itself, so a disagreement says whether this crate or
//! the checker is wrong.

use std::path::PathBuf;
use std::process::ExitCode;

use intlify_dev_support::{pretty_json, settle, Comparison, Mode};

const ARTIFACT: &str = "fixtures/envelope/vectors.json";

fn main() -> ExitCode {
    let mode = match std::env::args().nth(1).as_deref() {
        None | Some("--check") => Mode::Check,
        Some("--write") => Mode::Write,
        Some(_) => {
            eprintln!("usage: generate_envelope_vectors [--check | --write]");
            return ExitCode::FAILURE;
        }
    };
    let document = match intlify_config::vector_support::envelope::document() {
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
