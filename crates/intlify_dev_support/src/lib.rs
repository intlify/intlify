// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Contributor tooling for the generators under the crates' `examples/`.
//!
//! A generator renders the artifacts its crate commits. This crate writes each
//! artifact, or checks that the committed copy is fresh, and reports what
//! happened. How an artifact is compared stays the generator's choice. It is a
//! development dependency only and never part of a product.

use std::ffi::OsStr;
use std::fs;
use std::path::Path;
use std::process::ExitCode;

use serde::Serialize;
use serde_json::Value;

/// What a generator was asked to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Report whether every committed artifact is fresh, writing nothing.
    Check,
    /// Write every artifact whose committed copy is not fresh.
    Write,
}

impl Mode {
    /// Read a generator's arguments, after the program name.
    ///
    /// Nothing or `--check` checks, and `--write` writes. Anything else, a
    /// mistyped flag or a second flag included, is refused, so it never runs
    /// as a check.
    #[must_use]
    pub fn parse<S: AsRef<OsStr>>(arguments: &[S]) -> Option<Self> {
        match arguments {
            [] => Some(Self::Check),
            [flag] if flag.as_ref() == "--check" => Some(Self::Check),
            [flag] if flag.as_ref() == "--write" => Some(Self::Write),
            _ => None,
        }
    }

    /// Read this process's arguments with [`Mode::parse`], printing
    /// `usage: <program> [--check | --write]` when they are refused.
    #[must_use]
    pub fn from_env(program: &str) -> Option<Self> {
        let arguments = std::env::args_os().skip(1).collect::<Vec<_>>();
        let mode = Self::parse(&arguments);
        if mode.is_none() {
            eprintln!("usage: {program} [--check | --write]");
        }
        mode
    }
}

/// How a committed artifact is compared with the generated one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Comparison {
    /// Exact bytes, for an artifact whose bytes are pinned or formatted here.
    Bytes,
    /// Decoded JSON values, for an artifact whose layout the repository
    /// formatter owns: a byte comparison would report its formatting as a
    /// stale artifact.
    Json,
}

/// What happened to one artifact.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// The committed copy is fresh, and nothing was written.
    Fresh,
    /// The artifact was written.
    Written,
    /// The committed copy is not fresh, and nothing was written.
    Stale,
    /// The artifact could not be written.
    Failed,
}

impl Outcome {
    /// Whether the artifact is settled: fresh, or written.
    #[must_use]
    pub const fn is_settled(self) -> bool {
        matches!(self, Self::Fresh | Self::Written)
    }
}

impl From<Outcome> for ExitCode {
    fn from(outcome: Outcome) -> Self {
        if outcome.is_settled() {
            Self::SUCCESS
        } else {
            Self::FAILURE
        }
    }
}

/// Write `generated` to `path`, or check the committed copy at `path`, and
/// report what happened.
///
/// Writing leaves a fresh copy alone, so the formatter's layout of a JSON
/// artifact survives, and creates the missing directories above `path`.
pub fn settle(mode: Mode, path: &Path, generated: &[u8], comparison: Comparison) -> Outcome {
    let fresh = is_fresh(path, generated, comparison);
    match mode {
        Mode::Check if fresh => {
            println!("{} is fresh", path.display());
            Outcome::Fresh
        }
        Mode::Check => {
            eprintln!("{} is stale; rerun with --write", path.display());
            Outcome::Stale
        }
        Mode::Write if fresh => {
            println!("{} is already fresh", path.display());
            Outcome::Fresh
        }
        Mode::Write => write(path, generated),
    }
}

