// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The package's table of diagnostics names every code a report can give,
//! with the sentences the report gives for it, so a reader can look a code up
//! and find what the command line said.

use intlify_authoring::explanation::{DETAILS, FAMILIES};

/// The header of the table.
const HEADER: &str = "| Code | What it means | How to fix it |";

#[test]
fn the_table_of_diagnostics_lists_every_code_with_what_a_report_says() {
    let document = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../packages/intlify/docs/diagnostics.md"
    ))
    .expect("the package's document of diagnostics is readable");
    let mut rows: Vec<String> = intlify_authoring_js::explanation::DETAILS
        .iter()
        .chain(DETAILS.iter())
        .chain(FAMILIES.iter())
        .chain([
            &intlify_workflow::html::PAGE_TEXT,
            &intlify_workflow::html::PAGE_UNREAD,
            &intlify_workflow::sources::MODULE_UNREAD,
            &intlify_workflow::notes::TEXT_KEPT_ELSEWHERE,
            &intlify_workflow::notes::MESSAGE_REPEATED,
            &intlify_workflow::top_level::TOP_LEVEL_STATEMENT,
            &intlify_workflow::top_level::TOP_LEVEL_DECLARATION,
            &intlify_workflow::top_level::NAMESPACE_READ,
            &intlify_workflow::top_level::IMPORT_ATTRIBUTES,
            &intlify_workflow::top_level::EXPORT_RESERVED,
        ])
        .map(|explanation| {
            // A bar ends a cell of the table, in code too.
            format!(
                "| `{}` | {} | {} |",
                explanation.code,
                explanation.meaning.replace('|', "\\|"),
                explanation.fix.replace('|', "\\|")
            )
        })
        .collect();
    rows.sort();
    let expected = [HEADER.to_owned(), "| --- | --- | --- |".to_owned()]
        .into_iter()
        .chain(rows)
        .collect::<Vec<_>>()
        .join("\n");
    let start = document.find(HEADER).expect("the document has the table");
    let table = document[start..]
        .lines()
        .take_while(|line| line.starts_with('|'))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        table == expected,
        "the table of docs/diagnostics.md should read:\n{expected}\n"
    );
}
