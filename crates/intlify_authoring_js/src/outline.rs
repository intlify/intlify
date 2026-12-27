// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Where the comments, the calls and the arrays of a source are, and what is
//! around each place of it.
//!
//! An analysis reads the annotations among the comments, passes over the
//! rest, and says of a call what it made of it. A caller that finds a
//! declaration gone asks for all of them, to tell one that was commented out
//! from one that was taken away, and what a text that is still there is given
//! to.

use std::cmp::Reverse;
use std::collections::BTreeMap;

use intlify_authoring::ByteRange;
use oxc_allocator::Allocator;
use oxc_ast::ast::{
    Argument, ArrayExpression, ArrayExpressionElement, CallExpression, Expression, NewExpression,
};
use oxc_ast::AstKind;
use oxc_ast_visit::{walk, Visit};
use oxc_parser::Parser;
use oxc_span::{GetSpan, Span};

use crate::grammar::Grammar;

/// The comments, the calls and the arrays of a source.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Outline {
    comments: Vec<ByteRange>,
    holders: Vec<Holder>,
    lists: BTreeMap<ByteRange, List>,
}

/// What has an expression as one of its items: a call, among what it is given,
/// or an array.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct List {
    /// All of the call or the array.
    pub range: ByteRange,
    /// Where the last name of what the call calls is, when that ends in one.
    pub name: Option<ByteRange>,
    /// Which of its items the expression is, by how many come before it.
    pub index: usize,
    /// Whether it is a call, and no array.
    pub is_call: bool,
}

/// What holds a part of a source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Holder {
    range: ByteRange,
    is: Is,
    /// Where its name is, when it has one: the last one of what a call calls,
    /// that of what is declared, or what a case is for.
    name: Option<ByteRange>,
    /// The one around it.
    around: Option<usize>,
}

