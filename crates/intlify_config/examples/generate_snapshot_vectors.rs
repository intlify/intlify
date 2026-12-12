// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Write the Programmatic Entry Snapshot vectors an independent
//! implementation checks.
//!
//! The vectors hold canonical Snapshots with their framing `S`, their content
//! digest, and their counts under the `bootstrapOnly.snapshot` bounds. The
//! Node checker frames, digests, and counts every one itself, so a
//! disagreement says whether this crate or the checker is wrong.

use std::path::PathBuf;
use std::process::ExitCode;

use intlify_dev_support::{pretty_json, settle, Comparison, Mode};

const ARTIFACT: &str = "fixtures/snapshot/vectors.json";

fn main() -> ExitCode {
    let Some(mode) = Mode::from_env("generate_snapshot_vectors") else {
        return ExitCode::FAILURE;
    };
    let document = intlify_config::vector_support::snapshot::document();
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(ARTIFACT);
    settle(
        mode,
        &path,
        pretty_json(&document).as_bytes(),
        Comparison::Json,
    )
    .into()
}
