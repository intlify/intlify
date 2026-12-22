// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The experimental `init` command, run on a project that does not use
//! Intlify yet, and the configuration problems the other commands report.

use std::fs;
use std::path::Path;

fn intlify(dir: &Path, args: &[&str]) -> intlify_cli::CliRunResult {
    intlify_cli::run(args.iter().copied(), dir)
}

/// A project with a manifest and one unit that writes UI text, and no
/// Intlify files.
fn plain_project() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("package.json"),
        r#"{ "name": "@acme/mail", "private": true }"#,
    )
    .unwrap();
    fs::create_dir(dir.path().join("src")).unwrap();
    fs::write(
        dir.path().join("src/app.ts"),
        "export function render(): void {\n  const heading = document.querySelector('#heading')!\n  heading.textContent = 'Team inbox'\n}\n",
    )
    .unwrap();
    dir
}

#[test]
fn a_project_is_ready_for_its_first_update_after_init() {
    let dir = plain_project();
    let init = intlify(dir.path(), &["init", "--target-locale", "ja"]);
    assert_eq!(
        (init.exit_code, init.stdout.as_str()),
        (0, "intlify.config.json\n")
    );
    assert!(init
        .stderr
        .starts_with("Created intlify.config.json with the profile app\n"));
    assert!(init.stderr.contains("  projectId               mail\n"));
    assert!(init.stderr.contains("\nNext steps:\n"));
    assert!(fs::read_to_string(dir.path().join("AGENTS.md"))
        .unwrap()
        .contains("read `node_modules/intlify/AGENTS.md`"));

    let update = intlify(dir.path(), &["registry", "update"]);
    assert_eq!(update.exit_code, 0, "{}", update.stderr);
    assert!(
        update.stderr.contains("allocated  1\n"),
        "{}",
        update.stderr
    );
    let sync = intlify(dir.path(), &["sync"]);
    assert_eq!(sync.exit_code, 0, "{}", sync.stderr);
    assert!(
        sync.stderr.starts_with("Wrote 1 item to translate"),
        "{}",
        sync.stderr
    );
    assert_eq!(sync.stdout, ".intlify/work-set.json\n");
}

#[test]
fn a_test_beside_the_code_is_no_source_and_an_excluded_file_retires_its_ids() {
    let dir = plain_project();
    assert_eq!(intlify(dir.path(), &["init", "--no-agents"]).exit_code, 0);
    // `init` writes the patterns of the tests and the mocks.
    let written = fs::read_to_string(dir.path().join("intlify.config.json")).unwrap();
    assert!(
        written.contains(
            r#""exclude": ["**/*.test.*", "**/*.spec.*", "**/__tests__/**", "**/__mocks__/**"]"#
        ),
        "{written}"
    );
    let test = "export function check(): void {\n  const heading = document.querySelector('#heading')!\n  heading.textContent = 'Expected heading'\n}\n";
    fs::write(dir.path().join("src/app.test.ts"), test).unwrap();
    fs::create_dir(dir.path().join("src/__mocks__")).unwrap();
    fs::write(dir.path().join("src/__mocks__/page.ts"), test).unwrap();
    let banner = "export function show(): void {\n  const banner = document.querySelector('#banner')!\n  banner.textContent = 'Sale today'\n}\n";
    fs::write(dir.path().join("src/banner.ts"), banner).unwrap();
    let update = intlify(dir.path(), &["registry", "update", "--json"]);
    assert_eq!(update.exit_code, 0, "{}", update.stderr);
    let document: serde_json::Value = serde_json::from_str(&update.stdout).unwrap();
    let changes = document["registry"]["changes"].as_array().unwrap();
    let mut texts: Vec<&str> = changes
        .iter()
        .map(|change| change["place"]["text"].as_str().unwrap())
        .collect();
    texts.sort_unstable();
    // The tests' text is not read, so it has no ID.
    assert_eq!(texts, ["'Sale today'", "'Team inbox'"]);
    let banner_id = changes
        .iter()
        .find(|change| change["place"]["text"] == "'Sale today'")
        .map(|change| change["id"].as_str().unwrap().to_owned())
        .unwrap();
    assert!(!dir
        .path()
        .join(".intlify/registry/sources/src.app.test.ts")
        .exists());

    // Excluded later, the banner's message is gone, and its ID retires.
    fs::write(
        dir.path().join("intlify.config.json"),
        written.replace(
            r#""**/__mocks__/**"]"#,
            r#""**/__mocks__/**", "src/banner.ts"]"#,
        ),
    )
    .unwrap();
    let update = intlify(dir.path(), &["registry", "update"]);
    assert_eq!(update.exit_code, 0, "{}", update.stderr);
    assert!(
        update.stderr.contains("retired    1\n"),
        "{}",
        update.stderr
    );
    assert!(
        update.stderr.contains(&format!("retired    {banner_id}")),
        "{}",
        update.stderr
    );
}

