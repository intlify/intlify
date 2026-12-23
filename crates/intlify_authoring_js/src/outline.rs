// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Where the comments and the calls of a source are.
//!
//! An analysis reads the annotations among the comments, passes over the
//! rest, and says of a call what it made of it. A caller that finds a
//! declaration gone asks for all of them, to tell one that was commented out
//! from one that was taken away, and what a text that is still there is given
//! to.

use intlify_authoring::ByteRange;
use oxc_allocator::Allocator;
use oxc_ast::ast::{
    ArrowFunctionExpression, CallExpression, Class, Expression, Function, NewExpression,
};
use oxc_ast_visit::{walk, Visit};
use oxc_parser::Parser;
use oxc_semantic::ScopeFlags;
use oxc_span::{GetSpan, Span};

use crate::grammar::Grammar;

/// The comments and the calls of a source.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Outline {
    comments: Vec<ByteRange>,
    holders: Vec<Holder>,
}

/// What holds a part of a source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Holder {
    range: ByteRange,
    is: Is,
    /// The one around it.
    around: Option<usize>,
}

/// What a [`Holder`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Is {
    /// What a call is given, with where the last name of what it calls is, when
    /// that ends in one.
    Given(Option<ByteRange>),
    /// A function or a class.
    Code,
}

impl Outline {
    /// Read `text` under `grammar`.
    #[must_use]
    pub fn of(text: &str, grammar: Grammar) -> Self {
        let allocator = Allocator::default();
        let parsed = Parser::new(&allocator, text, grammar.source_type()).parse();
        let comments = parsed.program.comments.iter();
        let mut finder = Finder::default();
        finder.visit_program(&parsed.program);
        Self {
            comments: comments.filter_map(|comment| range(comment.span)).collect(),
            holders: nested(finder.holders),
        }
    }

    /// The comments, in the order they are written, each with the marks that
    /// open and close it.
    #[must_use]
    pub fn comments(&self) -> &[ByteRange] {
        &self.comments
    }

    /// The calls that are given what is at `at`, the one right around it first,
    /// each by where the last name of what it calls is, as `append` is that of
    /// `box.append()`, when that ends in one. What is in the code of a function
    /// or a class is given to none that is given the function or the class.
    pub fn calls_given(&self, at: u64) -> impl Iterator<Item = Option<ByteRange>> + '_ {
        let started = self
            .holders
            .partition_point(|holder| holder.range.start() <= at);
        let around = |index: usize| self.holders[index].around;
        std::iter::successors(started.checked_sub(1), move |index| around(*index))
            .map(|index| &self.holders[index])
            .filter(move |holder| at < holder.range.end())
            .map_while(|holder| match holder.is {
                Is::Given(name) => Some(name),
                Is::Code => None,
            })
    }
}

/// Where `span` is.
fn range(span: Span) -> Option<ByteRange> {
    ByteRange::new(u64::from(span.start), u64::from(span.end)).ok()
}

/// `holders` in the order each starts, with the one around each. No two start
/// at the same place.
fn nested(mut holders: Vec<Holder>) -> Vec<Holder> {
    holders.sort_unstable_by_key(|holder| holder.range.start());
    let mut open: Vec<usize> = Vec::new();
    for index in 0..holders.len() {
        let start = holders[index].range.start();
        while open
            .pop_if(|last| holders[*last].range.end() <= start)
            .is_some()
        {}
        holders[index].around = open.last().copied();
        open.push(index);
    }
    holders
}

/// Finds what holds the parts of a source.
#[derive(Default)]
struct Finder {
    holders: Vec<Holder>,
}

impl Finder {
    /// Put in what is at `span`.
    fn holds(&mut self, span: Span, is: Is) {
        self.holders.extend(range(span).map(|range| Holder {
            range,
            is,
            around: None,
        }));
    }
}

/// Where the last name of `callee` is, when it ends in one.
fn last_name(callee: &Expression<'_>) -> Option<ByteRange> {
    match callee {
        Expression::Identifier(identifier) => range(identifier.span),
        Expression::StaticMemberExpression(member) => range(member.property.span),
        Expression::PrivateFieldExpression(member) => range(member.field.span),
        _ => None,
    }
}

