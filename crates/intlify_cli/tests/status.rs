// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! `intlify status --check` on a copy of the example project: it passes as
//! the example is, and fails on what is left, as text and as JSON.

use std::fs;
use std::path::Path;

use intlify_workflow::build::prepare;
use intlify_workflow::config::read_config;
use serde_json::{json, Value};

mod common;

use common::{example_project, whole_example_project};

fn intlify(dir: &Path, args: &[&str]) -> intlify_cli::CliRunResult {
    intlify_cli::run(args.iter().copied(), dir)
}

fn error_of(result: &intlify_cli::CliRunResult) -> Value {
    serde_json::from_str(result.stderr.trim_end()).expect("stderr should be JSON")
}

/// What the status says of what the example keeps as written, and of what it
/// is not asked about.
const KEPT: &str = "Kept as written: 3 values with noIntent() and 2 statements with an annotation; --kept lists each\nNot asked about: 1 string that reads as a name; --unasked lists each";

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

/// A project keeps text as written in three ways, and the status counts and
/// lists each, with the reason its author gave.
#[test]
fn the_status_lists_each_text_kept_as_written_and_why() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("src")).unwrap();
    fs::write(
        dir.path().join("src/app.ts"),
        "import { noIntent } from 'intlify'\n\nexport function render(): string[] {\n  const brand = document.querySelector('#brand')!\n  brand.textContent = noIntent('Acme Mail', 'Brand name')\n  /* @intlify { \"noIntent\": \"Names of modes, used in class names\" } */\n  return ['system', 'dark']\n}\n",
    )
    .unwrap();
    fs::write(
        dir.path().join("index.html"),
        "<nav><a translate=\"no\" href=\"/ja/\">日本語</a></nav>\n",
    )
    .unwrap();
    let init = intlify(dir.path(), &["init", "--project", "mail", "--no-agents"]);
    assert_eq!(init.exit_code, 0, "{}", init.stderr);
    let shown = intlify(dir.path(), &["status"]);
    assert_eq!(
        shown.stderr,
        "No messages in the sources\nKept as written: 1 value with noIntent(), 1 statement with an annotation, and 1 text with translate=\"no\"; --kept lists each\n"
    );
    let listed = intlify(dir.path(), &["status", "--kept"]);
    assert_eq!(listed.exit_code, 0, "{}", listed.stderr);
    assert_eq!(
        listed.stdout,
        concat!(
            "Place\tText\tKept by\tReason\n",
            "index.html:1:36\t'日本語'\ttranslate=\"no\"\t\n",
            "src/app.ts:5:23\tnoIntent('Acme Mail', 'Brand name')\tnoIntent()\tBrand name\n",
            "src/app.ts:7:11\t'system', 'dark'\tannotation\tNames of modes, used in class names\n",
        )
    );
    // The document has them all, whether the check passes or fails.
    let kept = json!([
        {
            "by": "translate",
            "places": [{ "path": "index.html", "line": 1, "column": 36, "text": "'日本語'" }],
            "reason": null,
        },
        {
            "by": "noIntent",
            "places": [{ "path": "src/app.ts", "line": 5, "column": 23, "text": "noIntent('Acme Mail', 'Brand name')" }],
            "reason": "Brand name",
        },
        {
            "by": "annotation",
            "places": [
                { "path": "src/app.ts", "line": 7, "column": 11, "text": "'system'" },
                { "path": "src/app.ts", "line": 7, "column": 21, "text": "'dark'" },
            ],
            "reason": "Names of modes, used in class names",
        },
    ]);
    let passed = common::json_stdout(&intlify(dir.path(), &["status", "--check", "--json"]));
    assert_eq!(passed["kept"], kept);
    fs::write(
        dir.path().join("src/other.ts"),
        "export const LABELS = ['Primary']\n",
    )
    .unwrap();
    let failed = intlify(dir.path(), &["status", "--check", "--json"]);
    assert_eq!(failed.exit_code, 1);
    let error = error_of(&failed);
    assert_eq!(error["reason"], "check_failed");
    assert_eq!(error["data"]["kept"], kept);
}

