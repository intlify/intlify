// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The examples of the package's README, given to the command line they
//! describe. Each passes the checks the README says a project has to pass,
//! but for the ones it shows as code to change.

use std::fs;
use std::path::Path;

use serde_json::Value;

mod common;

use common::{json_stdout, write};

/// The examples that show code to change, each by a line of it, with the
/// code of each stop and each question the command line has about it.
const TO_CHANGE: &[(&str, &[&str])] = &[
    (
        "element.innerHTML = `Count is ${count}`",
        &["markup-text", "text-undecided", "text-undecided"],
    ),
    (
        "summary.textContent = `${count} items, ${price}`",
        &["sink-value-dynamic"],
    ),
];

/// What an example leaves to the text around it, by a line of the example.
const LEFT_OUT: &[(&str, &str)] = &[
    (
        "const localizer = await createLocalizer({ locale: 'ja', timeZone: 'Asia/Tokyo' })",
        "import { createLocalizer } from 'intlify/runtime'\n",
    ),
    (
        "badge.textContent = pending ? 'Busy' : 'Ready'",
        "const badge = document.querySelector('#badge')!\n\
         const note = document.querySelector('#note')!\n",
    ),
    (
        "const said = { saving: intent(syncing), saved: intent(synced) }",
        "const syncing = mf2`Syncing…`\n\
         const synced = mf2`All changes saved`\n\
         const inboxCount = mf2`{$count :number} messages`\n",
    ),
    (
        "field.title = 'Search by sender or subject'",
        "const field = document.querySelector('#field')!\n\
         const clear = document.querySelector('#clear')!\n\
         const logo = document.querySelector('#logo')!\n",
    ),
];

/// A fenced block of the README.
struct Block {
    language: String,
    /// The line of the README its first line is on.
    line: usize,
    /// Its text, without the indentation of a block in a list.
    text: String,
}

fn readme() -> String {
    common::read(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packages/intlify/README.md"))
}

/// Each fenced block of `document`, in its order.
fn blocks(document: &str) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut lines = document.lines().enumerate();
    while let Some((at, line)) = lines.next() {
        let Some(language) = line.trim_start().strip_prefix("```") else {
            continue;
        };
        let indent = &line[..line.len() - line.trim_start().len()];
        let mut text = String::new();
        for (_, line) in lines.by_ref() {
            let line = line.strip_prefix(indent).unwrap_or(line);
            if line == "```" {
                break;
            }
            text.push_str(line);
            text.push('\n');
        }
        blocks.push(Block {
            language: language.to_owned(),
            line: at + 2,
            text,
        });
    }
    blocks
}

/// The part of the README under one of its headings.
fn section<'a>(document: &'a str, heading: &str) -> &'a str {
    let start = document.find(heading).expect("the README has the heading");
    let body = &document[start + heading.len()..];
    let level = heading.trim_start_matches('\n').split(' ').next().unwrap();
    &body[..body.find(&format!("\n{level} ")).unwrap_or(body.len())]
}

/// The code of each stop and each question `result` holds.
fn said(result: &intlify_cli::CliRunResult) -> Vec<String> {
    let document: Value = if result.exit_code == 0 {
        json_stdout(result)
    } else {
        serde_json::from_str(result.stderr.trim_end()).unwrap()
    };
    ["issues", "warnings"]
        .into_iter()
        .filter_map(|key| document[key].as_array())
        .flatten()
        .flat_map(|kind| {
            let places = kind["places"].as_array().unwrap();
            places.iter().map(|place| {
                format!(
                    "{} {}:{}",
                    kind["reason"].as_str().unwrap(),
                    place["path"].as_str().unwrap_or_default(),
                    place["line"]
                )
            })
        })
        .collect()
}

fn init(dir: &Path, args: &[&str]) -> intlify_cli::CliRunResult {
    let args = [&["init", "--target-locale", "ja"], args].concat();
    common::run_in(&args, dir)
}

