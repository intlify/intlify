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
    assert_eq!((init.exit_code, init.stderr.as_str()), (0, ""));
    assert!(init
        .stdout
        .starts_with("Created intlify.config.json with the profile `app`:\n"));
    assert!(init.stdout.contains("  projectId               mail\n"));
    assert!(init.stdout.contains("\nNext:\n"));
    assert!(fs::read_to_string(dir.path().join("AGENTS.md"))
        .unwrap()
        .contains("read `node_modules/intlify/AGENTS.md`"));

    let update = intlify(dir.path(), &["identity", "update"]);
    assert_eq!(update.exit_code, 0, "{}", update.stderr);
    assert!(
        update.stdout.contains("allocated  1\n"),
        "{}",
        update.stdout
    );
    let sync = intlify(dir.path(), &["sync"]);
    assert_eq!(sync.exit_code, 0, "{}", sync.stderr);
    assert!(
        sync.stdout.starts_with("Wrote 1 untranslated message(s)"),
        "{}",
        sync.stdout
    );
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
            .contains("already exists, so nothing was written"),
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
    let update = intlify(dir.path(), &["identity", "update"]);
    assert_eq!(update.exit_code, 1);
    let lines: Vec<&str> = update.stderr.lines().collect();
    assert_eq!(lines[0], "error: the configuration has 4 problems:");
    assert!(
        lines[1].starts_with("  the configuration has no `schemaVersion`"),
        "{}",
        lines[1]
    );
    assert!(
        lines[2].starts_with("  profile `app` has an unknown member `locales`"),
        "{}",
        lines[2]
    );
    assert!(
        lines[3].starts_with(
            "  profile `app` has no `selectionScope`: write an identity such as \"my-app.web\""
        ),
        "{}",
        lines[3]
    );
    assert!(
        lines[4].starts_with(
            "  profile `app`: `requestedLocales` holds \"ja_JP\", which is not a locale"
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
        init.stdout.contains("\n  Then, after editing UI text, run intlify identity update. To translate, run\n  intlify sync, fill each candidate in .intlify/work-set.json, and run intlify\n  import;"),
        "{}",
        init.stdout
    );
}

#[test]
fn a_json_report_carries_the_version_of_the_command_line() {
    let dir = plain_project();
    let result = intlify(dir.path(), &["--json", "init", "--target-locale", "ja"]);
    assert_eq!(result.exit_code, 0, "{}", result.stderr);
    let report: serde_json::Value = serde_json::from_str(&result.stdout).unwrap();
    assert_eq!(report["version"], intlify_cli::version::VERSION);
    assert_eq!(report["command"], "init");
    let update = intlify(dir.path(), &["identity", "update", "--json=true"]);
    let report: serde_json::Value = serde_json::from_str(&update.stdout).unwrap();
    assert_eq!(report["summary"]["allocated"], 1);
}
