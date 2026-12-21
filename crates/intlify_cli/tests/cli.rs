// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

use std::fs;
use std::path::Path;

use serde_json::Value;

mod common;

use common::{json_stdout, run, run_in, temp_project_root};

const CLI_VERSION: &str = intlify_cli::version::VERSION;

#[test]
fn manifest_declares_cli_crate_contract() {
    let manifest = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml"));
    let expected_version = format!("version = \"{CLI_VERSION}\"");

    assert!(manifest.contains("name = \"intlify_cli\""));
    assert!(manifest.contains(&expected_version));
    assert!(manifest.contains("publish = false"));
    assert!(manifest.contains("[[bin]]"));
    assert!(manifest.contains("name = \"intlify\""));
    for cli_framework in ["argh", "bpaf", "clap", "lexopt", "pico-args"] {
        assert!(!manifest.contains(cli_framework));
    }
}

#[test]
fn no_args_prints_top_level_help() {
    let result = run(&[]);

    assert_eq!(result.exit_code, 0);
    assert!(result.stdout.starts_with("Usage: intlify [options]"));
    assert!(result.stdout.contains("Commands:"));
    assert!(result.stdout.contains("messages"));
    assert!(result.stderr.is_empty());
}

#[test]
fn top_level_help_says_which_commands_are_not_available_yet() {
    let help = run(&["--help"]).stdout;

    // The help that lists the experimental commands ends no summary with a
    // period.
    let not_yet = if cfg!(feature = "experimental") {
        "(not available yet)"
    } else {
        "(not available yet)."
    };
    for command in ["lint", "check"] {
        let line = help
            .lines()
            .find(|line| line.trim_start().starts_with(command))
            .expect("the command is listed");
        assert!(line.ends_with(not_yet), "{line}");
    }
    let init = help
        .lines()
        .find(|line| line.trim_start().starts_with("init"))
        .expect("init is listed");
    if cfg!(feature = "experimental") {
        assert!(init.ends_with("Create the configuration file and an empty identity registry"));
        // What to run after init is the help of init.
        assert!(!help.contains("registry update"), "{help}");
        assert!(run(&["init", "--help"])
            .stdout
            .contains("Then, after editing UI text, run intlify registry update."));
    } else {
        assert!(init.ends_with("(not available yet)."), "{init}");
        assert!(!help.contains("Translate (experimental):"));
    }
}

#[test]
fn messages_namespace_and_emit_help_are_human_readable() {
    let namespace = run(&["messages"]);
    let emit = run(&["messages", "emit", "--help", "unexpected"]);

    assert_eq!(namespace.exit_code, 0);
    assert!(namespace
        .stdout
        .starts_with("Usage: intlify messages <command>"));
    assert!(namespace.stdout.contains("emit"));
    assert_eq!(emit.exit_code, 0);
    assert!(emit.stdout.starts_with("Usage: intlify messages emit"));
    assert!(emit.stdout.contains("--target <name>"));
    assert!(emit.stdout.contains("--check"));
}

#[test]
fn unknown_messages_leaf_uses_joined_identity() {
    let result = run(&["messages", "inspect", "--reporter=json"]);
    let json = json_stdout(&result);

    assert_eq!(result.exit_code, 2);
    assert_eq!(json["command"], "intlify");
    assert_eq!(json["errors"][0]["details"]["command"], "messages.inspect");
}

#[test]
fn messages_emit_rejects_every_operand_before_config_loading() {
    for operand in ["file.json", "directory", "*.json", "-"] {
        let result = run(&[
            "messages",
            "emit",
            operand,
            "--config",
            "missing.json",
            "--reporter=json",
        ]);
        let json = json_stdout(&result);

        assert_eq!(result.exit_code, 2);
        assert_eq!(json["command"], "messages.emit");
        assert_eq!(json["errors"][0]["code"], "invalid_cli_argument");
        assert_eq!(json["errors"][0]["details"]["argument"], operand);
    }

    let post_marker = run(&["messages", "emit", "--", "file.json", "--reporter=json"]);
    let json = json_stdout(&post_marker);
    assert_eq!(json["errors"][0]["code"], "invalid_cli_argument");
    assert_eq!(json["errors"][0]["details"]["argument"], "file.json");
}

