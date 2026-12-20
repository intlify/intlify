// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The experimental `sync` and `import` commands, run on a copy of the
//! example project with its kept registry and Store.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use intlify_workflow::build::prepare;
use intlify_workflow::config::read_config;
use serde_json::Value;

mod common;

use common::example_project;

const WORK_SET: &str = ".intlify/work-set.json";

fn intlify(dir: &Path, args: &[&str]) -> intlify_cli::CliRunResult {
    intlify_cli::run(args.iter().copied(), dir)
}

#[test]
fn the_help_lists_the_experimental_commands() {
    let dir = tempfile::tempdir().unwrap();
    let help = intlify(dir.path(), &["--help"]);
    assert_eq!(help.exit_code, 0);
    let commands = &help.stdout[help.stdout.find("Translate (experimental):").unwrap()..];
    for name in ["identity", "sync", "import"] {
        assert!(
            commands.contains(&format!("\n  {name} ")),
            "{name} in {commands}"
        );
    }
}

fn work_set(dir: &Path) -> Value {
    serde_json::from_slice(&fs::read(dir.join(WORK_SET)).unwrap()).unwrap()
}

fn locale_module(dir: &Path, locale: &str) -> String {
    let config = read_config(&dir.join("intlify.config.json"), None).unwrap();
    prepare(&config, &BTreeMap::new())
        .unwrap()
        .locale_module(locale)
        .unwrap()
        .to_owned()
}

/// A new string, once the identity is updated and synchronized, is in the
/// work set with its registry ID and an empty candidate for each requested
/// locale but the source's; filled and imported, it links in each of them.
#[test]
fn a_new_string_is_listed_untranslated_and_links_once_imported() {
    let dir = example_project();
    assert_eq!(
        intlify(dir.path(), &["sync"]).stderr,
        "Every requested locale is translated; there is no work set to fill\n"
    );
    let path = dir.path().join("src/app.ts");
    let text = fs::read_to_string(&path).unwrap();
    let added =
        "  const footer = document.querySelector('#footer')!\n  footer.textContent = 'Saved'\n";
    fs::write(
        &path,
        text.replacen(
            "  brand.textContent",
            &format!("{added}  brand.textContent"),
            1,
        ),
    )
    .unwrap();

    // The build refuses the new string until the identity is updated.
    let config = read_config(&dir.path().join("intlify.config.json"), None).unwrap();
    assert!(prepare(&config, &BTreeMap::new()).is_err());
    let update = intlify(dir.path(), &["identity", "update"]);
    assert_eq!(update.exit_code, 0, "{}", update.stderr);
    let allocated = update
        .stderr
        .lines()
        .map(str::trim_start)
        .find(|line| line.starts_with("allocated  ") && line.ends_with("'Saved'"))
        .expect("the new string is allocated")
        .split_whitespace()
        .nth(1)
        .unwrap()
        .to_owned();

    // Now it links in en, and ja and ru are missing exactly it.
    assert!(prepare(&config, &BTreeMap::new()).is_err());
    let sync = intlify(dir.path(), &["sync"]);
    assert_eq!(sync.exit_code, 0, "{}", sync.stderr);
    assert!(sync.stderr.starts_with("Wrote 2 items to translate"));
    assert_eq!(sync.stdout, ".intlify/work-set.json\n");
    let mut set = work_set(dir.path());
    let items = set["items"].as_array().unwrap();
    let (line, column) = fs::read_to_string(&path)
        .unwrap()
        .lines()
        .enumerate()
        .find_map(|(index, line)| line.find("'Saved'").map(|at| (index + 1, at + 1)))
        .unwrap();
    assert_eq!(items.len(), 2);
    for (item, locale) in items.iter().zip(["ja", "ru"]) {
        assert_eq!(item["intentId"], allocated.as_str());
        assert_eq!(item["locale"], locale);
        assert_eq!(item["source"], "Saved");
        assert_eq!(item["place"], format!("src/app.ts:{line}:{column}"));
        assert_eq!(item["text"], "'Saved'");
        assert_eq!(item["candidate"], "");
    }

    set["items"][0]["candidate"] = Value::from("保存しました");
    set["items"][1]["candidate"] = Value::from("Сохранено");
    fs::write(
        dir.path().join(WORK_SET),
        serde_json::to_vec_pretty(&set).unwrap(),
    )
    .unwrap();
    let import = intlify(dir.path(), &["import"]);
    assert_eq!(import.exit_code, 0, "{}", import.stderr);
    assert_eq!(
        (import.stdout.as_str(), import.stderr.as_str()),
        (
            ".intlify/store\n",
            "Imported 2 translations into .intlify/store\n"
        )
    );
    assert!(!dir.path().join(WORK_SET).exists());
    let ja = locale_module(dir.path(), "ja");
    assert!(ja.contains("\"保存しました\""));
    assert!(ja.contains("\"保存\""));
    let ru = locale_module(dir.path(), "ru");
    assert!(ru.contains("\"Сохранено\""));
    assert!(ru.contains("\"Сохранить\""));
}

