// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Which source unit an import between units names.
//!
//! Only a relative specifier, one that starts with `./` or `../`, is
//! followed, and it is resolved against the importing unit's directory as
//! Vite resolves it by default: the path as written, then, from a TypeScript
//! unit, a `.js` or `.mjs` file read as its `.ts` or `.mts` source, then the
//! path with each unit extension added in Vite's order, `.mjs`, `.js`,
//! `.mts`, `.ts`, and last the directory's `index` with each of them. The
//! first that is a unit is the one imported. A specifier that is not
//! relative, one with a query, and one that leaves the project root name no
//! unit, so the command line and the bundler read the same imports without
//! asking the bundler. A `#` is a part of the path, as it is to Vite.

use std::collections::BTreeSet;
use std::path::Path;

use intlify_target_web::NamedFiles;

use crate::names::composed;
use crate::sources::kind_of;

/// The extensions a unit may have, in the order Vite tries them.
const EXTENSIONS: [&str; 4] = [".mjs", ".js", ".mts", ".ts"];

/// The unit among `units` that `specifier`, imported by the unit `importer`,
/// names, when it names one. Units are named by their paths below the project
/// root, as [`unit_of`](crate::sources::unit_of) spells them, and a specifier
/// may spell the same path in another way.
#[must_use]
pub fn resolve_unit(importer: &str, specifier: &str, units: &BTreeSet<String>) -> Option<String> {
    if !(specifier.starts_with("./") || specifier.starts_with("../")) || specifier.contains('?') {
        return None;
    }
    let directory = importer
        .rsplit_once('/')
        .map_or("", |(directory, _)| directory);
    let path = joined(directory, &composed(specifier))?;
    // Extensions are compared as the units' kinds are told apart.
    let typescript = matches!(
        Path::new(importer)
            .extension()
            .and_then(|extension| extension.to_str()),
        Some("ts" | "mts")
    );
    candidates(&path, typescript)
        .into_iter()
        .find(|candidate| units.contains(candidate))
}

/// The files the module at `path` names, by its imports and by URLs, `code`
/// being what its file holds. One that is no unit, or does not parse, is said
/// to name none.
#[must_use]
pub fn named_files(path: &str, code: &str) -> NamedFiles {
    let (_, name) = path.rsplit_once('/').unwrap_or(("", path));
    kind_of(name)
        .and_then(|kind| NamedFiles::of(code, kind.grammar().source_type()).ok())
        .unwrap_or_default()
}

/// `specifier` read from `directory`, with `.` and `..` resolved, or nothing
/// when it climbs above the project root.
fn joined(directory: &str, specifier: &str) -> Option<String> {
    let mut segments: Vec<&str> = directory
        .split('/')
        .filter(|segment| !segment.is_empty())
        .collect();
    for segment in specifier.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                segments.pop()?;
            }
            name => segments.push(name),
        }
    }
    Some(segments.join("/"))
}

/// The paths `path` may name a unit by, in the order they are tried.
fn candidates(path: &str, typescript: bool) -> Vec<String> {
    let mut paths = vec![path.to_owned()];
    if typescript {
        if let Some(stem) = path.strip_suffix(".mjs") {
            paths.push(format!("{stem}.mts"));
        } else if let Some(stem) = path.strip_suffix(".js") {
            paths.push(format!("{stem}.ts"));
        }
    }
    paths.extend(
        EXTENSIONS
            .iter()
            .map(|extension| format!("{path}{extension}")),
    );
    paths.extend(
        EXTENSIONS
            .iter()
            .map(|extension| format!("{path}/index{extension}")),
    );
    paths
}

#[cfg(test)]
mod tests {
    use super::*;

    fn units(paths: &[&str]) -> BTreeSet<String> {
        paths.iter().map(|path| (*path).to_owned()).collect()
    }

    #[test]
    fn a_unit_names_files_as_its_grammar_reads_it() {
        let typed =
            "import { a } from '@/a'\nconst b: string = a(new URL('./c.ts', import.meta.url))\n";
        let named = named_files("src/lib/app.ts", typed);
        assert_eq!(named.imports, units(&["@/a"]));
        assert_eq!(named.urls, units(&["./c.ts"]));
        assert_eq!(named_files("app.mts", typed), named);
        // Types are no JavaScript.
        assert_eq!(named_files("src/app.js", typed), NamedFiles::default());
    }

