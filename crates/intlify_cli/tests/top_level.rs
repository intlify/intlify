// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! What code at the top level of a unit of the example project may not do
//! once it needs a Localizer, since the module runs there once: the identity
//! update takes the edit, each command names the place and says where such
//! code goes, a build of the module stops there, and what the warning asks for
//! settles it.

use std::fs;
use std::path::Path;

use intlify_workflow::build::{prepare_for, BuildFailure, Mode};
use intlify_workflow::config::read_config;
use serde_json::Value;

mod common;

use common::{example_project, json_stdout, run_in};

/// Rewrite `file` of the project at `dir` by `edit`, and give it.
fn rewrite(dir: &Path, file: &str, edit: impl FnOnce(&str) -> String) -> String {
    let path = dir.join(file);
    let source = edit(&fs::read_to_string(&path).unwrap());
    fs::write(&path, &source).unwrap();
    source
}

/// `text` with `line` added after `after`, which it holds once.
fn after(text: &str, after: &str, line: &str) -> String {
    assert_eq!(text.matches(after).count(), 1, "{after}");
    text.replacen(after, &format!("{after}{line}"), 1)
}

/// What a build of the module `file`, whose source is `source`, gives. The
/// build is the dev server's, where a new message needs no translation yet.
fn build(dir: &Path, file: &str, source: &str) -> Result<(), BuildFailure> {
    let config = read_config(&dir.join("intlify.config.json"), None).unwrap();
    let build = prepare_for(&config, Mode::Development).unwrap();
    build.transform(file, source).map(|_| ())
}

/// Check that, once `edit` rewrites `file`, the commands warn of `text` there
/// as `code`, with what they say `about` it, and a build of it stops there.
fn assert_refused(
    file: &str,
    edit: impl FnOnce(&str) -> String,
    code: &str,
    text: &str,
    about: &str,
) {
    let dir = example_project();
    let source = rewrite(dir.path(), file, edit);
    let before = &source[..source.rfind(text).unwrap()];
    let line = before.matches('\n').count() + 1;
    let column = before.len() - before.rfind('\n').map_or(0, |index| index + 1) + 1;
    let kind = format!("\n  {code}: ");
    let place = format!("\n    {file}:{line}:{column}  ({about})  {text}");
    for (arguments, exit_code) in [
        (["registry", "update"].as_slice(), 0),
        (&["status"], 0),
        (&["status", "--check"], 1),
    ] {
        let told = run_in(arguments, dir.path());
        assert_eq!(told.exit_code, exit_code, "{}", told.stderr);
        for said in [&kind, &place] {
            assert_eq!(told.stderr.matches(said).count(), 1, "{}", told.stderr);
        }
    }
    let failure = build(dir.path(), file, &source).unwrap_err();
    let said = failure.to_string();
    assert!(said.starts_with("a module cannot be built:"), "{said}");
    assert!(said.contains(&kind) && said.contains(&place), "{said}");
    let stopped = failure.place().expect("the stop is placed");
    assert_eq!(
        (stopped.path.as_str(), stopped.line, stopped.column),
        (file, line, column)
    );
}

const IMPORT: &str = "import * as page from './page'\n";

#[test]
fn a_statement_that_calls_what_shows_a_message_is_refused() {
    assert_refused(
        "src/main.ts",
        |text| {
            let import = "import { render as renderApp } from './app'\n";
            format!("{}renderApp('Ada')\n", after(text, IMPORT, import))
        },
        "top-level-statement",
        "renderApp('Ada')",
        "reads `renderApp`",
    );
}

#[test]
fn a_statement_that_holds_a_message_is_refused() {
    assert_refused(
        "src/app.ts",
        |text| format!("{text}console.info(intent('Loaded'))\n"),
        "top-level-statement",
        "console.info(intent('Loaded'))",
        "holds a message",
    );
}

#[test]
fn a_const_that_keeps_what_a_function_formats_is_refused() {
    assert_refused(
        "src/main.ts",
        |text| {
            let import = "import { countLabel } from './inbox'\n";
            let text = after(text, IMPORT, import);
            format!("{text}export const shown = countLabel(3)\n")
        },
        "top-level-declaration",
        "countLabel(3)",
        "reads `countLabel`",
    );
}

#[test]
fn a_const_that_gives_a_message_parameters_is_refused() {
    assert_refused(
        "src/app.ts",
        |text| format!("{text}const welcome = intent('Hi, {{$name}}!', {{ name: 'Ada' }})\n"),
        "top-level-declaration",
        "intent('Hi, {$name}!', { name: 'Ada' })",
        "holds a message",
    );
}

#[test]
fn a_name_read_from_a_namespace_is_refused_with_the_import_of_it() {
    assert_refused(
        "src/main.ts",
        |text| {
            let text = after(text, IMPORT, "import * as app from './app'\n");
            format!("{text}export const greet = () => app.render('Ada')\n")
        },
        "namespace-read",
        "app.render",
        "`import { render } from './app'`",
    );
}

/// What `registry update --json` says of the project at `dir`.
fn updated(dir: &Path) -> Value {
    let update = run_in(&["registry", "update", "--json"], dir);
    assert_eq!(update.exit_code, 0, "{}", update.stdout);
    json_stdout(&update)
}

#[test]
fn a_statement_moved_into_a_function_is_told_of_no_more_and_keeps_its_message() {
    let dir = example_project();
    let line = "console.info(intent('Loaded'))\n";
    rewrite(dir.path(), "src/app.ts", |text| format!("{text}{line}"));
    let first = updated(dir.path());
    assert_eq!(first["warnings"][0]["reason"], "top-level-statement");
    assert_eq!(first["registry"]["counts"]["allocated"], 1);
    let messages = first["registry"]["counts"]["kept"].as_u64().unwrap() + 1;

    let moved = rewrite(dir.path(), "src/app.ts", |text| {
        text.replace(
            line,
            &format!("export function start(): void {{\n  {line}}}\n"),
        )
    });
    let second = updated(dir.path());
    assert_eq!(second["warnings"], Value::Array(Vec::new()));
    // Every message keeps its ID, that one too.
    assert_eq!(second["registry"]["changes"], Value::Array(Vec::new()));
    assert_eq!(second["registry"]["counts"]["kept"], messages);
    build(dir.path(), "src/app.ts", &moved).unwrap();
}
