// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! How the command line routes help, the version and the global options to
//! the experimental commands: the `--help` of each command, `--json` for help
//! and the version, and the global options before or after the command.

use std::fs;
use std::path::Path;

use serde_json::{json, Value};

fn intlify(dir: &Path, args: &[&str]) -> intlify_cli::CliRunResult {
    intlify_cli::run(args.iter().copied(), dir)
}

fn json_of(result: &intlify_cli::CliRunResult) -> Value {
    assert_eq!(result.exit_code, 0, "{}", result.stderr);
    assert_eq!(result.stdout.matches('\n').count(), 1, "{}", result.stdout);
    serde_json::from_str(&result.stdout).unwrap()
}

#[test]
fn each_command_shows_its_help_with_its_help_option() {
    let dir = tempfile::tempdir().unwrap();
    for path in [
        &[][..],
        &["init"],
        &["registry"],
        &["registry", "confirm"],
        &["sync"],
        &["defer"],
    ] {
        let mut flagged = path.to_vec();
        flagged.push("--help");
        let help = intlify(dir.path(), &flagged);
        assert_eq!(help.exit_code, 0, "{path:?}: {}", help.stderr);
        assert!(help.stdout.starts_with("Usage: intlify"), "{path:?}");
        // The short name, before the command's words, shows the same.
        let mut short = vec!["-h"];
        short.extend(path);
        assert_eq!(intlify(dir.path(), &short).stdout, help.stdout, "{path:?}");
    }
    // `help` is not a command.
    for line in [&["help"][..], &["help", "sync"]] {
        let result = intlify(dir.path(), line);
        assert_eq!(result.exit_code, 2, "{line:?}");
        assert_eq!(result.stdout, "", "{line:?}");
        assert!(
            result.stderr.contains("Unknown command: help"),
            "{line:?}: {}",
            result.stderr
        );
    }
}

#[test]
fn the_help_of_the_command_line_says_which_commands_take_which_options() {
    let dir = tempfile::tempdir().unwrap();
    let help = intlify(dir.path(), &["--help"]).stdout;
    for section in [
        "\nGlobal Options:\n  --config <FILE>  The configuration file (default: intlify.config.json)\n",
        "\nOptions of the translate commands:\n  --cwd <DIR>  ",
        "\nOptions of the other commands:\n  --reporter <text|json>  Select the output reporter\n",
    ] {
        assert!(help.contains(section), "{section}\n{help}");
    }
}

#[test]
fn the_help_as_json_describes_the_command_and_its_options() {
    let dir = tempfile::tempdir().unwrap();
    let init = json_of(&intlify(dir.path(), &["init", "--help", "--json"]));
    assert_eq!(init["path"], "intlify init");
    let names: Vec<&str> = init["options"]
        .as_array()
        .unwrap()
        .iter()
        .map(|opt| opt["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "--no-agents",
            "--no-register",
            "--project",
            "--source-locale",
            "--target-locale"
        ]
    );
    let root = json_of(&intlify(dir.path(), &["--help", "--json"]));
    let paths: Vec<&str> = root["commands"]
        .as_array()
        .unwrap()
        .iter()
        .map(|command| command["path"].as_str().unwrap())
        .collect();
    assert_eq!(
        paths,
        [
            "intlify fmt",
            "intlify lint",
            "intlify check",
            "intlify init",
            "intlify registry",
            "intlify sync",
            "intlify import",
            "intlify status",
            "intlify defer",
            "intlify release"
        ]
    );
    // Without --json, help is text.
    assert!(intlify(dir.path(), &["--help", "--json=false"])
        .stdout
        .starts_with("Usage: intlify [options] <command>\n"));
}

#[test]
fn the_version_is_json_when_json_is_asked_for() {
    let dir = tempfile::tempdir().unwrap();
    for line in [&["--version", "--json"][..], &["sync", "--json", "-V"]] {
        assert_eq!(
            json_of(&intlify(dir.path(), line)),
            json!({ "version": intlify_cli::version::VERSION })
        );
    }
    for line in [&["--version"][..], &["--version", "--json=false"]] {
        assert_eq!(
            intlify(dir.path(), line).stdout,
            format!("{}\n", intlify_cli::version::VERSION)
        );
    }
    // The other commands print it as text, as a build without the
    // experimental commands does.
    for command in ["fmt", "lint", "check"] {
        assert_eq!(
            intlify(dir.path(), &[command, "--version", "--json"]).stdout,
            format!("{}\n", intlify_cli::version::VERSION),
            "{command}"
        );
    }
}

/// After `--`, `--version` is an argument of the command, not a request for
/// the version; before it, the version is printed, as for every command.
#[test]
fn a_version_flag_after_the_end_of_options_is_an_argument() {
    let dir = tempfile::tempdir().unwrap();
    for (line, flag) in [
        (&["sync", "--", "--version"][..], "--version"),
        (&["sync", "--", "-V"], "-V"),
    ] {
        let result = intlify(dir.path(), line);
        assert_eq!(
            (result.exit_code, result.stdout.as_str()),
            (2, ""),
            "{line:?}"
        );
        assert!(
            result
                .stderr
                .contains(&format!("Unexpected argument {flag} for intlify sync.")),
            "{}",
            result.stderr
        );
    }
    assert_eq!(
        intlify(dir.path(), &["sync", "--version"]).stdout,
        format!("{}\n", intlify_cli::version::VERSION)
    );
}

#[test]
fn global_options_go_before_or_after_the_command() {
    let dir = tempfile::tempdir().unwrap();
    let app = dir.path().join("app");
    fs::create_dir_all(app.join("src")).unwrap();
    fs::write(
        app.join("src/app.ts"),
        "import { intent } from 'intlify'\nexport const save = intent('Save')\n",
    )
    .unwrap();
    let init = intlify(
        dir.path(),
        &[
            "--cwd",
            "app",
            "init",
            "--project",
            "mail",
            "--target-locale",
            "ja",
            "--no-agents",
        ],
    );
    assert_eq!(init.exit_code, 0, "{}", init.stderr);
    assert!(app.join("intlify.config.json").is_file());
    let update = json_of(&intlify(
        dir.path(),
        &["--json", "--cwd=app", "registry", "update"],
    ));
    // `init` gave the message its ID.
    assert_eq!(update["outcome"], "unchanged");
    let sync = intlify(
        dir.path(),
        &["sync", "--cwd", "app", "--config", "intlify.config.json"],
    );
    assert_eq!(sync.exit_code, 0, "{}", sync.stderr);
    assert!(app.join(".intlify/work-set.json").is_file());
    let status = json_of(&intlify(
        dir.path(),
        &["--profile", "app", "--cwd", "app", "status", "--json"],
    ));
    assert_eq!(status["summary"]["messages"], 1);
}

#[test]
fn an_option_of_the_other_commands_names_the_one_to_use() {
    let dir = tempfile::tempdir().unwrap();
    for line in [
        &["--reporter", "json", "sync"][..],
        &["sync", "--reporter=json"],
    ] {
        let result = intlify(dir.path(), line);
        assert_eq!(result.exit_code, 2, "{line:?}");
        assert_eq!(result.stdout, "");
        assert_eq!(
            result.stderr,
            "Error: Unknown option --reporter for intlify sync. Did you mean --json?\n\nTo see what the command takes, run:\n    intlify sync --help\n"
        );
    }
}
