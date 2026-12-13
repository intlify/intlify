// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Helpers the parser's integration tests share.

#![allow(dead_code, reason = "each test file uses its own subset")]

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use ox_mf2_parser::{parse_source, ParseOptions, ParseResult, SourceFileInput, SourceStore};

/// Parse `source` as one file with the default options.
pub fn parse(source: &str) -> (SourceStore, ParseResult) {
    let mut sources = SourceStore::new();
    let id = sources.add(SourceFileInput {
        source,
        ..Default::default()
    });
    let result = parse_source(&sources, id, ParseOptions::default()).expect("parse succeeds");
    (sources, result)
}

/// The crate's `fixtures` directory.
pub fn fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures")
}

/// The `.mf2` files directly in `dir`, in path order.
pub fn mf2_files(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut files = fs::read_dir(dir)?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "mf2"))
        .collect::<Vec<_>>();
    files.sort();
    Ok(files)
}