#[test]
fn a_partly_filled_or_wrong_work_set_imports_nothing() {
    let dir = example_project();
    let path = dir.path().join("src/app.ts");
    let text = fs::read_to_string(&path).unwrap();
    let added = concat!(
        "  const footer = document.querySelector('#footer')!\n",
        "  footer.textContent = 'Saved'\n",
        "  footer.title = intent('Saved {$name}', { name })\n",
    );
    fs::write(
        &path,
        text.replacen(
            "  brand.textContent",
            &format!("{added}  brand.textContent"),
            1,
        ),
    )
    .unwrap();
    assert_eq!(intlify(dir.path(), &["identity", "update"]).exit_code, 0);
    assert_eq!(intlify(dir.path(), &["sync"]).exit_code, 0);
    let store = fs::read(dir.path().join(".intlify/store/ja.json")).unwrap();

    let mut set = work_set(dir.path());
    set["items"][0]["candidate"] = Value::from("保存しました");
    fs::write(
        dir.path().join(WORK_SET),
        serde_json::to_vec_pretty(&set).unwrap(),
    )
    .unwrap();
    let import = intlify(dir.path(), &["import"]);
    assert_eq!(import.exit_code, 1);
    assert!(
        import.stderr.contains("the candidate is empty"),
        "{}",
        import.stderr
    );
    // The item is named by where its message is declared.
    let empty = import
        .stderr
        .lines()
        .find(|line| line.ends_with(": the candidate is empty"))
        .unwrap();
    assert!(
        empty.starts_with("  src/app.ts:")
            && ["  in ja: ", "  in ru: "]
                .iter()
                .any(|locale| empty.contains(locale)),
        "{empty}"
    );

    for item in set["items"].as_array_mut().unwrap() {
        item["candidate"] = Value::from("{$user} を保存しました");
    }
    fs::write(
        dir.path().join(WORK_SET),
        serde_json::to_vec_pretty(&set).unwrap(),
    )
    .unwrap();
    let import = intlify(dir.path(), &["import"]);
    assert_eq!(import.exit_code, 1);
    assert!(
        import.stderr.contains("are not the source's"),
        "{}",
        import.stderr
    );
    assert_eq!(
        fs::read(dir.path().join(".intlify/store/ja.json")).unwrap(),
        store
    );
    assert!(dir.path().join(WORK_SET).exists());
}

#[test]
fn sync_refuses_a_source_the_registry_does_not_cover() {
    let dir = example_project();
    let path = dir.path().join("src/app.ts");
    let text = fs::read_to_string(&path).unwrap();
    fs::write(
        &path,
        text.replacen(
            "  brand.textContent",
            "  save.title = intent('Save the draft')\n  brand.textContent",
            1,
        ),
    )
    .unwrap();
    let sync = intlify(dir.path(), &["sync"]);
    assert_eq!(sync.exit_code, 2);
    assert!(
        sync.stderr.contains("\n    intlify identity update\n"),
        "{}",
        sync.stderr
    );
    assert!(!dir.path().join(WORK_SET).exists());
}

/// Fill every item of the work set in `dir` with the candidate `fill` gives
/// for its source and locale.
/// A sync with nothing left to translate removes the work set that was
/// there, and says so; run again, it changes nothing.
#[test]
fn a_sync_with_nothing_to_translate_removes_the_work_set_that_was_there() {
    let dir = example_project();
    let path = dir.path().join("src/app.ts");
    let text = fs::read_to_string(&path).unwrap();
    let added =
        "  const footer = document.querySelector('#footer')!\n  footer.textContent = 'Saved'\n";
    fs::write(
        &path,
        text.replacen(
            "  brand.textContent",
            &format!("{added}  brand.textContent"),
            1,
        ),
    )
    .unwrap();
    assert_eq!(intlify(dir.path(), &["identity", "update"]).exit_code, 0);
    assert_eq!(intlify(dir.path(), &["sync"]).exit_code, 0);
    assert!(dir.path().join(WORK_SET).exists());
    // The new string goes again, so nothing is left to translate.
    fs::write(&path, &text).unwrap();
    let update = intlify(dir.path(), &["identity", "update"]);
    assert_eq!(update.exit_code, 0, "{}", update.stderr);
    let outcome = |dir: &Path| {
        let sync = intlify(dir, &["sync", "--json"]);
        assert_eq!(sync.exit_code, 0, "{}", sync.stderr);
        serde_json::from_str::<Value>(&sync.stdout).unwrap()["outcome"].clone()
    };
    assert_eq!(outcome(dir.path()), "removed");
    assert!(!dir.path().join(WORK_SET).exists());
    assert_eq!(outcome(dir.path()), "unchanged");
}

