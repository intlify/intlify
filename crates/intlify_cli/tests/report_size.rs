// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! What the commands write for a reader of a project with more in it than one
//! takes in at once: no more than there is room for, with the counts of the
//! JSON document, and with the commands that list all of it.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

use serde_json::Value;

mod common;

/// How many bytes a command writes for a reader at most, and how many one that
/// fails does.
const MOST: usize = 16_000;
const FAILED: usize = 9_500;

/// How many diagnostics of each kind there are, by its code.
type Counts = BTreeMap<String, usize>;

/// What the words after `intlify` in `line` write in `dir`, as one text.
fn told(dir: &Path, line: &str) -> String {
    let result = intlify_cli::run(line.split(' '), dir);
    let text = result.stdout + &result.stderr;
    let most = if result.exit_code == 0 { MOST } else { FAILED };
    assert!(text.len() <= most, "{line}: {} bytes", text.len());
    text
}

/// The document that the status writes, whether something stops it or not.
fn document(dir: &Path) -> Value {
    let result = intlify_cli::run(["status", "--json"], dir);
    let text = if result.exit_code == 0 {
        result.stdout
    } else {
        result.stderr
    };
    serde_json::from_str(&text).unwrap()
}

/// The words of the command that `text` names after `when`.
fn next(text: &str, when: &str) -> Option<String> {
    let (_, after) = text.split_once(&format!("{when}, run:\n    intlify "))?;
    Some(after.lines().next().unwrap().to_owned())
}

/// A unit that writes `values` values to the page, `texts` texts no one has
/// decided about, and `markup` texts in markup.
fn unit(values: usize, texts: usize, markup: usize) -> String {
    let mut unit =
        "export function render(view: HTMLElement): string[] {\n  const heading = document.querySelector('h1')!\n"
            .to_owned();
    for n in 0..values {
        let _ = writeln!(unit, "  heading.textContent = value{n}()");
    }
    for n in 0..markup {
        let _ = writeln!(unit, "  const part{n} = '<b>Part {n}</b>'");
    }
    unit.push_str("  return [\n");
    for n in 0..texts {
        let _ = writeln!(unit, "    'Text {n}',");
    }
    unit.push_str("  ]\n}\n");
    unit
}

