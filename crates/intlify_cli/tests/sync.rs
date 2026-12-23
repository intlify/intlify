// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The experimental `sync` and `import` commands, run on a copy of the
//! example project with its kept registry and Store.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use intlify_workflow::build::prepare;
use intlify_workflow::config::read_config;
use serde_json::{json, Value};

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
    for name in ["registry", "sync", "import"] {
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
        "Nothing is left to translate; there is no work set to fill\n"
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
    let update = intlify(dir.path(), &["registry", "update"]);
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
    assert_eq!(intlify(dir.path(), &["registry", "update"]).exit_code, 0);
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
        sync.stderr.contains("\n    intlify registry update\n"),
        "{}",
        sync.stderr
    );
    assert!(!dir.path().join(WORK_SET).exists());
}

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
    assert_eq!(intlify(dir.path(), &["registry", "update"]).exit_code, 0);
    assert_eq!(intlify(dir.path(), &["sync"]).exit_code, 0);
    assert!(dir.path().join(WORK_SET).exists());
    // The new string goes again, so nothing is left to translate.
    fs::write(&path, &text).unwrap();
    let update = intlify(dir.path(), &["registry", "update"]);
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

/// Whoever fills the work set reads the texts in the order the sources have
/// them, which is the order `intlify status` lists them in.
#[test]
fn a_work_set_has_the_messages_in_the_order_of_the_sources() {
    let dir = example_project();
    fs::remove_dir_all(dir.path().join(".intlify/store")).unwrap();
    assert_eq!(intlify(dir.path(), &["sync"]).exit_code, 0);
    let status = intlify(dir.path(), &["status"]);
    let listed: Vec<&str> = status
        .stdout
        .lines()
        .skip(1)
        .map(|row| row.split('\t').next().unwrap())
        .collect();
    let set = work_set(dir.path());
    let places: Vec<&str> = set["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| item["locale"] == "ja")
        .map(|item| item["place"].as_str().unwrap())
        .collect();
    assert_eq!(places, listed);
}

/// Fill every item of the work set in `dir` with the candidate `fill` gives
/// for its source and locale.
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
    assert_eq!(intlify(dir.path(), &["registry", "update"]).exit_code, 0);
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
            "\nWarning: 1 translation asks something of a call that its source does not\n  fix: If the value is always a number, "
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
    let update = intlify(dir.path(), &["registry", "update"]);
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
    assert_eq!(intlify(dir.path(), &["registry", "update"]).exit_code, 0);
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
    let update = intlify(dir.path(), &["registry", "update"]);
    assert_eq!(update.exit_code, 1);
    assert!(
        update.stderr.contains("\n  sink-value-dynamic: ")
            && update
                .stderr
                .contains("\n    src/status.ts:36:32  detail\n"),
        "{}",
        update.stderr
    );
}