/// A string that reads as a name fails nothing, and the status counts it, and
/// lists each when it is asked to. The two lists take each other's place.
#[test]
fn the_status_lists_each_string_no_warning_asks_about() {
    let dir = tempfile::tempdir().unwrap();
    common::write(
        &dir.path().join("src/app.ts"),
        "export const STATES = ['done', 'user-id']\nexport const id = (x: string) => `tab-${x}`\n",
    );
    let init = intlify(dir.path(), &["init", "--project", "mail", "--no-agents"]);
    assert_eq!(init.exit_code, 0, "{}", init.stderr);
    assert!(!init.stderr.contains("Warning"), "{}", init.stderr);
    let count = "No messages in the sources\nNot asked about: 3 strings that read as names";
    let shown = intlify(dir.path(), &["status", "--check"]);
    assert_eq!(
        (shown.exit_code, shown.stderr),
        (0, format!("{count}; --unasked lists each\n"))
    );
    let listed = intlify(dir.path(), &["status", "--unasked"]);
    assert_eq!(
        (listed.exit_code, listed.stdout.as_str(), listed.stderr),
        (
            0,
            "Place\tText\nsrc/app.ts:1:24\t'done'\nsrc/app.ts:1:32\t'user-id'\nsrc/app.ts:2:34\t`tab-${x}`\n",
            format!("{count}\n")
        )
    );
    let both = intlify(dir.path(), &["status", "--unasked", "--kept"]);
    assert_eq!(both.exit_code, 2);
    assert!(
        both.stderr
            .contains("Can't use --kept with --unasked: each is listed in place of the messages."),
        "{}",
        both.stderr
    );
    // The document counts them, and lists them when it is asked to, whether
    // the check passes or fails.
    let place = |line: u64, column: u64, text: &str| json!({ "path": "src/app.ts", "line": line, "column": column, "text": text });
    let all = json!({
        "count": 3,
        "places": [place(1, 24, "'done'"), place(1, 32, "'user-id'"), place(2, 34, "`tab-${x}`")],
    });
    let counted = common::json_stdout(&intlify(dir.path(), &["status", "--json"]));
    assert_eq!(counted["unasked"], json!({ "count": 3 }));
    let listing = ["status", "--check", "--json", "--unasked"];
    let passed = common::json_stdout(&intlify(dir.path(), &listing));
    assert_eq!(passed["unasked"], all);
    fs::write(
        dir.path().join("src/other.ts"),
        "export const LABELS = ['Primary']\n",
    )
    .unwrap();
    let failed = intlify(dir.path(), &listing);
    assert_eq!(failed.exit_code, 1);
    assert_eq!(error_of(&failed)["data"]["unasked"], all);
    let failed = intlify(dir.path(), &["status", "--check", "--json"]);
    assert_eq!(failed.exit_code, 1);
    assert_eq!(error_of(&failed)["data"]["unasked"], json!({ "count": 3 }));
}

/// A message and a string to decide about in `src/app.ts`, and in
/// `src/ui/menu.ts` a message, two strings to decide about, one that is kept
/// as written, and one that is not asked about.
fn project_in_parts() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    common::write(
        &dir.path().join("src/app.ts"),
        "export function render(): string[] {\n  document.querySelector('h1')!.textContent = 'Team inbox'\n  return ['Primary']\n}\n",
    );
    common::write(
        &dir.path().join("src/ui/menu.ts"),
        "import { noIntent } from 'intlify'\n\nexport function open(): string[] {\n  document.querySelector('h2')!.textContent = 'Menu'\n  return ['Open file', 'Close file', noIntent('Acme', 'Brand'), 'done']\n}\n",
    );
    let init = intlify(
        dir.path(),
        &[
            "init",
            "--project",
            "mail",
            "--target-locale",
            "ja",
            "--no-agents",
        ],
    );
    assert_eq!(init.exit_code, 0, "{}", init.stderr);
    dir
}