fn fill_work_set(dir: &Path, fill: impl Fn(&str, &str) -> String) {
    let mut set = work_set(dir);
    for item in set["items"].as_array_mut().unwrap() {
        let candidate = fill(
            item["source"].as_str().unwrap(),
            item["locale"].as_str().unwrap(),
        );
        item["candidate"] = Value::from(candidate);
    }
    fs::write(dir.join(WORK_SET), serde_json::to_vec_pretty(&set).unwrap()).unwrap();
}

/// A count message is listed with its parameter's kind. A translation that
/// formats the count as something else, or a text parameter as a number, is
/// refused; translations that drop or add plural variants are imported and
/// link in every locale.
#[test]
fn a_count_message_is_translated_with_the_forms_each_locale_needs() {
    let dir = example_project();
    let path = dir.path().join("src/inbox.ts");
    let text = fs::read_to_string(&path).unwrap();
    let count = "  inbox.textContent = countLabel(count)\n";
    assert!(text.contains(count));
    fs::write(
        &path,
        text.replacen(
            count,
            &format!(
                "{count}{}{}",
                "  inbox.title = intent('{$count :number} unread', { count })\n",
                "  usage.title = intent('Used by {$name}', { name: 'Ada' })\n",
            ),
            1,
        ),
    )
    .unwrap();
    assert_eq!(intlify(dir.path(), &["identity", "update"]).exit_code, 0);
    let sync = intlify(dir.path(), &["sync"]);
    assert_eq!(sync.exit_code, 0, "{}", sync.stderr);
    let set = work_set(dir.path());
    let items = set["items"].as_array().unwrap();
    assert_eq!(items.len(), 4);
    let unread = items
        .iter()
        .find(|item| item["source"] == "{$count :number} unread")
        .unwrap();
    assert_eq!(
        unread["parameters"],
        serde_json::json!([{ "name": "count", "kind": "number" }])
    );
    let used = items
        .iter()
        .find(|item| item["source"] == "Used by {$name}")
        .unwrap();
    // The source leaves `name` unannotated, so it takes text or a number.
    assert_eq!(
        used["parameters"],
        serde_json::json!([{ "name": "name", "kind": "text-or-number" }])
    );

    let stores = |dir: &Path| {
        ["ja", "ru"]
            .map(|locale| fs::read(dir.join(format!(".intlify/store/{locale}.json"))).unwrap())
    };
    let before = stores(dir.path());
    fill_work_set(dir.path(), |source, _| {
        if source.starts_with("{$count") {
            "{$count :string} 件の未読".to_owned()
        } else {
            "{$name :number} が使用中".to_owned()
        }
    });
    // `:string` cannot format a number; a numeric function on a parameter
    // the source leaves unannotated is taken.
    let import = intlify(dir.path(), &["import"]);
    assert_eq!(import.exit_code, 1);
    let reason = "the candidate cannot be built: the source message formats $count as a number, so :string cannot format it";
    assert!(
        import.stderr.contains(reason),
        "{reason} in {}",
        import.stderr
    );
    assert!(!import.stderr.contains("$name"), "{}", import.stderr);
    assert_eq!(stores(dir.path()), before);

    fill_work_set(dir.path(), |source, locale| {
        match (source.starts_with("{$count"), locale) {
            (true, "ja") => {
                ".input {$count :number}\n.match $count\n0 {{未読なし}}\n* {{未読 {$count} 件}}"
            }
            (true, _) => {
                ".input {$count :number}\n.match $count\none {{{$count} непрочитанное}}\nfew {{{$count} непрочитанных}}\nmany {{{$count} непрочитанных}}\n* {{{$count} непрочитанного}}"
            }
            (false, "ja") => "{$name :number} が使用中",
            (false, _) => "Использует {$name}",
        }
        .to_owned()
    });
    let import = intlify(dir.path(), &["import"]);
    assert_eq!(import.exit_code, 0, "{}", import.stderr);
    // A numeric function on a parameter the source leaves unannotated is
    // taken, with a warning on standard error.
    assert!(
        import
            .stderr
            .starts_with("Imported 4 translations into .intlify/store\n"),
        "{}",
        import.stderr
    );
    assert!(
        import.stderr.contains(
            "\nWarning: 1 translation asks something of a call that its source does not\n  "
        ),
        "{}",
        import.stderr
    );
    assert!(
        import.stderr.contains("  in ja: the source leaves $name unannotated, so a call may give it text, which the candidate formats with a numeric function and fails in this locale alone\n"),
        "{}",
        import.stderr
    );
    assert!(locale_module(dir.path(), "ja").contains("\"未読なし\""));
    let ru = locale_module(dir.path(), "ru");
    assert!(ru.contains("\"many\""));
    assert!(ru.contains("pluralCategory(\"ru\""));
}

