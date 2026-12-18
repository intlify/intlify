// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Guarantees checked against what a build is made of rather than what it
//! produces.
//!
//! A build reads the inputs a project pins and reaches no remote service, and
//! the stages every host shares know no host language and no target. Neither
//! is a property one run can show, so these tests look at the dependencies
//! the crates declare and the lock file records.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// Crates through which a program reaches a network: HTTP clients and
/// servers, TLS, and asynchronous runtimes with their sockets. A build that
/// linked one could ask a remote service for a translation while it builds.
/// The list names the common ones; it cannot name every crate that opens a
/// socket.
const NETWORK: &[&str] = &[
    "actix-web",
    "async-std",
    "attohttpc",
    "axum",
    "curl",
    "curl-sys",
    "h2",
    "h3",
    "hickory-resolver",
    "http",
    "hyper",
    "hyper-util",
    "isahc",
    "minreq",
    "mio",
    "native-tls",
    "openssl",
    "openssl-sys",
    "quinn",
    "reqwest",
    "rustls",
    "smol",
    "socket2",
    "surf",
    "tokio",
    "tonic",
    "trust-dns-resolver",
    "tungstenite",
    "ureq",
    "warp",
];

/// The stages every host language and every target share: the MF2 parser,
/// the shared JSON forms, authoring semantics, persistent identity and its
/// local host, requirement planning, the execution profile, the Store, and
/// synchronization.
const SHARED_STAGES: &[&str] = &[
    "ox_mf2_parser",
    "intlify_shared_json",
    "intlify_authoring",
    "intlify_authoring_identity",
    "intlify_local_host",
    "intlify_planning",
    "intlify_execution",
    "intlify_store",
    "intlify_sync",
];

/// Crates that read one host language, generate for one target, or put the
/// stages together for one of each.
const HOST_AND_TARGET: &[&str] = &[
    "intlify_authoring_js",
    "intlify_napi",
    "intlify_producer_js",
    "intlify_target_web",
    "intlify_workflow",
];

/// What the name of every crate of the JavaScript and TypeScript parser
/// starts with.
const HOST_PARSER: &str = "oxc";

/// Every package a lock file records, with the names it depends on.
fn locked_packages(lock: &str) -> BTreeMap<String, BTreeSet<String>> {
    let mut packages: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for block in lock.split("[[package]]").skip(1) {
        let mut name = None;
        let mut dependencies = BTreeSet::new();
        let mut in_dependencies = false;
        for line in block.lines() {
            let line = line.trim();
            if let Some(value) = line.strip_prefix("name = ") {
                name = Some(value.trim_matches('"').to_owned());
            } else if line.starts_with("dependencies = [") {
                in_dependencies = !line.ends_with(']');
            } else if in_dependencies && line == "]" {
                in_dependencies = false;
            } else if in_dependencies {
                // An entry is `"name"`, or `"name version"` when the lock holds
                // several versions of one crate.
                let entry = line.trim_end_matches(',').trim_matches('"');
                let dependency = entry.split(' ').next().unwrap_or(entry);
                dependencies.insert(dependency.to_owned());
            }
        }
        if let Some(name) = name {
            packages.entry(name).or_default().extend(dependencies);
        }
    }
    packages
}

/// Each character of `text` with its byte position, and whether it stands
/// outside a quoted string. A quote counts as inside. A basic string
/// (`"..."`) may escape its quote with a backslash; a literal string
/// (`'...'`) may not.
fn characters(text: &str) -> Vec<(usize, char, bool)> {
    let mut found = Vec::new();
    let mut quote = None;
    let mut escaped = false;
    for (index, character) in text.char_indices() {
        let outside = quote.is_none() && character != '"' && character != '\'';
        match quote {
            None if character == '"' || character == '\'' => quote = Some(character),
            Some(_) if escaped => escaped = false,
            Some('"') if character == '\\' => escaped = true,
            Some(open) if character == open => quote = None,
            _ => {}
        }
        found.push((index, character, outside));
    }
    found
}

