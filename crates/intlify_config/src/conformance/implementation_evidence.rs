// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The implementation evidence list: the tests and commands of the
//! implementation that verify a subject of the traceability report
//! (D15:3457).
//!
//! The list is a JSON artifact committed beside the suite and outside the
//! Suite Index closure, written by hand. The report generator reads it with
//! the suite, the registries, and design 015, and gives each subject it
//! names the list's evidence (D15:3422). A record names one subject by its
//! `kind` and `id`, and its evidence: each test by its crate and test path,
//! and each command by the root `package.json` script that runs it. This
//! module reads the list's form and finds the tests and scripts that the
//! repository does not define; the report checks each subject against
//! design 015's inventories.

use std::collections::BTreeSet;

use serde_json::Value;

use crate::construction::component::strict_json;

/// Where the list is committed below the suite root.
pub const PATH: &str = "implementation-evidence-v0.json";

/// The subject kinds a record may name, in the report's order.
pub(crate) const KINDS: [&str; 2] = ["decision", "coverage-item"];

/// One record of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Record {
    pub(crate) kind: String,
    pub(crate) id: String,
    /// Each test, as its crate and its path in the crate.
    pub(crate) tests: Vec<(String, String)>,
    /// Each command, as the root `package.json` script that runs it.
    pub(crate) commands: Vec<String>,
}

impl Record {
    /// The evidence the report gives the record's subject: each test as
    /// `<crate>::<path>`, and each command as `vp run <script>`.
    pub(crate) fn evidence(&self) -> impl Iterator<Item = String> + '_ {
        self.tests
            .iter()
            .map(|(krate, path)| format!("{krate}::{path}"))
            .chain(
                self.commands
                    .iter()
                    .map(|script| format!("vp run {script}")),
            )
    }
}

/// Whether `value` is an object of exactly the members `names`.
fn closed(value: &Value, names: &[&str]) -> bool {
    value.as_object().is_some_and(|members| {
        members.len() == names.len() && names.iter().all(|name| members.contains_key(*name))
    })
}

/// Whether `name` is a lowercase identifier: a lowercase letter or `_`,
/// then lowercase letters, digits, and `_`.
fn identifier(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes
        .next()
        .is_some_and(|first| first.is_ascii_lowercase() || first == b'_')
        && bytes.all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
}

/// Whether `path` is a test path: a module and a function, or more,
/// lowercase identifiers joined by `::`.
fn test_path(path: &str) -> bool {
    path.split("::").count() >= 2 && path.split("::").all(identifier)
}

/// Whether `name` is a script name: words of lowercase letters, digits,
/// and `-`, joined by `:`.
fn script_name(name: &str) -> bool {
    name.split(':').all(|word| {
        !word.is_empty()
            && word
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
    })
}

/// The records of the list `text`, or each way it departs from the list's
/// form: strict JSON holding exactly `listRevision` `"0"` and `records`;
/// each record exactly a `subject`, of exactly a `kind` it may name and an
/// `id`, and its `tests` and `commands`, at least one of them; each test
/// exactly a `crate` and a test `path`, and each command a script name; the
/// records in the report's order of their subjects, and each record's tests
/// and commands in byte order, none repeated.
pub(crate) fn read(text: &str) -> Result<Vec<Record>, Vec<String>> {
    let Some(list) = strict_json(text.as_bytes()) else {
        return Err(vec![format!("{PATH} is not strict UTF-8 JSON")]);
    };
    let mut wrong = Vec::new();
    if !closed(&list, &["listRevision", "records"])
        || list["listRevision"] != "0"
        || !list["records"].is_array()
    {
        wrong.push(format!(
            "{PATH} is not exactly listRevision \"0\" and an array of records"
        ));
    }
    let mut records = Vec::new();
    for (at, value) in list["records"].as_array().into_iter().flatten().enumerate() {
        match record(value) {
            Some(record) => records.push(record),
            None => wrong.push(format!(
                "record {at} is not a subject with its tests and commands in order"
            )),
        }
    }
    let rank = |record: &Record| {
        (
            KINDS.iter().position(|kind| *kind == record.kind),
            record.id.clone(),
        )
    };
    if !records
        .windows(2)
        .all(|pair| rank(&pair[0]) < rank(&pair[1]))
    {
        wrong.push(
            "the records are not in the report's order of their subjects, each once".to_owned(),
        );
    }
    if wrong.is_empty() {
        Ok(records)
    } else {
        Err(wrong)
    }
}