/// A translation is a message of its own with its source's parameters: it
/// need not repeat the source's `.input` or `.match`, but a `.match` it
/// writes needs its selector declared with a function, as in any message.
#[test]
fn a_translation_declares_only_what_it_selects_by() {
    let dir = example_project();
    let path = dir.path().join("src/inbox.ts");
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.contains("0 {{No messages}}"));
    fs::write(
        &path,
        text.replacen("0 {{No messages}}", "0 {{No mail}}", 1),
    )
    .unwrap();
    let update = intlify(dir.path(), &["identity", "update"]);
    assert_eq!(update.exit_code, 0, "{}", update.stderr);
    let sync = intlify(dir.path(), &["sync"]);
    assert_eq!(sync.exit_code, 0, "{}", sync.stderr);
    let set = work_set(dir.path());
    let items = set["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert!(items[0]["source"]
        .as_str()
        .unwrap()
        .starts_with(".input {$count :number}\n.match $count\n"));

    // Russian selects by the count without declaring it: refused.
    let russian = "{{{$count} письмо}}\nfew {{{$count} письма}}\nmany {{{$count} писем}}\n* {{{$count} письма}}";
    fill_work_set(dir.path(), |_, locale| match locale {
        "ja" => "{$count :number} 通のメール".to_owned(),
        _ => format!(".match $count\none {russian}"),
    });
    let import = intlify(dir.path(), &["import"]);
    assert_eq!(import.exit_code, 1);
    assert!(
        import.stderr.contains("missing-selector-annotation"),
        "{}",
        import.stderr
    );

    // Declared, it is taken; Japanese needs neither `.input` nor `.match`.
    fill_work_set(dir.path(), |_, locale| match locale {
        "ja" => "{$count :number} 通のメール".to_owned(),
        _ => format!(".input {{$count :number}}\n.match $count\none {russian}"),
    });
    let import = intlify(dir.path(), &["import"]);
    assert_eq!(import.exit_code, 0, "{}", import.stderr);
    assert!(locale_module(dir.path(), "ja").contains("通のメール"));
    assert!(locale_module(dir.path(), "ru").contains("письмо"));
}

/// Every text a state may show is listed for translation, and an empty
/// branch, which clears the text, is not. A branch whose value is known only
/// at run time stops the identity update where it is written.
#[test]
fn every_text_a_state_may_show_is_listed_and_an_empty_branch_is_not() {
    let dir = example_project();
    let path = dir.path().join("src/status.ts");
    let text = fs::read_to_string(&path).unwrap();
    let last = "  note.textContent = pending ? noIntent(detail, 'Server-provided text') : 'Done'\n";
    assert!(text.contains(last));
    let with = |line: &str| text.replacen(last, &format!("{last}{line}"), 1);

    fs::write(
        &path,
        with("  hint.textContent = pending ? 'Working' : detail ? 'Stalled' : ''\n"),
    )
    .unwrap();
    assert_eq!(intlify(dir.path(), &["identity", "update"]).exit_code, 0);
    let sync = intlify(dir.path(), &["sync"]);
    assert_eq!(sync.exit_code, 0, "{}", sync.stderr);
    let set = work_set(dir.path());
    let mut listed: Vec<(&str, &str)> = set["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| {
            (
                item["source"].as_str().unwrap(),
                item["locale"].as_str().unwrap(),
            )
        })
        .collect();
    listed.sort_unstable();
    assert_eq!(
        listed,
        [
            ("Stalled", "ja"),
            ("Stalled", "ru"),
            ("Working", "ja"),
            ("Working", "ru")
        ]
    );

    fs::write(
        &path,
        with("  hint.textContent = pending ? detail : 'Waiting'\n"),
    )
    .unwrap();
    let update = intlify(dir.path(), &["identity", "update"]);
    assert_eq!(update.exit_code, 1);
    assert!(
        update
            .stderr
            .contains("src/status.ts:36:32  detail\n    sink-value-dynamic"),
        "{}",
        update.stderr
    );
}

