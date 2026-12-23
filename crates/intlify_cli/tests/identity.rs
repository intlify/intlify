// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The experimental `registry` commands, run on a copy of the example
//! project with the registry it keeps.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use intlify_authoring::{intent_revision, IntentProjection};
use intlify_workflow::build::prepare;
use intlify_workflow::config::read_config;
use serde_json::Value;

mod common;

use common::example_project;

const REGISTRY: &str = ".intlify/registry";

fn identity(dir: &Path, command: &str) -> intlify_cli::CliRunResult {
    intlify_cli::run(["registry", command], dir)
}

fn edit(dir: &Path, from: &str, to: &str) {
    edit_in(dir, "src/app.ts", from, to);
}

fn edit_in(dir: &Path, file: &str, from: &str, to: &str) {
    let path = dir.join(file);
    let text = fs::read_to_string(&path).unwrap();
    assert_eq!(text.matches(from).count(), 1, "{from}");
    fs::write(path, text.replacen(from, to, 1)).unwrap();
}

/// The line and column, from 1, at which `text` starts in `src/app.ts`.
fn place(dir: &Path, text: &str) -> (usize, usize) {
    place_in(dir, "src/app.ts", text)
}

/// The line and column, from 1, at which `text` starts in `file`.
fn place_in(dir: &Path, file: &str, text: &str) -> (usize, usize) {
    let source = fs::read_to_string(dir.join(file)).unwrap();
    let before = &source[..source.find(text).unwrap()];
    let line = before.matches('\n').count() + 1;
    let column = before.len() - before.rfind('\n').map_or(0, |index| index + 1) + 1;
    (line, column)
}

fn artifact(dir: &Path, name: &str) -> Value {
    serde_json::from_slice(&fs::read(dir.join(REGISTRY).join("artifacts").join(name)).unwrap())
        .unwrap()
}

/// Every file of the kept state, with its bytes.
fn kept(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    fn walk(base: &Path, dir: &Path, files: &mut Vec<(PathBuf, Vec<u8>)>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(base, &path, files);
            } else {
                files.push((
                    path.strip_prefix(base).unwrap().to_owned(),
                    fs::read(&path).unwrap(),
                ));
            }
        }
    }
    let mut files = Vec::new();
    walk(&dir.join(REGISTRY), &dir.join(REGISTRY), &mut files);
    files.sort();
    files
}

fn ids(registry: &Value, state: &str) -> BTreeSet<String> {
    registry["body"]["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|entry| entry["state"] == state)
        .map(|entry| entry["intentId"]["value"].as_str().unwrap().to_owned())
        .collect()
}

/// The active entry whose declaration is `text` in the current `src/app.ts`.
fn entry_for<'r>(dir: &Path, registry: &'r Value, text: &str) -> &'r Value {
    entry_in(dir, "src/app.ts", registry, text)
}

/// The active entry whose declaration is `text` in the current `file`.
fn entry_in<'r>(dir: &Path, file: &str, registry: &'r Value, text: &str) -> &'r Value {
    let source = fs::read_to_string(dir.join(file)).unwrap();
    let found: Vec<&Value> = registry["body"]["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|entry| {
            let range = &entry["declaration"]["range"];
            let start: usize = range["start"].as_str().unwrap().parse().unwrap();
            let end: usize = range["end"].as_str().unwrap().parse().unwrap();
            entry["state"] == "active" && source.get(start..end) == Some(text)
        })
        .collect();
    assert_eq!(found.len(), 1, "one active entry for {text}");
    found[0]
}

