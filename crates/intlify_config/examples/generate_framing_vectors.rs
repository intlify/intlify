// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Write the framing vectors an independent implementation checks.
//!
//! The vectors hold records and collections in design 015's field framing,
//! bytes its strict readers refuse, unpadded base64url, and the text of
//! Resolver Construction Identities. The Node checker frames, encodes, and
//! classifies every one itself, so a disagreement says whether this crate or
//! the checker is wrong.

use std::path::PathBuf;
use std::process::ExitCode;

use intlify_dev_support::{pretty_json, settle, Comparison, Mode};

const ARTIFACT: &str = "fixtures/framing/vectors.json";

fn main() -> ExitCode {
    let mode = match std::env::args().nth(1).as_deref() {
        None | Some("--check") => Mode::Check,
        Some("--write") => Mode::Write,
        Some(_) => {
            eprintln!("usage: generate_framing_vectors [--check | --write]");
            return ExitCode::FAILURE;
        }
    };
    let document = match intlify_config::vector_support::framing::document() {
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