#[test]
fn a_pattern_that_cannot_be_read_is_named_with_the_other_problems() {
    let dir = plain_project();
    fs::write(
        dir.path().join("intlify.config.json"),
        r#"{ "schemaVersion": "0", "profiles": { "app": { "projectId": "mail", "selectionScope": "mail.web", "requestedLocales": ["en"], "defaultRequestedLocale": "en", "defaultSourceLocale": "en", "sources": { "exclude": ["**/*.{test,spec}.ts", "**/*.test.*", "**/*.test.*"] } } } }"#,
    )
    .unwrap();
    let update = intlify(dir.path(), &["registry", "update"]);
    assert_eq!(update.exit_code, 1);
    let lines: Vec<&str> = update.stderr.lines().collect();
    assert_eq!(
        lines[0],
        "Error: Can't use the configuration file intlify.config.json. It has 2 problems."
    );
    assert!(
        lines[1].contains("\"**/*.{test,spec}.ts\", which is no pattern"),
        "{}",
        lines[1]
    );
    assert!(lines[2].contains("\"**/*.test.*\" twice"), "{}", lines[2]);
    let json = intlify(dir.path(), &["registry", "update", "--json"]);
    let error: serde_json::Value = serde_json::from_str(&json.stderr).unwrap();
    assert_eq!(error["reason"], "invalid_config");
    assert_eq!(error["issues"][0]["field"], "profiles.app.sources.exclude");
}

#[test]
fn init_writes_nothing_over_what_a_project_has() {
    let dir = plain_project();
    assert_eq!(intlify(dir.path(), &["init"]).exit_code, 0);
    let config = fs::read(dir.path().join("intlify.config.json")).unwrap();
    let again = intlify(dir.path(), &["init", "--target-locale", "fr"]);
    assert_eq!(again.exit_code, 1);
    assert!(
        again
            .stderr
            .starts_with("Error: Can't create the configuration file intlify.config.json. It is already there.\n"),
        "{}",
        again.stderr
    );
    assert_eq!(
        fs::read(dir.path().join("intlify.config.json")).unwrap(),
        config
    );
}

#[test]
fn every_configuration_problem_is_reported_in_one_run() {
    let dir = plain_project();
    fs::write(
        dir.path().join("intlify.config.json"),
        r#"{ "profiles": { "app": { "projectId": "mail", "locales": ["en"], "requestedLocales": ["en", "ja_JP"], "defaultRequestedLocale": "en", "defaultSourceLocale": "en" } } }"#,
    )
    .unwrap();
    let update = intlify(dir.path(), &["registry", "update"]);
    assert_eq!(update.exit_code, 1);
    let lines: Vec<&str> = update.stderr.lines().collect();
    assert_eq!(
        lines[0],
        "Error: Can't use the configuration file intlify.config.json. It has 4 problems."
    );
    assert!(
        lines[1].starts_with("  The configuration has no `schemaVersion`"),
        "{}",
        lines[1]
    );
    assert!(
        lines[2].starts_with("  Profile `app` has an unknown member `locales`"),
        "{}",
        lines[2]
    );
    assert!(
        lines[3].starts_with(
            "  Profile `app` has no `selectionScope`: write an identity such as \"my-app.web\""
        ),
        "{}",
        lines[3]
    );
    assert!(
        lines[4].starts_with(
            "  Profile `app`: `requestedLocales` holds \"ja_JP\", which is not a locale"
        ),
        "{}",
        lines[4]
    );
    assert_eq!(lines.len(), 5);
}

#[test]
fn the_help_shows_init_and_the_order_of_the_commands() {
    let dir = tempfile::tempdir().unwrap();
    let help = intlify(dir.path(), &["--help"]);
    let commands = &help.stdout[help.stdout.find("Translate (experimental):").unwrap()..];
    assert!(commands.contains("\n  init "), "{commands}");
    assert!(commands.contains("\n  status "), "{commands}");
    let init = intlify(dir.path(), &["init", "--help"]);
    assert_eq!(init.exit_code, 0);
    assert!(init.stdout.starts_with("Usage: intlify init [options]"));
    // The order of the commands is in the notes of its help.
    assert!(
        init.stdout.contains("\n  Then, after editing UI text, run intlify registry update. To translate, run\n  intlify sync, fill each candidate in .intlify/work-set.json, and run intlify\n  import;"),
        "{}",
        init.stdout
    );
}

#[test]
fn a_json_document_names_what_was_made_and_what_to_run_next() {
    let dir = plain_project();
    let result = intlify(dir.path(), &["--json", "init", "--target-locale", "ja"]);
    assert_eq!(result.exit_code, 0, "{}", result.stderr);
    assert_eq!(result.stderr, "");
    let report: serde_json::Value = serde_json::from_str(&result.stdout).unwrap();
    assert_eq!(report["outcome"], "created");
    assert_eq!(report["config"]["path"], "intlify.config.json");
    assert_eq!(
        report["next"][0]["argv"],
        serde_json::json!(["intlify", "registry", "update"])
    );
    // The document names no version: the command line's own says it.
    assert!(report.get("version").is_none());
    let update = intlify(dir.path(), &["registry", "update", "--json=true"]);
    let report: serde_json::Value = serde_json::from_str(&update.stdout).unwrap();
    assert_eq!(report["registry"]["counts"]["allocated"], 1);
    // A failure writes its document on standard error, on one line.
    let again = intlify(dir.path(), &["init", "--json"]);
    assert_eq!((again.exit_code, again.stdout.as_str()), (1, ""));
    let error: serde_json::Value = serde_json::from_str(&again.stderr).unwrap();
    assert_eq!(error["reason"], "config_exists");
}