/// The revision of the inventory's declaration at an entry's occurrence.
fn revision(inventory: &Value, entry: &Value) -> String {
    let declaration = inventory["body"]["declarations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|declaration| declaration["occurrence"] == entry["declaration"])
        .expect("the entry's declaration is in the inventory");
    let projection: IntentProjection =
        serde_json::from_value(declaration["projection"].clone()).unwrap();
    intent_revision(&projection).unwrap().as_str().to_owned()
}

#[test]
fn the_example_keeps_a_current_registry() {
    let dir = example_project();
    let before = kept(dir.path());
    let result = identity(dir.path(), "update");
    assert_eq!(result.exit_code, 0, "{}", result.stderr);
    assert_eq!(result.stderr, "The identity registry is up to date\n");
    assert_eq!(kept(dir.path()), before);
    // In messages.ts the greeting's mf2 declaration, which app.ts and
    // page.ts use, in app.ts its two UI strings, in inbox.ts its
    // two messages and the count's label, in status.ts the box's label and
    // the six texts its state may show, in search.ts its four attribute
    // texts, in members.ts the role's message and the seats, in billing.ts
    // the viewers' message, the price, and the discount, in activity.ts
    // the update and the due date, in help.ts the sentence with a link and
    // the reply, and in footer.ts the copyright notice; noIntent text is
    // excluded, and an empty branch is no message.
    assert_eq!(
        ids(&artifact(dir.path(), "registry.json"), "active").len(),
        27
    );
}

/// The help sentences share one mapping, which another unit exports. A name
/// it no longer has stops the update and the build at each use, and a write
/// of one of its properties through the import stops them at the write.
#[test]
fn a_shared_mapping_that_misses_a_name_or_is_written_stops_the_build() {
    let dir = example_project();
    let elements = dir.path().join("src/elements.ts");
    let help = dir.path().join("src/help.ts");
    let (mapping, source) = (
        fs::read_to_string(&elements).unwrap(),
        fs::read_to_string(&help).unwrap(),
    );
    let config = read_config(&dir.path().join("intlify.config.json"), None).unwrap();
    let blocked = |path: &Path, text: &str| {
        fs::write(path, text).unwrap();
        let update = identity(dir.path(), "update");
        assert_eq!(update.exit_code, 1, "{}", update.stderr);
        let build = prepare(&config, &BTreeMap::new()).unwrap_err().to_string();
        (update.stderr, build)
    };

    let strong = mapping.find(",\n  /**\n   * Create the emphasis.").unwrap();
    let end = mapping[strong..].find("\n}").unwrap() + strong;
    let missing = format!("{}{}", &mapping[..strong], &mapping[end..]);
    let (update, build) = blocked(&elements, &missing);
    assert!(
        update.starts_with("Error: Couldn't read the sources. 2 diagnostics stop the command.\n"),
        "{update}"
    );
    assert!(
        build.contains("the sources have 2 blocking diagnostic(s):"),
        "{build}"
    );
    // Both places are under one kind, each with the markup it is about.
    for text in [&update, &build] {
        assert_eq!(
            text.matches("markup-element-missing: ").count(),
            1,
            "{text}"
        );
        for site in [
            "intentNodes(help, elements)",
            "intentNodes(reply, elements)",
        ] {
            assert!(text.contains(&format!("  ($strong)  {site}")), "{text}");
        }
    }
    fs::write(&elements, &mapping).unwrap();

    let render = "export function render(): void {\n";
    assert_eq!(source.matches(render).count(), 1);
    let written = source.replacen(
        render,
        &format!("elements.link = () => document.createElement('b')\n\n{render}"),
        1,
    );
    let (update, build) = blocked(&help, &written);
    assert!(
        update.starts_with("Error: Couldn't read the sources. 1 diagnostic stops the command.\n"),
        "{update}"
    );
    assert!(
        build.contains("the sources have 1 blocking diagnostic(s):"),
        "{build}"
    );
    for text in [&update, &build] {
        assert!(
            text.contains("elements-written: ")
                && text.contains("\n    src/help.ts:")
                && text.contains("  elements.link"),
            "{text}"
        );
    }
}

/// A value computed at run time in an attribute cannot be one message, so
/// it stops the update and the build where it is written, as at
/// `textContent`. Kept as written with `noIntent()`, it passes, and the
/// build gives only the warnings it had.
#[test]
fn a_value_computed_at_run_time_in_an_attribute_stops_until_it_is_kept() {
    let dir = example_project();
    edit(
        dir.path(),
        "  save.textContent = 'Save'\n",
        "  save.textContent = 'Save'\n  save.title = name\n",
    );
    let result = identity(dir.path(), "update");
    assert_eq!(result.exit_code, 1, "{}", result.stderr);
    let (line, column) = place(dir.path(), "name\n");
    // The kind once, then its place.
    assert!(
        result.stderr.starts_with(&format!(
            "Error: Couldn't read the sources. 1 diagnostic stops the command.\n  \
             attribute-value-dynamic: A value computed at run time is written to `ariaLabel`, `title`, \
             `placeholder` or `alt`, or set as one of those attributes, so it cannot be translated as \
             one message and would be shown as it is.\n  \
             fix: Write the whole text as one message with placeholders, such as \
             `field.title = intent('Search {{$folder}}', {{ folder }})`. Give it a date or a number \
             itself, with its format in the message, such as `{{$date :date}}`. A value that is a \
             message already is chosen in one `const`, such as \
             `const label = open ? intent('Close') : intent('Open')`, or, by a key, \
             returned from a function, such as `case 'sent': return intent('Sent')` and \
             `default: return noIntent('', 'No label')`. Where callers give the text, return the element and have each write it, \
             such as `iconButton().ariaLabel = intent('Close')`. Keep a value as \
             written with `noIntent(value, reason)` only when it must not be translated, such as a \
             file name or a name the user typed.\n    \
             src/app.ts:{line}:{column}  name\n"
        )),
        "{}",
        result.stderr
    );
    let config = read_config(&dir.path().join("intlify.config.json"), None).unwrap();
    let failure = prepare(&config, &BTreeMap::new()).unwrap_err().to_string();
    assert!(
        failure
            .starts_with("the sources have 1 blocking diagnostic(s):\n  attribute-value-dynamic: "),
        "{failure}"
    );

    edit(
        dir.path(),
        "  save.title = name\n",
        "  save.title = noIntent(name, 'The user name')\n",
    );
    let result = identity(dir.path(), "update");
    assert_eq!(result.exit_code, 0, "{}", result.stderr);
    let build = prepare(&config, &BTreeMap::new()).unwrap();
    // The build warns of the example's Russian seats, whose translation
    // formats a parameter the source leaves unannotated as a number.
    let reasons: Vec<&str> = build
        .warnings()
        .iter()
        .map(|warning| warning.reason.as_str())
        .collect();
    assert_eq!(reasons.len(), 1, "{reasons:?}");
    assert!(
        reasons[0].starts_with("the ru translation formats $used with a numeric function"),
        "{reasons:?}"
    );
    // The kept value is shown as it is.
    let source = fs::read_to_string(dir.path().join("src/app.ts")).unwrap();
    let lowered = build.transform("src/app.ts", &source).unwrap().unwrap();
    assert!(lowered.contains("  save.title = (name)\n"), "{lowered}");
}

#[test]
fn an_edited_string_keeps_its_id_and_changes_its_revision() {
    let dir = example_project();
    let registry = artifact(dir.path(), "registry.json");
    let entry = entry_for(dir.path(), &registry, "'Save'").clone();
    let id = entry["intentId"]["value"].as_str().unwrap().to_owned();
    let before = revision(&artifact(dir.path(), "inventory.json"), &entry);

    edit(dir.path(), "'Save'", "'Save changes'");
    let result = identity(dir.path(), "update");
    assert_eq!(result.exit_code, 0, "{}", result.stderr);
    let (line, column) = place(dir.path(), "'Save changes'");
    assert!(result.stderr.contains(&format!(
        "continued  {id}  src/app.ts:{line}:{column}  'Save changes'"
    )));
    // The other declarations were not edited.
    let others = ids(&registry, "active").len() - 1;
    assert!(
        result
            .stderr
            .contains(&format!("  kept       {others}\n  continued  1\n")),
        "{}",
        result.stdout
    );
    assert!(result.stderr.contains("allocated  0") && result.stderr.contains("retired    0"));

    let updated = artifact(dir.path(), "registry.json");
    assert_eq!(ids(&updated, "active"), ids(&registry, "active"));
    let moved = entry_for(dir.path(), &updated, "'Save changes'");
    assert_eq!(moved["intentId"]["value"], id.as_str());
    let after = revision(&artifact(dir.path(), "inventory.json"), moved);
    assert_ne!(after, before);
    // The registry now names the new snapshot, so the next update is quiet.
    assert_eq!(
        identity(dir.path(), "update").stderr,
        "The identity registry is up to date\n"
    );
}

#[test]
fn a_new_string_gets_a_new_id_and_a_removed_one_is_retired() {
    let dir = example_project();
    let before = ids(&artifact(dir.path(), "registry.json"), "active");
    let added =
        "  const footer = document.querySelector('#footer')\n  footer.textContent = 'Saved'\n";
    edit(
        dir.path(),
        "  brand.textContent",
        &format!("{added}  brand.textContent"),
    );
    let result = identity(dir.path(), "update");
    assert_eq!(result.exit_code, 0, "{}", result.stderr);
    assert!(result.stderr.contains("allocated  1"));
    let registry = artifact(dir.path(), "registry.json");
    let new = entry_for(dir.path(), &registry, "'Saved'")["intentId"]["value"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(!before.contains(&new));
    assert_eq!(ids(&registry, "active").len(), before.len() + 1);

    edit(dir.path(), added, "");
    let result = identity(dir.path(), "update");
    assert_eq!(result.exit_code, 0, "{}", result.stderr);
    assert!(result.stderr.contains(&format!("retired    {new}")));
    let registry = artifact(dir.path(), "registry.json");
    assert_eq!(ids(&registry, "active"), before);
    assert_eq!(ids(&registry, "retired"), BTreeSet::from([new]));
}

#[test]
fn the_same_text_in_another_place_is_another_intent() {
    let dir = example_project();
    let registry = artifact(dir.path(), "registry.json");
    let welcome = entry_for(dir.path(), &registry, "'Welcome'")["intentId"]["value"].clone();
    edit(
        dir.path(),
        "  brand.textContent",
        "  second.textContent = intent('Welcome')\n  brand.textContent",
    );
    let result = identity(dir.path(), "update");
    assert_eq!(result.exit_code, 0, "{}", result.stderr);
    assert!(result.stderr.contains("allocated  1"));
    let updated = artifact(dir.path(), "registry.json");
    let active = ids(&updated, "active");
    assert_eq!(active.len(), ids(&registry, "active").len() + 1);
    assert!(active.contains(welcome.as_str().unwrap()));
}

#[test]
fn an_edit_across_a_literal_end_stops_the_update_and_writes_nothing() {
    let dir = example_project();
    // A parameter goes in after the wording: the edit rewrites the closing
    // quote, so it crosses the literal's end.
    edit(dir.path(), "'Welcome'", "'Welcome {$name}', { name }");
    let before = kept(dir.path());
    let result = identity(dir.path(), "update");
    assert_eq!(result.exit_code, 2);
    assert!(result.stdout.is_empty());
    assert!(result.stderr.starts_with(
        "Error: Couldn't update the identity registry. 1 declaration needs an ID chosen.\n"
    ));
    let (line, column) = place(dir.path(), "'Welcome {$name}'");
    assert!(result
        .stderr
        .contains(&format!("src/app.ts:{line}:{column}  'Welcome {{$name}}'")));
    assert!(result
        .stderr
        .contains("meets or crosses an end of the declaration"));
    assert_eq!(kept(dir.path()), before);
}

#[test]
fn a_semicolon_or_a_change_of_quotes_keeps_every_id() {
    let dir = example_project();
    let active = ids(&artifact(dir.path(), "registry.json"), "active");
    for (from, to) in [
        ("'Save'\n", "'Save';\n"),
        ("intent('Welcome')", "intent(\"Welcome\")"),
    ] {
        edit(dir.path(), from, to);
        let result = identity(dir.path(), "update");
        assert_eq!(result.exit_code, 0, "{to}: {}", result.stderr);
        assert_eq!(
            ids(&artifact(dir.path(), "registry.json"), "active"),
            active
        );
    }
}

#[test]
fn a_semicolon_and_a_change_of_quotes_on_adjacent_lines_keep_every_id() {
    let dir = example_project();
    let active = ids(&artifact(dir.path(), "registry.json"), "active");
    edit(dir.path(), "'Save'\n", "'Save';\n");
    edit(dir.path(), "intent('Welcome')", "intent(\"Welcome\")");
    let result = identity(dir.path(), "update");
    assert_eq!(result.exit_code, 0, "{}", result.stderr);
    assert_eq!(
        ids(&artifact(dir.path(), "registry.json"), "active"),
        active
    );
}

#[test]
fn a_literal_wrapped_in_intent_stops_the_update() {
    let dir = example_project();
    let id = id_of(dir.path(), "'Save'");
    edit(dir.path(), "'Save'\n", "intent('Save')\n");
    let result = identity(dir.path(), "update");
    assert_eq!(result.exit_code, 2);
    assert!(result
        .stderr
        .contains(&format!("\n    the edit replaced {id} here: 'Save'\n")));
}

#[test]
fn a_line_moved_to_another_unit_stops_the_update() {
    let dir = example_project();
    let active = ids(&artifact(dir.path(), "registry.json"), "active");
    edit(dir.path(), "  save.textContent = 'Save'\n", "");
    fs::write(
        dir.path().join("src/more.ts"),
        "export function more(): void {\n  const save = document.querySelector('#save')!\n  save.textContent = 'Save'\n}\n",
    )
    .unwrap();
    let result = identity(dir.path(), "update");
    assert_eq!(result.exit_code, 2);
    assert!(
        result.stderr.contains("src/more.ts:3:22  'Save'"),
        "{}",
        result.stderr
    );
    assert!(result.stderr.contains("the message may have moved"));
    assert_eq!(
        ids(&artifact(dir.path(), "registry.json"), "active"),
        active
    );
}

/// The command a stopped update suggests, as arguments after `intlify`.
fn suggested(stderr: &str) -> Vec<String> {
    stderr
        .lines()
        .find_map(|line| line.strip_prefix("    intlify "))
        .expect("a suggested command")
        .split_whitespace()
        .map(str::to_owned)
        .collect()
}

#[test]
fn a_stopped_update_names_the_id_its_edit_replaced_and_how_to_keep_it() {
    let dir = example_project();
    let registry = artifact(dir.path(), "registry.json");
    let id = entry_for(dir.path(), &registry, "'Save'")["intentId"]["value"]
        .as_str()
        .unwrap()
        .to_owned();
    edit(dir.path(), "'Save'\n", "intent('Save')\n");
    let result = identity(dir.path(), "update");
    assert_eq!(result.exit_code, 2);
    let (line, column) = place(dir.path(), "'Save'");
    assert!(result
        .stderr
        .contains(&format!("\n    the edit replaced {id} here: 'Save'\n")));
    assert_eq!(
        suggested(&result.stderr),
        [
            "registry".to_owned(),
            "confirm".to_owned(),
            "--continue".to_owned(),
            format!("src/app.ts:{line}:{column}"),
            "--from".to_owned(),
            id,
        ]
    );
}

#[test]
fn a_stopped_update_suggests_the_profile_it_was_given() {
    let dir = example_project();
    edit(dir.path(), "'Save'\n", "intent('Save')\n");
    let result = intlify_cli::run(["registry", "update", "--profile", "web-app"], dir.path());
    assert_eq!(result.exit_code, 2);
    assert_eq!(
        suggested(&result.stderr)[..4],
        ["registry", "confirm", "--profile", "web-app"]
    );
}

#[test]
fn running_the_suggested_confirmation_keeps_the_id_and_updates() {
    let dir = example_project();
    let registry = artifact(dir.path(), "registry.json");
    let id = entry_for(dir.path(), &registry, "'Save'")["intentId"]["value"]
        .as_str()
        .unwrap()
        .to_owned();
    edit(dir.path(), "'Save'\n", "intent('Save')\n");
    let stopped = identity(dir.path(), "update");
    let result = intlify_cli::run(suggested(&stopped.stderr), dir.path());
    assert_eq!(result.exit_code, 0, "{}", result.stderr);
    let (line, column) = place(dir.path(), "'Save'");
    assert!(
        result.stderr.contains(&format!(
            "continued  {id}  src/app.ts:{line}:{column}  'Save'"
        )),
        "{}",
        result.stdout
    );
    let updated = artifact(dir.path(), "registry.json");
    assert_eq!(ids(&updated, "active"), ids(&registry, "active"));
    assert_eq!(
        identity(dir.path(), "update").stderr,
        "The identity registry is up to date\n"
    );
}

/// The ID of the active entry declared by `text`, before any edit.
fn id_of(dir: &Path, text: &str) -> String {
    id_in(dir, "src/app.ts", text)
}

fn id_in(dir: &Path, file: &str, text: &str) -> String {
    let registry = artifact(dir, "registry.json");
    entry_in(dir, file, &registry, text)["intentId"]["value"]
        .as_str()
        .unwrap()
        .to_owned()
}

/// The command a stopped update suggests after `header`, as arguments after
/// `intlify`.
fn suggested_after(stderr: &str, header: &str) -> Vec<String> {
    let mut lines = stderr.lines().skip_while(|line| *line != header);
    lines.next().expect("the header");
    lines
        .next()
        .and_then(|line| line.strip_prefix("    intlify "))
        .expect("a suggested command")
        .split_whitespace()
        .map(str::to_owned)
        .collect()
}

#[test]
fn a_moved_line_stops_and_the_suggested_command_keeps_its_id() {
    let dir = example_project();
    let id = id_of(dir.path(), "'Save'");
    let active = ids(&artifact(dir.path(), "registry.json"), "active");
    let (line, column) = place(dir.path(), "'Save'");
    let moved = "  save.textContent = 'Save'\n";
    edit(dir.path(), moved, "");
    edit(
        dir.path(),
        "  brand.textContent = noIntent('Intlify', 'Product name')\n",
        &format!("  brand.textContent = noIntent('Intlify', 'Product name')\n{moved}"),
    );
    let stopped = identity(dir.path(), "update");
    assert_eq!(stopped.exit_code, 2);
    assert!(
        stopped.stderr.contains(&format!(
            "\n    the update removed {id} from src/app.ts:{line}:{column}: 'Save'\n"
        )),
        "{}",
        stopped.stderr
    );
    let result = intlify_cli::run(suggested(&stopped.stderr), dir.path());
    assert_eq!(result.exit_code, 0, "{}", result.stderr);
    let (line, column) = place(dir.path(), "'Save'");
    assert!(result.stderr.contains(&format!(
        "continued  {id}  src/app.ts:{line}:{column}  'Save'"
    )));
    assert_eq!(
        ids(&artifact(dir.path(), "registry.json"), "active"),
        active
    );
}

#[test]
fn the_suggested_allocation_gives_a_new_id_and_retires_the_replaced_one() {
    let dir = example_project();
    let id = id_of(dir.path(), "'Save'");
    let before = ids(&artifact(dir.path(), "registry.json"), "active");
    edit(dir.path(), "'Save'\n", "intent('Save')\n");
    let stopped = identity(dir.path(), "update");
    assert_eq!(stopped.exit_code, 2);
    let (line, column) = place(dir.path(), "'Save'");
    let command = suggested_after(
        &stopped.stderr,
        "To give each declaration a new ID, which starts without translations, run:",
    );
    assert_eq!(
        command,
        [
            "registry".to_owned(),
            "confirm".to_owned(),
            "--allocate".to_owned(),
            format!("src/app.ts:{line}:{column}"),
        ]
    );
    let result = intlify_cli::run(command, dir.path());
    assert_eq!(result.exit_code, 0, "{}", result.stderr);
    assert!(result.stderr.contains("allocated  1"), "{}", result.stderr);
    assert!(result.stderr.contains(&format!("retired    {id}")));
    let after = ids(&artifact(dir.path(), "registry.json"), "active");
    assert!(!after.contains(&id));
    assert_eq!(after.len(), before.len());
}

#[test]
fn a_restore_gives_a_retired_id_back() {
    let dir = example_project();
    let id = id_of(dir.path(), "'Save'");
    let active = ids(&artifact(dir.path(), "registry.json"), "active");
    let line = "  save.textContent = 'Save'\n";
    edit(dir.path(), line, "");
    let removed = identity(dir.path(), "update");
    assert_eq!(removed.exit_code, 0, "{}", removed.stderr);
    assert!(removed.stderr.contains(&format!("retired    {id}")));
    edit(
        dir.path(),
        "  heading.textContent",
        &format!("{line}  heading.textContent"),
    );
    let (at, column) = place(dir.path(), "'Save'");
    let place = format!("src/app.ts:{at}:{column}");
    let result = intlify_cli::run(
        ["registry", "confirm", "--restore", &place, "--from", &id],
        dir.path(),
    );
    assert_eq!(result.exit_code, 0, "{}", result.stderr);
    assert!(result.stderr.contains("restored   1"), "{}", result.stderr);
    assert!(result
        .stderr
        .contains(&format!("restored   {id}  {place}  'Save'")));
    assert_eq!(
        ids(&artifact(dir.path(), "registry.json"), "active"),
        active
    );
}

/// Two edits far apart that each stop: the IDs and places of Save and of
/// the greeting. Save is wrapped in `intent()`, and the greeting's last
/// character is rewritten together with a semicolon after it, across its end.
fn two_stopped_edits(dir: &Path) -> [(String, String); 2] {
    const MESSAGES: &str = "src/messages.ts";
    let save = id_of(dir, "'Save'");
    let greeting = id_in(dir, MESSAGES, "mf2`Hello {$name}!`");
    edit(dir, "'Save'\n", "intent('Save')\n");
    edit_in(
        dir,
        MESSAGES,
        "mf2`Hello {$name}!`\n",
        "mf2`Hello {$name}.`;\n",
    );
    let at = |file: &str, text: &str| {
        let (line, column) = place_in(dir, file, text);
        format!("{file}:{line}:{column}")
    };
    [
        (save, at("src/app.ts", "'Save'")),
        (greeting, at(MESSAGES, "mf2`Hello")),
    ]
}

#[test]
fn a_partial_confirmation_suggests_its_choices_with_the_rest() {
    let dir = example_project();
    let [(save, save_place), (greeting, greeting_place)] = two_stopped_edits(dir.path());
    let before = kept(dir.path());
    let result = intlify_cli::run(
        [
            "registry",
            "confirm",
            "--continue",
            &save_place,
            "--from",
            &save,
            "--reason",
            "Wrapped",
        ],
        dir.path(),
    );
    assert_eq!(result.exit_code, 2);
    assert_eq!(kept(dir.path()), before);
    assert_eq!(
        suggested(&result.stderr),
        [
            "registry",
            "confirm",
            "--continue",
            &save_place,
            "--from",
            &save,
            // The reason is named again as one word.
            "--reason=Wrapped",
            "--continue",
            &greeting_place,
            "--from",
            &greeting,
        ]
    );
}

#[test]
fn the_command_a_partial_confirmation_suggests_keeps_every_id() {
    let dir = example_project();
    let active = ids(&artifact(dir.path(), "registry.json"), "active");
    let [(save, save_place), (greeting, greeting_place)] = two_stopped_edits(dir.path());
    let stopped = intlify_cli::run(
        [
            "registry",
            "confirm",
            "--continue",
            &save_place,
            "--from",
            &save,
        ],
        dir.path(),
    );
    let result = intlify_cli::run(suggested(&stopped.stderr), dir.path());
    assert_eq!(result.exit_code, 0, "{}", result.stderr);
    for (id, place) in [(&save, &save_place), (&greeting, &greeting_place)] {
        assert!(
            result
                .stderr
                .contains(&format!("continued  {id}  {place}  ")),
            "{}",
            result.stdout
        );
    }
    assert_eq!(
        ids(&artifact(dir.path(), "registry.json"), "active"),
        active
    );
}

#[test]
fn a_confirmation_keeps_the_id_an_edit_would_replace() {
    let dir = example_project();
    let registry = artifact(dir.path(), "registry.json");
    let id = entry_for(dir.path(), &registry, "'Welcome'")["intentId"]["value"]
        .as_str()
        .unwrap()
        .to_owned();
    edit(dir.path(), "'Welcome'", "'Welcome {$name}', { name }");
    let (line, column) = place(dir.path(), "'Welcome {$name}'");
    let place = format!("src/app.ts:{line}:{column}");
    let result = intlify_cli::run(
        [
            "registry",
            "confirm",
            "--continue",
            &place,
            "--from",
            &id,
            "--reason",
            "The greeting now names the user",
        ],
        dir.path(),
    );
    assert_eq!(result.exit_code, 0, "{}", result.stderr);
    assert!(result
        .stderr
        .contains(&format!("continued  {id}  {place}  'Welcome {{$name}}'")));
    let update = artifact(dir.path(), "update.json").to_string();
    assert!(update.contains("The greeting now names the user"));
}

#[test]
fn initialization_happens_once_and_only_where_nothing_is_kept() {
    let dir = example_project();
    let result = identity(dir.path(), "init");
    assert_eq!(result.exit_code, 1);
    assert!(result.stderr.starts_with(
        "Error: Can't create the identity registry in .intlify/registry. It is already there.\n"
    ));

    let active = ids(&artifact(dir.path(), "registry.json"), "active").len();
    fs::remove_dir_all(dir.path().join(".intlify")).unwrap();
    let result = identity(dir.path(), "update");
    assert_eq!(result.exit_code, 2);
    assert!(result.stderr.contains("\n    intlify registry init\n"));

    let result = identity(dir.path(), "init");
    assert_eq!(result.exit_code, 0, "{}", result.stderr);
    let result = identity(dir.path(), "update");
    assert_eq!(result.exit_code, 0, "{}", result.stderr);
    // Every declaration the example has is allocated again.
    assert!(result.stderr.contains(&format!("allocated  {active}\n")));
}

#[test]
fn a_damaged_registry_is_refused_not_initialized_again() {
    let dir = example_project();
    fs::remove_file(dir.path().join(REGISTRY).join("artifacts/update.json")).unwrap();
    let result = identity(dir.path(), "update");
    assert_eq!(result.exit_code, 1);
    assert!(
        result
            .stderr
            .starts_with("Error: Couldn't read the identity registry: ")
            && result.stderr.contains("is not a complete state"),
        "{}",
        result.stderr
    );
    assert_eq!(identity(dir.path(), "init").exit_code, 1);

    let dir = example_project();
    let path = dir.path().join(REGISTRY).join("artifacts/registry.json");
    let text = fs::read_to_string(&path).unwrap();
    fs::write(&path, text.replacen("\"active\"", "\"retired\"", 1)).unwrap();
    let result = identity(dir.path(), "update");
    assert_eq!(result.exit_code, 1);
    assert!(
        result.stderr.contains(
            "Error: Failed to admit the identity registry: its bytes are not one sealed artifact of its kind."
        ),
        "{}",
        result.stderr
    );
}

#[test]
fn a_string_added_again_reports_its_new_id_not_a_retired_one() {
    let dir = example_project();
    let added =
        "  const footer = document.querySelector('#footer')\n  footer.textContent = 'Saved'\n";
    // Every removal retires an ID whose last declaration is the very
    // occurrence the string comes back at, so a report that picked any entry
    // there would name a retired ID in all but one order of the IDs.
    for round in 0..6 {
        edit(
            dir.path(),
            "  brand.textContent",
            &format!("{added}  brand.textContent"),
        );
        let result = identity(dir.path(), "update");
        assert_eq!(result.exit_code, 0, "{}", result.stderr);
        let registry = artifact(dir.path(), "registry.json");
        assert_eq!(ids(&registry, "retired").len(), round);
        let id = entry_for(dir.path(), &registry, "'Saved'")["intentId"]["value"]
            .as_str()
            .unwrap()
            .to_owned();
        let (line, column) = place(dir.path(), "'Saved'");
        assert!(
            result.stderr.contains(&format!(
                "allocated  {id}  src/app.ts:{line}:{column}  'Saved'"
            )),
            "round {round}: {}",
            result.stdout
        );
        edit(dir.path(), added, "");
        let result = identity(dir.path(), "update");
        assert_eq!(result.exit_code, 0, "{}", result.stderr);
        assert!(result.stderr.contains(&format!("retired    {id}")));
    }
}

#[test]
fn a_version_request_prints_the_version_unless_help_is_asked_for() {
    let dir = example_project();
    let version = intlify_cli::run(["--version"], dir.path());
    assert_eq!(version.exit_code, 0);
    for args in [
        vec!["registry", "--version"],
        vec!["registry", "update", "-V"],
    ] {
        let result = intlify_cli::run(args.clone(), dir.path());
        assert_eq!(result.exit_code, 0, "{args:?}: {}", result.stderr);
        assert_eq!(result.stdout, version.stdout, "{args:?}");
    }
    let result = intlify_cli::run(["registry", "update", "--version", "--help"], dir.path());
    assert_eq!(result.exit_code, 0);
    assert!(result.stdout.starts_with("Usage: intlify registry"));
}

#[test]
fn the_configuration_is_read_from_the_named_file_only() {
    let dir = example_project();
    let nested = dir.path().join("nested");
    fs::create_dir_all(&nested).unwrap();
    // No search upward from the working directory.
    let result = identity(&nested, "update");
    assert_eq!(result.exit_code, 2);
    assert!(result.stderr.contains("intlify.config.json"));
    let result = intlify_cli::run(
        ["registry", "update", "--config", "../intlify.config.json"],
        &nested,
    );
    assert_eq!(result.exit_code, 0, "{}", result.stderr);
}
