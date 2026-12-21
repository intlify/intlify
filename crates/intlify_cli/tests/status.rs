// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! `intlify status --check` on a copy of the example project: it passes as
//! the example is, and fails on what is left, as text and as JSON.

use std::fs;
use std::path::Path;

use serde_json::{json, Value};

mod common;

use common::example_project;

fn intlify(dir: &Path, args: &[&str]) -> intlify_cli::CliRunResult {
    intlify_cli::run(args.iter().copied(), dir)
}

fn error_of(result: &intlify_cli::CliRunResult) -> Value {
    serde_json::from_str(result.stderr.trim_end()).expect("stderr should be JSON")
}

#[test]
fn the_check_passes_on_the_example_and_fails_on_a_missing_translation() {
    let dir = example_project();
    let passed = intlify(dir.path(), &["status", "--check"]);
    assert_eq!(passed.exit_code, 0, "{}", passed.stderr);
    assert!(!passed.stderr.contains("Error:"), "{}", passed.stderr);
    // Without its Japanese translation, the welcome lacks a current one.
    let store = dir.path().join(".intlify/store/ja.json");
    let mut ja: Value = serde_json::from_slice(&fs::read(&store).unwrap()).unwrap();
    let translations = ja["translations"].as_array_mut().unwrap();
    let welcome = translations
        .iter()
        .position(|translation| translation["mf2Source"] == "ようこそ")
        .expect("the example translates the welcome into Japanese");
    let removed = translations.remove(welcome);
    fs::write(&store, serde_json::to_vec(&ja).unwrap()).unwrap();
    let failed = intlify(dir.path(), &["status", "--check"]);
    assert_eq!(failed.exit_code, 1);
    assert!(
        failed
            .stderr
            .ends_with("\nError: The check failed: 1 message lacks a current translation.\n"),
        "{}",
        failed.stderr
    );
    let json = intlify(dir.path(), &["status", "--check", "--json"]);
    assert_eq!(json.exit_code, 1);
    let error = error_of(&json);
    assert_eq!(error["reason"], "check_failed");
    assert_eq!(error["issues"].as_array().unwrap().len(), 1);
    assert_eq!(error["issues"][0]["reason"], "translation_missing");
    assert_eq!(error["issues"][0]["intentId"], removed["intentId"]);
    assert_eq!(error["issues"][0]["locale"], "ja");
    assert_eq!(error["next"][0]["argv"], json!(["intlify", "sync"]));
    // Without --check, status lists the same and succeeds.
    assert_eq!(intlify(dir.path(), &["status"]).exit_code, 0);
}

#[test]
fn the_check_fails_on_text_in_index_html_until_it_is_marked_to_stay_as_written() {
    let dir = example_project();
    let page = dir.path().join("index.html");
    fs::write(&page, "<!doctype html>\n<title>Inbox</title>\n").unwrap();
    let warned = intlify(dir.path(), &["status", "--check"]);
    assert_eq!(warned.exit_code, 1);
    assert!(
        warned
            .stderr
            .contains("  index.html:2:8  'Inbox'\n    page-text: "),
        "{}",
        warned.stderr
    );
    assert!(
        warned
            .stderr
            .ends_with("\nError: The check failed: 1 warning remains.\n"),
        "{}",
        warned.stderr
    );
    let error = error_of(&intlify(dir.path(), &["status", "--check", "--json"]));
    assert_eq!(error["issues"], json!([]));
    assert_eq!(error["warnings"][0]["reason"], "page-text");
    fs::write(
        &page,
        "<!doctype html>\n<title translate=\"no\">Inbox</title>\n",
    )
    .unwrap();
    let passed = intlify(dir.path(), &["status", "--check"]);
    assert_eq!(passed.exit_code, 0, "{}", passed.stderr);
}