/// The position of the first `wanted` outside a quoted string.
fn find_outside(text: &str, wanted: char) -> Option<usize> {
    characters(text)
        .into_iter()
        .find(|&(_, character, outside)| outside && character == wanted)
        .map(|(index, _, _)| index)
}

/// A line without its comment, which a `#` outside a quoted string opens.
fn without_comment(line: &str) -> &str {
    find_outside(line, '#').map_or(line, |index| &line[..index])
}

/// A part of a key or of a table's name, without its spacing and quotes.
fn unquote(part: &str) -> String {
    let part = part.trim();
    for quote in ['"', '\''] {
        if let Some(inner) = part
            .strip_prefix(quote)
            .and_then(|rest| rest.strip_suffix(quote))
        {
            return inner.to_owned();
        }
    }
    part.to_owned()
}

/// The parts of a dotted key or of a table's name. `a.'b.c'.d` has three
/// parts, and `"a.b"` one.
fn key_path(key: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut start = 0;
    for (index, character, outside) in characters(key) {
        if outside && character == '.' {
            parts.push(unquote(&key[start..index]));
            start = index + 1;
        }
    }
    parts.push(unquote(&key[start..]));
    parts
}

/// What a value says once its quoted strings and spacing are left out:
/// `{ path = "../a[", optional = true }` reads `{path=,optional=true}`.
fn skeleton(value: &str) -> String {
    characters(value)
        .into_iter()
        .filter(|&(_, character, outside)| outside && !character.is_whitespace())
        .map(|(_, character, _)| character)
        .collect()
}

/// A value without the spacing outside its quoted strings.
fn compact(value: &str) -> String {
    characters(value)
        .into_iter()
        .filter(|&(_, character, outside)| !(outside && character.is_whitespace()))
        .map(|(_, character, _)| character)
        .collect()
}

/// Whether every bracket and brace a value opens outside its strings is
/// closed.
fn is_whole(value: &str) -> bool {
    let value = skeleton(value);
    value.matches('{').count() == value.matches('}').count()
        && value.matches('[').count() == value.matches(']').count()
}

/// One key of a manifest, with the table it stands in and its value.
struct Entry {
    table: Vec<String>,
    key: Vec<String>,
    value: String,
}

/// Every key of a manifest, with the table it stands in. A value runs on
/// over the following lines until its brackets close. A multi-line string
/// is refused, since a reading line by line would misread it.
fn manifest_entries(manifest: &str) -> Vec<Entry> {
    assert!(
        !manifest.contains("\"\"\"") && !manifest.contains("'''"),
        "a manifest with a multi-line string"
    );
    let mut entries = Vec::new();
    let mut table = Vec::new();
    let mut open: Option<Entry> = None;
    for line in manifest.lines() {
        let line = without_comment(line).trim();
        if let Some(entry) = open.as_mut() {
            entry.value.push(' ');
            entry.value.push_str(line);
        } else if line.starts_with('[') {
            // `[[bench]]` opens a table as `[bench]` does.
            table = key_path(line.trim_start_matches('[').trim_end_matches(']'));
        } else if !line.is_empty() {
            let index =
                find_outside(line, '=').unwrap_or_else(|| panic!("a key without a value: {line}"));
            open = Some(Entry {
                table: table.clone(),
                key: key_path(&line[..index]),
                value: line[index + 1..].trim().to_owned(),
            });
        }
        if open.as_ref().is_some_and(|entry| is_whole(&entry.value)) {
            entries.extend(open.take());
        }
    }
    assert!(open.is_none(), "a value that never closes");
    entries
}

/// Whether a table holds dependencies of every ordinary build:
/// `[dependencies]`, or `[target.<cfg>.dependencies]`.
fn is_ordinary_table(table: &[String]) -> bool {
    match table {
        [name] => name == "dependencies",
        [target, _, name] => target == "target" && name == "dependencies",
        _ => false,
    }
}

/// The keys an inline table sets, each with what follows its `=`, from a
/// value's skeleton.
fn inline_keys(skeleton: &str) -> impl Iterator<Item = &str> {
    skeleton.split(['{', ',', '}'])
}

