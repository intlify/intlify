// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! What Git makes of the sources of a project whose registry is kept beside
//! them, where a branch that moved a source and one that changed it come
//! together. The registry holds a copy of each source, which Git must not take
//! for the place the source went to. And what it makes of the record of what each
//! branch put off, which it merges itself.

use std::env;
use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use serde_json::Value;

mod common;

use common::{read, write};

const REGISTRY: &str = ".intlify/registry/artifacts/registry.json";
const DEFERRED: &str = ".intlify/deferred/places.jsonl";

/// Run Git in `dir`, with none of the settings of whoever runs the tests, nor
/// what a hook that runs them says of its own repository.
fn run_git(dir: &Path, args: &[&str]) -> Output {
    let mut git = Command::new("git");
    for (name, _) in env::vars_os() {
        if name.to_string_lossy().starts_with("GIT_") {
            git.env_remove(name);
        }
    }
    git.env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", dir.join("no-config"))
        .env("XDG_CONFIG_HOME", dir.join("no-config"))
        .args(["-c", "user.name=test"])
        .args(["-c", "user.email=test@example.invalid"])
        .args(["-c", "merge.directoryRenames=true"])
        .args(args)
        .current_dir(dir)
        .output()
        .expect("the tests need git")
}

/// Run Git in `dir`, which is to succeed.
fn git(dir: &Path, args: &[&str]) {
    let output = run_git(dir, args);
    let said = [output.stdout, output.stderr].concat();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&said)
    );
}

fn commit(dir: &Path, message: &str) {
    git(dir, &["add", "--all"]);
    git(dir, &["commit", "--quiet", "--message", message]);
}

/// A source with six functions, each with a message that names `name`.
fn source(name: &str) -> String {
    let functions = ["one", "two", "three", "four", "five", "six"].map(|number| {
        format!(
            "export function {number}(element: HTMLElement): void {{\n  element.id = '{number}'\n  element.append(intent('The {number} of {name}'))\n}}\n"
        )
    });
    format!(
        "import {{ intent }} from 'intlify'\n\n{}",
        functions.join("\n")
    )
}

/// Change a line of the code of `file`, and no message.
fn change(dir: &Path, file: &str) {
    let path = dir.join(file);
    let changed = read(&path).replace("element.id = 'three'", "element.id = 'changed'");
    fs::write(path, changed).unwrap();
}

/// Whether `file` has the line [`change`] makes.
fn is_changed(dir: &Path, file: &str) -> bool {
    read(&dir.join(file)).contains("element.id = 'changed'")
}

fn move_to(dir: &Path, from: &str, to: &str) {
    let to = dir.join(to);
    fs::create_dir_all(to.parent().unwrap()).unwrap();
    fs::rename(dir.join(from), to).unwrap();
}

/// Update the registry, and choose what it proposes where it asks.
fn update(dir: &Path) {
    let updated = intlify_cli::run(["registry", "update", "--json"], dir);
    if updated.exit_code == 0 {
        return;
    }
    let told: Value = serde_json::from_str(&updated.stderr).unwrap();
    let argv: Vec<&str> = told["next"][0]["argv"]
        .as_array()
        .unwrap()
        .iter()
        .map(|word| word.as_str().unwrap())
        .collect();
    let chosen = intlify_cli::run(argv[1..].iter().copied(), dir);
    assert_eq!(chosen.exit_code, 0, "{argv:?}: {}", chosen.stderr);
}

/// The ID of each message there is, in the order of the registry.
fn ids(dir: &Path) -> Vec<String> {
    let registry: Value = serde_json::from_str(&read(&dir.join(REGISTRY))).unwrap();
    registry["body"]["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|entry| entry["state"] == "active")
        .map(|entry| entry["intentId"]["value"].as_str().unwrap().to_owned())
        .collect()
}

/// A repository of a project with the sources `files`, each with what it holds,
/// and with a registry of them. Its branch is `main`.
fn repository<'a>(files: impl IntoIterator<Item = (&'a str, String)>) -> tempfile::TempDir {
    let project = tempfile::tempdir().unwrap();
    let dir = project.path();
    for (file, holds) in files {
        write(&dir.join(file), &holds);
    }
    let made = intlify_cli::run(["init", "--target-locale", "ja", "--no-agents"], dir);
    assert_eq!(made.exit_code, 0, "{}", made.stderr);
    git(dir, &["init", "--quiet", "--initial-branch", "main"]);
    commit(dir, "base");
    project
}

