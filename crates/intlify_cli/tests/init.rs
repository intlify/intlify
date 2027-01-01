// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The experimental `init` command, run on a project that does not use
//! Intlify yet, and the configuration problems the other commands report.

use std::fs;
use std::path::Path;
#[cfg(target_os = "macos")]
use std::process::Command;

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

/// The paths of source files as frameworks, languages, and people name them.
const NAMES: [&str; 8] = [
    "src/components/UserMenu.ts",
    "src/routes/[id].ts",
    "src/routes/+page.ts",
    "src/$store.ts",
    "src/my page.ts",
    "src/(shop)/it's.ts",
    "src/保存.ts",
    "src/cafe\u{301}.ts",
];

/// A unit that shows `text`.
fn showing(text: &str) -> String {
    format!("import {{ intent }} from 'intlify'\n\nexport function render(): string {{\n  return intent('{text}')\n}}\n")
}

#[test]
fn a_file_keeps_its_name_from_init_to_its_translation() {
    let dir = plain_project();
    for (index, name) in NAMES.iter().enumerate() {
        let path = dir.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, showing(&format!("Message {index}"))).unwrap();
    }
    let init = intlify(dir.path(), &["init", "--target-locale", "ja"]);
    assert_eq!(init.exit_code, 0, "{}", init.stderr);
    let status = |args: &[&str]| -> serde_json::Value {
        let result = intlify(dir.path(), &[&["status", "--json"], args].concat());
        serde_json::from_str(&format!("{}{}", result.stdout, result.stderr)).unwrap()
    };
    let paths = |document: &serde_json::Value| -> Vec<String> {
        document["messages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|message| message["place"]["path"].as_str().unwrap().to_owned())
            .collect()
    };
    let told = paths(&status(&[]));
    for name in NAMES {
        assert!(told.contains(&name.to_owned()), "{name} in {told:?}");
    }

    // Each is translated by the place it is told at.
    let sync = intlify(dir.path(), &["sync"]);
    assert_eq!(sync.exit_code, 0, "{}", sync.stderr);
    let work_set = dir.path().join(".intlify/work-set.json");
    let filled = fs::read_to_string(&work_set)
        .unwrap()
        .replace("\"candidate\": \"\"", "\"candidate\": \"訳\"");
    fs::write(&work_set, filled).unwrap();
    let import = intlify(dir.path(), &["import"]);
    assert_eq!(import.exit_code, 0, "{}", import.stderr);
    for name in NAMES {
        let place = format!("{name}:4:17");
        let revise = intlify(dir.path(), &["sync", "--revise", &place]);
        assert_eq!(revise.exit_code, 0, "{}", revise.stderr);
    }
}

#[test]
fn a_message_that_moves_between_files_of_any_name_keeps_its_id() {
    for (from, to) in [(4, 5), (5, 6), (7, 1), (0, 3)] {
        let dir = plain_project();
        for name in [NAMES[from], NAMES[to]] {
            let path = dir.path().join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "").unwrap();
        }
        fs::write(dir.path().join(NAMES[from]), showing("Archive")).unwrap();
        let init = intlify(dir.path(), &["init", "--target-locale", "ja"]);
        assert_eq!(init.exit_code, 0, "{}", init.stderr);
        fs::write(dir.path().join(NAMES[from]), "").unwrap();
        fs::write(dir.path().join(NAMES[to]), showing("Archive")).unwrap();
        let stopped = intlify(dir.path(), &["registry", "update", "--json"]);
        assert_eq!(stopped.exit_code, 2, "{}", stopped.stderr);
        let document: serde_json::Value = serde_json::from_str(&stopped.stderr).unwrap();
        // The command it names, as it names it.
        let words: Vec<&str> = document["next"][0]["argv"]
            .as_array()
            .unwrap()
            .iter()
            .skip(1)
            .map(|word| word.as_str().unwrap())
            .collect();
        assert_eq!(words[..3], ["registry", "confirm", "--continue"]);
        assert_eq!(words[3], format!("{}:4:17", NAMES[to]));
        let confirmed = intlify(dir.path(), &words);
        assert_eq!(confirmed.exit_code, 0, "{}", confirmed.stderr);
        assert!(
            confirmed.stderr.contains("continued  1"),
            "{}",
            confirmed.stderr
        );
    }
}