/// A project that names `units`, each with what [`unit`] writes, and whose
/// page has a title.
fn project(units: &[(&str, usize, usize, usize)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (path, values, texts, markup) in units {
        common::write(&dir.path().join(path), &unit(*values, *texts, *markup));
    }
    common::write(
        &dir.path().join("index.html"),
        "<title>Inbox</title>\n<script type=\"module\" src=\"/src/app.ts\"></script>\n",
    );
    told(
        dir.path(),
        "init --project mail --target-locale ja --no-agents",
    );
    dir
}

/// A project with a long list of each sort: a file that has more than fits,
/// one with a few of each kind, and many with a little.
fn large(values: usize) -> tempfile::TempDir {
    let small: Vec<String> = (0..60).map(|n| format!("src/parts/{n:02}.ts")).collect();
    let mut units = vec![
        ("src/app.ts", values * 16, 9, 0),
        ("src/texts.ts", 0, 1_100, 400),
        ("src/view.ts", values, 30, 7),
    ];
    units.extend(small.iter().enumerate().map(|(n, path)| {
        let path = path.as_str();
        (path, if n % 7 == 0 { values } else { 0 }, n % 5 + 1, n % 2)
    }));
    project(&units)
}

/// What a report lists of the diagnostics of one sort.
#[derive(Default)]
struct Listed {
    /// How many of each kind it says there are.
    counts: Counts,
    /// The places it lists, each after its kind.
    places: Vec<(String, String)>,
}

/// What `text` lists of the diagnostics below the line that starts with
/// `headline`.
fn listed(text: &str, headline: &str) -> Listed {
    let mut found = Listed::default();
    let below = text.lines().skip_while(|line| !line.starts_with(headline));
    let mut code = String::new();
    let mut counted = false;
    for line in below.skip(1).take_while(|line| !line.is_empty()) {
        if let Some(place) = line.strip_prefix("    ") {
            let place = place.split("  ").next().unwrap();
            found.places.push((code.clone(), place.to_owned()));
            if !counted {
                *found.counts.entry(code.clone()).or_default() += 1;
            }
        } else if let Some((count, _)) = line.trim_start().split_once(" places in ") {
            found.counts.insert(code.clone(), count.parse().unwrap());
            counted = true;
        } else if !line.starts_with("  fix: ") && !line.starts_with("  and ") {
            line.trim_start()
                .split_once(": ")
                .unwrap()
                .0
                .clone_into(&mut code);
            counted = false;
        }
    }
    found
}

/// The diagnostics of `document` under `key`: how many of each kind it says
/// there are, and each place after its kind.
fn documented(document: &Value, key: &str) -> Listed {
    let mut found = Listed::default();
    for kind in document[key].as_array().unwrap() {
        let code = kind["reason"].as_str().unwrap();
        let count = usize::try_from(kind["count"].as_u64().unwrap()).unwrap();
        found.counts.insert(code.to_owned(), count);
        for place in kind["places"].as_array().unwrap() {
            let at = format!(
                "{}:{}:{}",
                place["path"].as_str().unwrap(),
                place["line"],
                place["column"]
            );
            found.places.push((code.to_owned(), at));
        }
    }
    found
}

/// How many of each sort `text` says each file has, and those it does not
/// name together.
fn files(text: &str) -> (BTreeMap<String, [usize; 2]>, [usize; 2]) {
    let counts = |said: &str| {
        let mut counts = [0; 2];
        for part in said.split(", ") {
            let (count, noun) = part.split_once(' ').unwrap();
            counts[usize::from(noun.starts_with("warning"))] = count.parse().unwrap();
        }
        counts
    };
    let below = text
        .lines()
        .skip_while(|line| !line.starts_with("Files to settle first, by "));
    let (mut named, mut others) = (BTreeMap::new(), [0; 2]);
    for line in below.skip(1).take_while(|line| !line.is_empty()) {
        if let Some((_, said)) = line.split_once(" more files: ") {
            others = counts(said);
        } else {
            let (path, said) = line.trim_start().split_once("  ").unwrap();
            named.insert(path.to_owned(), counts(said));
        }
    }
    (named, others)
}

/// The place of each diagnostic that `line` and the commands it names to go
/// on list, after its kind.
fn pages(dir: &Path, line: &str) -> Vec<(String, String)> {
    let mut places = Vec::new();
    let mut line = line.to_owned();
    loop {
        let text = told(dir, &line);
        for headline in ["Error: ", "Warning: "] {
            places.extend(listed(&text, headline).places);
        }
        match next(&text, "To go on from there") {
            Some(on) => line = on,
            None => return places,
        }
    }
}

/// Whether what the status says of the project in `dir`, and each command it
/// names leads to, is what the document of it holds.
fn agrees(dir: &Path) {
    let document = document(dir);
    let issues = documented(&document, "issues");
    let warnings = documented(&document, "warnings");
    let summary = told(dir, "status");
    assert_eq!(listed(&summary, "Error: ").counts, issues.counts);
    assert_eq!(listed(&summary, "Warning: ").counts, warnings.counts);

    // Each file has as many as it is said to have, and the others the rest.
    let mut held: BTreeMap<String, [usize; 2]> = BTreeMap::new();
    for (sort, found) in [&issues, &warnings].into_iter().enumerate() {
        for (_, place) in &found.places {
            let path = place.rsplitn(3, ':').last().unwrap();
            held.entry(path.to_owned()).or_default()[sort] += 1;
        }
    }
    let (named, others) = files(&summary);
    let mut rest = [0; 2];
    for (path, counts) in &held {
        match named.get(path) {
            Some(said) => assert_eq!(said, counts, "{path}"),
            None => rest = [rest[0] + counts[0], rest[1] + counts[1]],
        }
    }
    assert_eq!(rest, others);

    // File after file, each place is listed once.
    let mut places = Vec::new();
    for path in held.keys() {
        let line = format!("status --path {path}");
        let text = told(dir, &line);
        if text.contains("; the first ") {
            let kinds = [&issues, &warnings]
                .into_iter()
                .flat_map(|sort| sort.counts.keys());
            for kind in kinds {
                places.extend(pages(dir, &format!("{line} --kind {kind}")));
            }
        } else {
            places.extend(pages(dir, &line));
        }
    }
    let mut each = [issues.places, warnings.places].concat();
    places.sort();
    each.sort();
    assert_eq!(places, each);
}

#[test]
fn what_stops_a_large_project_is_counted_and_listed_as_in_its_document() {
    let dir = large(40);
    let summary = told(dir.path(), "status");
    assert!(summary.starts_with("Error: "), "{summary}");
    agrees(dir.path());
}

#[test]
fn what_a_large_project_warns_of_is_counted_and_listed_as_in_its_document() {
    let dir = large(0);
    let document = document(dir.path());
    assert_eq!(document["issues"], Value::Null);
    let summary = told(dir.path(), "status");
    let warnings = documented(&document, "warnings");
    assert_eq!(listed(&summary, "Warning: ").counts, warnings.counts);
    for (kind, count) in &warnings.counts {
        let places = pages(dir.path(), &format!("status --kind {kind}"));
        assert_eq!(places.len(), *count, "{kind}");
    }
}

/// The command a report names lists what it left out, whichever it names.
#[test]
fn each_command_a_large_project_is_told_to_run_next_lists_more() {
    let dir = large(40);
    let mut line = "status".to_owned();
    let mut lines = Vec::new();
    while let Some(more) = [
        "To list what is left in the first file to settle",
        "To list what is left in the first 2 files to settle",
        "To list each sink-value-dynamic in the first file to settle",
        "To list each sink-value-dynamic there",
        "To go on from there",
    ]
    .iter()
    .find_map(|when| next(&told(dir.path(), &line), when))
    {
        assert!(!lines.contains(&more), "{more} again after {lines:?}");
        lines.push(more.clone());
        line = more;
    }
    let first = "status --path src/app.ts --kind sink-value-dynamic";
    assert_eq!(lines[0], first);
    assert!(
        lines[1].starts_with(&format!("{first} --next ")),
        "{lines:?}"
    );
    let last = told(dir.path(), &line);
    assert!(last.contains("  and "), "{last}");
}

#[test]
fn every_command_a_large_project_stops_keeps_within_what_a_reader_takes_in() {
    let dir = large(40);
    for line in [
        "registry update",
        "sync",
        "import",
        "status --check",
        "status --kept",
        "status --unasked",
        "status --path src",
        "status --path src/parts",
    ] {
        told(dir.path(), line);
    }
}
