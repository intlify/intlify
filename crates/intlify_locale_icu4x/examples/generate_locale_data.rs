// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Developer-only writer and freshness check for the committed artifact in
//! `data/`: the marker blob, the conformance payload, and the manifest.

use std::error::Error;
use std::path::Path;
use std::process::ExitCode;

use intlify_dev_support::{settle_all, Comparison, Mode};

fn run() -> Result<ExitCode, Box<dyn Error>> {
    let Some(mode) = Mode::from_env("generate_locale_data") else {
        return Ok(ExitCode::FAILURE);
    };
    let artifact = intlify_locale_icu4x::generate::artifact()
        .map_err(|failure| format!("cannot write the artifact: {failure:?}"))?;
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("data");
    let files = artifact
        .files()
        .into_iter()
        .map(|(name, bytes)| (directory.join(name), bytes));
    Ok(settle_all(mode, files, Comparison::Bytes))
}

fn main() -> ExitCode {
    run().unwrap_or_else(|error| {
        eprintln!("error: {error}");
        ExitCode::FAILURE
    })
}