#[test]
fn a_project_is_ready_to_be_translated_after_init() {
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
    assert!(init.stderr.contains(
        "\nCreated an identity registry in .intlify/registry, with an ID for 1 message\n"
    ));
    assert!(init.stderr.contains("\nNext steps:\n"));
    assert!(fs::read_to_string(dir.path().join("AGENTS.md"))
        .unwrap()
        .contains("read `node_modules/intlify/AGENTS.md`"));

    let sync = intlify(dir.path(), &["sync"]);
    assert_eq!(sync.exit_code, 0, "{}", sync.stderr);
    assert!(
        sync.stderr.starts_with("Wrote 1 item to translate"),
        "{}",
        sync.stderr
    );
    assert_eq!(sync.stdout, ".intlify/work-set.json\n");
}

/// The page as a template writes it: text in markup it shows, and strings only
/// their author can decide about.
fn templated_project() -> tempfile::TempDir {
    let dir = plain_project();
    fs::write(
        dir.path().join("src/main.ts"),
        "document.querySelector<HTMLDivElement>('#app')!.innerHTML = `\n  <h1>Get started</h1>\n`\n\nexport const TABS = ['Primary', 'Social']\n",
    )
    .unwrap();
    dir
}

/// `init` hands over what is left to do: each place it stops at and each
/// string to decide about. It exits 1, and what it wrote stays, so that the
/// update goes on from there.
#[test]
fn init_that_finds_text_it_cannot_localize_lists_it_and_keeps_what_it_wrote() {
    let dir = templated_project();
    let init = intlify(dir.path(), &["init", "--target-locale", "ja"]);
    assert_eq!(
        (init.exit_code, init.stdout.as_str()),
        (1, "intlify.config.json\n")
    );
    let kept = init
        .stderr
        .find("\nAll of this stays, so do not run intlify init again\n")
        .unwrap_or_else(|| panic!("{}", init.stderr));
    let error = init.stderr.find("\nError: ").unwrap();
    assert!(kept < error, "{}", init.stderr);
    let listed = &init.stderr[error..];
    for (what, place) in [
        ("markup-text: ", "    src/main.ts:2:7  Get started\n"),
        ("text-undecided: ", "    src/main.ts:5:22  'Primary'\n"),
        ("text-undecided: ", "    src/main.ts:5:33  'Social'\n"),
    ] {
        assert!(listed.contains(what), "{what}: {listed}");
        assert!(listed.contains(place), "{place}: {listed}");
    }
    for file in ["intlify.config.json", ".intlify/registry", "AGENTS.md"] {
        assert!(dir.path().join(file).exists(), "{file}");
    }
    // Run again, it writes nothing, and names the update to run instead.
    let again = intlify(dir.path(), &["init", "--target-locale", "ja", "--json"]);
    let error: serde_json::Value = serde_json::from_str(&again.stderr).unwrap();
    assert_eq!(error["reason"], "config_exists");
    assert_eq!(
        error["next"][0]["argv"],
        serde_json::json!(["intlify", "registry", "update"])
    );
    // Once each is decided, the text where it is, the update gives every
    // message its ID.
    fs::write(
        dir.path().join("src/main.ts"),
        "import { intent } from 'intlify'\n\ndocument.querySelector<HTMLDivElement>('#app')!.innerHTML = `\n  <h1>${intent('Get started')}</h1>\n`\n",
    )
    .unwrap();
    let update = intlify(dir.path(), &["registry", "update"]);
    assert_eq!(update.exit_code, 0, "{}", update.stderr);
    assert!(
        update.stderr.contains("  allocated  2\n"),
        "{}",
        update.stderr
    );
    // Only now is it known that the statement shows a message, which it may
    // not at the top of a file: it is the one thing left.
    assert!(
        update
            .stderr
            .contains("\nWarning: The project has 1 warning that stops a production build\n")
            && update.stderr.contains("  top-level-statement: ")
            && update
                .stderr
                .contains("    src/main.ts:3:1  (holds a message)  "),
        "{}",
        update.stderr
    );
}

