// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! How the command line routes help, the version and the global options to
//! the experimental commands: `intlify help <command>...` as the command's
//! `--help`, `--json` for help and the version, and the global options before
//! or after the command.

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
fn help_and_a_path_show_what_the_path_and_help_do() {
    let dir = tempfile::tempdir().unwrap();
    for path in [
        &[][..],
        &["init"],
        &["identity"],
        &["identity", "confirm"],
        &["sync"],
        &["fmt"],
        &["messages", "emit"],
    ] {
        let mut asked = vec!["help"];
        asked.extend(path);
        let mut flagged = path.to_vec();
        flagged.push("--help");
        let (asked, flagged) = (intlify(dir.path(), &asked), intlify(dir.path(), &flagged));
        assert_eq!(asked.exit_code, 0, "{path:?}: {}", asked.stderr);
        assert_eq!(asked.stdout, flagged.stdout, "{path:?}");
        assert!(asked.stdout.starts_with("Usage: intlify"), "{path:?}");
    }
    // The options around `help` stay, and a value is not a command's word.
    for (asked, flagged) in [
        (
            &["--config", "sync", "help", "status"][..],
            &["status", "--help"][..],
        ),
        (&["--reporter", "json", "help", "sync"], &["sync", "--help"]),
        (&["help", "sync", "--", "now"], &["sync", "--help"]),
        (
            &["--target", "web", "help", "messages", "emit"],
            &["messages", "emit", "--help"],
        ),
    ] {
        let result = intlify(dir.path(), asked);
        assert_eq!(result.exit_code, 0, "{asked:?}: {}", result.stderr);
        assert_eq!(
            result.stdout,
            intlify(dir.path(), flagged).stdout,
            "{asked:?}"
        );
    }
    assert_eq!(
        intlify(dir.path(), &["help", "sync", "--json"]).stdout,
        intlify(dir.path(), &["sync", "--help", "--json"]).stdout
    );
    // After `--`, or after another word, `help` is an argument.
    // An option that lacks its value does not take the next option as it.
    for line in [
        &["sync", "--", "help"][..],
        &["--", "help"],
        &["-", "help"],
        &["--cwd", "--config", "help", "status"],
    ] {
        let result = intlify(dir.path(), line);
        assert_eq!(result.exit_code, 2, "{line:?}: {}", result.stdout);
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
            "intlify messages",
            "intlify fmt",
            "intlify lint",
            "intlify check",
            "intlify init",
            "intlify identity",
            "intlify sync",
            "intlify import",
            "intlify status"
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
        &["--json", "--cwd=app", "identity", "update"],
    ));
    assert_eq!(update["summary"]["allocated"], 1);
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
            "error: Unknown option --reporter for intlify sync. Did you mean --json?\n\nFor help, run:\n    intlify sync --help\n"
        );
    }
}