/// The messages, the warnings, and what is counted are those of the files
/// asked for, beside how many the project has, and what to run next.
#[test]
fn the_status_of_a_part_lists_what_its_files_hold() {
    let dir = project_in_parts();
    let part = intlify(dir.path(), &["status", "--path", "src/ui"]);
    assert_eq!(part.exit_code, 0, "{}", part.stderr);
    let rows: Vec<&str> = part.stdout.lines().collect();
    assert_eq!(rows.len(), 2, "{}", part.stdout);
    assert_eq!(rows[0], "Place\tText\tID\ten\tja");
    assert!(
        rows[1].starts_with("src/ui/menu.ts:4:47\t'Menu'\t"),
        "{}",
        rows[1]
    );
    assert!(
        part.stderr.starts_with(
            "Warning: 2 of the project's 3 warnings are in src/ui; they stop a production build\n  text-undecided: "
        ),
        "{}",
        part.stderr
    );
    assert!(
        part.stderr.ends_with(concat!(
            "\n    src/ui/menu.ts:5:11  'Open file'\n    src/ui/menu.ts:5:24  'Close file'\n",
            "\nKept as written in src/ui: 1 value with noIntent(); --kept lists each\n",
            "Not asked about: 1 string in src/ui that reads as a name; --unasked lists each\n",
            "1 message in src/ui lacks a current translation; 2 warnings above need a look\n",
            "\nAfter settling each warning, run:\n    intlify registry update\n",
        )),
        "{}",
        part.stderr
    );
    // The document holds the same, how many the project has, and what it is of.
    let args = ["status", "--path", "src/ui", "--json"];
    let document = common::json_stdout(&intlify(dir.path(), &args));
    assert_eq!(
        document["filter"],
        json!({ "path": ["src/ui"], "kind": null })
    );
    assert_eq!(
        document["totals"],
        json!({ "messages": 2, "warnings": 3, "deferred": 0 })
    );
    assert_eq!(document["messages"].as_array().unwrap().len(), 1);
    assert_eq!(document["messages"][0]["source"], "Menu");
    assert_eq!(document["summary"]["messages"], 1);
    assert_eq!(document["warnings"][0]["count"], 2);
    assert_eq!(document["kept"].as_array().unwrap().len(), 1);
    assert_eq!(document["unasked"], json!({ "count": 1 }));
    assert_eq!(
        document["next"][0]["argv"],
        json!(["intlify", "registry", "update"])
    );
    // The document of all of it says neither.
    let whole = common::json_stdout(&intlify(dir.path(), &["status", "--json"]));
    assert_eq!(
        (&whole["filter"], &whole["totals"]),
        (&Value::Null, &Value::Null)
    );
    assert_eq!(whole["messages"].as_array().unwrap().len(), 2);
    // Its other lists are of the part too.
    let unasked = intlify(dir.path(), &["status", "--unasked", "--path", "src/app.ts"]);
    assert_eq!(unasked.stdout, "Place\tText\n");
    let kept = intlify(
        dir.path(),
        &["status", "--kept", "--path", "src/ui/menu.ts"],
    );
    assert!(
        kept.stdout
            .ends_with("\nsrc/ui/menu.ts:5:38\tnoIntent('Acme', 'Brand')\tnoIntent()\tBrand\n"),
        "{}",
        kept.stdout
    );
}

/// Once a part is settled, the command names the file that is next, then the
/// check, and at last the translations.
#[test]
fn the_status_of_a_settled_part_names_what_is_next() {
    let dir = project_in_parts();
    let settle = |file: &str, from: &str, to: &str| {
        let path = dir.path().join(file);
        let source = fs::read_to_string(&path).unwrap();
        assert!(source.contains(from), "{source}");
        fs::write(&path, source.replace(from, to)).unwrap();
    };
    let part = |args: &[&str]| intlify(dir.path(), &[&["status"], args].concat());
    settle(
        "src/ui/menu.ts",
        "'Open file', 'Close file'",
        "noIntent('Open file', 'a'), noIntent('Close file', 'b')",
    );
    let settled = part(&["--path", "src/ui"]);
    assert_eq!(settled.exit_code, 0);
    assert_eq!(
        settled.stderr,
        concat!(
            "No diagnostic is left in src/ui.\n",
            "Kept as written in src/ui: 3 values with noIntent(); --kept lists each\n",
            "Not asked about: 1 string in src/ui that reads as a name; --unasked lists each\n",
            "1 message in src/ui lacks a current translation\n",
            "\nTo list what is left in the next file to settle, run:\n    intlify status --path src/app.ts\n",
        )
    );
    settle("src/app.ts", "'Primary'", "'primary'");
    let done = part(&["--path", "src/app.ts"]);
    assert_eq!(
        done.stderr,
        concat!(
            "No diagnostic is left in src/app.ts.\n",
            "Not asked about: 1 string in src/app.ts that reads as a name; --unasked lists each\n",
            "1 message in src/app.ts lacks a current translation\n",
            "\nNext steps:\n",
            "  To translate, write the work set, fill each candidate in it, and import it:\n",
            "    intlify sync\n    intlify import\n",
        )
    );
    // A list of one kind is not about the messages.
    let kind = part(&["--kind", "text-undecided"]);
    assert_eq!((kind.exit_code, kind.stdout.as_str()), (0, ""));
    assert_eq!(
        kind.stderr,
        "No text-undecided is left.\n\nTo check the whole project, run:\n    intlify status --check\n"
    );
}