/// The TypeScript examples that are modules of an application, and not the
/// configuration of Vite or a test.
fn modules(document: &str) -> Vec<Block> {
    let mut modules = blocks(document);
    modules.retain(|block| {
        block.language == "ts"
            && !block.text.contains("intlify/vite")
            && !block.text.contains("intlify/dev")
    });
    modules
}

#[test]
fn no_example_shows_text_nobody_decided_about() {
    let dir = tempfile::tempdir().unwrap();
    let modules = modules(&readme());
    for (line, _) in LEFT_OUT {
        assert_eq!(
            modules.iter().filter(|m| m.text.contains(line)).count(),
            1,
            "the README has one example with `{line}`"
        );
    }
    let mut written = 0;
    for module in &modules {
        if TO_CHANGE.iter().any(|(line, _)| module.text.contains(line)) {
            continue;
        }
        let mut source = String::new();
        let imports = |line: &str| line.starts_with("import {") && line.ends_with("'intlify'");
        if !module.text.lines().any(imports) {
            source.push_str("import { intent, mf2, noIntent } from 'intlify'\n");
        }
        for (line, left_out) in LEFT_OUT {
            if module.text.contains(line) {
                source.push_str(left_out);
            }
        }
        source.push_str(&module.text);
        write(
            &dir.path().join(format!("src/readme-{}.ts", module.line)),
            &source,
        );
        written += 1;
    }
    assert!(written > 20, "{written} examples were read");
    let result = init(dir.path(), &["--json"]);
    let mut said = said(&result);
    // Two examples may show the same text, each a project of its own, and one
    // may leave out the function its statements belong in, as the README says.
    said.retain(|item| {
        !item.starts_with("message-repeated ") && !item.starts_with("top-level-statement ")
    });
    assert_eq!(
        said, [""; 0],
        "each file is named by its line of the README"
    );
    // One that reads no source names nothing.
    assert_eq!(result.exit_code, 0, "{}", result.stderr);
}

#[test]
fn an_example_of_code_to_change_is_named_as_the_readme_says() {
    let modules = modules(&readme());
    for (line, codes) in TO_CHANGE {
        let shown: Vec<_> = modules.iter().filter(|m| m.text.contains(line)).collect();
        assert_eq!(shown.len(), 1, "the README has one example with `{line}`");
        let dir = tempfile::tempdir().unwrap();
        write(&dir.path().join("src/example.ts"), &shown[0].text);
        let said = said(&init(dir.path(), &["--json"]));
        let named: Vec<_> = said
            .iter()
            .map(|item| item.split(' ').next().unwrap())
            .collect();
        assert_eq!(&named, codes);
    }
}

#[test]
fn the_steps_show_what_init_names_and_how_it_is_settled() {
    let readme = readme();
    let blocks = blocks(section(&readme, "\n## Getting started\n"));
    let [before, output, after] = [1, 2, 3].map(|at| &blocks[at]);
    assert_eq!(
        [before, output, after].map(|block| block.language.as_str()),
        ["ts", "text", "ts"]
    );
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("src/counter.ts");
    write(&source, &before.text);
    let result = init(dir.path(), &[]);
    assert_eq!(result.exit_code, 1);
    for line in output.text.lines() {
        // A line the README cuts short ends with an ellipsis.
        let shown = match line.strip_suffix('…') {
            Some(start) => result.stderr.lines().any(|said| said.starts_with(start)),
            None => result.stderr.lines().any(|said| said == line),
        };
        assert!(shown, "`{line}` is not in:\n{}", result.stderr);
    }

    write(&source, &after.text);
    let settled = common::run_in(&["registry", "update", "--json"], dir.path());
    assert_eq!(settled.exit_code, 0, "{}", settled.stderr);
    assert_eq!(said(&settled), [""; 0]);
}