#[test]
fn messages_emit_rejects_an_invalid_target_name_before_config_loading() {
    let result = run(&[
        "messages",
        "emit",
        "--target",
        "Web",
        "--config",
        "missing.json",
        "--reporter=json",
    ]);
    let json = json_stdout(&result);

    assert_eq!(result.exit_code, 2);
    assert_eq!(json["command"], "messages.emit");
    assert_eq!(json["errors"][0]["code"], "invalid_cli_argument");
    assert_eq!(
        json["errors"][0]["details"]["reason"],
        "invalid_target_name"
    );
    assert_eq!(json["errors"][0]["details"]["option"], "--target");
    assert_eq!(json["errors"][0]["details"]["value"], "Web");
}

#[test]
fn help_prints_top_level_help() {
    for flag in ["--help", "-h"] {
        let result = run(&[flag]);

        assert_eq!(result.exit_code, 0);
        assert!(result.stdout.starts_with("Usage: intlify [options]"));
        assert!(result.stderr.is_empty());
    }
}

#[test]
fn version_prints_version_only() {
    for flag in ["--version", "-V"] {
        let result = run(&[flag]);

        assert_eq!(result.exit_code, 0);
        assert_eq!(result.stdout, format!("{CLI_VERSION}\n"));
        assert!(result.stderr.is_empty());
    }
}

#[test]
fn help_wins_over_version_and_invalid_args() {
    let result = run(&["--help", "--version", "--unknown"]);

    assert_eq!(result.exit_code, 0);
    assert!(result.stdout.starts_with("Usage: intlify [options]"));
    assert!(result.stderr.is_empty());
}

#[test]
fn version_wins_over_invalid_args() {
    let result = run(&["--version", "--unknown"]);

    assert_eq!(result.exit_code, 0);
    assert_eq!(result.stdout, format!("{CLI_VERSION}\n"));
    assert!(result.stderr.is_empty());
}

#[test]
fn help_and_version_stay_human_readable_with_json_reporter() {
    let help = run(&["--reporter=json", "--help"]);
    let version = run(&["--reporter", "json", "--version"]);

    assert_eq!(help.exit_code, 0);
    assert!(help.stdout.starts_with("Usage: intlify [options]"));
    assert!(!help.stdout.contains("schemaVersion"));
    assert!(help.stderr.is_empty());
    assert_eq!(version.exit_code, 0);
    assert_eq!(version.stdout, format!("{CLI_VERSION}\n"));
    assert!(version.stderr.is_empty());
}

#[test]
fn reporter_json_without_command_prints_human_help() {
    let result = run(&["--reporter", "json"]);

    assert_eq!(result.exit_code, 0);
    assert!(result.stdout.starts_with("Usage: intlify [options]"));
    assert!(result.stderr.is_empty());
}

#[test]
fn reserved_command_text_reporter_writes_stderr() {
    let result = run(&["lint"]);

    assert_eq!(result.exit_code, 2);
    assert!(result.stdout.is_empty());
    assert!(result.stderr.contains("reserved"));
}

#[test]
fn explicit_text_reporter_writes_operational_errors_to_stderr() {
    let result = run(&["lint", "--reporter=text"]);

    assert_eq!(result.exit_code, 2);
    assert!(result.stdout.is_empty());
    assert!(result.stderr.contains("reserved"));
}

#[test]
fn reserved_command_help_prints_placeholder_help() {
    // A build with the experimental commands has its own `init`.
    let commands: &[&str] = if cfg!(feature = "experimental") {
        &["lint", "check"]
    } else {
        &["lint", "check", "init"]
    };
    for &command in commands {
        let result = run(&[command, "--help"]);

        assert_eq!(result.exit_code, 0);
        assert!(result
            .stdout
            .starts_with(&format!("Usage: intlify {command}")));
        assert!(result.stdout.contains("reserved but not available"));
        assert!(result.stderr.is_empty());
    }
}

