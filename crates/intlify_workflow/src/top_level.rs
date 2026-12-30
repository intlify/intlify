// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! What the top level of a source file holds that no build can make.
//!
//! A build makes what formats a message anew for each Localizer, and runs the
//! rest of a module once, when it is loaded, where there is no Localizer yet.
//! What does not divide so stops a build, and nothing about it depends on an
//! ID or a translation, so it is a warning of the project: a command names
//! every such place while the application is still being taken over, and a
//! build that begins names them all at once.

use std::ops::Range;

use intlify_authoring::explanation::Explanation;
use intlify_authoring::ByteRange;
use intlify_target_web::{refusals, LoweringFailure, Refusal, Refused};

use crate::identity::{About, Warning};
use crate::place::{Lines, Place};
use crate::units::UnitBuild;

/// What the warning of a statement at the top level means, and what to do
/// about it.
pub const TOP_LEVEL_STATEMENT: Explanation = Explanation {
    code: "top-level-statement",
    meaning: "A statement at the top of a module holds a message, or reads a name that needs a Localizer, such as a function that shows one; but it runs when the module is loaded, before there is a Localizer.",
    fix: "Move it into a function, export that, and have the entry module call it through a Localizer, such as `localizer.instantiate(page).start()`. Where the entry module is the one that holds it, leave the code in its file, in such a function, and make a new entry module that creates the Localizer with `createLocalizer({ locale })` from `intlify/runtime` and calls it, for `index.html` to load instead. By then `DOMContentLoaded` has passed, so do at once what the code waits for it to do. `load` may have passed too, so wait for it only while `document.readyState` is not `'complete'`. Where `intlify registry update` then asks for the IDs of the messages that moved, run the command it prints that keeps them.",
};

/// What the warning of a declaration at the top level means, and what to do
/// about it.
pub const TOP_LEVEL_DECLARATION: Explanation = Explanation {
    code: "top-level-declaration",
    meaning: "A declaration at the top of a module holds a message, or reads a name that needs a Localizer, so it is made anew for each Localizer; but this one runs code when it is made, such as a call, `new`, a spread, or a template with a value, is a `let` or a `var`, or holds a name whose value may change later, such as one that a function writes.",
    fix: "Take what runs code out of it, into a function, such as `const left = () => intent('{$n} left', { n: cats.length })`, and call that where the value is used. Each call makes another value, so where it has to be the same one, such as an element or a list that changes later, move the declaration instead, with the code that uses it, into the function that starts the application. In place of a name whose value may change, hold a `const` that has taken its value, such as `const first = next`. What may stay is a function, a class that extends only what is imported or declared before it, and a `const` that holds functions, literals, messages without parameters, names imported or declared before it, or objects and arrays of these. Where `intlify registry update` then asks for the ID of a message that moved, run the command it prints that keeps it.",
};

/// What the warning of a name read from a namespace means, and what to do
/// about it.
pub const NAMESPACE_READ: Explanation = Explanation {
    code: "namespace-read",
    meaning: "A name that needs a Localizer, such as a function that shows a message, is read from the namespace of its module, such as `page.render` of `import * as page`, where a build does not give it.",
    fix: "Import the name itself, such as `import { render } from './page'`, and use that. Where the code makes the name, choose among names imported so, such as `{ open, close }[action]`. Give the namespace itself only to `localizer.instantiate()`.",
};

/// What the warning of an import with attributes means, and what to do about
/// it.
pub const IMPORT_ATTRIBUTES: Explanation = Explanation {
    code: "import-attributes",
    meaning: "An import of a name that needs a Localizer, such as a function that shows a message, has attributes, such as `with { type: 'js' }`, which a build cannot keep.",
    fix: "Import the name without attributes.",
};

/// What the warning of an export by the name a build needs means, and what to
/// do about it.
pub const EXPORT_RESERVED: Explanation = Explanation {
    code: "export-reserved",
    meaning: "A module that shows messages exports the name `createApplication`, by which a build exports what makes the module for a Localizer.",
    fix: "Export it by another name.",
};

/// The warnings of what no build can make at the top level of `unit`, whose
/// source is `source`, in the order of the source.
pub(crate) fn warnings_of(unit: &UnitBuild, source: &str) -> Result<Vec<Warning>, LoweringFailure> {
    let source_type = unit.kind.grammar().source_type();
    let refused = refusals(source, source_type, &unit.sites, &unit.links)?;
    let lines = Lines::new(&unit.bytes);
    let place = |range: Range<usize>| {
        let range = ByteRange::new(range.start as u64, range.end as u64);
        lines.place(&unit.path, range.expect("an ordered range"))
    };
    let warnings = refused.into_iter();
    Ok(warnings.map(|it| warning_of(it, &place)).collect())
}