/// What stops the command stops it whatever it is asked for, and is counted,
/// listed, and suggested by where it is.
#[test]
fn the_status_of_a_part_stops_at_what_is_outside_it() {
    let dir = project_in_parts();
    let unit = dir.path().join("src/app.ts");
    let source = fs::read_to_string(&unit).unwrap();
    fs::write(&unit, source.replace("'Team inbox'", "String(Date.now())")).unwrap();
    let outside = intlify(dir.path(), &["status", "--path", "src/ui/menu.ts"]);
    assert_eq!((outside.exit_code, outside.stdout.as_str()), (1, ""));
    assert!(
        outside.stderr.starts_with(concat!(
            "Error: Couldn't read the sources. 1 diagnostic stops the command, and it is not in src/ui/menu.ts.\n",
            "\nTo list what is left in the next file to settle, run:\n    intlify status --path src/app.ts\n",
            "\nWarning: 2 of the project's 3 warnings are in src/ui/menu.ts; they stop a production build\n",
        )),
        "{}",
        outside.stderr
    );
    let args = ["status", "--path", "src/ui/menu.ts", "--json"];
    let error = error_of(&intlify(dir.path(), &args));
    assert_eq!(error["reason"], "blocking_diagnostics");
    assert_eq!(error["issues"], json!([]));
    assert_eq!(error["warnings"][0]["count"], 2);
    assert_eq!(
        error["data"],
        json!({
            "filter": { "path": ["src/ui/menu.ts"], "kind": null },
            "totals": { "issues": 1, "warnings": 3, "deferred": 0 },
            "deferred": { "count": 0, "files": 0, "unread": [], "gone": [] },
        })
    );
    // Of a part where nothing is left, what is left elsewhere is next.
    let kind = intlify(
        dir.path(),
        &["status", "--path", "src/ui", "--kind", "sink-value-dynamic"],
    );
    assert_eq!(
        kind.stderr,
        concat!(
            "Error: Couldn't read the sources. 1 diagnostic stops the command, and it is not sink-value-dynamic in src/ui.\n",
            "\nNo sink-value-dynamic is left in src/ui. Some kinds are found only once nothing stops the command.\n",
            "To list what is left in the next file to settle, run:\n    intlify status --path src/ui/menu.ts\n",
        )
    );
    // The whole of it is as before.
    let error = error_of(&intlify(dir.path(), &["status", "--json"]));
    assert_eq!(
        error["data"],
        json!({ "deferred": { "count": 0, "files": 0, "unread": [], "gone": [] } })
    );
    assert_eq!(error["issues"][0]["reason"], "sink-value-dynamic");
}

/// A command line that names no part there is, or that asks for two lists or
/// for the check of a part, is refused before anything is listed.
#[test]
fn the_status_of_no_part_there_is_is_refused() {
    let dir = project_in_parts();
    for (args, message) in [
        (
            &["--path", "src/ui/menus.ts"][..],
            "Can't use --path src/ui/menus.ts: there is no such file or directory. Did you mean src/ui/menu.ts?",
        ),
        (
            &["--path", "src", "--path", "package.json"],
            "Can't use --path package.json: there is no such file or directory.",
        ),
        (
            &["--kind", "text-undecide"],
            "Can't use --kind text-undecide: it is not the code of a diagnostic. Did you mean text-undecided?",
        ),
        (
            &["--check", "--path", "src"],
            "Can't use --check with --path: a check is of the whole project.",
        ),
        (
            &["--kind", "page-text", "--check"],
            "Can't use --check with --kind: a check is of the whole project.",
        ),
        (
            &["--kept", "--kind", "page-text"],
            "Can't use --kind with --kept: each is listed in place of the messages.",
        ),
        (
            &["--kind", "page-text", "--unasked"],
            "Can't use --kind with --unasked: each is listed in place of the messages.",
        ),
    ] {
        let text = intlify(dir.path(), &[&["status"], args].concat());
        assert_eq!(
            (text.exit_code, text.stderr.as_str()),
            (
                2,
                format!("Error: {message}\n\nTo see what the command takes, run:\n    intlify status --help\n").as_str()
            )
        );
        let error = error_of(&intlify(dir.path(), &[&["status", "--json"], args].concat()));
        assert_eq!(error["reason"], "invalid_arguments", "{message}");
        assert_eq!(error["message"], message);
    }
}