/// The record `value` holds, when it has a record's form.
fn record(value: &Value) -> Option<Record> {
    let subject = &value["subject"];
    if !closed(value, &["subject", "tests", "commands"]) || !closed(subject, &["kind", "id"]) {
        return None;
    }
    let kind = subject["kind"]
        .as_str()
        .filter(|kind| KINDS.contains(kind))?;
    let id = subject["id"].as_str()?;
    let tests = value["tests"]
        .as_array()?
        .iter()
        .map(|test| {
            let krate = test["crate"].as_str().filter(|krate| identifier(krate))?;
            let path = test["path"].as_str().filter(|path| test_path(path))?;
            closed(test, &["crate", "path"]).then(|| (krate.to_owned(), path.to_owned()))
        })
        .collect::<Option<Vec<_>>>()?;
    let commands = value["commands"]
        .as_array()?
        .iter()
        .map(|command| {
            command
                .as_str()
                .filter(|name| script_name(name))
                .map(str::to_owned)
        })
        .collect::<Option<Vec<_>>>()?;
    let ascending = tests.windows(2).all(|pair| pair[0] < pair[1])
        && commands.windows(2).all(|pair| pair[0] < pair[1]);
    (ascending && !(tests.is_empty() && commands.is_empty())).then(|| Record {
        kind: kind.to_owned(),
        id: id.to_owned(),
        tests,
        commands,
    })
}

/// Each test and script that `records` name and the repository does not
/// define, where `read` gives the text of a file by its repository-relative
/// path. A test is defined when `crates/<crate>/Cargo.toml` is the crate's
/// package and a source file of the crate, reached from `src/lib.rs`
/// through the file modules each file declares and then the file's inline
/// modules, holds the test's function under `#[test]` and not `#[ignore]`,
/// which would keep it from running. A script is defined when the root
/// `package.json` lists it among its `scripts`.
pub(crate) fn undefined(records: &[Record], read: &dyn Fn(&str) -> Option<String>) -> Vec<String> {
    let scripts = read("package.json")
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|package| {
            package["scripts"]
                .as_object()
                .map(|scripts| scripts.keys().cloned().collect::<BTreeSet<_>>())
        })
        .unwrap_or_default();
    let mut undefined = Vec::new();
    for record in records {
        let subject = format!("{}/{}", record.kind, record.id);
        for (krate, path) in &record.tests {
            if !defines(read, krate, path) {
                undefined.push(format!(
                    "{subject} names the test {krate}::{path}, which the implementation does not define"
                ));
            }
        }
        for script in &record.commands {
            if !scripts.contains(script) {
                undefined.push(format!(
                    "{subject} names the script {script}, which the repository does not define"
                ));
            }
        }
    }
    undefined
}

/// Whether the crate `krate` defines the test at `path`.
fn defines(read: &dyn Fn(&str) -> Option<String>, krate: &str, path: &str) -> bool {
    let root = format!("crates/{krate}");
    let package = read(&format!("{root}/Cargo.toml")).is_some_and(|manifest| {
        manifest
            .lines()
            .skip_while(|line| line.trim() != "[package]")
            .skip(1)
            .take_while(|line| !line.trim_start().starts_with('['))
            .any(|line| line.trim() == format!("name = \"{krate}\""))
    });
    let segments = path.split("::").collect::<Vec<_>>();
    let Some((name, modules)) = segments.split_last() else {
        return false;
    };
    let mut directory = format!("{root}/src");
    let Some(mut source) = read(&format!("{directory}/lib.rs")).filter(|_| package) else {
        return false;
    };
    let mut inline = Vec::new();
    for module in modules {
        if inline.is_empty() && declares(&source, module) {
            let file = [
                format!("{directory}/{module}.rs"),
                format!("{directory}/{module}/mod.rs"),
            ]
            .iter()
            .find_map(|file| read(file));
            let Some(file) = file else {
                return false;
            };
            source = file;
            directory = format!("{directory}/{module}");
        } else {
            inline.push(*module);
        }
    }
    tested(&source, &inline, name)
}

/// `line` without its leading whitespace and visibility.
fn unqualified(line: &str) -> &str {
    let line = line.trim();
    line.strip_prefix("pub(crate) ")
        .or_else(|| line.strip_prefix("pub(super) "))
        .or_else(|| line.strip_prefix("pub "))
        .unwrap_or(line)
}

/// Whether `source` declares the file module `module`, `mod <module>;`.
fn declares(source: &str, module: &str) -> bool {
    source
        .lines()
        .any(|line| unqualified(line) == format!("mod {module};"))
}