/// What a [`Holder`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Is {
    /// What a call is given.
    Given,
    /// A function or a class, the body of one, or another block.
    Code,
    /// A case of a `switch`.
    Case,
    /// Another part of the code.
    Part,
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
            lists: finder.lists,
        }
    }

    /// The list that has the expression at `item` as an item of its own, if one
    /// has: what is only a part of an item is in none.
    #[must_use]
    pub fn list_of(&self, item: ByteRange) -> Option<List> {
        self.lists.get(&item).copied()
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
        self.up_from(self.last_before(at))
            .filter(move |holder| at < holder.range.end())
            .take_while(|holder| holder.is != Is::Code)
            .filter(|holder| holder.is == Is::Given)
            .map(|holder| holder.name)
    }

    /// The statement that has what is at `range`: the largest part that holds it
    /// in the function, the class or the block that it is in. What has none is
    /// all of it.
    #[must_use]
    pub fn statement_of(&self, range: ByteRange) -> ByteRange {
        let parts = self.parts_in_statement(range);
        parts.last().map_or(range, |part| part.range)
    }

    /// What is right before each part of its statement that holds what is at
    /// `range` and more, and what is right after it: where that is, and whether
    /// it is after it. One that `is_passed` tells is none, and the next one is
    /// looked at, unless there are more than a few.
    pub fn next_to(
        &self,
        range: ByteRange,
        is_passed: impl Fn(ByteRange) -> bool,
    ) -> Vec<(ByteRange, bool)> {
        let sides = |part| [false, true].map(|is_after| (part, is_after));
        let sides = self.parts_in_statement(range).flat_map(sides);
        let next = sides.filter_map(|(part, is_after)| {
            let next = |part: &&Holder| self.next(part, is_after);
            let mut others = std::iter::successors(next(&part), next).take(PASSED);
            let other = others.find(|other| !is_passed(other.range))?;
            Some((other.range, is_after))
        });
        next.collect()
    }

    /// Where the names are of what is declared around what is at `range`, the
    /// nearest first: the functions, the classes, their members, the variables
    /// and the keys of the objects it is in.
    pub fn names_around(&self, range: ByteRange) -> impl Iterator<Item = ByteRange> + '_ {
        self.parts_around(range)
            .filter(|holder| holder.is != Is::Case)
            .filter_map(|holder| holder.name)
    }

    /// The heads of the code that holds what is at `range`, the nearest first:
    /// what is before each function, class or block in the statement that one is
    /// in, as `done.then(` is in `done.then(() => { … })`, and what each case is
    /// for.
    #[must_use]
    pub fn heads_around(&self, range: ByteRange) -> Vec<ByteRange> {
        let mut heads = Vec::new();
        // From where on the code last found has a head, and where it starts.
        let mut code: Option<(u64, u64)> = None;
        for holder in self.parts_around(range) {
            let start = holder.range.start();
            match holder.is {
                Is::Code => heads.extend(code.replace((start, start))),
                Is::Case => {
                    heads.extend(code.take());
                    heads.extend(holder.name.map(|name| (start, name.end())));
                }
                Is::Given | Is::Part => code = code.map(|(_, end)| (start, end)),
            }
        }
        heads.extend(code);
        let heads = heads.into_iter().filter(|(start, end)| start < end);
        heads
            .filter_map(|(start, end)| ByteRange::new(start, end).ok())
            .collect()
    }

    /// The parts of the code that hold what is at `range` and more, the
    /// smallest first: a call, a statement, a function, and what else has an
    /// end of its own.
    fn parts_around(&self, range: ByteRange) -> impl Iterator<Item = &Holder> + '_ {
        self.up_from(self.last_before(range.start() + 1))
            .filter(|holder| holder.is != Is::Given)
            .filter(move |part| range.end() <= part.range.end() && part.range != range)
    }

    /// Those that are in the code that has what is at `range`, and are no code.
    fn parts_in_statement(&self, range: ByteRange) -> impl Iterator<Item = &Holder> + '_ {
        let parts = self.parts_around(range);
        parts.take_while(|part| !matches!(part.is, Is::Code | Is::Case))
    }

    /// The one right after `part` in what is around both, or else the one right
    /// before it.
    fn next(&self, part: &Holder, is_after: bool) -> Option<&Holder> {
        let first = if is_after {
            self.holders.get(self.count_before(part.range.end()))
        } else {
            self.last_before(part.range.start())
        };
        self.up_from(first)
            .find(|other| other.around == part.around)
    }

    /// The one that is `first`, and those around it, the nearest first.
    fn up_from<'a>(&'a self, first: Option<&'a Holder>) -> impl Iterator<Item = &'a Holder> {
        std::iter::successors(first, |holder| Some(&self.holders[holder.around?]))
    }

    /// The last one that starts before `at`.
    fn last_before(&self, at: u64) -> Option<&Holder> {
        self.holders[..self.count_before(at)].last()
    }

    /// How many start before `at`.
    fn count_before(&self, at: u64) -> usize {
        self.holders
            .partition_point(|holder| holder.range.start() < at)
    }
}

/// How many parts are looked at, at the most, for the one next to another.
const PASSED: usize = 8;

/// Where `span` is.
fn range(span: Span) -> Option<ByteRange> {
    ByteRange::new(u64::from(span.start), u64::from(span.end)).ok()
}

/// `holders` in the order each starts, one that holds another before that, with
/// the one around each.
fn nested(mut holders: Vec<Holder>) -> Vec<Holder> {
    holders.sort_by_key(|holder| (holder.range.start(), Reverse(holder.range.end())));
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
    /// The list each item is in.
    lists: BTreeMap<ByteRange, List>,
}

impl Finder {
    /// Put in what is at `span`, which has the name at `name`.
    fn holds(&mut self, span: Span, is: Is, name: Option<ByteRange>) {
        self.holders.extend(range(span).map(|range| Holder {
            range,
            is,
            name,
            around: None,
        }));
    }