/// The table shows the start of a long text, and the document holds all of
/// it, so that text a reader would want is found wherever in it it is.
#[test]
fn a_long_text_kept_as_written_is_whole_in_the_document() {
    let dir = tempfile::tempdir().unwrap();
    let markup = "<section class=\"hero\">\n  <img src=\"/hero.png\" alt=\"\">\n  <h1>Get started</h1>\n</section>";
    let first = "the id of a page, as long as a sentence, and the first of two";
    let id = "an id of the page as long as a sentence, which no reader sees";
    let title = "Acme Mail, the mail of the people who make everything at Acme";
    common::write(
        &dir.path().join("src/app.ts"),
        &format!(
            "import {{ noIntent }} from 'intlify'\n\n/* @intlify {{ \"noIntent\": \"IDs\" }} */\nconst IDS = ['{first}', '{id}']\n\nexport function render(view: HTMLElement): void {{\n  view.id = IDS[1]\n  view.innerHTML = noIntent(`{markup}`, 'Markup')\n}}\n"
        ),
    );
    common::write(
        &dir.path().join("index.html"),
        &format!("<title translate=\"no\">{title}</title>\n"),
    );
    let init = intlify(dir.path(), &["init", "--project", "mail", "--no-agents"]);
    assert_eq!(init.exit_code, 0, "{}", init.stderr);
    let document = common::json_stdout(&intlify(dir.path(), &["status", "--json"]));
    let texts: Vec<Vec<&str>> = document["kept"]
        .as_array()
        .unwrap()
        .iter()
        .map(|kept| {
            let places = kept["places"].as_array().unwrap();
            places
                .iter()
                .map(|place| place["text"].as_str().unwrap())
                .collect()
        })
        .collect();
    assert_eq!(
        texts,
        [
            vec![format!("'{title}'")],
            vec![format!("'{first}'"), format!("'{id}'")],
            vec![format!("noIntent(`{markup}`, 'Markup')")],
        ]
    );
    let table = intlify(dir.path(), &["status", "--kept"]).stdout;
    assert!(
        table.contains("\tnoIntent(`<section class=\"hero\">\\n  <img src=\"/he…\t"),
        "{table}"
    );
}