/// The text of an attribute sink is listed with the attribute as its usage,
/// so whoever translates it knows where it is shown. A runtime value at an
/// attribute sink is a warning where it is written, which stops nothing.
#[test]
fn an_attribute_text_is_listed_with_the_attribute_as_its_usage() {
    let dir = example_project();
    let path = dir.path().join("src/search.ts");
    let text = fs::read_to_string(&path).unwrap();
    let last = "  logo.alt = 'Intlify logo'\n";
    assert!(text.contains(last));
    let with = |line: &str| text.replacen(last, &format!("{last}{line}"), 1);

    fs::write(&path, with("  clear.title = 'Clear'\n")).unwrap();
    assert_eq!(intlify(dir.path(), &["identity", "update"]).exit_code, 0);
    let sync = intlify(dir.path(), &["sync"]);
    assert_eq!(sync.exit_code, 0, "{}", sync.stderr);
    let set = work_set(dir.path());
    let listed: Vec<(&str, &str, &str)> = set["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| {
            (
                item["source"].as_str().unwrap(),
                item["locale"].as_str().unwrap(),
                item["usage"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(listed, [("Clear", "ja", "title"), ("Clear", "ru", "title")]);

    fs::write(&path, with("  clear.title = label()\n")).unwrap();
    let update = intlify(dir.path(), &["identity", "update"]);
    assert_eq!(update.exit_code, 0, "{}", update.stderr);
    assert!(
        update
            .stderr
            .contains("src/search.ts:20:17  label()\n    attribute-value-dynamic"),
        "{}",
        update.stderr
    );
}

/// A sentence whose link the page assembles into DOM nodes is listed like
/// any other. A translation that drops the link is refused at import, as is
/// one whose link does not nest, which only an assembled message needs;
/// one that moves the link with the word order is imported.
#[test]
fn a_translation_that_drops_or_unnests_a_link_is_refused() {
    let dir = example_project();
    let path = dir.path().join("src/search.ts");
    let text = fs::read_to_string(&path).unwrap();
    let last = "  logo.alt = 'Intlify logo'\n";
    assert!(text.contains(last));
    let assembled = text.replacen(
        last,
        &format!(
            "{last}  const link = () => document.createElement('a')\n  document.body.append(intentNodes('Read the {{#link}}guide{{/link}}.', {{ link }}))\n"
        ),
        1,
    );
    let assembled = format!("import {{ intentNodes }} from 'intlify/dom'\n{assembled}");
    fs::write(&path, assembled).unwrap();
    let update = intlify(dir.path(), &["identity", "update"]);
    assert_eq!(update.exit_code, 0, "{}", update.stderr);
    let sync = intlify(dir.path(), &["sync"]);
    assert_eq!(sync.exit_code, 0, "{}", sync.stderr);
    let set = work_set(dir.path());
    let listed: Vec<&str> = set["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["source"].as_str().unwrap())
        .collect();
    assert_eq!(
        listed,
        [
            "Read the {#link}guide{/link}.",
            "Read the {#link}guide{/link}."
        ]
    );

    let import_with = |candidate: &str| {
        fill_work_set(dir.path(), |_, _| candidate.to_owned());
        intlify(dir.path(), &["import"])
    };
    let dropped = import_with("ガイドを読んでください。");
    assert_eq!(dropped.exit_code, 1);
    assert!(
        dropped.stderr.contains(
            "a variant has no markup, while every variant of the source message has some"
        ),
        "{}",
        dropped.stderr
    );
    let unnested = import_with("{/link}ガイド{#link}を読んでください。");
    assert_eq!(unnested.exit_code, 1);
    assert!(
        unnested
            .stderr
            .contains("the open and close markup of a variant do not nest"),
        "{}",
        unnested.stderr
    );
    let moved = import_with("{#link}ガイド{/link}を読んでください。");
    assert_eq!(moved.exit_code, 0, "{}", moved.stderr);
}
