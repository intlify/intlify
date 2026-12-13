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
    let commands = &help.stdout[help.stdout.find("Experimental commands:").unwrap()..];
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
        intlify(dir.path(), &["sync"]).stdout,
        "Every requested locale is translated; there is no work set to fill.\n"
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
        .stdout
        .lines()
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
    assert!(sync.stdout.starts_with("Wrote 2 untranslated message(s)"));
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
        import.stdout,
        "Imported 2 translation(s) into .intlify/store.\n"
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
    assert_eq!(sync.exit_code, 1);
    assert!(
        sync.stderr.contains("run `intlify identity update`"),
        "{}",
        sync.stderr
    );
    assert!(!dir.path().join(WORK_SET).exists());
}