impl<'a> Visit<'a> for Finder {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        let given = Span::new(call.callee.span().end, call.span.end);
        self.holds(given, Is::Given(last_name(&call.callee)));
        walk::walk_call_expression(self, call);
    }

    fn visit_new_expression(&mut self, new: &NewExpression<'a>) {
        let given = Span::new(new.callee.span().end, new.span.end);
        self.holds(given, Is::Given(last_name(&new.callee)));
        walk::walk_new_expression(self, new);
    }

    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        self.holds(function.span, Is::Code);
        walk::walk_function(self, function, flags);
    }

    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        self.holds(arrow.span, Is::Code);
        walk::walk_arrow_function_expression(self, arrow);
    }

    fn visit_class(&mut self, class: &Class<'a>) {
        self.holds(class.span, Is::Code);
        walk::walk_class(self, class);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The part of `text` at `range`.
    fn part(text: &str, range: ByteRange) -> &str {
        let at = |offset: u64| usize::try_from(offset).unwrap();
        &text[at(range.start())..at(range.end())]
    }

    /// The text of each comment in `text`.
    fn read(text: &str) -> Vec<&str> {
        let outline = Outline::of(text, Grammar::TsModule);
        let comments = outline.comments().iter();
        comments.map(|range| part(text, *range)).collect()
    }

    /// The calls that are given the last `'Save'` of `text`, by their names,
    /// the one right around it first.
    fn given_to(text: &str) -> Vec<&str> {
        let at = text.rfind("'Save'").unwrap() as u64;
        Outline::of(text, Grammar::TsModule)
            .calls_given(at)
            .map(|name| name.map_or("", |name| part(text, name)))
            .collect()
    }

    #[test]
    fn each_comment_is_found_with_its_marks_in_the_order_written() {
        assert_eq!(
            read("// one\nconst a: number = 1 /* two */ // three\n/*\n  four\n*/\n"),
            ["// one", "/* two */", "// three", "/*\n  four\n*/"]
        );
    }

    #[test]
    fn the_marks_of_a_comment_in_a_string_or_a_pattern_open_none() {
        assert_eq!(
            read("const a = 'https://example.com' + \"/* no */\" + `// no`\nconst b = /[/*]/\n"),
            Vec::<&str>::new()
        );
    }

    #[test]
    fn a_call_is_told_by_the_last_name_of_what_it_calls() {
        for (text, names) in [
            ("add('Save')", &["add"][..]),
            ("box.append(1, 'Save')", &["append"]),
            ("box?.append?.('Save')", &["append"]),
            ("this.#row('Save')", &["#row"]),
            ("new Option('Save')", &["Option"]),
            ("add<'Open'>('Save')", &["add"]),
            ("a['b']('Save')", &[""]),
            ("make()('Save')", &[""]),
            ("label = 'Save'", &[]),
        ] {
            assert_eq!(given_to(text), names, "{text}");
        }
    }

    #[test]
    fn the_calls_come_from_the_one_right_around_it_on() {
        assert_eq!(
            given_to("list.append(new Option(1, { a: [intent('Save')] }), b(2))"),
            ["intent", "Option", "append"]
        );
    }

    #[test]
    fn a_call_that_ended_or_is_not_started_is_given_nothing_after_or_before_it() {
        for text in [
            "add(1, f(2)); label = 'Save'",
            "a.b(')').c('(').d = 'Save'",
            "label = ['Save', add(1)]",
            "label = 'Save'.concat('Open')",
            "of<'Save'>",
        ] {
            assert_eq!(given_to(text), Vec::<&str>::new(), "{text}");
        }
    }

    #[test]
    fn what_a_call_is_made_on_is_not_given_to_it() {
        assert_eq!(given_to("add('Save').then(1)"), ["add"]);
        assert_eq!(
            given_to("done.then(1).catch(add('Save'))"),
            ["add", "catch"]
        );
        assert_eq!(given_to("new (pick('Save'))(1)"), ["pick"]);
    }

    #[test]
    fn what_is_in_a_function_or_a_class_is_not_given_to_a_call_around_that() {
        for (text, names) in [
            ("done.then(() => { label = 'Save' })", &[][..]),
            ("done.then(() => 'Save')", &[]),
            ("done.then(() => { add('Save') })", &["add"]),
            ("each(function () { return 'Save' })", &[]),
            ("each(function () { add('Save') })", &["add"]),
            ("each({ label() { return 'Save' } })", &[]),
            ("each(class { label = 'Save' })", &[]),
            ("each(() => 1, 'Save')", &["each"]),
            // What is given to the call that decorates a class is.
            ("@named('Save') class A {}", &["named"]),
            ("class A { @named('Save') label = 1 }", &["named"]),
        ] {
            assert_eq!(given_to(text), names, "{text}");
        }
    }

    #[test]
    fn a_source_that_cannot_be_read_has_no_calls() {
        assert_eq!(given_to("add('Save'"), Vec::<&str>::new());
    }
}
