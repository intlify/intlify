// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

use std::fs;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;

pub struct TempProjectRoot {
    path: PathBuf,
}

impl Deref for TempProjectRoot {
    type Target = Path;

    fn deref(&self) -> &Self::Target {
        &self.path
    }
}

impl Drop for TempProjectRoot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[allow(dead_code)]
pub fn run(args: &[&str]) -> intlify_cli::CliRunResult {
    run_in(args, Path::new("."))
}

#[allow(dead_code)]
pub fn run_in(args: &[&str], cwd: &Path) -> intlify_cli::CliRunResult {
    intlify_cli::run(args.iter().copied(), cwd)
}

#[allow(dead_code)]
pub fn run_stdin(args: &[&str], cwd: &Path, stdin: &str) -> intlify_cli::CliRunResult {
    intlify_cli::run_with_stdin(args.iter().copied(), cwd, stdin.as_bytes())
}

#[allow(dead_code)]
pub fn json_stdout(result: &intlify_cli::CliRunResult) -> Value {
    serde_json::from_str(result.stdout.trim_end()).expect("stdout should be JSON")
}

/// A temporary project root holding a `.git` marker, so discovery stops at
/// it; removed when dropped.
#[allow(dead_code)]
pub fn temp_project_root(name: &str) -> TempProjectRoot {
    let path = unique_temp_path(name);
    fs::create_dir_all(path.join(".git")).expect("temp project git marker should be created");
    TempProjectRoot { path }
}

/// An empty temporary directory without a `.git` marker; removed when
/// dropped.
#[allow(dead_code)]
pub fn temp_root(name: &str) -> TempProjectRoot {
    let path = unique_temp_path(name);
    fs::create_dir_all(&path).expect("temp root should be created");
    TempProjectRoot { path }
}

fn unique_temp_path(name: &str) -> PathBuf {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock should be after unix epoch")
        .as_nanos();
    std::env::temp_dir().join(format!(
        "intlify-cli-{name}-{}-{unique}",
        std::process::id()
    ))
}

#[allow(dead_code)]
pub fn write(path: &Path, source: &str) {
    fs::create_dir_all(path.parent().expect("fixture parent"))
        .expect("fixture parent should be created");
    fs::write(path, source).expect("fixture should be written");
}

#[allow(dead_code)]
pub fn read(path: &Path) -> String {
    fs::read_to_string(path).expect("fixture should be readable")
}

/// A copy of the example project, as [`whole_example_project`] makes it, in
/// which each locale it requests, `en`, `ja` and `ru`, needs every message
/// translated: the one that may fall back is left out, so a test sees only
/// what its own change makes.
#[allow(dead_code)]
pub fn example_project() -> tempfile::TempDir {
    let dir = whole_example_project();
    let path = dir.path().join("intlify.config.json");
    let mut config: Value = serde_json::from_str(&read(&path)).unwrap();
    let profile = config["profiles"]["web-app"].as_object_mut().unwrap();
    profile["requestedLocales"]
        .as_array_mut()
        .unwrap()
        .retain(|locale| locale != "en-GB");
    for member in ["messageFallback", "coverage"] {
        profile.remove(member).unwrap();
    }
    fs::write(&path, serde_json::to_vec_pretty(&config).unwrap()).unwrap();
    fs::remove_file(dir.path().join(".intlify/store/en-GB.json")).unwrap();
    dir
}

/// A copy of the example project's configuration, sources and kept
/// `.intlify` state, in a directory removed when dropped.
#[allow(dead_code)]
pub fn whole_example_project() -> tempfile::TempDir {
    let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/web-vanilla-ts");
    let dir = tempfile::tempdir().unwrap();
    for name in ["intlify.config.json", "src", ".intlify"] {
        let from = example.join(name);
        if from.is_dir() {
            copy_dir(&from, &dir.path().join(name));
        } else {
            fs::copy(from, dir.path().join(name)).unwrap();
        }
    }
    dir
}

/// Copy a directory tree, leaving out `node_modules` and `dist`.
#[allow(dead_code)]
fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name();
        if name == "node_modules" || name == "dist" {
            continue;
        }
        let target = to.join(&name);
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}
