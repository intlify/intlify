// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The experimental `release verify` command, run on the output of a
//! production build of a copy of the example project: the build's modules
//! as files, and the Release manifest the build writes beside them.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use intlify_workflow::build::prepare;
use intlify_workflow::config::read_config;
use intlify_workflow::release::{self, Manifest, Output, MANIFEST_FILE};
use serde_json::Value;

mod common;

use common::example_project;

fn intlify(dir: &Path, args: &[&str]) -> intlify_cli::CliRunResult {
    intlify_cli::run(args.iter().copied(), dir)
}

/// Write the output of a production build of the project in `dir` into its
/// `dist`: the catalog and each locale's module as files, and the manifest
/// that names them.
fn built(dir: &Path) -> Manifest {
    let config = read_config(&dir.join("intlify.config.json"), None).unwrap();
    let build = prepare(&config, &BTreeMap::new()).unwrap();
    let out = dir.join("dist/assets");
    fs::create_dir_all(&out).unwrap();
    let mut outputs = Vec::new();
    let mut write = |file: &str, code: &str, roles: &[&str], locales: Vec<String>| {
        fs::write(dir.join("dist").join(file), code).unwrap();
        outputs.push(Output {
            file: file.to_owned(),
            roles: roles.iter().map(|role| (*role).to_owned()).collect(),
            locales,
            integrity: release::digest(code.as_bytes()),
        });
    };
    write(
        "assets/index.js",
        &build.catalog_module(),
        &["catalog"],
        Vec::new(),
    );
    for locale in build.locales() {
        let code = build.locale_module(locale).unwrap();
        write(
            &format!("assets/{locale}.js"),
            code,
            &["locale"],
            vec![locale.clone()],
        );
    }
    let manifest = release::manifest(&config, build.release().unwrap(), outputs).unwrap();
    fs::write(
        dir.join("dist").join(MANIFEST_FILE),
        release::manifest_text(&manifest),
    )
    .unwrap();
    manifest
}

fn issues(stderr: &str) -> Vec<(String, String)> {
    let error: Value = serde_json::from_str(stderr.trim_end()).unwrap();
    error["issues"]
        .as_array()
        .unwrap()
        .iter()
        .map(|issue| {
            (
                issue["field"].as_str().unwrap().to_owned(),
                issue["reason"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

#[test]
fn the_output_of_a_build_verifies() {
    let dir = example_project();
    let manifest = built(dir.path());
    let verified = intlify(dir.path(), &["release", "verify"]);
    assert_eq!(verified.exit_code, 0, "{}", verified.stderr);
    assert_eq!(verified.stdout, format!("{}\n", manifest.identity));
    assert!(
        verified
            .stderr
            .starts_with("Verified 4 files in dist against intlify-release.json\n"),
        "{}",
        verified.stderr
    );
}

#[test]
fn a_file_with_one_changed_byte_is_named() {
    let dir = example_project();
    built(dir.path());
    let path = dir.path().join("dist/assets/ja.js");
    let mut bytes = fs::read(&path).unwrap();
    bytes[0] ^= 1;
    fs::write(&path, bytes).unwrap();
    let text = intlify(dir.path(), &["release", "verify"]);
    assert_eq!(text.exit_code, 1);
    assert!(
        text.stderr
            .contains("  assets/ja.js differs from its digest\n"),
        "{}",
        text.stderr
    );
    let json = intlify(dir.path(), &["release", "verify", "--json"]);
    assert_eq!(
        issues(&json.stderr),
        [("assets/ja.js".to_owned(), "file_changed".to_owned())]
    );
}

#[test]
fn a_removed_file_is_named() {
    let dir = example_project();
    built(dir.path());
    fs::remove_file(dir.path().join("dist/assets/ru.js")).unwrap();
    let json = intlify(dir.path(), &["release", "verify", "dist", "--json"]);
    assert_eq!(json.exit_code, 1);
    assert_eq!(
        issues(&json.stderr),
        [("assets/ru.js".to_owned(), "file_missing".to_owned())]
    );
}

#[test]
fn a_rewritten_manifest_is_named() {
    let dir = example_project();
    let manifest = built(dir.path());
    // A changed file, and its digest written over in the manifest.
    let path = dir.path().join("dist/assets/ja.js");
    let changed = format!("{}// changed\n", fs::read_to_string(&path).unwrap());
    fs::write(&path, &changed).unwrap();
    let ja = manifest
        .outputs
        .iter()
        .find(|output| output.file == "assets/ja.js")
        .unwrap();
    let written = release::manifest_text(&manifest)
        .replace(&ja.integrity, &release::digest(changed.as_bytes()));
    fs::write(dir.path().join("dist").join(MANIFEST_FILE), written).unwrap();
    let json = intlify(dir.path(), &["release", "verify", "--json"]);
    assert_eq!(json.exit_code, 1);
    assert_eq!(
        issues(&json.stderr),
        [("identity".to_owned(), "identity_changed".to_owned())]
    );
}

#[test]
fn a_directory_without_a_manifest_asks_for_a_build() {
    let dir = example_project();
    let missing = intlify(dir.path(), &["release", "verify", "--json"]);
    assert_eq!(missing.exit_code, 2);
    let error: Value = serde_json::from_str(missing.stderr.trim_end()).unwrap();
    assert_eq!(error["reason"], "release_missing");
}