/// Whether `source` holds, below the inline modules `inline` opened in that
/// order, the function `name` under `#[test]` and not `#[ignore]`. The
/// attributes are the lines right above the function, an attribute that
/// spans lines included, past doc comments.
fn tested(source: &str, inline: &[&str], name: &str) -> bool {
    let lines = source.lines().map(str::trim).collect::<Vec<_>>();
    let mut from = 0;
    for module in inline {
        let opens = format!("mod {module} {{");
        match lines[from..]
            .iter()
            .position(|line| unqualified(line) == opens)
        {
            Some(at) => from += at + 1,
            None => return false,
        }
    }
    let function = format!("fn {name}(");
    let Some(at) = lines[from..]
        .iter()
        .position(|line| unqualified(line).starts_with(&function))
    else {
        return false;
    };
    let mut attributes = Vec::new();
    let mut spanning = false;
    for line in lines[from..from + at].iter().rev() {
        if spanning {
            if line.starts_with("#[") {
                attributes.push(*line);
                spanning = false;
            }
        } else if line.starts_with("#[") {
            attributes.push(*line);
        } else if line.ends_with(']') {
            spanning = true;
        } else if !line.starts_with("//") {
            break;
        }
    }
    attributes.contains(&"#[test]") && !attributes.iter().any(|line| line.starts_with("#[ignore"))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    /// A list of `records`.
    fn list(records: &str) -> String {
        format!("{{\"listRevision\": \"0\", \"records\": [{records}]}}")
    }

    /// A record of the `decision` `id` with one test and one command.
    fn decision(id: &str) -> String {
        format!(
            "{{\"subject\": {{\"kind\": \"decision\", \"id\": \"{id}\"}}, \"tests\": [{{\"crate\": \"a\", \"path\": \"m::tests::t\"}}], \"commands\": [\"c:check\"]}}"
        )
    }

    #[test]
    fn the_list_has_its_form() {
        let one = read(&list(&decision("015-001"))).unwrap();
        assert_eq!(
            one,
            [Record {
                kind: "decision".to_owned(),
                id: "015-001".to_owned(),
                tests: vec![("a".to_owned(), "m::tests::t".to_owned())],
                commands: vec!["c:check".to_owned()],
            }]
        );
        assert_eq!(
            one[0].evidence().collect::<Vec<_>>(),
            ["a::m::tests::t", "vp run c:check"]
        );
        let item = "{\"subject\": {\"kind\": \"coverage-item\", \"id\": \"015-COV-001/020\"}, \"tests\": [], \"commands\": [\"c\"]}";
        assert!(read(&list(&format!("{}, {item}", decision("015-002")))).is_ok());
        let wrong = |text: &str| read(text).unwrap_err();
        // Not strict JSON, or not the list's members.
        assert_eq!(wrong("[")[0], format!("{PATH} is not strict UTF-8 JSON"));
        assert_eq!(
            wrong("{\"listRevision\": \"0\", \"listRevision\": \"0\", \"records\": []}")[0],
            format!("{PATH} is not strict UTF-8 JSON")
        );
        for text in [
            "{\"listRevision\": \"1\", \"records\": []}",
            "{\"records\": []}",
            "{\"listRevision\": \"0\", \"records\": {}}",
            "{\"listRevision\": \"0\", \"records\": [], \"note\": \"\"}",
        ] {
            assert_eq!(
                wrong(text),
                [format!(
                    "{PATH} is not exactly listRevision \"0\" and an array of records"
                )],
                "{text}"
            );
        }
        // A record that is not a subject with its tests and commands in order.
        let one_wrong =
            ["record 0 is not a subject with its tests and commands in order".to_owned()];
        for record in [
            decision("015-001").replace("\"decision\"", "\"check\""),
            decision("015-001").replace(", \"commands\": [\"c:check\"]", ""),
            decision("015-001").replace("\"id\": \"015-001\"", "\"id\": 1"),
            decision("015-001").replace("}, \"tests\"", ", \"note\": 1}, \"tests\""),
            decision("015-001").replace("\"crate\": \"a\"", "\"crate\": \"../a\""),
            decision("015-001").replace("\"path\": \"m::tests::t\"", "\"path\": \"t\""),
            decision("015-001").replace("\"path\": \"m::tests::t\"", "\"path\": \"m::Tests::t\""),
            decision("015-001").replace("\"path\": \"m::tests::t\"", "\"path\": \"m::tEsts::t\""),
            decision("015-001").replace("\"path\": \"m::tests::t\"}", "\"path\": \"m::tests::t\", \"line\": 1}"),
            decision("015-001").replace("\"c:check\"", "\"C:check\""),
            decision("015-001").replace("\"c:check\"", "\"c::check\""),
            decision("015-001").replace("\"c:check\"", "\"b\", \"a\""),
            decision("015-001").replace("\"c:check\"", "\"a\", \"a\""),
            decision("015-001").replace(
                "{\"crate\": \"a\", \"path\": \"m::tests::t\"}",
                "{\"crate\": \"a\", \"path\": \"m::tests::u\"}, {\"crate\": \"a\", \"path\": \"m::tests::t\"}",
            ),
            decision("015-001")
                .replace("{\"crate\": \"a\", \"path\": \"m::tests::t\"}", "")
                .replace("\"c:check\"", ""),
        ] {
            assert_eq!(wrong(&list(&record)), one_wrong, "{record}");
        }
        // Records out of the report's order, or repeated.
        let order =
            ["the records are not in the report's order of their subjects, each once".to_owned()];
        assert_eq!(
            wrong(&list(&format!("{item}, {}", decision("015-002")))),
            order
        );
        assert_eq!(
            wrong(&list(&format!(
                "{}, {}",
                decision("015-002"),
                decision("015-001")
            ))),
            order
        );
        assert_eq!(
            wrong(&list(&format!(
                "{}, {}",
                decision("015-001"),
                decision("015-001")
            ))),
            order
        );
    }

    /// A repository of these files, read by path.
    fn repository(files: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let files = files
            .iter()
            .map(|(path, text)| ((*path).to_owned(), (*text).to_owned()))
            .collect::<BTreeMap<_, _>>();
        move |path: &str| files.get(path).cloned()
    }

    #[test]
    fn a_test_is_defined_where_its_crate_declares_it() {
        let read = repository(&[
            ("package.json", "{\"scripts\": {\"c:check\": \"true\"}}"),
            ("crates/a/Cargo.toml", "[package]\nname = \"a\"\n\n[[example]]\nname = \"b\"\n"),
            ("crates/a/src/lib.rs", "#[cfg(test)]\nmod m;\npub(crate) mod n;\n"),
            (
                "crates/a/src/m.rs",
                concat!(
                    "#[test]\nfn outside() {}\nfn helper() {}\n",
                    "#[cfg(test)]\nmod tests {\n",
                    "    /// One.\n    #[test]\n    fn t() {}\n\n",
                    "    #[test]\n    #[ignore = \"slow\"]\n    fn ignored() {}\n\n",
                    "    fn not_a_test() {}\n\n",
                    "    #[test]\n    #[should_panic(\n        expected = \"x\"\n    )]\n    fn spans() {}\n",
                    "}\n",
                ),
            ),
            ("crates/a/src/n/mod.rs", "mod o;\n"),
            ("crates/a/src/n/o.rs", "mod tests {\n    #[test]\n    fn t() {}\n}\n"),
            ("crates/a/src/p.rs", "mod tests {\n    #[test]\n    fn t() {}\n}\n"),
            ("crates/b/Cargo.toml", "[package]\nname = \"c\"\n"),
            ("crates/b/src/lib.rs", "mod tests {\n    #[test]\n    fn t() {}\n}\n"),
        ]);
        let record = |tests: &[(&str, &str)], commands: &[&str]| Record {
            kind: "decision".to_owned(),
            id: "015-001".to_owned(),
            tests: tests
                .iter()
                .map(|(krate, path)| ((*krate).to_owned(), (*path).to_owned()))
                .collect(),
            commands: commands.iter().map(|script| (*script).to_owned()).collect(),
        };
        // Defined: below a file module, an attribute that spans lines, a
        // file module's `mod.rs`, and a script the root package lists.
        assert!(undefined(
            &[record(
                &[
                    ("a", "m::tests::spans"),
                    ("a", "m::tests::t"),
                    ("a", "n::o::tests::t")
                ],
                &["c:check"],
            )],
            &read,
        )
        .is_empty());
        // Not defined: an ignored test, a function without `#[test]`, a
        // function outside the inline module, even under `#[test]`, a module
        // no file declares, a file module the crate does not declare, a crate
        // whose package has another name, a crate without a package, and a
        // script the root package does not list.
        for (krate, path) in [
            ("a", "m::tests::ignored"),
            ("a", "m::tests::not_a_test"),
            ("a", "m::tests::helper"),
            ("a", "m::tests::outside"),
            ("a", "m::other::t"),
            ("a", "p::tests::t"),
            ("b", "tests::t"),
            ("d", "tests::t"),
        ] {
            assert_eq!(
                undefined(&[record(&[(krate, path)], &[])], &read),
                [format!(
                    "decision/015-001 names the test {krate}::{path}, which the implementation does not define"
                )],
                "{krate}::{path}"
            );
        }
        assert_eq!(
            undefined(&[record(&[], &["c:test"])], &read),
            ["decision/015-001 names the script c:test, which the repository does not define"]
        );
    }

    #[test]
    fn the_committed_list_names_what_the_repository_defines() {
        let records = read(include_str!(
            "../../conformance/implementation-evidence-v0.json"
        ))
        .unwrap();
        let repository = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let read = |path: &str| std::fs::read_to_string(repository.join(path)).ok();
        assert_eq!(undefined(&records, &read), Vec::<String>::new());
    }
}