/// The text of an attribute sink is listed with the attribute as its usage,
/// so whoever translates it knows where it is shown. A runtime value at an
/// attribute sink stops the identity update where it is written, as it does
/// at `textContent`.
#[test]
fn an_attribute_text_is_listed_with_the_attribute_as_its_usage() {
    let dir = example_project();
    let path = dir.path().join("src/search.ts");
    let text = fs::read_to_string(&path).unwrap();
    let last = "  logo.alt = 'Intlify logo'\n";
    assert!(text.contains(last));
    let with = |line: &str| text.replacen(last, &format!("{last}{line}"), 1);

    fs::write(&path, with("  clear.title = 'Clear'\n")).unwrap();
    assert_eq!(intlify(dir.path(), &["registry", "update"]).exit_code, 0);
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
    let update = intlify(dir.path(), &["registry", "update"]);
    assert_eq!(update.exit_code, 1, "{}", update.stderr);
    assert!(
        update.stderr.contains("\n  attribute-value-dynamic: ")
            && update
                .stderr
                .contains("\n    src/search.ts:20:17  label()\n"),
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
    let update = intlify(dir.path(), &["registry", "update"]);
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

/// Request the Japanese of Japan in the project in `dir` too, which falls
/// back to Japanese.
fn fall_back_to_japanese(dir: &Path) {
    let path = dir.join("intlify.config.json");
    let mut config: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let profile = &mut config["profiles"]["web-app"];
    profile["requestedLocales"]
        .as_array_mut()
        .unwrap()
        .push(json!("ja-JP"));
    profile["messageFallback"] = json!({ "ja-JP": ["ja"] });
    profile["coverage"] = json!({
        "rules": [{ "requestedLocales": ["ja-JP"], "mode": "fallback-allowed" }],
    });
    fs::write(&path, serde_json::to_vec_pretty(&config).unwrap()).unwrap();
}

/// The Store's file of `locale` of the project in `dir`, or nothing when
/// there is none.
fn stored(dir: &Path, locale: &str) -> Vec<(String, String)> {
    let path = dir.join(format!(".intlify/store/{locale}.json"));
    let Ok(bytes) = fs::read(path) else {
        return Vec::new();
    };
    let file: Value = serde_json::from_slice(&bytes).unwrap();
    file["translations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|translation| {
            (
                translation["intentId"].as_str().unwrap().to_owned(),
                translation["mf2Source"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

/// Edit the items of the work set in `dir`.
fn edit_work_set(dir: &Path, edit: impl Fn(&mut Value)) {
    let mut work = work_set(dir);
    for item in work["items"].as_array_mut().unwrap() {
        edit(item);
    }
    fs::write(
        dir.join(".intlify/work-set.json"),
        serde_json::to_vec(&work).unwrap(),
    )
    .unwrap();
}

/// The place of the message whose text is `text`, as `intlify status` shows
/// it.
fn place_of(dir: &Path, text: &str) -> String {
    let listed = intlify(dir, &["status"]);
    listed
        .stdout
        .lines()
        .map(|line| line.split('\t').collect::<Vec<_>>())
        .find(|cells| cells[1] == text)
        .unwrap_or_else(|| panic!("no message is {text}"))[0]
        .to_owned()
}

#[test]
fn a_message_that_falls_back_is_an_optional_item() {
    let dir = example_project();
    fall_back_to_japanese(dir.path());
    let messages = stored(dir.path(), "ja").len();
    let synced = intlify(dir.path(), &["sync"]);
    assert_eq!(synced.exit_code, 0, "{}", synced.stderr);
    assert!(
        synced.stderr.starts_with(&format!(
            "Wrote {messages} optional items to .intlify/work-set.json\n"
        )),
        "{}",
        synced.stderr
    );
    let items = work_set(dir.path())["items"].as_array().unwrap().clone();
    let japanese = stored(dir.path(), "ja");
    for item in &items {
        assert_eq!(item["optional"], true);
        assert_eq!(item["locale"], "ja-JP");
        // Each shows what a build shows without it.
        assert_eq!(item["current"]["locale"], "ja");
        let shown = item["current"]["message"].as_str().unwrap();
        assert!(japanese
            .iter()
            .any(|(id, mf2)| item["intentId"] == id.as_str() && mf2 == shown));
    }
    // Nothing is filled, so nothing is imported, and the file stays. The
    // standard output names no path, as none was written.
    let nothing = intlify(dir.path(), &["import"]);
    assert_eq!((nothing.exit_code, nothing.stdout.as_str()), (0, ""));
    assert_eq!(
        nothing.stderr,
        format!(
            "No candidate is filled in .intlify/work-set.json, so nothing was imported; {messages} optional items may stay empty\n"
        )
    );
    let nothing = intlify(dir.path(), &["import", "--json"]);
    assert_eq!(nothing.exit_code, 0, "{}", nothing.stderr);
    let document: Value = serde_json::from_str(&nothing.stdout).unwrap();
    assert_eq!(document["outcome"], "unchanged");
    assert_eq!(
        document["store"],
        json!({ "path": ".intlify/store", "imported": 0, "left": messages })
    );
    assert!(dir.path().join(".intlify/work-set.json").exists());
    assert!(stored(dir.path(), "ja-JP").is_empty());
    // One is filled: it alone is imported, and a build shows it.
    edit_work_set(dir.path(), |item| {
        if item["current"]["message"] == "保存" {
            item["candidate"] = json!("保存する");
        }
    });
    let imported = intlify(dir.path(), &["import"]);
    assert_eq!(imported.exit_code, 0, "{}", imported.stderr);
    assert_eq!(
        imported.stderr,
        format!(
            "Imported 1 translation into .intlify/store\nLeft {} optional items empty\n",
            messages - 1
        )
    );
    assert!(!dir.path().join(".intlify/work-set.json").exists());
    let regional = stored(dir.path(), "ja-JP");
    assert_eq!(regional.len(), 1);
    assert_eq!(regional[0].1, "保存する");
    let module = locale_module(dir.path(), "ja-JP");
    assert!(module.contains("保存する") && module.contains("ようこそ"));
}

#[test]
fn an_item_a_build_stops_without_has_to_be_filled_beside_optional_ones() {
    let dir = example_project();
    fall_back_to_japanese(dir.path());
    // Without its Russian, the welcome is required there and optional in
    // the Japanese of Japan.
    let store = dir.path().join(".intlify/store/ru.json");
    let mut ru: Value = serde_json::from_slice(&fs::read(&store).unwrap()).unwrap();
    let removed = ru["translations"].as_array_mut().unwrap().remove(0);
    fs::write(&store, serde_json::to_vec(&ru).unwrap()).unwrap();
    assert_eq!(intlify(dir.path(), &["sync"]).exit_code, 0);
    let work = work_set(dir.path());
    // The required item comes first.
    assert_eq!(work["items"][0]["locale"], "ru");
    assert_eq!(work["items"][0]["intentId"], removed["intentId"]);
    assert!(work["items"][0].get("optional").is_none());
    let refused = intlify(dir.path(), &["import", "--json"]);
    assert_eq!(refused.exit_code, 1);
    let error: Value = serde_json::from_str(&refused.stderr).unwrap();
    assert_eq!(error["issues"].as_array().unwrap().len(), 1);
    assert_eq!(error["issues"][0]["reason"], "candidate_invalid");
    assert_eq!(error["issues"][0]["locale"], "ru");
    // The file cannot make it optional.
    edit_work_set(dir.path(), |item| item["optional"] = json!(true));
    assert_eq!(intlify(dir.path(), &["import"]).exit_code, 1);
    edit_work_set(dir.path(), |item| {
        if item["locale"] == "ru" {
            item["candidate"] = removed["mf2Source"].clone();
        }
    });
    let imported = intlify(dir.path(), &["import"]);
    assert_eq!(imported.exit_code, 0, "{}", imported.stderr);
}

#[test]
fn a_translation_is_revised_through_an_item_that_shows_it() {
    let dir = example_project();
    let place = place_of(dir.path(), "'Save'");
    let synced = intlify(dir.path(), &["sync", "--revise", &place]);
    assert_eq!(synced.exit_code, 0, "{}", synced.stderr);
    assert_eq!(
        synced.stderr,
        concat!(
            "Wrote 2 translations to revise to .intlify/work-set.json\n",
            "\nNext steps:\n",
            "  Fill each candidate in MF2 (one marked optional may stay empty), then import the work set:\n",
            "    intlify import\n",
        )
    );
    let items = work_set(dir.path())["items"].as_array().unwrap().clone();
    assert_eq!(
        items[0]["current"],
        json!({ "locale": "ja", "message": "保存" })
    );
    assert_eq!(items[1]["locale"], "ru");
    // Only the Japanese is filled; the Russian stays as it is.
    let russian = stored(dir.path(), "ru");
    edit_work_set(dir.path(), |item| {
        if item["locale"] == "ja" {
            item["candidate"] = json!("保存する");
        }
    });
    // Writing the work set again without naming the place keeps it.
    let again = intlify(dir.path(), &["sync"]);
    assert!(
        again.stderr.starts_with(
            "Wrote 1 translation to revise to .intlify/work-set.json\nKept 1 filled candidate"
        ),
        "{}",
        again.stderr
    );
    let imported = intlify(dir.path(), &["import"]);
    assert_eq!(imported.exit_code, 0, "{}", imported.stderr);
    let japanese = stored(dir.path(), "ja");
    assert!(japanese.iter().any(|(_, mf2)| mf2 == "保存する"));
    assert!(!japanese.iter().any(|(_, mf2)| mf2 == "保存"));
    assert_eq!(stored(dir.path(), "ru"), russian);
    assert_eq!(intlify(dir.path(), &["status", "--check"]).exit_code, 0);
}

#[test]
fn a_translation_named_twice_to_revise_is_one_item() {
    let dir = example_project();
    let place = place_of(dir.path(), "'Save'");
    let revise = ["sync", "--revise", &place, "--revise", &place];
    let revised = || -> Vec<(String, String)> {
        let synced = intlify(dir.path(), &revise);
        assert_eq!(synced.exit_code, 0, "{}", synced.stderr);
        work_set(dir.path())["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| {
                (
                    item["locale"].as_str().unwrap().to_owned(),
                    item["candidate"].as_str().unwrap().to_owned(),
                )
            })
            .collect()
    };
    let pair = |locale: &str, candidate: &str| (locale.to_owned(), candidate.to_owned());
    assert_eq!(revised(), [pair("ja", ""), pair("ru", "")]);
    // Named again once one is filled, it is still one item, and filled.
    edit_work_set(dir.path(), |item| {
        if item["locale"] == "ja" {
            item["candidate"] = json!("保存する");
        }
    });
    assert_eq!(revised(), [pair("ja", "保存する"), pair("ru", "")]);
}

#[test]
fn a_sync_writes_what_it_was_asked_to_revise_before_what_is_optional() {
    let dir = example_project();
    fall_back_to_japanese(dir.path());
    let place = place_of(dir.path(), "'Save'");
    let synced = intlify(dir.path(), &["sync", "--revise", &place]);
    assert_eq!(synced.exit_code, 0, "{}", synced.stderr);
    let items = work_set(dir.path())["items"].as_array().unwrap().clone();
    let first: Vec<_> = items
        .iter()
        .take_while(|item| item["current"]["locale"] == item["locale"])
        .map(|item| item["locale"].as_str().unwrap())
        .collect();
    assert_eq!(first, ["ja", "ru"]);
    assert!(items[2..].iter().all(|item| item["locale"] == "ja-JP"));
}

#[test]
fn a_sync_says_which_message_has_no_translation_to_revise() {
    let dir = example_project();
    let place = place_of(dir.path(), "'Save'");
    fs::remove_dir_all(dir.path().join(".intlify/store")).unwrap();
    // Named twice, it is said once.
    let synced = intlify(
        dir.path(),
        &["sync", "--revise", &place, "--revise", &place],
    );
    assert_eq!(synced.exit_code, 0, "{}", synced.stderr);
    assert_eq!(
        synced
            .stderr
            .lines()
            .filter(|line| line.ends_with(" has no translation to revise"))
            .collect::<Vec<_>>(),
        [format!(
            "The message at {place} has no translation to revise"
        )]
    );
    // Its items ask for the translations all the same.
    let items = work_set(dir.path())["items"].as_array().unwrap().clone();
    assert!(items
        .iter()
        .any(|item| item["source"] == "Save" && item.get("current").is_none()));
}

#[test]
fn a_revision_of_a_translation_that_changed_meanwhile_is_refused() {
    let dir = example_project();
    let place = place_of(dir.path(), "'Save'");
    assert_eq!(
        intlify(dir.path(), &["sync", "--revise", &place]).exit_code,
        0
    );
    edit_work_set(dir.path(), |item| {
        if item["locale"] == "ja" {
            item["candidate"] = json!("保存する");
        }
    });
    let store = dir.path().join(".intlify/store/ja.json");
    let before = fs::read_to_string(&store).unwrap();
    let merged = before.replace("\"保存\"", "\"記録\"");
    assert_ne!(merged, before);
    fs::write(&store, &merged).unwrap();
    let refused = intlify(dir.path(), &["import", "--json"]);
    assert_eq!(refused.exit_code, 1);
    let error: Value = serde_json::from_str(&refused.stderr).unwrap();
    assert_eq!(error["issues"][0]["reason"], "translation_changed");
    assert_eq!(
        error["next"][1]["argv"],
        json!(["intlify", "sync", "--revise", place])
    );
    assert_eq!(fs::read_to_string(&store).unwrap(), merged);
    // The sync it suggests shows the translation there is, without the
    // candidate made from the other.
    let shown = intlify(dir.path(), &["sync", "--revise", &place]);
    assert!(
        shown.stderr.contains("Dropped 1 filled candidate"),
        "{}",
        shown.stderr
    );
    let items = work_set(dir.path())["items"].clone();
    assert_eq!(items[0]["current"]["message"], "記録");
    assert_eq!(items[0]["candidate"], "");
}

#[test]
fn a_revision_does_not_replace_a_translation_broken_meanwhile() {
    let dir = example_project();
    revise_save(dir.path());
    let store = dir.path().join(".intlify/store/ja.json");
    let before = fs::read_to_string(&store).unwrap();
    // Edited by hand, it asks for a parameter the message does not have.
    let broken = before.replace("\"保存\"", "\"{$document}を保存\"");
    assert_ne!(broken, before);
    fs::write(&store, &broken).unwrap();
    let refused = intlify(dir.path(), &["import", "--json"]);
    assert_eq!(refused.exit_code, 1, "{}", refused.stdout);
    let error: Value = serde_json::from_str(&refused.stderr).unwrap();
    assert_eq!(error["issues"].as_array().unwrap().len(), 1);
    assert_eq!(error["issues"][0]["reason"], "translation_changed");
    assert_eq!(error["issues"][0]["locale"], "ja");
    assert_eq!(fs::read_to_string(&store).unwrap(), broken);
    // A sync asks for what a build stops without now, and does not fill it
    // with the candidate made from the other translation.
    let synced = intlify(dir.path(), &["sync"]);
    assert!(
        synced.stderr.contains("Dropped 1 filled candidate"),
        "{}",
        synced.stderr
    );
    let items = work_set(dir.path())["items"].as_array().unwrap().clone();
    assert_eq!(items.len(), 1);
    assert!(items[0].get("optional").is_none());
    assert_eq!(items[0]["candidate"], "");
}

#[test]
fn a_revision_made_before_the_message_changed_is_dropped() {
    let dir = example_project();
    let place = place_of(dir.path(), "'Save'");
    assert_eq!(
        intlify(dir.path(), &["sync", "--revise", &place]).exit_code,
        0
    );
    edit_work_set(dir.path(), |item| item["candidate"] = json!("OK"));
    let path = dir.path().join(".intlify/work-set.json");
    let filled = fs::read_to_string(&path).unwrap();
    // The message changes and is translated again.
    change_save(dir.path());
    assert_eq!(intlify(dir.path(), &["sync"]).exit_code, 0);
    edit_work_set(dir.path(), |item| item["candidate"] = json!("OK"));
    assert_eq!(intlify(dir.path(), &["import"]).exit_code, 0);
    // The work set from before comes back, as with a change of branch.
    fs::write(&path, filled).unwrap();
    let synced = intlify(dir.path(), &["sync"]);
    assert_eq!(
        synced.stderr,
        concat!(
            "Nothing is left to translate, so .intlify/work-set.json was removed\n",
            "Dropped 2 filled candidates whose message or translation changed, or that no item needs now\n",
        )
    );
}

#[test]
fn what_was_filled_before_its_message_was_translated_revises_nothing() {
    let dir = example_project();
    let store = dir.path().join(".intlify/store");
    let taken = fs::read(store.join("ja.json")).unwrap();
    fs::remove_file(store.join("ja.json")).unwrap();
    assert_eq!(intlify(dir.path(), &["sync"]).exit_code, 0);
    edit_work_set(dir.path(), |item| {
        if item["source"] == "Save" {
            item["candidate"] = json!("保存する");
        }
    });
    // The translations come in another way, as with a merge.
    fs::write(store.join("ja.json"), taken).unwrap();
    let synced = intlify(dir.path(), &["sync"]);
    assert_eq!(
        synced.stderr,
        concat!(
            "Nothing is left to translate, so .intlify/work-set.json was removed\n",
            "Dropped 1 filled candidate whose message or translation changed, or that no item needs now\n",
        )
    );
}

#[test]
fn messages_that_are_written_alike_are_revised_apart() {
    let dir = example_project();
    fs::write(
        dir.path().join("src/title.ts"),
        "import { intent } from 'intlify'\n\nexport function title(): string {\n  return intent('Welcome')\n}\n",
    )
    .unwrap();
    let run = |args: &[&str]| {
        let ran = intlify(dir.path(), args);
        assert_eq!(ran.exit_code, 0, "{args:?}: {}", ran.stderr);
        ran
    };
    run(&["registry", "update"]);
    run(&["sync"]);
    edit_work_set(dir.path(), |item| item["candidate"] = json!("歓迎"));
    run(&["import"]);
    let listed = run(&["status"]).stdout;
    let places: Vec<&str> = listed
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .filter(|(_, rest)| rest.starts_with("'Welcome'\t"))
        .map(|(place, _)| place)
        .collect();
    assert_eq!(places.len(), 2, "{listed}");
    run(&["sync", "--revise", places[0], "--revise", places[1]]);
    let items = work_set(dir.path())["items"].clone();
    assert!(items
        .as_array()
        .unwrap()
        .iter()
        .all(|item| item["intentRevision"] == items[0]["intentRevision"]));
    edit_work_set(dir.path(), |item| {
        let shown = item["current"]["message"].as_str().unwrap();
        item["candidate"] = json!(format!("{shown}!"));
    });
    let again = run(&["sync"]);
    assert!(
        again.stderr.contains("Kept 4 filled candidates"),
        "{}",
        again.stderr
    );
    run(&["import"]);
    let japanese = stored(dir.path(), "ja");
    for text in ["ようこそ!", "歓迎!"] {
        assert!(japanese.iter().any(|(_, mf2)| mf2 == text), "{japanese:?}");
    }
}

/// Revise the Japanese of `Save` of the project in `dir`, up to a filled
/// work set.
fn revise_save(dir: &Path) {
    let place = place_of(dir, "'Save'");
    assert_eq!(intlify(dir, &["sync", "--revise", &place]).exit_code, 0);
    edit_work_set(dir, |item| {
        if item["locale"] == "ja" {
            item["candidate"] = json!("保存する");
        }
    });
}

#[test]
fn a_revision_of_a_message_that_changed_is_sent_back_to_a_sync() {
    let dir = example_project();
    revise_save(dir.path());
    change_save(dir.path());
    let refused = intlify(dir.path(), &["import"]);
    assert_eq!(refused.exit_code, 1);
    for line in [
        "'Save now'  in ja: no filled entry answers it\n",
        "'Save now'  in ru: no filled entry answers it\n",
        "'Save'  in ja: the entry answers nothing that needs a translation now\n",
        "an item still takes, run:\n    intlify sync\n",
    ] {
        assert!(refused.stderr.contains(line), "{line}: {}", refused.stderr);
    }
    assert!(!refused.stderr.contains("--revise"), "{}", refused.stderr);
    // It then asks to translate the message as it is now.
    let synced = intlify(dir.path(), &["sync"]);
    assert!(
        synced
            .stderr
            .starts_with("Wrote 2 items to translate to .intlify/work-set.json\nDropped 1 "),
        "{}",
        synced.stderr
    );
}

#[test]
fn a_revision_of_a_message_that_is_gone_is_sent_back_to_a_sync() {
    let dir = example_project();
    revise_save(dir.path());
    // Another message is declared at its place now.
    let unit = dir.path().join("src/app.ts");
    let source = fs::read_to_string(&unit).unwrap();
    let place = place_of(dir.path(), "'Save'");
    let line: usize = place.split(':').nth(1).unwrap().parse().unwrap();
    let kept: Vec<&str> = source
        .lines()
        .enumerate()
        .filter(|(index, _)| index + 1 != line)
        .map(|(_, line)| line)
        .collect();
    fs::write(&unit, kept.join("\n")).unwrap();
    let updated = intlify(dir.path(), &["registry", "update"]);
    assert_eq!(updated.exit_code, 0, "{}", updated.stderr);
    let refused = intlify(dir.path(), &["import", "--json"]);
    let error: Value = serde_json::from_str(&refused.stderr).unwrap();
    assert_eq!(error["issues"][0]["reason"], "entry_unsolicited");
    assert_eq!(error["next"][0]["argv"], json!(["intlify", "sync"]));
    assert_eq!(error["next"].as_array().unwrap().len(), 2);
}

#[test]
fn an_entry_written_by_hand_for_a_translated_message_says_how_to_revise_it() {
    let dir = example_project();
    let place = place_of(dir.path(), "'Save'");
    assert_eq!(
        intlify(dir.path(), &["sync", "--revise", &place]).exit_code,
        0
    );
    // Without what it revises, an entry only answers a message that has a
    // translation.
    edit_work_set(dir.path(), |item| {
        let item = item.as_object_mut().unwrap();
        item.remove("current");
        item.remove("optional");
        item.insert("candidate".to_owned(), json!("保存する"));
    });
    // The message moves meanwhile, and is named by where it is now.
    let unit = dir.path().join("src/app.ts");
    let source = fs::read_to_string(&unit).unwrap();
    fs::write(&unit, format!("// The page.\n{source}")).unwrap();
    let updated = intlify(dir.path(), &["registry", "update"]);
    assert_eq!(updated.exit_code, 0, "{}", updated.stderr);
    let before = place;
    let place = place_of(dir.path(), "'Save'");
    assert_ne!(place, before);
    let refused = intlify(dir.path(), &["import"]);
    assert_eq!(refused.exit_code, 1);
    assert!(
        refused.stderr.contains(&format!(
            "  {place}  'Save'  in ja: it has a translation already\n"
        )),
        "{}",
        refused.stderr
    );
    assert!(
        refused.stderr.contains(&format!(
            "To revise a translation there is now, in a new, empty item, run:\n    intlify sync --revise {place}\n"
        )),
        "{}",
        refused.stderr
    );
}

#[test]
fn a_sync_names_a_place_that_holds_no_message() {
    let dir = example_project();
    let refused = intlify(dir.path(), &["sync", "--revise", "src/app.ts:1:1"]);
    assert_eq!(refused.exit_code, 2);
    assert!(
        refused.stderr.starts_with(
            "Error: Can't revise a translation: no message is declared at src/app.ts:1:1, so nothing was written.\n"
        ),
        "{}",
        refused.stderr
    );
    assert!(!dir.path().join(".intlify/work-set.json").exists());
}

/// Change `Save` of the project in `dir` to `Save now`, which keeps the
/// message's ID and makes its translations earlier ones.
fn change_save(dir: &Path) {
    let unit = dir.join("src/app.ts");
    let source = fs::read_to_string(&unit).unwrap();
    let edited = source.replacen("'Save'", "'Save now'", 1);
    assert_ne!(edited, source);
    fs::write(&unit, edited).unwrap();
    let updated = intlify(dir, &["registry", "update"]);
    assert_eq!(updated.exit_code, 0, "{}", updated.stderr);
}

/// Japanese of Japan shows the Japanese, so a message that changed is
/// translated again for both by the one item for Japanese.
#[test]
fn a_text_that_two_locales_share_is_translated_once() {
    let dir = example_project();
    fall_back_to_japanese(dir.path());
    let messages = stored(dir.path(), "ja").len();
    change_save(dir.path());
    let synced = intlify(dir.path(), &["sync"]);
    assert!(
        synced.stderr.starts_with(&format!(
            "Wrote 2 items to translate and {messages} optional items to .intlify/work-set.json\n"
        )),
        "{}",
        synced.stderr
    );
    let items = work_set(dir.path())["items"].as_array().unwrap().clone();
    let changed: Vec<(&str, bool, bool)> = items
        .iter()
        .filter(|item| item["source"] == "Save now")
        .map(|item| {
            (
                item["locale"].as_str().unwrap(),
                item["optional"] == true,
                item.get("current").is_some(),
            )
        })
        .collect();
    assert_eq!(
        changed,
        [
            ("ja", false, false),
            ("ru", false, false),
            ("ja-JP", true, false)
        ]
    );
    // What is left to fill is named, and only that.
    let refused = |filled: &[&str]| {
        edit_work_set(dir.path(), |item| {
            if item["source"] == "Save now" {
                let fill = filled.contains(&item["locale"].as_str().unwrap());
                item["candidate"] = json!(if fill { "今すぐ保存" } else { "" });
            }
        });
        let refused = intlify(dir.path(), &["import", "--json"]);
        assert_eq!(refused.exit_code, 1);
        let error: Value = serde_json::from_str(&refused.stderr).unwrap();
        let issues = error["issues"].as_array().unwrap();
        issues
            .iter()
            .map(|issue| issue["locale"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(refused(&[]), ["ja", "ru"]);
    // Japanese shows no text of Japan in its place.
    assert_eq!(refused(&["ja-JP", "ru"]), ["ja"]);
    edit_work_set(dir.path(), |item| {
        let fill = item["source"] == "Save now" && item["locale"] != "ja-JP";
        item["candidate"] = json!(if fill { "今すぐ保存" } else { "" });
    });
    let imported = intlify(dir.path(), &["import"]);
    assert_eq!(imported.exit_code, 0, "{}", imported.stderr);
    assert_eq!(
        imported.stderr,
        format!(
            "Imported 2 translations into .intlify/store\nLeft {messages} optional items empty\n"
        )
    );
    assert!(locale_module(dir.path(), "ja-JP").contains("今すぐ保存"));
}

/// Japanese may show the English here, and Japanese of Japan only the
/// Japanese, which has to be filled, as it serves both. One into Japanese of
/// Japan alone, once filled, does as well.
#[test]
fn a_translation_that_is_filled_serves_in_place_of_the_one_asked_for() {
    let dir = example_project();
    fall_back_to_japanese(dir.path());
    let path = dir.path().join("intlify.config.json");
    let mut config: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let profile = &mut config["profiles"]["web-app"];
    profile["messageFallback"]["ja"] = json!(["en"]);
    profile["coverage"]["rules"][0]["requestedLocales"] = json!(["ja", "ja-JP"]);
    fs::write(&path, serde_json::to_vec_pretty(&config).unwrap()).unwrap();
    change_save(dir.path());
    // Each locale the changed message has an item for, whether that is
    // optional, and what a build shows there now.
    let synced = || {
        let synced = intlify(dir.path(), &["sync"]);
        assert_eq!(synced.exit_code, 0, "{}", synced.stderr);
        let items = work_set(dir.path())["items"].as_array().unwrap().clone();
        items
            .into_iter()
            .filter(|item| item["source"] == "Save now")
            .map(|item| {
                (
                    item["locale"].as_str().unwrap().to_owned(),
                    item["optional"] == true,
                    item["current"]["locale"].clone(),
                )
            })
            .collect::<Vec<_>>()
    };
    let marks = |marks: [(&str, bool, Value); 3]| {
        marks.map(|(locale, optional, shown)| (locale.to_owned(), optional, shown))
    };
    assert_eq!(
        synced(),
        marks([
            ("ja", false, Value::Null),
            ("ru", false, Value::Null),
            ("ja-JP", true, Value::Null)
        ])
    );
    let fill = |filled: &[&str]| {
        edit_work_set(dir.path(), |item| {
            let fill =
                item["source"] == "Save now" && filled.contains(&item["locale"].as_str().unwrap());
            item["candidate"] = json!(if fill { "今すぐ保存" } else { "" });
        });
    };
    fill(&["ru"]);
    let refused = intlify(dir.path(), &["import"]);
    assert_eq!(refused.exit_code, 1);
    assert!(
        refused
            .stderr
            .contains("'Save now'  in ja: the candidate is empty\n"),
        "{}",
        refused.stderr
    );
    // Written again, the work set asks for no more than is left to fill.
    fill(&["ru", "ja-JP"]);
    assert_eq!(
        synced(),
        marks([
            ("ja-JP", false, Value::Null),
            ("ru", false, Value::Null),
            ("ja", true, json!("en"))
        ])
    );
    let imported = intlify(dir.path(), &["import"]);
    assert_eq!(imported.exit_code, 0, "{}", imported.stderr);
    assert!(locale_module(dir.path(), "ja-JP").contains("今すぐ保存"));
    assert!(!locale_module(dir.path(), "ja").contains("今すぐ保存"));
}

#[test]
fn an_item_shows_the_translation_made_before_its_message_changed() {
    let dir = example_project();
    change_save(dir.path());
    assert_eq!(intlify(dir.path(), &["sync"]).exit_code, 0);
    let items = work_set(dir.path())["items"].as_array().unwrap().clone();
    let shown: Vec<(&str, &str)> = items
        .iter()
        .map(|item| {
            assert_eq!(item["source"], "Save now");
            (
                item["locale"].as_str().unwrap(),
                item["previous"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(shown, [("ja", "保存"), ("ru", "Сохранить")]);
}