/// A repository of a project with the sources `files`. On its branch `changed`,
/// each of them is changed, `added` is there too when one is named, and the
/// registry is as it was. On `moved`, which is checked out, `move_them` moved
/// the sources, and the registry was updated.
fn branches(
    files: &[&str],
    added: Option<&str>,
    move_them: impl FnOnce(&Path),
) -> tempfile::TempDir {
    let project = repository(files.iter().map(|file| (*file, source(file))));
    let dir = project.path();
    git(dir, &["checkout", "--quiet", "-b", "changed"]);
    for file in files {
        change(dir, file);
    }
    if let Some(added) = added {
        write(&dir.join(added), "export const added = true\n");
    }
    commit(dir, "change the sources");
    git(dir, &["checkout", "--quiet", "-b", "moved", "main"]);
    move_them(dir);
    update(dir);
    commit(dir, "move the sources");
    project
}

/// Check that the registry in `dir` is read still, and that the messages have
/// the IDs they had `before`.
fn assert_kept(dir: &Path, before: &[String]) {
    let updated = intlify_cli::run(["registry", "update"], dir);
    assert_eq!(updated.exit_code, 0, "{}", updated.stderr);
    assert_eq!(ids(dir), before);
}

#[test]
fn what_a_branch_changed_is_merged_into_the_source_another_moved() {
    for to in ["src/views/page.ts", "src/views/home.ts", "src/home.ts"] {
        let project = branches(&["src/page.ts"], None, |dir| {
            move_to(dir, "src/page.ts", to);
        });
        let dir = project.path();
        let before = ids(dir);
        git(dir, &["merge", "--quiet", "--no-edit", "changed"]);
        assert!(is_changed(dir, to), "{to}");
        assert_kept(dir, &before);
    }
}

#[test]
fn what_a_branch_changed_is_rebased_onto_the_source_another_moved() {
    let project = branches(&["src/page.ts"], None, |dir| {
        move_to(dir, "src/page.ts", "src/views/page.ts");
    });
    let dir = project.path();
    let before = ids(dir);
    git(dir, &["checkout", "--quiet", "changed"]);
    git(dir, &["rebase", "--quiet", "moved"]);
    assert!(is_changed(dir, "src/views/page.ts"));
    assert_kept(dir, &before);
}

#[test]
fn what_a_branch_did_in_a_directory_is_merged_into_the_one_another_named_it() {
    let files = ["src/components/button.ts", "src/components/menu.ts"];
    let project = branches(&files, Some("src/components/added.ts"), |dir| {
        move_to(dir, "src/components", "src/ui");
    });
    let dir = project.path();
    let before = ids(dir);
    git(dir, &["merge", "--quiet", "--no-edit", "changed"]);
    assert!(is_changed(dir, "src/ui/button.ts"));
    assert!(is_changed(dir, "src/ui/menu.ts"));
    assert!(dir.join("src/ui/added.ts").is_file());
    assert_kept(dir, &before);
}

/// A source that is mostly one long line, as one that holds an icon is.
fn icon(name: &str) -> String {
    let path: Vec<String> = (0..200)
        .map(|at| format!("M{at} {}", at * 7 % 24))
        .collect();
    format!(
        "import {{ intent }} from 'intlify'\n\nexport const {name} = '{}'\nexport const label = (): string => intent('Icon')\n",
        path.join("")
    )
}

/// Merge a branch that adds a line to a source that is mostly one long line into
/// one that moves it, and names what is in it `to` and not `from`. Git compares
/// a long line by blocks from its start, which such an edit shifts, as a mark
/// before the line does.
fn assert_a_long_line_is_no_copy(from: &str, to: &str) {
    let project = repository([("src/icon.ts", icon(from))]);
    let dir = project.path();
    let changed = format!("{}export const size = 24\n", icon(from));
    git(dir, &["checkout", "--quiet", "-b", "changed"]);
    write(&dir.join("src/icon.ts"), &changed);
    update(dir);
    commit(dir, "change the source");
    git(dir, &["checkout", "--quiet", "-b", "moved", "main"]);
    move_to(dir, "src/icon.ts", "src/ui/icon.ts");
    write(&dir.join("src/ui/icon.ts"), &icon(to));
    update(dir);
    commit(dir, "move the source");
    // Git cannot tell where it went, and leaves what each branch has of it.
    assert!(!run_git(dir, &["merge", "--no-edit", "changed"])
        .status
        .success());
    assert!(dir.join("src/icon.ts").is_file(), "it went to a copy");
    assert_eq!(read(&dir.join("src/icon.ts")), changed);
    assert_eq!(read(&dir.join("src/ui/icon.ts")), icon(to));
}

