// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! What the build stops when a unit of the example project uses what needs
//! a Localizer at its top level, where the module runs once: the identity
//! update takes the edit, and lowering the unit stops at the place it
//! names, saying where such code goes.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use intlify_workflow::build::{prepare_for, BuildFailure, Mode};
use intlify_workflow::config::read_config;

mod common;

use common::example_project;

/// What lowering `file` stops with, after `edit` rewrites the file of the
/// project at `dir` and the identity registry is updated; and the file.
/// The build is the dev server's, where a new message needs no translation
/// yet.
fn stopped(dir: &Path, file: &str, edit: impl FnOnce(&str) -> String) -> (BuildFailure, String) {
    let path = dir.join(file);
    let source = edit(&fs::read_to_string(&path).unwrap());
    fs::write(&path, &source).unwrap();
    let update = intlify_cli::run(["registry", "update"], dir);
    assert_eq!(update.exit_code, 0, "{}", update.stderr);
    let config = read_config(&dir.join("intlify.config.json"), None).unwrap();
    let build = prepare_for(&config, &BTreeMap::new(), Mode::Development).unwrap();
    let failure = build.transform(file, &source).unwrap_err();
    (failure, source)
}

/// `text` with `line` added after `after`, which it holds once.
fn after(text: &str, after: &str, line: &str) -> String {
    assert_eq!(text.matches(after).count(), 1, "{after}");
    text.replacen(after, &format!("{after}{line}"), 1)
}

/// Check that `failure` names `file` where `text` starts in `source`, with
/// `text` as what stands there, and `reason`.
fn assert_stopped_at(failure: &BuildFailure, source: &str, file: &str, text: &str, reason: &str) {
    let before = &source[..source.find(text).unwrap()];
    let line = before.matches('\n').count() + 1;
    let column = before.len() - before.rfind('\n').map_or(0, |index| index + 1) + 1;
    assert_eq!(
        failure.to_string(),
        format!("{file}:{line}:{column}: {reason}")
    );
    let place = failure.place().expect("the stop is placed");
    assert_eq!(
        (
            place.path.as_str(),
            place.line,
            place.column,
            place.text.as_str()
        ),
        (file, line, column, text)
    );
}

const IMPORT: &str = "import * as page from './page'\n";

#[test]
fn an_entry_that_calls_an_imported_function_at_its_top_level_is_stopped() {
    let dir = example_project();
    let (failure, source) = stopped(dir.path(), "src/main.ts", |text| {
        let text = after(
            text,
            IMPORT,
            "import { render as renderApp } from './app'\n",
        );
        format!("{text}renderApp('Ada')\n")
    });
    assert_stopped_at(
        &failure,
        &source,
        "src/main.ts",
        "renderApp('Ada')",
        "this statement runs once, when the module is evaluated, and reads `renderApp`, which needs a Localizer: move it into a function that another module calls through a Localizer, such as `localizer.instantiate(page).render()`",
    );
}

#[test]
fn an_entry_that_keeps_what_an_imported_function_formats_at_its_top_level_is_stopped() {
    let dir = example_project();
    let (failure, source) = stopped(dir.path(), "src/main.ts", |text| {
        let text = after(text, IMPORT, "import { countLabel } from './inbox'\n");
        format!("{text}export const shown = countLabel(3)\n")
    });
    assert_stopped_at(
        &failure,
        &source,
        "src/main.ts",
        "countLabel(3)",
        "a top-level declaration that needs a Localizer may not call anything but `noIntent()` and an `intent()` without a parameter object: move the call into a function, and call that inside one that another module calls through a Localizer, such as `localizer.instantiate(page).render()`",
    );
}

#[test]
fn a_top_level_statement_that_formats_is_stopped() {
    let dir = example_project();
    let (failure, source) = stopped(dir.path(), "src/app.ts", |text| {
        format!("{text}console.info(intent('Loaded'))\n")
    });
    assert_stopped_at(
        &failure,
        &source,
        "src/app.ts",
        "console.info(intent('Loaded'))",
        "this statement runs once, when the module is evaluated, and formats a message: move it into a function that another module calls through a Localizer, such as `localizer.instantiate(page).render()`",
    );
}

#[test]
fn a_top_level_const_that_gives_intent_parameters_is_stopped() {
    let dir = example_project();
    let (failure, source) = stopped(dir.path(), "src/app.ts", |text| {
        format!("{text}const welcome = intent('Hi, {{$name}}!', {{ name: 'Ada' }})\n")
    });
    assert_stopped_at(
        &failure,
        &source,
        "src/app.ts",
        "intent('Hi, {$name}!', { name: 'Ada' })",
        "an `intent()` with a parameter object, an `intent()` choosing among declarations, or an `intentNodes()` may not be in a top-level declaration, where it would run for each Localizer: move it into a function, and call that inside one that another module calls through a Localizer, such as `localizer.instantiate(page).render()`",
    );
}