/// What a manifest declares as a dependency of every ordinary build: the
/// keys of `[dependencies]` and of `[target.<cfg>.dependencies]` that are
/// not optional. A development or build dependency is not one. A form this
/// reading would follow wrongly is refused rather than skipped.
fn ordinary_dependencies(manifest: &str) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for entry in manifest_entries(manifest) {
        // A dependency with a table of its own keeps its `optional` there,
        // apart from its name.
        if let Some((_, outer)) = entry.table.split_last() {
            assert!(
                !is_ordinary_table(outer),
                "a dependency with a table of its own: [{}]",
                entry.table.join(".")
            );
        }
        if !is_ordinary_table(&entry.table) {
            continue;
        }
        let name = match entry.key.as_slice() {
            [name] => name,
            // `name.workspace = true` takes the dependency as the workspace
            // declares it.
            [name, inherited] if inherited == "workspace" => name,
            key => panic!("a dependency written with a dotted key: {}", key.join(".")),
        };
        let value = skeleton(&entry.value);
        // The lock names a renamed dependency by its package, not by the
        // name a manifest gives it.
        assert!(
            !inline_keys(&value).any(|key| key.starts_with("package=")),
            "{name} is renamed"
        );
        if !inline_keys(&value).any(|key| key == "optional=true") {
            names.insert(name.clone());
        }
    }
    names
}

/// The name a manifest gives its package.
fn package_name(manifest: &str) -> String {
    manifest_entries(manifest)
        .into_iter()
        .find(|entry| entry.table == ["package"] && entry.key == ["name"])
        .map(|entry| unquote(&entry.value))
        .expect("a package with a name")
}

/// Every name reached from `root` by following `next`, `root` included.
fn reachable_from(root: &str, next: impl Fn(&str) -> BTreeSet<String>) -> BTreeSet<String> {
    let mut reached = BTreeSet::new();
    let mut pending = vec![root.to_owned()];
    while let Some(name) = pending.pop() {
        if reached.insert(name.clone()) {
            pending.extend(next(&name));
        }
    }
    reached
}

/// The crates of [`NETWORK`] among `linked`.
fn network_crates(linked: &BTreeSet<String>) -> Vec<&'static str> {
    NETWORK
        .iter()
        .copied()
        .filter(|name| linked.contains(*name))
        .collect()
}

/// The names among `reached` that belong to a host parser, a host, or a
/// target.
fn hosts_and_targets(reached: &BTreeSet<String>) -> Vec<&str> {
    reached
        .iter()
        .map(String::as_str)
        .filter(|name| name.starts_with(HOST_PARSER) || HOST_AND_TARGET.contains(name))
        .collect()
}

/// The features a manifest's `[features]` table turns on by default, read
/// whole and without the spacing outside its strings.
fn default_features(manifest: &str) -> Option<String> {
    manifest_entries(manifest)
        .into_iter()
        .find(|entry| entry.table == ["features"] && entry.key == ["default"])
        .map(|entry| compact(&entry.value))
}

/// The packages the workspace's lock file records.
fn workspace_lock() -> BTreeMap<String, BTreeSet<String>> {
    let lock =
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Cargo.lock"))
            .expect("the workspace lock file");
    locked_packages(&lock)
}

/// Every crate of the workspace by name, with its manifest.
fn workspace_manifests() -> BTreeMap<String, String> {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut manifests = BTreeMap::new();
    for entry in std::fs::read_dir(crates).expect("the directory of the crates") {
        let manifest = entry.expect("a directory entry").path().join("Cargo.toml");
        if manifest.is_file() {
            let text = std::fs::read_to_string(&manifest).expect("a readable manifest");
            manifests.insert(package_name(&text), text);
        }
    }
    manifests
}

#[test]
fn no_crate_that_reaches_a_network_is_among_what_the_build_binding_depends_on() {
    // The binding is what a build integration loads, so what it links is all
    // a build can do. The lock records development and optional dependencies
    // too, so the walk covers more than an ordinary build links.
    let packages = workspace_lock();
    let linked = reachable_from("intlify_napi", |name| {
        packages.get(name).cloned().unwrap_or_default()
    });
    // The walk really followed the tree: this crate, the host's parser and
    // the binding's interface to its caller are in it.
    for expected in ["intlify_workflow", "oxc_parser", "napi"] {
        assert!(linked.contains(expected), "{expected} was not reached");
    }
    assert_eq!(
        network_crates(&linked),
        Vec::<&str>::new(),
        "the build binding depends on a crate that reaches a network"
    );
}