#[test]
fn the_copy_of_a_long_line_that_got_shorter_is_not_taken_for_its_source() {
    assert_a_long_line_is_no_copy("icons", "icon");
}

#[test]
fn a_long_line_that_got_longer_is_not_taken_for_a_moved_copy() {
    assert_a_long_line_is_no_copy("icon", "icons");
}

#[test]
fn what_a_branch_wrote_in_an_empty_source_is_applied_where_another_moved_it() {
    let project = repository([("src/page.ts", source("page"))]);
    let dir = project.path();
    // It has no message, so an update is not asked for, and makes the copy only
    // once it has another reason to write.
    write(&dir.join("src/state.ts"), "");
    commit(dir, "add an empty source");
    git(dir, &["checkout", "--quiet", "-b", "moved"]);
    move_to(dir, "src/state.ts", "src/views/state.ts");
    move_to(dir, "src/page.ts", "src/views/page.ts");
    update(dir);
    commit(dir, "move the sources");
    git(dir, &["checkout", "--quiet", "-b", "written", "main"]);
    write(&dir.join("src/state.ts"), "export const state = {}\n");
    commit(dir, "write the source");
    git(dir, &["diff", "--output=moved.patch", "main", "moved"]);
    git(dir, &["apply", "--index", "moved.patch"]);
    assert_eq!(
        read(&dir.join("src/views/state.ts")),
        "export const state = {}\n"
    );
}

/// Settle a merge that stopped at the registry with the commands that the README
/// gives, once the conflicts of the sources are settled.
fn settle_the_merge(dir: &Path) {
    let readme = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packages/intlify/README.md");
    let readme = read(&readme);
    let commands = readme
        .split("```sh\n")
        .find(|block| block.starts_with("git restore "))
        .and_then(|block| block.split("```").next())
        .expect("the README gives the commands");
    for command in commands.lines() {
        // A quoted word of them has no space in it.
        let words = command.split(' ').map(|word| word.trim_matches('"'));
        let words: Vec<&str> = words.collect();
        if words[0] == "git" {
            git(dir, &words[1..]);
        } else {
            assert_eq!(words[0], "intlify", "{command}");
            let done = intlify_cli::run(words[1..].iter().copied(), dir);
            assert_eq!(done.exit_code, 0, "{command}: {}", done.stderr);
        }
    }
}

/// The way back from a conflict in the registry, with the commands the README
/// gives.
#[test]
fn the_registry_is_restored_where_one_side_has_no_copy_of_a_source() {
    let project = repository([
        ("src/page.ts", source("page")),
        ("src/help.ts", source("help")),
    ]);
    let dir = project.path();
    git(dir, &["checkout", "--quiet", "-b", "changed"]);
    let changed = source("help").replace("The one of", "The first of");
    write(&dir.join("src/help.ts"), &changed);
    update(dir);
    commit(dir, "change a message");
    git(dir, &["checkout", "--quiet", "-b", "removed", "main"]);
    fs::remove_file(dir.join("src/help.ts")).unwrap();
    update(dir);
    commit(dir, "remove the source");
    let before = ids(dir);
    assert!(!run_git(dir, &["merge", "--no-edit", "changed"])
        .status
        .success());
    // The conflict of the source is settled as this side has it.
    git(dir, &["rm", "--quiet", "src/help.ts"]);
    settle_the_merge(dir);
    assert_kept(dir, &before);
}

/// A source with `count` functions that each return a string of `name` nothing
/// says a reader sees.
fn unsettled(name: &str, count: usize) -> String {
    let functions = (0..count).map(|at| {
        format!("export function a{at}(): string {{\n  return 'Row {at} of {name}'\n}}\n")
    });
    functions.collect::<Vec<_>>().join("\n")
}

/// Settle the string in the function `at` of the `file` with some.
fn settle(dir: &Path, file: &str, at: usize) {
    let path = dir.join(file);
    let source = read(&path);
    let own = source
        .lines()
        .find(|line| line.starts_with(&format!("  return 'Row {at} ")));
    let own = own.expect("it is there");
    let text = own.strip_prefix("  return ").unwrap();
    let import = "import { intent } from 'intlify'\n";
    let rest = source.strip_prefix(import).unwrap_or(&source);
    let settled = rest.replace(own, &format!("  return intent({text})"));
    fs::write(path, format!("{import}{settled}")).unwrap();
}

/// Run `intlify` with `args`, which is to do what it is asked.
fn done(dir: &Path, args: &[&str]) {
    let ran = intlify_cli::run(args.iter().copied(), dir);
    assert_eq!(ran.exit_code, 0, "{args:?}: {}", ran.stderr);
}