/// A string nothing decides about is asked about, which fails the check and
/// stops a production build, until it is a message, is kept as written, or
/// the project says not to ask. A string that stops where it is shown does so
/// either way.
#[test]
fn the_check_fails_on_a_string_nothing_decides_about_until_it_is_decided() {
    let dir = example_project();
    let unit = dir.path().join("src/status.ts");
    let source = fs::read_to_string(&unit).unwrap();
    let modes = "const MODES = ['System', 'Dark']\n";
    fs::write(&unit, format!("{source}\n{modes}")).unwrap();
    let update = intlify(dir.path(), &["registry", "update"]);
    assert_eq!(update.exit_code, 0, "{}", update.stderr);
    let line = source.lines().count() + 2;
    assert!(
        update.stderr.contains(&format!(
            "\n    src/status.ts:{line}:16  'System'\n    src/status.ts:{line}:26  'Dark'\n"
        )),
        "{}",
        update.stderr
    );
    let failed = intlify(dir.path(), &["status", "--check", "--json"]);
    assert_eq!(failed.exit_code, 1);
    let error = error_of(&failed);
    assert_eq!(error["message"], "The check failed: 2 warnings remain.");
    assert_eq!(error["warnings"][0]["reason"], "text-undecided");
    assert_eq!(error["warnings"][0]["places"][1]["text"], "'Dark'");
    let path = dir.path().join("intlify.config.json");
    let stopping = || {
        let config = read_config(&path, None).unwrap();
        let build = prepare(&config).unwrap();
        build.stopping().count()
    };
    assert_eq!(stopping(), 2);

    // An annotation decides about every string of its statement.
    let kept = "/* @intlify { \"noIntent\": \"The names of the modes\" } */\n";
    fs::write(&unit, format!("{source}\n{kept}{modes}")).unwrap();
    assert_eq!(intlify(dir.path(), &["registry", "update"]).exit_code, 0);
    let passed = intlify(dir.path(), &["status", "--check"]);
    assert_eq!(passed.exit_code, 0, "{}", passed.stderr);
    assert_eq!(stopping(), 0);

    // So does the project, for all of them, but not for what stops.
    fs::write(&unit, format!("{source}\n{modes}")).unwrap();
    let config = fs::read_to_string(&path).unwrap();
    let member = "\"defaultSourceLocale\": \"en\"";
    assert_eq!(config.matches(member).count(), 1);
    fs::write(
        &path,
        config.replace(
            member,
            &format!("{member},\n      \"sources\": {{ \"textCheck\": \"off\" }}"),
        ),
    )
    .unwrap();
    assert_eq!(intlify(dir.path(), &["registry", "update"]).exit_code, 0);
    let passed = intlify(dir.path(), &["status", "--check"]);
    assert_eq!(passed.exit_code, 0, "{}", passed.stderr);
    fs::write(&unit, format!("{source}\nalert('Shown')\n")).unwrap();
    let stopped = intlify(dir.path(), &["registry", "update"]);
    assert_eq!(stopped.exit_code, 1);
    assert!(
        stopped.stderr.contains("\n  text-unfollowed: "),
        "{}",
        stopped.stderr
    );
}

/// What two places say of one text together is listed with the warnings and
/// fails no check, and is gone once the author says what each means.
#[test]
fn the_notes_on_two_places_that_disagree_or_repeat_fail_no_check() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("src")).unwrap();
    let write = |file: &str, text: &str| fs::write(dir.path().join(file), text).unwrap();
    write(
        "src/brand.ts",
        "import { noIntent } from 'intlify'\nexport const brand = noIntent('Acme', 'Brand name')\n",
    );
    write(
        "src/page.ts",
        "import { intent } from 'intlify'\nexport function render(): void {\n  document.querySelector('h1')!.textContent = 'Acme'\n  document.querySelector('p')!.textContent = intent('Search')\n}\n",
    );
    write(
        "src/search.ts",
        "export function field(): HTMLInputElement {\n  const field = document.createElement('input')\n  field.placeholder = 'Search'\n  return field\n}\n",
    );
    let notes = concat!(
        "Warning: The project has 2 warnings, which stop nothing\n",
        "  text-kept-elsewhere: This string is localized, but the same text is kept as written elsewhere, so a translation may change it in one place alone; this stops nothing.\n",
        "  fix: If it must stay as written here too, such as a brand name, write it with `noIntent(text, reason)`. If it is UI text here, write it with `intent()`, which says so. Where it has an ID already, the update then asks whether to continue it, and its translations are to be imported once more.\n",
        "    src/page.ts:3:47  (kept at src/brand.ts:2:22)  'Acme'\n",
        "  message-repeated: The same message is declared in more than one place, so it is translated more than once, and its translations may differ; this stops nothing.\n",
        "  fix: Declare it once with `mf2`, in a `const` right after the imports at the top of the file, or, where more than one file uses it, in a file that holds only such declarations. Use that in each place with `intent()`, or `intentNodes()` where it holds markup, and run `intlify registry update`. It may then have the translations of any one of the places, or none: check them with `intlify sync --revise` and its place, and change those that do not fit. If it means something else in one of the places, say what each is for with a `description`, in an annotation before a statement that declares it alone, and import its translations once more.\n",
        "    src/page.ts:4:53  (also at src/search.ts:3:23)  'Search'\n",
    );
    let init = intlify(dir.path(), &["init", "--project", "mail", "--no-agents"]);
    assert_eq!(init.exit_code, 0, "{}", init.stderr);
    assert!(init.stderr.contains(notes), "{}", init.stderr);

    let passed = intlify(dir.path(), &["status", "--check"]);
    assert_eq!(passed.exit_code, 0, "{}", passed.stderr);
    assert!(passed.stderr.contains(notes), "{}", passed.stderr);
    let listed = common::json_stdout(&intlify(dir.path(), &["status", "--check", "--json"]));
    let warnings = listed["warnings"].as_array().unwrap();
    assert_eq!(
        warnings
            .iter()
            .map(|warning| (&warning["reason"], &warning["places"][0]["about"]))
            .collect::<Vec<_>>(),
        [
            (
                &json!("text-kept-elsewhere"),
                &json!("kept at src/brand.ts:2:22")
            ),
            (
                &json!("message-repeated"),
                &json!("also at src/search.ts:3:23")
            ),
        ]
    );

    // The brand is one here too, and what the message is for is said.
    write(
        "src/page.ts",
        "import { intent } from 'intlify'\nimport { brand } from './brand'\nexport function render(): void {\n  document.querySelector('h1')!.textContent = brand\n  /* @intlify { \"description\": \"The heading of the results\" } */\n  document.querySelector('p')!.textContent = intent('Search')\n}\n",
    );
    let settled = intlify(dir.path(), &["registry", "update"]);
    assert_eq!(settled.exit_code, 0, "{}", settled.stderr);
    assert!(!settled.stderr.contains("Warning:"), "{}", settled.stderr);
}