    /// Put in that the list at `span` has `items`, each without the marks that
    /// only say of what type it is, and a template without its tag too. One that
    /// puts in more than one is none.
    fn lists<'a>(
        &mut self,
        span: Span,
        callee: Option<&Expression<'a>>,
        items: impl Iterator<Item = Option<&'a Expression<'a>>>,
    ) {
        let Some(list) = range(span) else {
            return;
        };
        let (name, is_call) = (callee.and_then(last_name), callee.is_some());
        for (index, item) in items.enumerate() {
            let list = List {
                range: list,
                name,
                index,
                is_call,
            };
            let item = item.map(Expression::get_inner_expression);
            let text = match item {
                Some(Expression::TaggedTemplateExpression(tagged)) => Some(tagged.quasi.span),
                _ => None,
            };
            let spans = item.map(GetSpan::span).into_iter().chain(text);
            let ranges = spans.filter_map(range);
            self.lists.extend(ranges.map(|item| (item, list)));
        }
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
    fn enter_node(&mut self, kind: AstKind<'a>) {
        let (is, name) = match kind {
            AstKind::Program(_) => return,
            AstKind::Function(function) => (Is::Code, function.id.as_ref().map(GetSpan::span)),
            AstKind::Class(class) => (Is::Code, class.id.as_ref().map(GetSpan::span)),
            AstKind::ArrowFunctionExpression(_)
            | AstKind::FunctionBody(_)
            | AstKind::ClassBody(_)
            | AstKind::StaticBlock(_)
            | AstKind::BlockStatement(_) => (Is::Code, None),
            AstKind::SwitchCase(case) => (Is::Case, case.test.as_ref().map(GetSpan::span)),
            AstKind::MethodDefinition(method) => (Is::Part, Some(method.key.span())),
            AstKind::PropertyDefinition(property) => (Is::Part, Some(property.key.span())),
            AstKind::VariableDeclarator(variable) => (Is::Part, Some(variable.id.span())),
            AstKind::ObjectProperty(property) => (Is::Part, Some(property.key.span())),
            _ => (Is::Part, None),
        };
        self.holds(kind.span(), is, name.and_then(range));
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        let given = Span::new(call.callee.span().end, call.span.end);
        self.holds(given, Is::Given, last_name(&call.callee));
        let items = call.arguments.iter().map(Argument::as_expression);
        self.lists(call.span, Some(&call.callee), items);
        walk::walk_call_expression(self, call);
    }

    fn visit_new_expression(&mut self, new: &NewExpression<'a>) {
        let given = Span::new(new.callee.span().end, new.span.end);
        self.holds(given, Is::Given, last_name(&new.callee));
        let items = new.arguments.iter().map(Argument::as_expression);
        self.lists(new.span, Some(&new.callee), items);
        walk::walk_new_expression(self, new);
    }

    fn visit_array_expression(&mut self, array: &ArrayExpression<'a>) {
        let items = array.elements.iter();
        let items = items.map(ArrayExpressionElement::as_expression);
        self.lists(array.span, None, items);
        walk::walk_array_expression(self, array);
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
            "add(1) // 'Save'",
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

    /// The lists the last `'Save'` of `text` is in, the one that has it first:
    /// each a call by its name, or an array, with which item that is.
    fn lists_of(text: &str) -> Vec<(&str, usize)> {
        let outline = Outline::of(text, Grammar::TsModule);
        let start = text.rfind("'Save'").unwrap() as u64;
        let mut item = ByteRange::new(start, start + 6).unwrap();
        let next = || {
            let list = outline.list_of(item)?;
            item = list.range;
            let name = list.name.map_or("", |name| part(text, name));
            Some((if list.is_call { name } else { "[]" }, list.index))
        };
        std::iter::from_fn(next).collect()
    }

    #[test]
    fn a_list_is_that_of_a_call_or_an_array_which_has_the_text_as_an_item() {
        for (text, lists) in [
            ("add('Save')", &[("add", 0)][..]),
            ("box.append(1, 'Save', 2)", &[("append", 1)]),
            ("new Option(label, 'Save')", &[("Option", 1)]),
            ("make()('Save')", &[("", 0)]),
            ("const all = ['Save']", &[("[]", 0)]),
            (
                "add(1, [2, ['Open', 'Save']])",
                &[("[]", 1), ("[]", 1), ("add", 1)],
            ),
            ("add(intent('Save'))", &[("intent", 0), ("add", 0)]),
            // One that is left out, or that puts in more, is one all the same.
            ("add(...all, 'Save')", &[("add", 1)]),
            ("all = [, ...all, 'Save']", &[("[]", 2)]),
            // What says of which type it is, and what is around it, is no part.
            ("add(('Save' as const), 1)", &[("add", 0)]),
            ("add('Save'!, 1)", &[("add", 0)]),
        ] {
            assert_eq!(lists_of(text), lists, "{text}");
        }
    }

    #[test]
    fn a_template_is_an_item_with_its_tag_and_without() {
        let text = "add(1, mf2`Save`)";
        let outline = Outline::of(text, Grammar::TsModule);
        for start in [7, 10] {
            let list = outline.list_of(ByteRange::new(start, 16).unwrap());
            assert_eq!(list.map(|list| list.index), Some(1), "{start}");
        }
    }

    #[test]
    fn a_part_of_an_item_is_in_no_list() {
        for text in [
            "add({ label: 'Save' })",
            "add(name + 'Save')",
            "add(b ? 'Save' : 1)",
            "add(...'Save')",
            "[...'Save']",
            "add(() => 'Save')",
            "label = 'Save'",
            "add('Save'.length)",
            "of<'Save'>(1)",
        ] {
            assert_eq!(lists_of(text), [], "{text}");
        }
    }

    /// Where the last `'Save'` of `text` is.
    fn last_of(text: &str) -> ByteRange {
        let start = text.rfind("'Save'").unwrap() as u64;
        ByteRange::new(start, start + 6).unwrap()
    }

    #[test]
    fn a_statement_is_all_that_has_the_text_in_the_code_it_is_in() {
        for (text, statement) in [
            ("a(1); if (b) { add(1, 'Save'); }", "add(1, 'Save');"),
            (
                "a(1)\nlist.append(new Option('Save'))",
                "list.append(new Option('Save'))",
            ),
            (
                "const a = { b: ['Save'] }, c = 1",
                "const a = { b: ['Save'] }, c = 1",
            ),
            ("done.then(() => { add('Save') })", "add('Save')"),
            ("class A { a = 1; b = 'Save' }", "b = 'Save'"),
            ("switch (a) { case 'b': add('Save'); c() }", "add('Save');"),
            // One may start with the text.
            ("a(1); 'Save' + b; c(1)", "'Save' + b;"),
            // One without a block is a part of what it is the body of.
            ("if (a) add('Save')", "if (a) add('Save')"),
            // There is none, or it is no more than the text.
            ("each(() => 'Save')", "'Save'"),
            ("'Save'", "'Save'"),
            ("{ add(1); /* 'Save' */ }", "'Save'"),
        ] {
            let outline = Outline::of(text, Grammar::TsModule);
            assert_eq!(
                part(text, outline.statement_of(last_of(text))),
                statement,
                "{text}"
            );
        }
    }

    /// What is next to the last `'Save'` of `text` and the parts that hold it,
    /// but for those that say `passed`: what is before each one, and what is
    /// after it.
    fn next_to<'a>(text: &'a str, passed: &str) -> [Vec<&'a str>; 2] {
        let outline = Outline::of(text, Grammar::TsModule);
        let is_passed = |range: ByteRange| part(text, range).contains(passed);
        let next = outline.next_to(last_of(text), is_passed);
        [false, true].map(|side| {
            let next = next.iter().filter(|(_, is_after)| *is_after == side);
            next.map(|(range, _)| part(text, *range)).collect()
        })
    }

    #[test]
    fn what_is_next_to_a_text_is_next_to_each_part_that_holds_it() {
        for (text, before, after) in [
            (
                "a(1)\nadd(1, b('Save'), 2)\nc(3)\n",
                &["1", "a(1)"][..],
                &["2", "c(3)"][..],
            ),
            // The text itself has more next to it in its list.
            ("a(1)\nadd('Open', 'Save')\nc(3)", &["a(1)"], &["c(3)"]),
            (
                "all = [{ a: 1, b: 'Save' }, { c: 2 }]",
                &["a: 1", "all"],
                &["{ c: 2 }"],
            ),
            // What is next to the code it is in is not next to it.
            (
                "a(1)\nb(() => { c(1); add('Save') }, 2)\nd(1)",
                &["c(1);"],
                &[],
            ),
            (
                "switch (a) { case 1: b(); case 2: add('Save'); c() }",
                &["2"],
                &["c()"],
            ),
            ("add('Save')", &[], &[]),
        ] {
            assert_eq!(next_to(text, "none"), [before, after], "{text}");
        }
    }

    #[test]
    fn one_that_is_passed_is_not_next_to_a_text() {
        let text = "a(1)\nadd('Save')\nrow('Save')\nlog(b('Save'))\n";
        assert_eq!(next_to(text, "'Save'")[0], ["a(1)"]);
        assert_eq!(next_to(text, "none")[0], ["row('Save')"]);
        // No more than a few are.
        let passed = |count: usize| format!("a(1)\n{}add('Save')", "row()\n".repeat(count));
        assert_eq!(next_to(&passed(PASSED - 1), "row")[0], ["a(1)"]);
        assert_eq!(next_to(&passed(PASSED), "row")[0], Vec::<&str>::new());
    }

    #[test]
    fn what_is_declared_around_a_text_is_told_by_its_name() {
        for (text, names) in [
            (
                "function a() { const b = () => { add('Save') } }",
                &["b", "a"][..],
            ),
            ("class A { b() { return 'Save' } }", &["b", "A"]),
            ("class A { static b = 'Save' }", &["b", "A"]),
            (
                "const a = { b: { 'c-d': 'Save' }, e: 1 }",
                &["'c-d'", "b", "a"],
            ),
            // What a case is for is not declared there.
            (
                "function a(b) { switch (b) { case c: add('Save') } }",
                &["a"],
            ),
            // One that has no name tells nothing, and nor does a call.
            ("a.b = function () { add('Save') }", &[]),
            ("a(class { b() { add('Save') } })", &["b"]),
            ("function a() {} class B {} add('Save')", &[]),
        ] {
            let start = text.rfind("'Save'").unwrap() as u64;
            let range = ByteRange::new(start, start + 6).unwrap();
            let outline = Outline::of(text, Grammar::TsModule);
            let found = outline.names_around(range).map(|name| part(text, name));
            assert_eq!(found.collect::<Vec<&str>>(), names, "{text}");
        }
    }

    #[test]
    fn the_head_of_a_code_is_what_its_statement_has_before_it() {
        for (text, heads) in [
            (
                "a(1)\nb.on('c', () => { add('Save') })",
                &["b.on('c', "][..],
            ),
            ("b.on('c', function () { add('Save') })", &["b.on('c', "]),
            ("a(1)\nif (b === 'c') { add('Save') }", &["if (b === 'c') "]),
            ("for (const a of b) add('Save')", &[]),
            (
                "for (const a of b) { add('Save') }",
                &["for (const a of b) "],
            ),
            ("a = { id: 'b', c: () => 'Save' }", &["a = { id: 'b', c: "]),
            ("class A { a = 1; b() { add('Save') } }", &["b"]),
            ("export class A { static { add('Save') } }", &["export "]),
            (
                "class A { static { a(1); b.on('c', () => 'Save') } }",
                &["b.on('c', "],
            ),
            // Other code may be before it there.
            ("a(() => { b() }, () => 'Save')", &["a(() => { b() }, "]),
            (
                "if (a) { b() } else { add('Save') }",
                &["if (a) { b() } else "],
            ),
            // One in another has a head of its own.
            (
                "a(1)\nb.on('c', () => { d(1)\nd.then(() => add('Save')) })",
                &["d.then(", "b.on('c', "],
            ),
            // A case says what it is for, and not what is before it.
            (
                "switch (a) { case 'b': c(); case 'd': add('Save') }",
                &["case 'd'"],
            ),
            (
                "switch (a) { case 'b': c.then(() => 'Save') }",
                &["c.then(", "case 'b'"],
            ),
            (
                "e(() => { switch (a) { case 'b': { c.then(() => 'Save') } } })",
                &["c.then(", "case 'b'", "e("],
            ),
            ("switch (a) { default: add('Save') }", &[]),
            // What is declared by its name has it, and no head but that.
            ("function a() { add('Save') }", &[]),
            ("add('Save')", &[]),
        ] {
            let start = text.rfind("'Save'").unwrap() as u64;
            let range = ByteRange::new(start, start + 6).unwrap();
            let outline = Outline::of(text, Grammar::TsModule);
            let found = outline.heads_around(range).into_iter();
            let found: Vec<&str> = found.map(|head| part(text, head)).collect();
            assert_eq!(found, heads, "{text}");
        }
    }

    #[test]
    fn a_source_that_cannot_be_read_has_no_calls() {
        assert_eq!(given_to("add('Save'"), Vec::<&str>::new());
    }
}