#[test]
fn fmt_help_after_a_global_option_prints_formatter_help() {
    // As `intlify --check messages --help` prints the messages help.
    let result = run(&["--check", "fmt", "--help"]);

    assert_eq!(result.exit_code, 0);
    assert_eq!(result.stdout, run(&["fmt", "--help"]).stdout);
    assert!(result.stderr.is_empty());
}

#[test]
fn fmt_help_prints_formatter_help() {
    let result = run(&["fmt", "--help", "--config", "missing.json"]);

    assert_eq!(result.exit_code, 0);
    assert!(result.stdout.starts_with("Usage: intlify fmt"));
    assert!(result.stdout.contains("--mode <standard|preserve>"));
    assert!(result.stdout.contains("--config <path>"));
    assert!(!result.stdout.contains("reserved but not available"));
    assert!(result.stderr.is_empty());
}

#[test]
#[cfg(not(feature = "experimental"))]
fn init_help_mentions_future_config_scaffolding() {
    let result = run(&["init", "--help"]);

    assert_eq!(result.exit_code, 0);
    assert!(result.stdout.contains("future config scaffolding"));
    assert!(result.stderr.is_empty());
}

#[test]
fn reserved_command_json_envelope_uses_stdout() {
    let result = run(&["lint", "--reporter", "json"]);
    let json = json_stdout(&result);
    let project_root = intlify_cli::config::discover_project_root(Path::new("."));
    let project_root = intlify_cli::config::slash_normalize_path(&project_root);

    assert_eq!(result.exit_code, 2);
    assert!(result.stderr.is_empty());
    assert_eq!(json["schemaVersion"], "0");
    assert_eq!(json["command"], "lint");
    assert_eq!(json["version"], CLI_VERSION);
    assert_eq!(json["projectRoot"], project_root);
    assert_eq!(json["summary"]["status"], "error");
    assert_eq!(json["results"], Value::Array(Vec::new()));
    assert_eq!(json["errors"][0]["kind"], "unsupported");
    assert_eq!(json["errors"][0]["code"], "command_not_ready");
    assert_eq!(json["errors"][0]["details"]["phase"], "3A");
    assert_eq!(json["errors"][0]["details"]["requiredPhase"], "3C");
}

#[test]
fn reserved_command_operands_do_not_change_placeholder_behavior() {
    let result = run(&["lint", "file.mf2", "--reporter=json"]);
    let json = json_stdout(&result);

    assert_eq!(result.exit_code, 2);
    assert_eq!(json["command"], "lint");
    assert_eq!(json["errors"][0]["code"], "command_not_ready");
}

#[test]
fn reserved_command_accepts_global_options_before_and_after_command() {
    let result = run(&["--config", "intlify.config.json", "lint", "--reporter=json"]);
    let json = json_stdout(&result);

    assert_eq!(result.exit_code, 2);
    assert_eq!(json["command"], "lint");
    assert_eq!(json["errors"][0]["code"], "command_not_ready");
}

#[test]
fn reporter_json_is_equivalent_before_or_after_reserved_command() {
    let before = json_stdout(&run(&["--reporter", "json", "lint"]));
    let after = json_stdout(&run(&["lint", "--reporter=json"]));

    assert_eq!(before["command"], "lint");
    assert_eq!(after["command"], "lint");
    assert_eq!(before["errors"][0]["code"], "command_not_ready");
    assert_eq!(after["errors"][0]["code"], "command_not_ready");
}

#[test]
fn reserved_command_does_not_load_missing_explicit_config() {
    let result = run(&["lint", "--config", "missing.json", "--reporter=json"]);
    let json = json_stdout(&result);

    assert_eq!(result.exit_code, 2);
    assert_eq!(json["command"], "lint");
    assert_eq!(json["errors"][0]["code"], "command_not_ready");
    assert!(json["errors"][0].get("path").is_none());
}