#[test]
fn no_stage_every_host_shares_depends_on_a_host_parser_a_host_or_a_target() {
    let packages = workspace_lock();
    let manifests = workspace_manifests();
    // A crate of the workspace is followed through what its manifest
    // declares for every build. Any other package is followed through the
    // lock, which records what any of its features may ask for.
    let ordinary = |name: &str| match manifests.get(name) {
        Some(manifest) => ordinary_dependencies(manifest),
        None => packages.get(name).cloned().unwrap_or_default(),
    };
    for stage in SHARED_STAGES {
        assert!(
            manifests.contains_key(*stage),
            "{stage} is no crate of the workspace"
        );
        assert_eq!(
            hosts_and_targets(&reachable_from(stage, ordinary)),
            Vec::<&str>::new(),
            "{stage} depends on a host parser, a host, or a target"
        );
    }
    // The same walk does see a host parser, a host and a target where they
    // belong, and reaches every stage from the crate that puts them together.
    assert!(reachable_from("intlify_authoring_js", ordinary).contains("oxc_parser"));
    let workflow = reachable_from("intlify_workflow", ordinary);
    for expected in ["intlify_authoring_js", "intlify_target_web"]
        .iter()
        .chain(SHARED_STAGES)
    {
        assert!(workflow.contains(*expected), "{expected} was not reached");
    }
}

#[test]
fn no_stage_every_host_shares_turns_a_feature_on_by_default() {
    // An optional dependency stays out of an ordinary build only while no
    // default feature asks for it.
    let manifests = workspace_manifests();
    for stage in SHARED_STAGES {
        let manifest = manifests
            .get(*stage)
            .unwrap_or_else(|| panic!("{stage} is no crate of the workspace"));
        let default = default_features(manifest);
        assert!(
            matches!(default.as_deref(), None | Some("[]")),
            "{stage} turns {default:?} on by default"
        );
    }
}

#[test]
fn a_crate_that_reaches_a_network_is_found_among_the_linked() {
    let linked = BTreeSet::from(["serde".to_owned(), "ureq".to_owned(), "tokio".to_owned()]);
    assert_eq!(network_crates(&linked), ["tokio", "ureq"]);
}

#[test]
fn a_host_parser_a_host_and_a_target_are_found_among_the_reached() {
    let reached = BTreeSet::from([
        "intlify_planning".to_owned(),
        "intlify_target_web".to_owned(),
        "intlify_workflow".to_owned(),
        "oxc_span".to_owned(),
        "serde".to_owned(),
    ]);
    assert_eq!(
        hosts_and_targets(&reached),
        ["intlify_target_web", "intlify_workflow", "oxc_span"]
    );
}

#[test]
fn the_parser_of_messages_is_no_host_parser() {
    // Its name starts almost as the host parser's crates do.
    let reached = BTreeSet::from(["ox_mf2_parser".to_owned()]);
    assert_eq!(hosts_and_targets(&reached), Vec::<&str>::new());
}

#[test]
fn a_manifest_without_default_features_turns_none_on() {
    assert_eq!(default_features("[features]\nmeasure = []\n"), None);
    assert_eq!(
        default_features("[dependencies]\na = { version = \"1\", default-features = false }\n"),
        None
    );
}

#[test]
fn default_features_are_read_whole_without_their_spacing() {
    assert_eq!(
        default_features("[features]\ndefault = [ ]\n").as_deref(),
        Some("[]")
    );
    assert_eq!(
        default_features("[features]\ndefault = [\n  \"measure\", # kept\n]\n").as_deref(),
        Some("[\"measure\",]")
    );
}

#[test]
fn default_features_are_read_only_from_the_features_table() {
    let manifest = concat!(
        "[package.metadata.example]\ndefault = []\n\n",
        "[features]\ndefault = [\"digest\"]\n",
    );
    assert_eq!(default_features(manifest).as_deref(), Some("[\"digest\"]"));
}

