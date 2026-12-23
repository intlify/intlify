// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! How the executable writes its two streams: in which order, read where both
//! go to one file, as in the log of a script or of a coding agent, and what
//! is left of them where one cannot be written.

use std::fs::{self, File};
use std::io::{self, PipeWriter};
use std::path::Path;
use std::process::Command;
use std::sync::{Mutex, MutexGuard, PoisonError};

mod common;

use common::example_project;

/// Held by the one test that runs.
static ALONE: Mutex<()> = Mutex::new(());

/// Wait until no other test of this file runs, and let none run while the
/// result is held. A pipe takes two steps to be kept from the processes
/// started meanwhile, as on macOS, and one that another test starts between
/// them holds the reader `unread` closes, so that the pipe can be written.
fn alone() -> MutexGuard<'static, ()> {
    ALONE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The executable, to run with `args` in the copy of the example at
/// `dir`, without its Japanese translations.
fn untranslated(dir: &Path, args: &[&str]) -> Command {
    fs::remove_file(dir.join(".intlify/store/ja.json")).unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_intlify"));
    command.args(args).current_dir(dir);
    command
}

/// Run `untranslated` with both of its streams going to one file, and give
/// its exit code and what the file holds.
fn logged(dir: &Path, args: &[&str]) -> (Option<i32>, String) {
    let path = dir.join("streams.log");
    let log = File::create(&path).unwrap();
    let status = untranslated(dir, args)
        .stdout(log.try_clone().unwrap())
        .stderr(log)
        .status()
        .unwrap();
    (status.code(), fs::read_to_string(path).unwrap())
}

/// A stream that nobody reads, so that nothing can be written to it.
fn unread() -> PipeWriter {
    let (reader, writer) = io::pipe().unwrap();
    drop(reader);
    writer
}

#[test]
fn a_receipt_comes_before_the_line_a_script_reads() {
    let _alone = alone();
    let dir = example_project();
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
    let _alone = alone();
    let dir = example_project();
    let (code, log) = logged(dir.path(), &["status", "--check"]);
    assert_eq!(code, Some(1), "{log}");
    assert!(log.starts_with("Place\t"), "{log}");
    assert!(
        log.trim_end().ends_with(" lack a current translation."),
        "{log}"
    );
}

#[test]
fn the_line_a_script_reads_is_written_where_the_receipt_cannot_be() {
    let _alone = alone();
    let dir = example_project();
    let output = untranslated(dir.path(), &["sync"])
        .stderr(unread())
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        ".intlify/work-set.json\n"
    );
}

#[test]
fn a_receipt_is_written_where_the_line_a_script_reads_cannot_be() {
    let _alone = alone();
    let dir = example_project();
    let output = untranslated(dir.path(), &["sync"])
        .stdout(unread())
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let receipt = String::from_utf8(output.stderr).unwrap();
    assert!(receipt.starts_with("Wrote "), "{receipt}");
}

#[test]
fn a_table_is_written_where_what_is_said_of_it_cannot_be() {
    let _alone = alone();
    let dir = example_project();
    let output = untranslated(dir.path(), &["status"])
        .stderr(unread())
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let table = String::from_utf8(output.stdout).unwrap();
    assert!(table.starts_with("Place\t"), "{table}");
}

#[test]
fn what_is_said_of_a_table_is_written_where_the_table_cannot_be() {
    let _alone = alone();
    let dir = example_project();
    let output = untranslated(dir.path(), &["status"])
        .stdout(unread())
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let said = String::from_utf8(output.stderr).unwrap();
    assert!(said.contains(" lack a current translation\n"), "{said}");
}