#[test]
fn reserved_command_does_not_check_discovered_config_conflicts() {
    let root = temp_project_root("config-conflict");
    fs::write(root.join("intlify.config.json"), "{}").expect("json config should be written");
    fs::write(root.join("intlify.config.jsonc"), "{}").expect("jsonc config should be written");

    let result = run_in(&["lint", "--reporter=json"], &root);
    let json = json_stdout(&result);

    assert_eq!(result.exit_code, 2);
    assert_eq!(json["command"], "lint");
    assert_eq!(json["errors"][0]["code"], "command_not_ready");
}

#[test]
fn input_errors_use_json_when_reporter_json_is_present() {
    let result = run(&["--unknown", "--reporter", "json"]);
    let json = json_stdout(&result);

    assert_eq!(result.exit_code, 2);
    assert!(result.stderr.is_empty());
    assert_eq!(json["command"], "intlify");
    assert_eq!(json["errors"][0]["kind"], "input");
    assert_eq!(json["errors"][0]["code"], "unknown_cli_option");
    assert_eq!(json["errors"][0]["details"]["option"], "--unknown");
}

#[test]
fn input_errors_use_stderr_with_text_reporter() {
    let result = run(&["--unknown"]);

    assert_eq!(result.exit_code, 2);
    assert!(result.stdout.is_empty());
    assert!(result.stderr.contains("Unknown CLI option"));
}

#[test]
fn unsupported_short_option_is_an_input_error() {
    let result = run(&["-x", "--reporter=json"]);
    let json = json_stdout(&result);

    assert_eq!(result.exit_code, 2);
    assert_eq!(json["errors"][0]["code"], "unknown_cli_option");
    assert_eq!(json["errors"][0]["details"]["option"], "-x");
}

#[test]
fn cwd_root_and_short_aliases_are_not_supported() {
    for option in ["--cwd", "--root", "-c", "-r"] {
        let result = run(&[option, "--reporter=json"]);
        let json = json_stdout(&result);

        assert_eq!(result.exit_code, 2);
        assert_eq!(json["errors"][0]["kind"], "input");
        assert_eq!(json["errors"][0]["code"], "unknown_cli_option");
        assert_eq!(json["errors"][0]["details"]["option"], option);
    }
}

#[test]
fn end_of_options_marker_is_not_special_cased() {
    let result = run(&["--", "--reporter=json"]);
    let json = json_stdout(&result);

    assert_eq!(result.exit_code, 2);
    assert_eq!(json["errors"][0]["kind"], "input");
    assert_eq!(json["errors"][0]["code"], "unknown_cli_option");
    assert_eq!(json["errors"][0]["details"]["option"], "--");
}

#[test]
fn duplicate_reporter_is_an_input_error() {
    let result = run(&["--reporter", "json", "--reporter=json"]);
    let json = json_stdout(&result);

    assert_eq!(result.exit_code, 2);
    assert_eq!(json["errors"][0]["kind"], "input");
    assert_eq!(json["errors"][0]["code"], "duplicate_cli_option");
    assert_eq!(json["errors"][0]["details"]["option"], "--reporter");
}

#[test]
fn duplicate_config_is_an_input_error() {
    let result = run(&["--config", "a.json", "--config=b.json", "--reporter=json"]);
    let json = json_stdout(&result);

    assert_eq!(result.exit_code, 2);
    assert_eq!(json["errors"][0]["code"], "duplicate_cli_option");
    assert_eq!(json["errors"][0]["details"]["option"], "--config");
}

#[test]
fn missing_config_value_is_an_input_error() {
    let result = run(&["--config", "--reporter=json"]);
    let json = json_stdout(&result);

    assert_eq!(result.exit_code, 2);
    assert_eq!(json["errors"][0]["code"], "missing_cli_option_value");
    assert_eq!(json["errors"][0]["details"]["option"], "--config");
}

#[test]
fn unsupported_reporter_is_reporter_error() {
    let result = run(&["--reporter", "xml"]);

    assert_eq!(result.exit_code, 2);
    assert!(result.stdout.is_empty());
    assert!(result.stderr.contains("Reporter is not supported"));
}