#[test]
fn a_lock_lists_each_package_with_the_names_it_depends_on() {
    let lock = concat!(
        "version = 4\n\n",
        "[[package]]\nname = \"a\"\nversion = \"1.0.0\"\n",
        "dependencies = [\n \"b\",\n \"c 2.0.0\",\n]\n\n",
        "[[package]]\nname = \"b\"\nversion = \"1.0.0\"\n\n",
        "[[package]]\nname = \"c\"\nversion = \"1.0.0\"\n\n",
        "[[package]]\nname = \"c\"\nversion = \"2.0.0\"\ndependencies = [\n \"d\",\n]\n",
    );
    let packages = locked_packages(lock);
    assert_eq!(
        packages.get("a"),
        Some(&BTreeSet::from(["b".to_owned(), "c".to_owned()]))
    );
    assert_eq!(packages.get("b"), Some(&BTreeSet::new()));
    // Two versions of one crate are one name with what either depends on.
    assert_eq!(packages.get("c"), Some(&BTreeSet::from(["d".to_owned()])));
}

#[test]
fn the_walk_reaches_a_package_through_another_and_ends_on_a_cycle() {
    let edges = BTreeMap::from([("a", vec!["b"]), ("b", vec!["c", "a"]), ("d", vec!["e"])]);
    let reached = reachable_from("a", |name| {
        edges
            .get(name)
            .into_iter()
            .flatten()
            .map(|next| (*next).to_owned())
            .collect()
    });
    assert_eq!(
        reached,
        BTreeSet::from(["a".to_owned(), "b".to_owned(), "c".to_owned()])
    );
}

#[test]
fn an_optional_dependency_is_not_one_of_every_ordinary_build() {
    let manifest = concat!(
        "[dependencies]\n",
        "kept = { path = \"../kept\" }\n",
        "plain = \"1\"\n",
        "shared.workspace = true\n",
        "left = { path = \"../left\", optional = true }\n",
        "first = { optional = true, path = \"../first\" }\n",
        "spaced = { version = \"1\", optional=true }\n",
    );
    assert_eq!(
        ordinary_dependencies(manifest),
        BTreeSet::from(["kept".to_owned(), "plain".to_owned(), "shared".to_owned()])
    );
}

#[test]
fn a_development_or_a_build_dependency_is_not_one_of_every_ordinary_build() {
    let manifest = concat!(
        "[package]\nname = \"a\"\n\n",
        "[dependencies]\nkept = \"1\"\n\n",
        "[dev-dependencies]\ntested = \"1\"\n\n",
        "[build-dependencies]\nbuilt = \"1\"\n\n",
        "[features]\ndefault = []\n",
    );
    assert_eq!(
        ordinary_dependencies(manifest),
        BTreeSet::from(["kept".to_owned()])
    );
}

#[test]
fn a_dependency_of_one_platform_is_one_of_an_ordinary_build() {
    let manifest = concat!(
        "[dependencies]\nkept = \"1\"\n\n",
        "[target.'cfg(any(target_os = \"linux\", target_os = \"macos\"))'.dependencies]\n",
        "native = \"1\"\n\n",
        "[target.'cfg(unix)'.dev-dependencies]\ntested = \"1\"\n",
    );
    assert_eq!(
        ordinary_dependencies(manifest),
        BTreeSet::from(["kept".to_owned(), "native".to_owned()])
    );
}

#[test]
fn a_dependency_written_over_several_lines_is_read_whole() {
    let manifest = concat!(
        "[dependencies]\n",
        "wide = { path = \"../wide\", features = [\n",
        "  # A comment with a bracket [ that opens nothing.\n",
        "  \"one\",\n",
        "  \"two\"\n",
        "], optional = true }\n",
        "kept = { path = \"../kept\", features = [\n  \"one\"\n] }\n",
        "after = \"1\"\n",
    );
    assert_eq!(
        ordinary_dependencies(manifest),
        BTreeSet::from(["after".to_owned(), "kept".to_owned()])
    );
}