#[test]
fn the_check_fails_on_text_in_index_html_until_it_is_marked_to_stay_as_written() {
    let dir = example_project();
    let page = dir.path().join("index.html");
    fs::write(&page, "<!doctype html>\n<title>Inbox</title>\n").unwrap();
    let warned = intlify(dir.path(), &["status", "--check"]);
    assert_eq!(warned.exit_code, 1);
    assert!(
        warned.stderr.contains("\n  page-text: ")
            && warned.stderr.contains("\n    index.html:2:8  'Inbox'\n"),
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

/// The table, the document, and what a check names all have the messages in
/// the order the sources do.
#[test]
fn the_status_lists_the_messages_in_the_order_of_the_sources() {
    let dir = example_project();
    // Without a Store, the check names a translation of every message.
    fs::remove_dir_all(dir.path().join(".intlify/store")).unwrap();
    let table: Vec<(String, u64, u64)> = intlify(dir.path(), &["status"])
        .stdout
        .lines()
        .skip(1)
        .map(|row| {
            let mut place = row.split('\t').next().unwrap().rsplitn(3, ':');
            let mut number = || place.next().unwrap().parse().unwrap();
            let (column, line) = (number(), number());
            (place.next().unwrap().to_owned(), line, column)
        })
        .collect();
    let mut ordered = table.clone();
    ordered.sort();
    assert_eq!(table, ordered);

    let places = |listed: &Value| -> Vec<(String, u64, u64)> {
        let mut places: Vec<(String, u64, u64)> = listed
            .as_array()
            .unwrap()
            .iter()
            .map(|listed| {
                let place = &listed["place"];
                (
                    place["path"].as_str().unwrap().to_owned(),
                    place["line"].as_u64().unwrap(),
                    place["column"].as_u64().unwrap(),
                )
            })
            .collect();
        // An issue is named for each locale of its message.
        places.dedup();
        places
    };
    let listed = common::json_stdout(&intlify(dir.path(), &["status", "--json"]));
    assert_eq!(places(&listed["messages"]), ordered);
    let failed = error_of(&intlify(dir.path(), &["status", "--check", "--json"]));
    assert_eq!(places(&failed["issues"]), ordered);
}

/// Request the Japanese of Japan in the project in `dir` too, with
/// `members` written into the profile.
fn request_regional(dir: &Path, members: &Value) {
    let path = dir.join("intlify.config.json");
    let mut config: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let profile = &mut config["profiles"]["web-app"];
    profile["requestedLocales"]
        .as_array_mut()
        .unwrap()
        .push(json!("ja-JP"));
    for (name, value) in members.as_object().unwrap() {
        profile[name.as_str()] = value.clone();
    }
    fs::write(&path, serde_json::to_vec_pretty(&config).unwrap()).unwrap();
}

#[test]
fn the_check_passes_on_a_locale_that_falls_back_and_fails_where_a_translation_is_required() {
    let order = json!({ "ja-JP": ["ja"] });
    let allowed = example_project();
    request_regional(
        allowed.path(),
        &json!({
            "messageFallback": order,
            "coverage": { "rules": [{ "requestedLocales": ["ja-JP"], "mode": "fallback-allowed" }] },
        }),
    );
    let passed = intlify(allowed.path(), &["status", "--check"]);
    assert_eq!(passed.exit_code, 0, "{}", passed.stderr);
    let messages = passed.stdout.lines().count() - 1;
    assert_eq!(
        passed.stderr,
        format!(
            "{KEPT}\nja-JP falls back to ja for {messages} messages\nEvery message has a current translation or a fallback in each requested locale\n"
        )
    );
    let rows: Vec<&str> = passed.stdout.lines().skip(1).collect();
    assert!(
        rows.iter().all(|row| row.ends_with("\tfallback ja")),
        "{}",
        passed.stdout
    );
    let listed = common::json_stdout(&intlify(allowed.path(), &["status", "--json"]));
    assert_eq!(listed["summary"]["fallback"], messages);
    assert_eq!(listed["summary"]["missing"], 0);
    assert_eq!(listed["next"], json!([]));

    // The source stands in the same way.
    let source = example_project();
    request_regional(
        source.path(),
        &json!({
            "messageFallback": { "ja-JP": [{ "kind": "intent-source-locale" }] },
            "coverage": { "defaultMode": "fallback-allowed", "rules": [{ "requestedLocales": ["ja", "ru"], "mode": "direct-required" }] },
        }),
    );
    let shown = intlify(source.path(), &["status", "--check"]);
    assert_eq!(shown.exit_code, 0, "{}", shown.stderr);
    assert!(
        shown
            .stdout
            .lines()
            .skip(1)
            .all(|row| row.ends_with("\tfallback en")),
        "{}",
        shown.stdout
    );

    // The same order without leave to use it changes nothing, and is
    // reported where it is written.
    let required = example_project();
    request_regional(required.path(), &json!({ "messageFallback": order }));
    let failed = intlify(required.path(), &["status", "--check", "--json"]);
    assert_eq!(failed.exit_code, 1);
    let error = error_of(&failed);
    assert_eq!(error["issues"].as_array().unwrap().len(), messages);
    assert_eq!(error["issues"][0]["locale"], "ja-JP");
    assert_eq!(error["warnings"][0]["reason"], "fallback_unused");
    let place = &error["warnings"][0]["places"][0];
    assert_eq!(place["about"], "messageFallback.ja-JP");
    assert_eq!(place["path"], "intlify.config.json");
}

#[test]
fn the_locale_of_the_example_that_falls_back_translates_what_it_formats_otherwise() {
    let dir = whole_example_project();
    let passed = intlify(dir.path(), &["status", "--check"]);
    assert_eq!(passed.exit_code, 0, "{}", passed.stderr);
    let messages = passed.stdout.lines().count() - 1;
    // The price, the update time, and the due date, each current.
    let translated = 3;
    assert_eq!(
        passed.stderr,
        format!(
            "{KEPT}\nen-GB falls back to en for {} messages\nEvery message has a current translation or a fallback in each requested locale\n",
            messages - translated
        )
    );
}

#[test]
fn each_problem_of_a_fallback_is_an_issue_that_names_its_member() {
    let dir = example_project();
    request_regional(
        dir.path(),
        &json!({
            "messageFallback": { "ja-JP": ["ja-JP", "zh"], "fr": ["en"] },
            "coverage": {
                "defaultMode": "sometimes",
                "rules": [{ "intentSurfaceClasses": ["checkout"], "mode": "fallback-allowed" }],
            },
        }),
    );
    let refused = intlify(dir.path(), &["status", "--json"]);
    assert_eq!(refused.exit_code, 1);
    let error = error_of(&refused);
    assert_eq!(error["reason"], "invalid_config");
    let fields: Vec<&str> = error["issues"]
        .as_array()
        .unwrap()
        .iter()
        .map(|issue| {
            assert_eq!(issue["reason"], "invalid_value");
            issue["field"].as_str().unwrap()
        })
        .collect();
    assert_eq!(
        fields,
        [
            "profiles.web-app.messageFallback.ja-JP",
            "profiles.web-app.messageFallback.ja-JP",
            "profiles.web-app.messageFallback.fr",
            "profiles.web-app.coverage.defaultMode",
            "profiles.web-app.coverage.rules.0.intentSurfaceClasses",
            "profiles.web-app.coverage.rules.0.requestedLocales",
        ]
    );
}