/// Settle every artifact, going on past one that is stale or cannot be
/// written so the report names them all.
pub fn settle_all<P, B>(
    mode: Mode,
    artifacts: impl IntoIterator<Item = (P, B)>,
    comparison: Comparison,
) -> ExitCode
where
    P: AsRef<Path>,
    B: AsRef<[u8]>,
{
    let mut settled = true;
    for (path, generated) in artifacts {
        settled &= settle(mode, path.as_ref(), generated.as_ref(), comparison).is_settled();
    }
    if settled {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// Render `value` as the generators commit JSON: indented by two spaces, with
/// one final newline.
///
/// # Panics
///
/// Panics if `value` cannot be serialized, which a JSON value never does.
pub fn pretty_json<T: Serialize + ?Sized>(value: &T) -> String {
    let mut rendered = serde_json::to_string_pretty(value).expect("a serializable document");
    rendered.push('\n');
    rendered
}

fn is_fresh(path: &Path, generated: &[u8], comparison: Comparison) -> bool {
    let Ok(committed) = fs::read(path) else {
        return false;
    };
    match comparison {
        Comparison::Bytes => committed == generated,
        Comparison::Json => {
            match (
                serde_json::from_slice::<Value>(&committed),
                serde_json::from_slice::<Value>(generated),
            ) {
                (Ok(committed), Ok(generated)) => committed == generated,
                _ => false,
            }
        }
    }
}

fn write(path: &Path, bytes: &[u8]) -> Outcome {
    if let Some(parent) = path.parent() {
        if let Err(error) = fs::create_dir_all(parent) {
            eprintln!("could not create {}: {error}", parent.display());
            return Outcome::Failed;
        }
    }
    match fs::write(path, bytes) {
        Ok(()) => {
            println!("wrote {}", path.display());
            Outcome::Written
        }
        Err(error) => {
            eprintln!("could not write {}: {error}", path.display());
            Outcome::Failed
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::process::ExitCode;

    use serde_json::json;

    use super::*;

    const COMPACT: &[u8] = br#"{"a":[1,2]}"#;
    const SPREAD: &[u8] = b"{\n  \"a\": [\n    1,\n    2\n  ]\n}\n";

    #[test]
    fn checking_compares_bytes_exactly() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("artifact.json");
        fs::write(&path, COMPACT).unwrap();
        assert_eq!(
            settle(Mode::Check, &path, COMPACT, Comparison::Bytes),
            Outcome::Fresh
        );
        assert_eq!(
            settle(Mode::Check, &path, SPREAD, Comparison::Bytes),
            Outcome::Stale
        );
    }

    #[test]
    fn checking_json_ignores_the_layout_but_not_the_value() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("artifact.json");
        fs::write(&path, SPREAD).unwrap();
        assert_eq!(
            settle(Mode::Check, &path, COMPACT, Comparison::Json),
            Outcome::Fresh
        );
        assert_eq!(
            settle(Mode::Check, &path, br#"{"a":[2,1]}"#, Comparison::Json),
            Outcome::Stale
        );
        fs::write(&path, b"{").unwrap();
        assert_eq!(
            settle(Mode::Check, &path, COMPACT, Comparison::Json),
            Outcome::Stale
        );
    }

    #[test]
    fn a_missing_artifact_is_stale_and_checking_writes_nothing() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("missing.json");
        for comparison in [Comparison::Bytes, Comparison::Json] {
            assert_eq!(
                settle(Mode::Check, &path, COMPACT, comparison),
                Outcome::Stale
            );
        }
        assert!(!path.exists());
    }

    #[test]
    fn writing_leaves_a_fresh_copy_in_its_own_layout() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("artifact.json");
        fs::write(&path, SPREAD).unwrap();
        assert_eq!(
            settle(Mode::Write, &path, COMPACT, Comparison::Json),
            Outcome::Fresh
        );
        assert_eq!(fs::read(&path).unwrap(), SPREAD);
    }

    #[test]
    fn writing_replaces_a_stale_copy_and_creates_its_directories() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("nested/deeper/artifact.json");
        assert_eq!(
            settle(Mode::Write, &path, COMPACT, Comparison::Bytes),
            Outcome::Written
        );
        assert_eq!(fs::read(&path).unwrap(), COMPACT);
        assert_eq!(
            settle(Mode::Write, &path, SPREAD, Comparison::Bytes),
            Outcome::Written
        );
        assert_eq!(fs::read(&path).unwrap(), SPREAD);
    }

    #[test]
    fn a_write_that_cannot_happen_fails() {
        let root = tempfile::tempdir().unwrap();
        let blocker = root.path().join("file");
        fs::write(&blocker, b"").unwrap();
        let under_a_file = blocker.join("artifact.json");
        assert_eq!(
            settle(Mode::Write, &under_a_file, COMPACT, Comparison::Bytes),
            Outcome::Failed
        );
        let a_directory = root.path().join("directory");
        fs::create_dir(&a_directory).unwrap();
        assert_eq!(
            settle(Mode::Write, &a_directory, COMPACT, Comparison::Bytes),
            Outcome::Failed
        );
    }

    #[test]
    fn only_fresh_and_written_artifacts_are_settled() {
        assert!(Outcome::Fresh.is_settled());
        assert!(Outcome::Written.is_settled());
        assert!(!Outcome::Stale.is_settled());
        assert!(!Outcome::Failed.is_settled());
        assert_eq!(ExitCode::from(Outcome::Written), ExitCode::SUCCESS);
        assert_eq!(ExitCode::from(Outcome::Stale), ExitCode::FAILURE);
    }

    #[test]
    fn settling_all_goes_on_past_a_stale_artifact() {
        let root = tempfile::tempdir().unwrap();
        let (stale, fresh) = (root.path().join("stale"), root.path().join("fresh"));
        fs::write(&fresh, COMPACT).unwrap();
        let artifacts = [(&stale, COMPACT), (&fresh, COMPACT)];
        assert_eq!(
            settle_all(Mode::Check, artifacts, Comparison::Bytes),
            ExitCode::FAILURE
        );
        assert_eq!(
            settle_all(Mode::Write, artifacts, Comparison::Bytes),
            ExitCode::SUCCESS
        );
        assert_eq!(fs::read(&stale).unwrap(), COMPACT);
        assert_eq!(
            settle_all(Mode::Check, artifacts, Comparison::Bytes),
            ExitCode::SUCCESS
        );
    }

    #[test]
    fn pretty_json_indents_by_two_spaces_and_ends_with_one_newline() {
        assert_eq!(pretty_json(&json!({"a": [1, 2]})).as_bytes(), SPREAD);
    }

    #[test]
    fn nothing_or_check_checks_and_write_writes() {
        let none: [&str; 0] = [];
        assert_eq!(Mode::parse(&none), Some(Mode::Check));
        assert_eq!(Mode::parse(&["--check"]), Some(Mode::Check));
        assert_eq!(Mode::parse(&["--write"]), Some(Mode::Write));
    }

    #[test]
    fn any_other_argument_is_refused_rather_than_checked() {
        for arguments in [
            &["--writes"][..],
            &["write"],
            &["-w"],
            &["--Check"],
            &["--write", "--check"],
            &["--check", "--check"],
            &[""],
        ] {
            assert_eq!(Mode::parse(arguments), None, "{arguments:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn an_argument_that_is_not_unicode_is_refused() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;

        assert_eq!(Mode::parse(&[OsStr::from_bytes(b"--write\xff")]), None);
    }
}