#[test]
fn a_dotted_name_splits_only_outside_its_quotes() {
    assert_eq!(
        key_path("target . 'cfg(a = \"1.0\")' . \"dependencies\""),
        ["target", "cfg(a = \"1.0\")", "dependencies"]
    );
}

#[test]
fn a_comment_is_no_part_of_a_value() {
    let manifest = concat!(
        "[dependencies]\n",
        "a = \"1\" # [\n",
        "b = \"1\" # ]\n",
        "c = { path = \"../c\" } # optional = true\n",
    );
    assert_eq!(
        ordinary_dependencies(manifest),
        BTreeSet::from(["a".to_owned(), "b".to_owned(), "c".to_owned()])
    );
}

#[test]
fn a_string_may_hold_a_hash_brackets_a_quote_or_a_key() {
    let manifest = concat!(
        "[dependencies]\n",
        "a = { git = \"https://example.com/a#main\", optional = true }\n",
        "b = { path = \"../b[\" }\n",
        "c = { path = '../c#' }\n",
        "d = { path = \"../d,optional=true\" }\n",
        "e = { features = [\"x\\\"]\"] }\n",
        "f = \"1\"\n",
    );
    assert_eq!(
        ordinary_dependencies(manifest),
        BTreeSet::from(["b", "c", "d", "e", "f"].map(str::to_owned))
    );
}

#[test]
fn a_table_name_is_read_with_its_spacing_quotes_and_comment() {
    let manifest = concat!(
        "[ \"dependencies\" ] # every build\n",
        "a = \"1\"\n\n",
        "[ target . 'cfg(unix)' . dependencies ] # one platform\n",
        "b = \"1\"\n",
    );
    assert_eq!(
        ordinary_dependencies(manifest),
        BTreeSet::from(["a".to_owned(), "b".to_owned()])
    );
}

#[test]
fn a_quoted_key_names_the_dependency_it_quotes() {
    let manifest = concat!(
        "[dependencies]\n",
        "\"a\" = \"1\"\n",
        "'b' = { path = \"../b\" }\n",
        "\"c\".workspace = true\n",
    );
    assert_eq!(
        ordinary_dependencies(manifest),
        BTreeSet::from(["a".to_owned(), "b".to_owned(), "c".to_owned()])
    );
}

#[test]
#[should_panic(expected = "a dependency with a table of its own")]
fn a_dependency_with_a_table_of_its_own_is_refused() {
    ordinary_dependencies("[dependencies.hidden]\npath = \"../hidden\"\noptional = true\n");
}

#[test]
#[should_panic(expected = "a dependency with a table of its own")]
fn a_dependency_of_one_platform_with_a_table_of_its_own_is_refused() {
    ordinary_dependencies("[target.'cfg(unix)'.dependencies.oxc_parser]\nworkspace = true\n");
}

#[test]
#[should_panic(expected = "is renamed")]
fn a_renamed_dependency_is_refused() {
    ordinary_dependencies("[dependencies]\nalias = { version = \"1\", package = \"real\" }\n");
}

#[test]
#[should_panic(expected = "a dependency written with a dotted key")]
fn a_dependency_written_with_a_dotted_key_is_refused() {
    ordinary_dependencies("[dependencies]\nparser.package = \"oxc_parser\"\n");
}

#[test]
#[should_panic(expected = "a value that never closes")]
fn a_value_that_never_closes_is_refused() {
    ordinary_dependencies("[dependencies]\nopen = { path = \"../open\", features = [\n");
}

#[test]
#[should_panic(expected = "a key without a value")]
fn a_key_without_a_value_is_refused() {
    ordinary_dependencies("[dependencies]\nbare\n");
}

#[test]
#[should_panic(expected = "a manifest with a multi-line string")]
fn a_manifest_with_a_multi_line_string_is_refused() {
    ordinary_dependencies("[package]\ndescription = \"\"\"\nmany\nlines\n\"\"\"\n");
}

#[test]
fn a_manifest_names_its_package() {
    let manifest = "[lib]\nname = \"other\"\n\n[package]\nname = \"real\"\nversion = \"1\"\n";
    assert_eq!(package_name(manifest), "real");
}