/// Check that `count` places are deferred in `dir`, that nothing else is left to
/// settle, and that the record has no more than those.
fn assert_deferred(dir: &Path, count: usize) {
    let status = intlify_cli::run(["status", "--json"], dir);
    assert_eq!(status.exit_code, 0, "{}", status.stderr);
    let status: Value = serde_json::from_str(&status.stdout).unwrap();
    assert_eq!(status["warnings"].as_array().map(Vec::len), Some(0));
    assert_eq!(status["deferred"]["count"], count);
    assert_eq!(status["deferred"]["gone"].as_array().map(Vec::len), Some(0));
}

/// Merge the branch `other` into the one that is checked out. It stops at the
/// registry, and not at the record of what is put off.
fn merge_up_to_the_registry(dir: &Path, other: &str) {
    assert!(!run_git(dir, &["merge", "--no-edit", other])
        .status
        .success());
    let left = run_git(dir, &["diff", "--name-only", "--diff-filter=U"]).stdout;
    let left = String::from_utf8(left).unwrap();
    assert!(
        left.lines()
            .all(|file| file.starts_with(".intlify/registry/")),
        "{left}"
    );
    assert!(!read(&dir.join(DEFERRED)).contains("<<<<<<<"));
}

#[test]
fn what_each_branch_puts_off_stays_so_where_they_are_merged() {
    let project = repository([
        ("src/help.ts", source("help")),
        ("src/page.ts", source("page")),
        ("src/names.ts", unsettled("names", 5)),
        ("src/lists.ts", unsettled("lists", 7)),
    ]);
    let dir = project.path();
    for (branch, changed, file) in [
        ("names", "src/help.ts", "src/names.ts"),
        ("lists", "src/page.ts", "src/lists.ts"),
    ] {
        git(dir, &["checkout", "--quiet", "-b", branch, "main"]);
        let source = read(&dir.join(changed)).replace("'The one of", "'The first of");
        write(&dir.join(changed), &source);
        done(dir, &["defer", "--path", file]);
        done(dir, &["registry", "update"]);
        commit(dir, "change a message, and put places off");
    }
    merge_up_to_the_registry(dir, "names");
    settle_the_merge(dir);
    commit(dir, "merge");
    assert_deferred(dir, 12);
}

#[test]
fn what_either_branch_settles_is_deferred_no_more_where_they_are_merged() {
    let project = repository([
        ("src/names.ts", unsettled("names", 6)),
        ("src/lists.ts", unsettled("lists", 6)),
    ]);
    let dir = project.path();
    done(dir, &["defer", "--all"]);
    done(dir, &["registry", "update"]);
    commit(dir, "put places off");
    for (branch, settled) in [
        ("first", [("src/names.ts", 0), ("src/lists.ts", 5)]),
        ("last", [("src/names.ts", 5), ("src/lists.ts", 0)]),
    ] {
        git(dir, &["checkout", "--quiet", "-b", branch, "main"]);
        for (file, at) in settled {
            settle(dir, file, at);
        }
        done(dir, &["registry", "update"]);
        commit(dir, "settle two places");
        assert_deferred(dir, 10);
    }
    merge_up_to_the_registry(dir, "first");
    settle_the_merge(dir);
    // Both are staged with the rest, so nothing is left to add.
    git(dir, &["commit", "--quiet", "--no-edit"]);
    let left = run_git(dir, &["status", "--porcelain"]).stdout;
    assert_eq!(String::from_utf8(left).unwrap(), "");
    assert_deferred(dir, 8);
}

#[test]
fn a_merge_that_is_given_up_leaves_what_was_deferred_as_it_was() {
    let project = repository([
        ("src/names.ts", unsettled("names", 6)),
        ("src/lists.ts", unsettled("lists", 6)),
    ]);
    let dir = project.path();
    for (branch, file) in [("names", "src/names.ts"), ("lists", "src/lists.ts")] {
        git(dir, &["checkout", "--quiet", "-b", branch, "main"]);
        settle(dir, file, 0);
        done(dir, &["defer", "--path", file]);
        done(dir, &["registry", "update"]);
        commit(dir, "settle one place, and put the others off");
    }
    let before = read(&dir.join(DEFERRED));
    merge_up_to_the_registry(dir, "names");
    settle_the_merge(dir);
    assert_ne!(read(&dir.join(DEFERRED)), before);
    git(dir, &["merge", "--abort"]);
    assert_eq!(read(&dir.join(DEFERRED)), before);
}