    #[test]
    fn a_module_that_is_no_unit_names_no_file() {
        let code = "import '@/a'\n";
        for path in ["src/app.vue", "src/app.d.ts", "src/app.ts/readme"] {
            assert_eq!(named_files(path, code), NamedFiles::default(), "{path}");
        }
    }

    #[test]
    fn a_relative_specifier_names_the_unit_it_writes() {
        let all = units(&["src/app.ts", "src/inbox.ts", "src/lib/clamp.ts"]);
        assert_eq!(
            resolve_unit("src/app.ts", "./inbox.ts", &all).as_deref(),
            Some("src/inbox.ts")
        );
        assert_eq!(
            resolve_unit("src/app.ts", "./lib/clamp.ts", &all).as_deref(),
            Some("src/lib/clamp.ts")
        );
        assert_eq!(
            resolve_unit("src/lib/clamp.ts", "../inbox.ts", &all).as_deref(),
            Some("src/inbox.ts")
        );
    }

    #[test]
    fn a_specifier_names_a_unit_whatever_characters_its_name_holds() {
        let all = units(&[
            "src/app.ts",
            "src/UserMenu.ts",
            "src/routes/[id].ts",
            "src/my page.ts",
            "src/caf\u{e9}.ts",
        ]);
        for (specifier, unit) in [
            ("./UserMenu", "src/UserMenu.ts"),
            ("./routes/[id].js", "src/routes/[id].ts"),
            ("./my page.ts", "src/my page.ts"),
            // The two ways to spell the last letter.
            ("../src/caf\u{e9}", "src/caf\u{e9}.ts"),
            ("../src/cafe\u{301}", "src/caf\u{e9}.ts"),
        ] {
            assert_eq!(
                resolve_unit("src/app.ts", specifier, &all).as_deref(),
                Some(unit)
            );
        }
        // Letters in another case make another name.
        assert_eq!(resolve_unit("src/app.ts", "./usermenu", &all), None);
    }

    #[test]
    fn an_extension_left_out_is_tried_in_vites_order() {
        let all = units(&["src/app.ts", "src/inbox.ts", "src/both.js", "src/both.ts"]);
        assert_eq!(
            resolve_unit("src/app.ts", "./inbox", &all).as_deref(),
            Some("src/inbox.ts")
        );
        // `.js` comes before `.ts`, as Vite tries them.
        assert_eq!(
            resolve_unit("src/app.ts", "./both", &all).as_deref(),
            Some("src/both.js")
        );
        let modules = units(&["src/app.ts", "src/a.mjs", "src/a.mts"]);
        assert_eq!(
            resolve_unit("src/app.ts", "./a", &modules).as_deref(),
            Some("src/a.mjs")
        );
        // Each extension before the next: `.mjs`, `.js`, `.mts`, `.ts`.
        for (first, second) in [("mjs", "js"), ("js", "mts"), ("mts", "ts")] {
            let pair = units(&[
                "src/app.ts",
                &format!("src/b.{second}"),
                &format!("src/b.{first}"),
            ]);
            assert_eq!(
                resolve_unit("src/app.ts", "./b", &pair),
                Some(format!("src/b.{first}")),
                "{first} before {second}"
            );
        }
    }

    #[test]
    fn a_typescript_unit_reads_a_js_file_as_its_ts_source() {
        let all = units(&["src/app.ts", "src/inbox.ts", "src/main.mts", "src/page.js"]);
        assert_eq!(
            resolve_unit("src/app.ts", "./inbox.js", &all).as_deref(),
            Some("src/inbox.ts")
        );
        assert_eq!(
            resolve_unit("src/app.ts", "./main.mjs", &all).as_deref(),
            Some("src/main.mts")
        );
        // So does a `.mts` unit.
        assert_eq!(
            resolve_unit("src/main.mts", "./inbox.js", &all).as_deref(),
            Some("src/inbox.ts")
        );
        // A JavaScript unit does not.
        assert_eq!(resolve_unit("src/page.js", "./inbox.js", &all), None);
        // A `.js` file that exists is the one imported.
        let both = units(&["src/app.ts", "src/x.js", "src/x.ts"]);
        assert_eq!(
            resolve_unit("src/app.ts", "./x.js", &both).as_deref(),
            Some("src/x.js")
        );
    }