#[test]
fn places_are_put_off_as_the_section_that_the_commands_name_shows() {
    let readme = readme();
    let name = "Putting off what is not settled";
    let section = section(&readme, &format!("\n### {name}\n"));
    let shown = blocks(section);
    let words = |line| str::split_whitespace(line).collect::<Vec<_>>();
    let commands = shown[0].text.lines().map(words).collect::<Vec<_>>();
    let [all, update] = commands.as_slice() else {
        panic!("the section shows {commands:?}")
    };
    let [all, update] = [&all[1..], &update[1..]];
    assert_eq!(all, ["defer", "--all"]);
    // What it says to give in place of that.
    let [path, kind] = ["--path src/legacy", "--kind text-undecided"].map(|part| {
        assert!(section.contains(&format!("`{part}`")), "{part}");
        [&all[..1], &words(part)].concat()
    });
    let rows = (1..=300).map(|at| format!("  'The row {at} of a list that a reader may see',"));
    let rows = rows.collect::<Vec<_>>().join("\n");
    for (defer, count) in [(all, 302), (&path[..], 300), (&kind[..], 301)] {
        let dir = tempfile::tempdir().unwrap();
        write(
            &dir.path().join("src/legacy/rows.ts"),
            &format!("export const rows = (): string[] => [\n{rows}\n]\n"),
        );
        write(
            &dir.path().join("src/page.ts"),
            "export function render(count: number): string {\n  \
             document.querySelector('#status')!.textContent = `${count} rows`\n  \
             return 'Shown somewhere'\n}\n",
        );
        // Each of the two says of so many where that is shown.
        for said in [
            init(dir.path(), &[]),
            common::run_in(&["registry", "update"], dir.path()),
        ] {
            assert_eq!(said.exit_code, 1, "{}", said.stderr);
            assert!(
                said.stderr.contains(&format!("\"{name}\" in ")),
                "{}",
                said.stderr
            );
            assert!(said.stderr.contains("node_modules/intlify/README.md"));
        }
        let done = common::run_in(defer, dir.path());
        assert_eq!(done.exit_code, 0, "{defer:?}: {}", done.stderr);
        let status = common::run_in(&["status", "--deferred", "--json"], dir.path());
        assert_eq!(
            json_stdout(&status)["deferred"]["count"],
            count,
            "{defer:?}"
        );
        if defer == all {
            let updated = common::run_in(&[update, &["--json"]].concat(), dir.path());
            assert_eq!(updated.exit_code, 0, "{}", updated.stderr);
            assert_eq!(said(&updated), [""; 0]);
        }
    }
}

#[test]
fn the_small_application_passes_every_check() {
    let readme = readme();
    let blocks = blocks(section(&readme, "\n## A small application\n"));
    let [html, page, main, translations] = [0, 1, 2, 3].map(|at| blocks[at].text.as_str());
    let dir = tempfile::tempdir().unwrap();
    write(&dir.path().join("index.html"), html);
    write(&dir.path().join("src/page.ts"), page);
    write(&dir.path().join("src/main.ts"), main);
    let made = init(dir.path(), &["--json"]);
    assert_eq!(made.exit_code, 0, "{}", made.stderr);
    assert_eq!(said(&made), [""; 0]);

    // The README gives the translations in the order of the items, with an
    // empty line between two of them.
    assert_eq!(common::run_in(&["sync"], dir.path()).exit_code, 0);
    let path = dir.path().join(".intlify/work-set.json");
    let mut set: Value = serde_json::from_str(&common::read(&path)).unwrap();
    let translations: Vec<_> = translations.trim_end().split("\n\n").collect();
    let items = set["items"].as_array_mut().unwrap();
    assert_eq!(items.len(), translations.len());
    for (item, translation) in items.iter_mut().zip(translations) {
        item["candidate"] = Value::from(translation);
    }
    fs::write(&path, serde_json::to_vec_pretty(&set).unwrap()).unwrap();
    let import = common::run_in(&["import"], dir.path());
    assert_eq!(import.exit_code, 0, "{}", import.stderr);

    let checked = common::run_in(&["status", "--check"], dir.path());
    assert_eq!(checked.exit_code, 0, "{}", checked.stderr);
}