#[test]
fn unsupported_reporter_details_are_fixed_in_json() {
    let result = run(&["--reporter", "xml", "--reporter=json"]);
    let json = json_stdout(&result);

    assert_eq!(result.exit_code, 2);
    assert_eq!(json["errors"][0]["kind"], "reporter");
    assert_eq!(json["errors"][0]["code"], "reporter_not_supported");
    assert_eq!(json["errors"][0]["details"]["reporter"], "xml");
    assert_eq!(
        json["errors"][0]["details"]["supportedReporters"][0],
        "text"
    );
    assert_eq!(
        json["errors"][0]["details"]["supportedReporters"][1],
        "json"
    );
}

#[test]
fn missing_reporter_value_is_input_error() {
    let result = run(&["--reporter", "--reporter=json"]);
    let json = json_stdout(&result);

    assert_eq!(result.exit_code, 2);
    assert_eq!(json["errors"][0]["code"], "missing_cli_option_value");
    assert_eq!(json["errors"][0]["details"]["option"], "--reporter");
}

#[test]
fn unknown_command_is_reported_in_details() {
    let result = run(&["foo", "--reporter=json"]);
    let json = json_stdout(&result);

    assert_eq!(result.exit_code, 2);
    assert_eq!(json["command"], "intlify");
    assert_eq!(json["errors"][0]["kind"], "unsupported");
    assert_eq!(json["errors"][0]["code"], "unknown_command");
    assert_eq!(json["errors"][0]["details"]["command"], "foo");
}

// A release builds the default features, which leave the experimental
// registry commands out.
#[cfg(not(feature = "experimental"))]
#[test]
fn registry_is_an_unknown_command_without_the_experimental_feature() {
    let result = run(&["registry", "init", "--reporter=json"]);
    let json = json_stdout(&result);

    assert_eq!(result.exit_code, 2);
    assert_eq!(json["errors"][0]["code"], "unknown_command");
    assert_eq!(json["errors"][0]["details"]["command"], "registry");
}

#[test]
fn unknown_positional_uses_first_token_as_command() {
    let result = run(&["file.mf2", "extra", "--reporter=json"]);
    let json = json_stdout(&result);

    assert_eq!(result.exit_code, 2);
    assert_eq!(json["command"], "intlify");
    assert_eq!(json["errors"][0]["code"], "unknown_command");
    assert_eq!(json["errors"][0]["details"]["command"], "file.mf2");
}

#[test]
fn reserved_command_details_match_required_phases() {
    let mut cases = vec![("lint", "3C", false), ("check", "3B+3C", true)];
    // A build with the experimental commands has its own `init`.
    if !cfg!(feature = "experimental") {
        cases.push(("init", "3B+3C", true));
    }

    for (command, required_phase, requires_engines) in cases {
        let result = run(&[command, "--reporter=json"]);
        let json = json_stdout(&result);
        let details = &json["errors"][0]["details"];

        assert_eq!(result.exit_code, 2);
        assert_eq!(json["command"], command);
        assert_eq!(json["errors"][0]["code"], "command_not_ready");
        assert_eq!(details["phase"], "3A");
        assert_eq!(details["requiredPhase"], required_phase);
        if requires_engines {
            assert_eq!(details["requires"][0], "fmt");
            assert_eq!(details["requires"][1], "lint");
        } else {
            assert!(details.get("requires").is_none());
        }
    }
}

#[test]
fn json_envelope_field_order_is_deterministic() {
    let root = temp_project_root("fmt-field-order");
    let result = run_in(&["fmt", "--reporter=json"], &root);
    let output = result.stdout.as_str();

    let keys = [
        "\"schemaVersion\"",
        "\"command\"",
        "\"version\"",
        "\"projectRoot\"",
        "\"summary\"",
        "\"results\"",
        "\"errors\"",
    ];
    let positions = keys
        .iter()
        .map(|key| output.find(key).expect("key should exist"))
        .collect::<Vec<_>>();

    assert!(positions.windows(2).all(|window| window[0] < window[1]));
    assert!(output.ends_with('\n'));
    assert!(!output.contains('\n') || output.matches('\n').count() == 1);
}
