// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The order the executable writes its two streams in, read where both go
//! to one file, as in the log of a script or of a coding agent.

use std::fs::{self, File};
use std::path::Path;
use std::process::Command;

mod common;

use common::example_project;

/// Run the executable with `args` in `dir`, both of its streams going to one
/// file, and give its exit code and what the file holds.
fn logged(dir: &Path, args: &[&str]) -> (Option<i32>, String) {
    let path = dir.join("streams.log");
    let log = File::create(&path).unwrap();
    let status = Command::new(env!("CARGO_BIN_EXE_intlify"))
        .args(args)
        .current_dir(dir)
        .stdout(log.try_clone().unwrap())
        .stderr(log)
        .status()
        .unwrap();
    (status.code(), fs::read_to_string(path).unwrap())
}

#[test]
fn a_receipt_comes_before_the_line_a_script_reads() {
    let dir = example_project();
    fs::remove_file(dir.path().join(".intlify/store/ja.json")).unwrap();
    let (code, log) = logged(dir.path(), &["sync"]);
    assert_eq!(code, Some(0), "{log}");
    assert!(log.starts_with("Wrote "), "{log}");
    assert!(
        log.ends_with("\n    intlify import\n.intlify/work-set.json\n"),
        "{log}"
    );
}

#[test]
fn a_table_comes_before_what_is_said_of_it() {
    let dir = example_project();
    fs::remove_file(dir.path().join(".intlify/store/ja.json")).unwrap();
    let (code, log) = logged(dir.path(), &["status", "--check"]);
    assert_eq!(code, Some(1), "{log}");
    assert!(log.starts_with("Place\t"), "{log}");
    assert!(
        log.trim_end().ends_with(" lack a current translation."),
        "{log}"
    );
}
