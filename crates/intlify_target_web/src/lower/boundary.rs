// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Keeping apart the statements that lowering would join.
//!
//! A line break ends a statement only where the next line cannot continue
//! it, so a statement that starts with `(`, `[`, `` ` ``, `+`, `-`, `/` or
//! `<` continues the one before it: it calls, indexes or operates on what
//! that one ends with. Code written without semicolons avoids such starts,
//! but lowering makes them: a read of an imported name becomes `(0, …)`,
//! an excluded value becomes `(value)`, and the statements that move into
//! the factory leave the ones around them side by side. A `;` before such
//! a statement keeps it apart, and changes nothing where it is not needed.

use std::collections::BTreeSet;

use oxc_allocator::Vec as ArenaVec;
use oxc_ast::ast::{ArrowFunctionExpression, Program, Statement};
use oxc_ast_visit::{walk, Visit};

use super::edit::{Edit, Part};

/// Whether a statement that starts with `text` continues the statement
/// before it across a line break.
pub(super) fn continues(text: &str) -> bool {
    text.starts_with(['(', '[', '`', '+', '-', '/', '<'])
}

/// The offsets where an expression statement starts in a list of
/// statements, where another statement may end right before it.
pub(super) fn statement_starts(program: &Program<'_>) -> BTreeSet<usize> {
    let mut starts = StatementStarts::default();
    starts.visit_program(program);
    starts.0
}

/// Put `;` before the text of each edit that starts a statement at one of
/// `starts` with text that continues the statement before it.
pub(super) fn keep_apart(edits: &mut [Edit], starts: &BTreeSet<usize>) {
    for edit in edits {
        if !starts.contains(&edit.range.start) {
            continue;
        }
        if let Some(Part::Text(text)) = edit.parts.first_mut() {
            if continues(text) {
                text.insert(0, ';');
            }
        }
    }
}

/// Collects where expression statements start in lists of statements.
#[derive(Default)]
struct StatementStarts(BTreeSet<usize>);

impl<'a> Visit<'a> for StatementStarts {
    fn visit_statements(&mut self, statements: &ArenaVec<'a, Statement<'a>>) {
        for statement in statements {
            if let Statement::ExpressionStatement(expression) = statement {
                self.0.insert(expression.span.start as usize);
            }
        }
        walk::walk_statements(self, statements);
    }

    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        // A concise body is an expression, which `=>` comes right before.
        match arrow.get_expression() {
            Some(body) => {
                self.visit_formal_parameters(&arrow.params);
                self.visit_expression(body);
            }
            None => walk::walk_arrow_function_expression(self, arrow),
        }
    }
}

#[cfg(test)]
mod tests {
    use oxc_allocator::Allocator;
    use oxc_parser::Parser;
    use oxc_span::SourceType;

    use super::*;

    /// The texts that start at the statement starts of `source`.
    fn started(source: &str) -> Vec<&str> {
        let allocator = Allocator::default();
        let parsed = Parser::new(&allocator, source, SourceType::ts()).parse();
        assert!(parsed.diagnostics.is_empty(), "{source}");
        statement_starts(&parsed.program)
            .into_iter()
            .map(|start| {
                let rest = &source[start..];
                &rest[..rest.find([';', '\n']).unwrap_or(rest.len())]
            })
            .collect()
    }

    fn text_edit(range: std::ops::Range<usize>, text: &str) -> Edit {
        Edit {
            range,
            parts: vec![Part::Text(text.to_owned())],
        }
    }

    fn first_text(edit: &Edit) -> Option<&str> {
        match edit.parts.first() {
            Some(Part::Text(text)) => Some(text),
            _ => None,
        }
    }

    #[test]
    fn a_statement_continues_the_one_before_when_it_starts_with_an_operator_or_bracket() {
        for text in [
            "(0, a.b)()",
            "[a, b]",
            "`a`",
            "+a",
            "-a",
            "/a/.test(b)",
            "<T>a",
        ] {
            assert!(continues(text), "{text}");
        }
        for text in ["a()", "const a = 1", ";(a)", "'a'", "{}", ""] {
            assert!(!continues(text), "{text}");
        }
    }

    #[test]
    fn expression_statements_start_in_each_list_of_statements() {
        let source = "a()\nfunction f() { b() }\n{ c() }\nswitch (x) { case 1: d() }\nclass K { static { e() } }\nnamespace N { g() }\nconst h = () => { i() }\n";
        assert_eq!(
            started(source),
            ["a()", "b() }", "c() }", "d() }", "e() } }", "g() }", "i() }"]
        );
    }

    #[test]
    fn a_statement_after_a_keyword_or_a_head_starts_no_list() {
        // What comes right before is `)`, `else`, `do` or a label's `:`,
        // which nothing continues.
        let source =
            "if (x) a()\nelse b()\nfor (;;) c()\nwhile (x) d()\ndo e()\nwhile (x)\nl: g()\n";
        assert_eq!(started(source), Vec::<&str>::new());
    }

    #[test]
    fn a_concise_arrow_body_is_no_statement() {
        assert_eq!(started("const f = () => a()\n"), Vec::<&str>::new());
        assert_eq!(
            started("f(() => a(), () => { b() })\n"),
            ["f(() => a(), () => { b() })", "b() })"]
        );
    }

    #[test]
    fn statements_inside_a_concise_arrow_body_or_its_parameters_start_lists() {
        assert_eq!(started("const f = () => () => { a() }\n"), ["a() }"]);
        assert_eq!(
            started("const g = (x = () => { b() }) => x\n"),
            ["b() }) => x"]
        );
    }

    #[test]
    fn only_expression_statements_are_started() {
        assert_eq!(
            started("const a = 1\nlet b\nif (a) {}\nfunction f() {}\n"),
            Vec::<&str>::new()
        );
    }

    #[test]
    fn an_edit_that_starts_a_statement_with_a_bracket_is_kept_apart() {
        let starts = BTreeSet::from([4]);
        let mut edits = [
            text_edit(4..7, "(0, a.b)"),
            text_edit(8..9, "(0, a.c)"),
            text_edit(4..6, "format(h)"),
        ];
        keep_apart(&mut edits, &starts);
        assert_eq!(first_text(&edits[0]), Some(";(0, a.b)"));
        assert_eq!(first_text(&edits[1]), Some("(0, a.c)"), "not at a start");
        assert_eq!(
            first_text(&edits[2]),
            Some("format(h)"),
            "continues nothing"
        );
    }

    #[test]
    fn an_edit_that_opens_with_the_source_or_removes_it_is_left_alone() {
        let starts = BTreeSet::from([0]);
        let mut edits = [
            Edit {
                range: 0..3,
                parts: vec![Part::Source(0..1), Part::Text("(".to_owned())],
            },
            Edit::removal(0..3),
        ];
        keep_apart(&mut edits, &starts);
        assert!(
            matches!(edits[0].parts.as_slice(), [Part::Source(_), Part::Text(text)] if text == "(")
        );
        assert!(edits[1].parts.is_empty());
    }
}