/// The same as one JSON document, for a coding agent: every issue and every
/// warning, what was written, and the update to run after fixing them.
#[test]
fn init_that_stops_hands_over_every_place_in_one_document() {
    let dir = templated_project();
    let init = intlify(dir.path(), &["init", "--target-locale", "ja", "--json"]);
    assert_eq!((init.exit_code, init.stdout.as_str()), (1, ""));
    let error: serde_json::Value = serde_json::from_str(&init.stderr).unwrap();
    assert_eq!(error["reason"], "blocking_diagnostics");
    let places = |key: &str| -> Vec<String> {
        error[key]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|kind| {
                let places = kind["places"].as_array().unwrap();
                places.iter().map(|place| {
                    format!(
                        "{} {}:{}:{}",
                        kind["reason"].as_str().unwrap(),
                        place["path"].as_str().unwrap(),
                        place["line"],
                        place["column"]
                    )
                })
            })
            .collect()
    };
    assert_eq!(places("issues"), ["markup-text src/main.ts:2:7"]);
    assert_eq!(
        places("warnings"),
        [
            "text-undecided src/main.ts:5:22",
            "text-undecided src/main.ts:5:33"
        ]
    );
    assert_eq!(error["data"]["config"]["path"], "intlify.config.json");
    assert_eq!(error["data"]["agents"]["outcome"], "created");
    assert_eq!(error["next"][0]["command"], "intlify registry update");
}