    #[test]
    fn a_directory_names_its_index() {
        let all = units(&["src/app.ts", "src/inbox/index.ts", "src/help/index.js"]);
        assert_eq!(
            resolve_unit("src/app.ts", "./inbox", &all).as_deref(),
            Some("src/inbox/index.ts")
        );
        assert_eq!(
            resolve_unit("src/app.ts", "./help/", &all).as_deref(),
            Some("src/help/index.js")
        );
        // The directory's own file comes first.
        let both = units(&["src/app.ts", "src/inbox.ts", "src/inbox/index.ts"]);
        assert_eq!(
            resolve_unit("src/app.ts", "./inbox", &both).as_deref(),
            Some("src/inbox.ts")
        );
    }

    #[test]
    fn a_specifier_that_is_not_relative_names_no_unit() {
        let all = units(&["src/app.ts", "src/inbox.ts"]);
        for specifier in [
            "inbox",
            "@/inbox",
            "/src/inbox.ts",
            "src/inbox",
            ".inbox",
            "intlify",
        ] {
            assert_eq!(
                resolve_unit("src/app.ts", specifier, &all),
                None,
                "{specifier}"
            );
        }
    }

    #[test]
    fn a_query_names_no_unit() {
        let all = units(&["src/app.ts", "src/inbox.ts"]);
        assert_eq!(resolve_unit("src/app.ts", "./inbox.ts?raw", &all), None);
        // Even where a unit's file name holds the character.
        let named = units(&["src/app.ts", "src/a?b.ts"]);
        assert_eq!(resolve_unit("src/app.ts", "./a?b.ts", &named), None);
    }

    #[test]
    fn a_hash_is_a_part_of_the_path() {
        let all = units(&["src/app.ts", "src/inbox.ts", "src/c#.ts"]);
        assert_eq!(
            resolve_unit("src/app.ts", "./c#.ts", &all).as_deref(),
            Some("src/c#.ts")
        );
        assert_eq!(resolve_unit("src/app.ts", "./inbox#part", &all), None);
    }

    #[test]
    fn a_file_that_is_no_unit_is_not_followed() {
        // A declaration file is never a unit.
        let all = units(&["src/app.ts"]);
        assert_eq!(resolve_unit("src/app.ts", "./style.css", &all), None);
        assert_eq!(resolve_unit("src/app.ts", "./missing", &all), None);
        assert_eq!(resolve_unit("src/app.ts", "./types.d.ts", &all), None);
    }

    #[test]
    fn a_path_that_leaves_the_root_names_no_unit() {
        let all = units(&["src/app.ts", "app.ts"]);
        assert_eq!(
            resolve_unit("src/app.ts", "../app.ts", &all).as_deref(),
            Some("app.ts")
        );
        assert_eq!(resolve_unit("src/app.ts", "../../app.ts", &all), None);
    }

    #[test]
    fn a_unit_at_the_root_imports_beside_it() {
        let all = units(&["app.ts", "inbox.ts", "lib/clamp.ts"]);
        assert_eq!(
            resolve_unit("app.ts", "./inbox", &all).as_deref(),
            Some("inbox.ts")
        );
        assert_eq!(
            resolve_unit("app.ts", "./lib/clamp.ts", &all).as_deref(),
            Some("lib/clamp.ts")
        );
    }

    #[test]
    fn dots_and_doubled_separators_are_resolved() {
        let all = units(&["src/app.ts", "src/lib/clamp.ts"]);
        assert_eq!(
            resolve_unit("src/app.ts", "./lib/../lib/./clamp", &all).as_deref(),
            Some("src/lib/clamp.ts")
        );
        assert_eq!(
            resolve_unit("src/app.ts", ".//lib//clamp.ts", &all).as_deref(),
            Some("src/lib/clamp.ts")
        );
    }
}
