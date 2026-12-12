// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Developer-only writer and freshness check for the committed artifact in
//! `data/`: the marker blob, the conformance payload, and the manifest.

use std::env;
use std::error::Error;
use std::path::Path;
use std::process::ExitCode;

use intlify_dev_support::{settle_all, Comparison, Mode};

fn run() -> Result<ExitCode, Box<dyn Error>> {
    let args = env::args_os().skip(1).collect::<Vec<_>>();
    let artifact = intlify_locale_icu4x::generate::artifact()
        .map_err(|failure| format!("cannot write the artifact: {failure:?}"))?;
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("data");
    let mode = match args.as_slice() {
        [flag] if flag == "--check" => Mode::Check,
        [flag] if flag == "--write" => Mode::Write,
        _ => return Err("usage: generate_locale_data (--check | --write)".into()),
    };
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