/// `--no-register` leaves the sources unread and has the configuration ask
/// about no string; text where Intlify knows it is shown stops the update
/// all the same.
#[test]
fn init_without_an_update_leaves_the_sources_to_a_later_one() {
    let dir = templated_project();
    let init = intlify(dir.path(), &["init", "--no-register"]);
    assert_eq!(init.exit_code, 0, "{}", init.stderr);
    assert!(
        init.stderr
            .contains("\nCreated an empty identity registry in .intlify/registry\n")
            && !init.stderr.contains("src/main.ts"),
        "{}",
        init.stderr
    );
    let written = fs::read_to_string(dir.path().join("intlify.config.json")).unwrap();
    assert!(written.contains(r#""textCheck": "off""#), "{written}");
    let update = intlify(dir.path(), &["registry", "update", "--json"]);
    assert_eq!(update.exit_code, 1);
    let error: serde_json::Value = serde_json::from_str(&update.stderr).unwrap();
    assert_eq!(error["issues"][0]["reason"], "markup-text");
    assert!(error.get("warnings").is_none(), "{error}");
}

/// Claude Code reads `CLAUDE.md` in place of `AGENTS.md`, so where a project
/// has one, `init` has it read the other too.
#[test]
fn the_guide_reaches_a_project_with_instructions_for_claude_code() {
    let dir = plain_project();
    fs::write(dir.path().join("CLAUDE.md"), "# Mail\n\nUse pnpm.\n").unwrap();
    let init = intlify(dir.path(), &["init"]);
    assert_eq!(init.exit_code, 0, "{}", init.stderr);
    assert!(
        init.stderr.contains("\nCreated AGENTS.md with the Intlify section for coding agents\nAdded the line @AGENTS.md to CLAUDE.md\n"),
        "{}",
        init.stderr
    );
    let claude = fs::read_to_string(dir.path().join("CLAUDE.md")).unwrap();
    assert!(claude.contains("\n\n@AGENTS.md\n\n"), "{claude}");
    assert!(claude.ends_with("\n\n# Mail\n\nUse pnpm.\n"), "{claude}");

    // Neither is touched when the project says so, and none is made where
    // there is none.
    let dir = plain_project();
    fs::write(dir.path().join("CLAUDE.md"), "# Mail\n").unwrap();
    assert_eq!(intlify(dir.path(), &["init", "--no-agents"]).exit_code, 0);
    assert_eq!(
        fs::read_to_string(dir.path().join("CLAUDE.md")).unwrap(),
        "# Mail\n"
    );
    let dir = plain_project();
    assert_eq!(intlify(dir.path(), &["init"]).exit_code, 0);
    assert!(!dir.path().join("CLAUDE.md").exists());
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
    let texts: Vec<&str> = changes
        .iter()
        .map(|change| change["place"]["text"].as_str().unwrap())
        .collect();
    // The tests' text is not read, so it has no ID.
    assert_eq!(texts, ["'Sale today'"]);
    let banner_id = changes
        .iter()
        .find(|change| change["place"]["text"] == "'Sale today'")
        .map(|change| change["id"].as_str().unwrap().to_owned())
        .unwrap();
    let kept = fs::read_to_string(dir.path().join(".intlify/registry/current.json")).unwrap();
    assert!(kept.contains("\"src/banner.ts\"") && !kept.contains("src/app.test.ts"));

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

/// The one file `init` cannot replace stops it, and the other, which it wrote
/// before that, cannot be put back: no file may grow as large as it was, over
/// 128 blocks of either 512 or 1,024 bytes.
#[cfg(target_os = "macos")]
#[test]
fn init_that_cannot_put_a_file_back_names_it() {
    let dir = plain_project();
    let [agents, claude] = ["AGENTS.md", "CLAUDE.md"].map(|name| dir.path().join(name));
    let older = "An older line.\n".repeat(10_000);
    fs::write(
        &agents,
        format!("<!--INTLIFY START-->\n{older}<!--INTLIFY END-->\n"),
    )
    .unwrap();
    fs::write(&claude, "# Rules\n").unwrap();
    let flag = |flag: &str| {
        let mut command = Command::new("/usr/bin/chflags");
        assert!(command.arg(flag).arg(&claude).status().unwrap().success());
    };
    flag("uappnd");
    let init = Command::new("/bin/sh")
        .arg("-c")
        .arg("trap '' XFSZ; ulimit -f 128; exec \"$0\" init --target-locale ja --json")
        .arg(env!("CARGO_BIN_EXE_intlify"))
        .current_dir(dir.path())
        .output()
        .unwrap();
    flag("nouappnd");
    assert_eq!(init.status.code(), Some(1));
    let error: serde_json::Value = serde_json::from_slice(&init.stderr).unwrap();
    assert_eq!(
        error["data"],
        serde_json::json!({
            "path": "CLAUDE.md",
            "agents": { "path": "AGENTS.md", "outcome": "updated" },
        })
    );
    // The file that keeps its section is whole, not the older text cut short.
    let left = fs::read_to_string(&agents).unwrap();
    assert!(left.ends_with("<!--INTLIFY END-->\n"), "{left}");
    assert!(!left.contains("An older line."), "{left}");
    // What it made is gone.
    let mut names: Vec<_> = fs::read_dir(dir.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    names.sort();
    assert_eq!(names, ["AGENTS.md", "CLAUDE.md", "package.json", "src"]);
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
        init.stdout.contains("\n  After editing UI text, run intlify registry update. To translate, run intlify\n  sync, fill each candidate in .intlify/work-set.json, and run intlify import;"),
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
    assert_eq!(report["registry"]["counts"]["allocated"], 1);
    // The document names no version: the command line's own says it.
    assert!(report.get("version").is_none());
    let update = intlify(dir.path(), &["registry", "update", "--json=true"]);
    let report: serde_json::Value = serde_json::from_str(&update.stdout).unwrap();
    assert_eq!(report["outcome"], "unchanged");
    // A failure writes its document on standard error, on one line.
    let again = intlify(dir.path(), &["init", "--json"]);
    assert_eq!((again.exit_code, again.stdout.as_str()), (1, ""));
    let error: serde_json::Value = serde_json::from_str(&again.stderr).unwrap();
    assert_eq!(error["reason"], "config_exists");
}