fn warning_of(
    Refusal { range, refused }: Refusal,
    place: &dyn Fn(Range<usize>) -> Place,
) -> Warning {
    let (explanation, about) = match refused {
        Refused::Statement(need) => (&TOP_LEVEL_STATEMENT, Some(About::Name(need.to_string()))),
        Refused::Declaration {
            need,
            within,
            others,
        } => {
            // Where the place, which shows what runs, does not say why it may
            // not, the declaration does.
            let of = if within { "" } else { "the declaration " };
            let about = if others.is_empty() {
                About::Name(format!("{of}{need}"))
            } else {
                let others = others.into_iter().map(|range| place(range).location());
                About::Places(
                    format!("{of}{need}; runs code also at").into(),
                    others.collect(),
                )
            };
            (&TOP_LEVEL_DECLARATION, Some(about))
        }
        Refused::Namespace(import) => (
            &NAMESPACE_READ,
            import.map(|import| About::Name(format!("`{import}`"))),
        ),
        Refused::Attributes => (&IMPORT_ATTRIBUTES, None),
        Refused::Factory => (&EXPORT_RESERVED, None),
    };
    Warning::explained_by(place(range), explanation, about)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::build::project_warnings;
    use crate::config::read_config;
    use crate::test_support::CONFIG;

    /// The code of each warning of a project of `files`, whose messages have
    /// no IDs yet, its place, and what it says of its cause.
    fn warned_of(files: &[(&str, &str)]) -> Vec<(String, String, Option<String>)> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("intlify.config.json");
        fs::write(&path, CONFIG).unwrap();
        for (name, source) in files {
            let file = dir.path().join("src").join(name);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, source).unwrap();
        }
        project_warnings(&read_config(&path, None).unwrap())
            .unwrap()
            .into_iter()
            .map(|warning| {
                let explained = warning.explained.expect("an explanation");
                (
                    warning.reason,
                    warning.place.to_string(),
                    explained.about.as_ref().map(About::whole),
                )
            })
            .collect()
    }

    /// Check that the one file `source` has the one warning `code` at
    /// `place`, which says `about` of its cause.
    fn warned_once(source: &str, code: &str, place: &str, about: Option<&str>) {
        assert_eq!(
            warned_of(&[("app.ts", source)]),
            [(code.to_owned(), place.to_owned(), about.map(str::to_owned))],
            "{source}"
        );
    }

    #[test]
    fn a_statement_that_holds_a_message_is_warned_of() {
        warned_once(
            "import { intent } from 'intlify'\n\ndocument.title = intent('Drafts')\n",
            "top-level-statement",
            "src/app.ts:3:1  document.title = intent('Drafts')",
            Some("holds a message"),
        );
    }

    #[test]
    fn a_statement_of_several_lines_is_shown_from_its_start() {
        warned_once(
            "import { intent } from 'intlify'\nif (document.body) {\n  document.title = intent('Drafts')\n}\n",
            "top-level-statement",
            "src/app.ts:2:1  if (document.body) {\\n  document.title = intent('…",
            Some("holds a message"),
        );
    }

    #[test]
    fn a_statement_that_reads_what_shows_a_message_is_warned_of() {
        warned_once(
            "import { intent } from 'intlify'\nfunction start() {\n  document.title = intent('Drafts')\n}\nstart()\n",
            "top-level-statement",
            "src/app.ts:5:1  start()",
            Some("reads `start`"),
        );
    }

    #[test]
    fn a_statement_that_reads_a_function_of_several_signatures_is_warned_of() {
        warned_once(
            "import { intent } from 'intlify'\nfunction start(at: string): void\nfunction start(at: number): void\nfunction start(at: any): void {\n  document.title = intent('Drafts')\n}\nstart(1)\n",
            "top-level-statement",
            "src/app.ts:7:1  start(1)",
            Some("reads `start`"),
        );
    }

    #[test]
    fn a_name_whose_value_changes_is_warned_of_where_a_declaration_holds_it() {
        warned_once(
            "import { intent } from 'intlify'\nlet next = 1\nexport const first = { id: next, name: intent('Drafts') }\nnext += 1\n",
            "top-level-declaration",
            "src/app.ts:3:28  next",
            Some("the declaration holds a message"),
        );
    }

    #[test]
    fn a_declaration_that_runs_code_is_warned_of_there() {
        warned_once(
            "import { intent } from 'intlify'\nconst cats = [{ id: 1, name: intent('Drafts') }]\nexport const byId = new Map(cats.map((cat) => [cat.id, cat]))\n",
            "top-level-declaration",
            "src/app.ts:3:21  new Map(cats.map((cat) => [cat.id, cat]))",
            Some("reads `cats`"),
        );
    }

    #[test]
    fn a_declaration_that_runs_code_beside_its_message_says_what_it_holds() {
        warned_once(
            "import { intent } from 'intlify'\nexport const draft = { at: Date.now(), name: intent('Drafts') }\n",
            "top-level-declaration",
            "src/app.ts:2:28  Date.now()",
            Some("the declaration holds a message"),
        );
    }

    #[test]
    fn a_declaration_is_warned_of_once_with_each_place_where_it_runs_code() {
        let source = "import { intent } from 'intlify'\nconst make = (label: string) => ({ label })\nexport const actions = {\n  open: make(intent('Open')),\n  close: make(intent('Close')),\n  more: [Date.now()]\n}\n";
        warned_once(
            source,
            "top-level-declaration",
            "src/app.ts:4:9  make(intent('Open'))",
            Some("holds a message; runs code also at src/app.ts:5:10 and src/app.ts:6:10"),
        );
    }

    /// A module that exports what shows a message, by its name and as the
    /// default.
    const PAGE: (&str, &str) = (
        "page.ts",
        "import { intent } from 'intlify'\nexport function render() {\n  document.title = intent('Drafts')\n}\nexport default render\n",
    );

    #[test]
    fn what_reads_a_name_of_another_module_is_warned_of() {
        for name in ["main.ts", "z/main.ts"] {
            let page = if name == "main.ts" {
                "./page"
            } else {
                "../page"
            };
            let main = format!("import {{ render }} from '{page}'\nrender()\n");
            assert_eq!(
                warned_of(&[PAGE, (name, &main)]),
                [(
                    "top-level-statement".to_owned(),
                    format!("src/{name}:2:1  render()"),
                    Some("reads `render`".to_owned())
                )]
            );
        }
    }

    #[test]
    fn a_name_read_from_a_namespace_is_warned_of_with_the_import_to_write() {
        let main = "import * as page from './page'\nexport function open(action: 'render') {\n  page.render()\n  page.default()\n  page[action]()\n}\n";
        let warned = warned_of(&[PAGE, ("main.ts", main)]);
        let at = |place: &str, about: Option<&str>| {
            (
                "namespace-read".to_owned(),
                place.to_owned(),
                about.map(str::to_owned),
            )
        };
        assert_eq!(
            warned,
            [
                at(
                    "src/main.ts:3:3  page.render",
                    Some("`import { render } from './page'`")
                ),
                at(
                    "src/main.ts:4:3  page.default",
                    Some("`import name from './page'`")
                ),
                at("src/main.ts:5:3  page[action]", None),
            ]
        );
    }

    #[test]
    fn an_import_with_attributes_is_warned_of() {
        let import = "import open from './page' with { type: 'js' }";
        let main = format!("{import}\nexport const show = () => open()\n");
        assert_eq!(
            warned_of(&[PAGE, ("main.ts", &main)]),
            [(
                "import-attributes".to_owned(),
                format!("src/main.ts:1:1  {import}"),
                None
            )]
        );
    }

    #[test]
    fn an_export_by_the_name_a_build_needs_is_warned_of() {
        warned_once(
            "import { intent } from 'intlify'\nexport function createApplication() {\n  document.title = intent('Drafts')\n}\n",
            "export-reserved",
            "src/app.ts:2:1  export function createApplication() {\\n  document…",
            None,
        );
    }

    #[test]
    fn a_module_that_shows_no_message_may_hold_anything() {
        let source = "export function createApplication() {}\nexport let count = Date.now()\ncreateApplication()\n";
        assert_eq!(warned_of(&[("app.ts", source)]), []);
        // Nor does what stays as written need a Localizer.
        let source = format!("import {{ intent, noIntent }} from 'intlify'\n{source}document.title = noIntent('Acme', 'A brand name')\n");
        assert_eq!(warned_of(&[("app.ts", &source)]), []);
    }

    #[test]
    fn every_place_of_every_module_is_warned_of() {
        let main = "import { render } from './page'\nrender()\nrender()\n";
        let other = "import { render } from './page'\nlet later = render\n";
        let places: Vec<String> = warned_of(&[("a.ts", main), ("b.ts", other), PAGE])
            .into_iter()
            .map(|(code, place, _)| format!("{code} {place}"))
            .collect();
        assert_eq!(
            places,
            [
                "top-level-statement src/a.ts:2:1  render()",
                "top-level-statement src/a.ts:3:1  render()",
                "top-level-declaration src/b.ts:2:1  let later = render",
            ]
        );
    }

    #[test]
    fn the_top_level_is_warned_of_after_the_strings_and_before_the_page() {
        let source = "import { intent } from 'intlify'\ndocument.title = intent('Drafts')\nexport const tabs = ['Primary']\n";
        let page = ("../index.html", "<p>Inbox</p>\n");
        let codes: Vec<String> = warned_of(&[("app.ts", source), page])
            .into_iter()
            .map(|(code, ..)| code)
            .collect();
        assert_eq!(
            codes,
            ["text-undecided", "top-level-statement", "page-text"]
        );
    }

    #[test]
    fn the_top_level_is_warned_of_once_each_text_is_decided() {
        // Which statements hold a message is not known before that.
        let source = "import { intent } from 'intlify'\ndocument.title = intent('Drafts')\ndocument.body.title = 'Inbox' + location.hash\n";
        assert_eq!(warned_of(&[("app.ts", source)]), []);
    }
}
