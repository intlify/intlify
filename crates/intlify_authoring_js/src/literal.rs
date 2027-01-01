// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The texts that some places of a source spell.
//!
//! An analysis says where a text is that nothing decides about, and a caller
//! that compares what a page shows with those reads what each place spells
//! here: a string, a template, or what strings and templates are added to, as
//! far as it is in the place. Each is read whole, since what a part of it is
//! may be known by another alone, as in markup that has a value in a tag.

use std::cmp::Reverse;

use intlify_authoring::ByteRange;
use oxc_allocator::Allocator;
use oxc_ast::ast::{
    BinaryExpression, BinaryOperator, Expression, StringLiteral, TaggedTemplateExpression,
    TemplateLiteral,
};
use oxc_ast_visit::{walk, Visit};
use oxc_parser::Parser;
use oxc_span::Span;

use crate::cooked::{read_part, Kind};
use crate::grammar::Grammar;
use crate::syntax::{has_letter, transparent};
use crate::undecided::property;

/// What stands in a text that [`spelled_in`] reads for what the source does not
/// spell there, such as a value. No page shows one.
pub const UNSPELLED: char = '\0';

/// The texts that the strings and the templates of `text` spell, a source
/// `grammar` reads, as far as they are in one of `places`. What is in one of
/// `others` is no part of a place around that, while a place in one of them is
/// read as any.
///
/// What a program adds to one text is one here, with an [`UNSPELLED`] for each
/// value in it, and for each part of it that is in no place. A value that spells
/// texts of its own, as the operands of a condition do, has each of them after
/// that. A text with no letter is left out.
#[must_use]
pub fn spelled_in(
    text: &str,
    grammar: Grammar,
    places: &[ByteRange],
    others: &[ByteRange],
) -> Vec<String> {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, text, grammar.source_type()).parse();
    let mut spelled = Spelled {
        text,
        places: innermost(places, others),
        texts: Vec::new(),
    };
    spelled.visit_program(&parsed.program);
    spelled.texts
}

/// What is in one of `places`, but for what is in one of `others` that starts
/// later: where each part of that starts and ends, in order. Of two that start
/// as one, the shorter is taken for the later, and of two as long, the place. A
/// place in another, with none of `others` between, is a part of that.
fn innermost(places: &[ByteRange], others: &[ByteRange]) -> Vec<(u64, u64)> {
    let of = |ranges: &[ByteRange], is_place| {
        let ranges = ranges.iter();
        let ranges = ranges.map(|range| (range.start(), Reverse(range.end()), is_place));
        ranges.collect::<Vec<_>>()
    };
    let mut ranges = [of(places, true), of(others, false)].concat();
    ranges.sort_unstable();
    // Each part, with a number that those of one place have in common.
    let mut out: Vec<((u64, u64), usize)> = Vec::new();
    let mut add = |from: u64, to: u64, of: Option<usize>| {
        let Some(of) = of.filter(|_| from < to) else {
            return;
        };
        match out.last_mut() {
            Some((last, same)) if last.1 == from && *same == of => last.1 = to,
            _ => out.push(((from, to), of)),
        }
    };
    // Where each of those ends that are around `at`, the innermost last.
    let mut around: Vec<(u64, Option<usize>)> = Vec::new();
    let (mut at, mut numbers) = (0, 0);
    for (start, Reverse(end), is_place) in ranges {
        while let Some(&(last, of)) = around.last() {
            let to = last.min(start);
            add(at, to, of);
            at = at.max(to);
            if last > start {
                break;
            }
            around.pop();
        }
        at = start;
        let of = is_place.then(|| {
            let around = around.last().and_then(|&(_, of)| of);
            around.unwrap_or_else(|| {
                numbers += 1;
                numbers
            })
        });
        around.push((end, of));
    }
    while let Some((end, of)) = around.pop() {
        add(at, end, of);
        at = at.max(end);
    }
    out.into_iter().map(|(part, _)| part).collect()
}

/// What some places of a source spell.
struct Spelled<'t> {
    text: &'t str,
    /// Where each place starts and ends, in order, no two of which have a part
    /// in common.
    places: Vec<(u64, u64)>,
    texts: Vec<String>,
}

/// A part of what a program makes one text of.
enum Part<'n, 'a> {
    /// What a literal spells at its content, of the kind that says how its
    /// escapes are read, if they are.
    Written(Span, Option<Kind>),
    Value(&'n Expression<'a>),
}

/// The parts of `literal`, the last first.
fn of_string<'n, 'a>(literal: &StringLiteral<'a>) -> Vec<Part<'n, 'a>> {
    // Without the quotation mark at either end.
    vec![Part::Written(literal.span.shrink(1), Some(Kind::String))]
}

/// The parts of `template`, the escapes in which are read as those of `kind`
/// are, if they are, the last first.
fn of_template<'n, 'a>(template: &'n TemplateLiteral<'a>, kind: Option<Kind>) -> Vec<Part<'n, 'a>> {
    let mut values = template.expressions.iter().map(Part::Value);
    let mut parts = Vec::with_capacity(template.quasis.len() + values.len());
    for element in &template.quasis {
        parts.push(Part::Written(element.span, kind));
        parts.extend(values.next());
    }
    parts.reverse();
    parts
}

/// The operands of `sum`, the last first.
fn of_sum<'n, 'a>(sum: &'n BinaryExpression<'a>) -> Vec<Part<'n, 'a>> {
    vec![Part::Value(&sum.right), Part::Value(&sum.left)]
}

/// Whether the text `tagged` makes is its template as that is spelled, as the
/// one of `String.raw` is. The source is read on its own, without what its names
/// are, so any `String` is taken for the global one.
fn is_raw(tagged: &TaggedTemplateExpression<'_>) -> bool {
    property(&tagged.tag).is_some_and(|(object, name)| {
        let of = transparent(object);
        name == "raw" && matches!(of, Expression::Identifier(of) if of.name == "String")
    })
}

/// What `source` spells between `start` and `end` as `String.raw` gives it: no
/// escape is read, and a line ends in a line feed, however it does there.
fn as_spelled(source: &str, (start, end): (u64, u64)) -> Option<String> {
    let at = |offset: u64| usize::try_from(offset).ok();
    let spelled = source.get(at(start)?..at(end)?)?;
    Some(spelled.replace("\r\n", "\n").replace('\r', "\n"))
}

/// Have `text` go on after what the source does not spell of it.
fn leave_out(text: &mut String) {
    if !text.ends_with(UNSPELLED) {
        text.push(UNSPELLED);
    }
}

impl Spelled<'_> {
    /// Read the one text that `parts` make, the last of which is the first, and
    /// then each of its values that is no part of it.
    fn read(&mut self, mut parts: Vec<Part<'_, '_>>) {
        let (mut text, mut values) = (String::new(), Vec::new());
        while let Some(part) = parts.pop() {
            let value = match part {
                Part::Written(content, kind) => {
                    self.spell(content, kind, &mut text);
                    continue;
                }
                Part::Value(value) => transparent(value),
            };
            match value {
                Expression::StringLiteral(literal) => parts.extend(of_string(literal)),
                Expression::TemplateLiteral(template) => {
                    parts.extend(of_template(template, Some(Kind::Template)));
                }
                Expression::TaggedTemplateExpression(tagged) if is_raw(tagged) => {
                    parts.extend(of_template(&tagged.quasi, None));
                }
                Expression::BinaryExpression(sum) if is_sum(sum) => parts.extend(of_sum(sum)),
                other => {
                    leave_out(&mut text);
                    values.push(other);
                }
            }
        }
        if has_letter(&text, false) {
            self.texts.push(text);
        }
        for value in values {
            self.visit_expression(value);
        }
    }

    /// Add what a literal spells, all of which is at `content`, to `text`, as
    /// far as that is in one of the places. Its escapes are read as those of
    /// `kind` are, if they are.
    fn spell(&self, content: Span, kind: Option<Kind>, text: &mut String) {
        let (start, end) = (u64::from(content.start), u64::from(content.end));
        let first = self.places.partition_point(|place| place.1 <= start);
        let places = self.places[first..].iter();
        let mut at = start;
        for place in places.take_while(|place| place.0 < end) {
            let part = (start.max(place.0), end.min(place.1));
            // One right after another is another text.
            if part.0 > start {
                leave_out(text);
            }
            let read = match kind {
                Some(kind) => read_part(self.text, part, kind),
                None => as_spelled(self.text, part),
            };
            match read {
                Some(read) => text.push_str(&read),
                None => leave_out(text),
            }
            at = part.1;
        }
        if at < end {
            leave_out(text);
        }
    }
}

/// Whether `operation` adds one operand to the other, which makes one text of
/// two where either is one.
fn is_sum(operation: &BinaryExpression<'_>) -> bool {
    operation.operator == BinaryOperator::Addition
}

impl<'a> Visit<'a> for Spelled<'_> {
    fn visit_string_literal(&mut self, literal: &StringLiteral<'a>) {
        self.read(of_string(literal));
    }

    fn visit_template_literal(&mut self, template: &TemplateLiteral<'a>) {
        self.read(of_template(template, Some(Kind::Template)));
    }

    fn visit_tagged_template_expression(&mut self, tagged: &TaggedTemplateExpression<'a>) {
        if is_raw(tagged) {
            self.read(of_template(&tagged.quasi, None));
        } else {
            walk::walk_tagged_template_expression(self, tagged);
        }
    }

    fn visit_binary_expression(&mut self, operation: &BinaryExpression<'a>) {
        if is_sum(operation) {
            self.read(of_sum(operation));
        } else {
            walk::walk_binary_expression(self, operation);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The texts that `text` spells in its parts `places`.
    fn spelled(text: &str, places: &[&str]) -> Vec<String> {
        spelled_but(text, places, &[])
    }

    /// The same, where each of its parts `others` is no part of a place.
    fn spelled_but(text: &str, places: &[&str], others: &[&str]) -> Vec<String> {
        let place = |part: &&str| {
            assert_eq!(text.matches(part).count(), 1, "{part} in {text}");
            let start = text.find(part).unwrap() as u64;
            ByteRange::new(start, start + part.len() as u64).unwrap()
        };
        let of = |parts: &[&str]| parts.iter().map(place).collect::<Vec<ByteRange>>();
        spelled_in(text, Grammar::TsModule, &of(places), &of(others))
    }

    #[test]
    fn a_string_is_read_as_a_program_reads_it() {
        for (source, text) in [
            ("'Save all'", "Save all"),
            ("\"It's done\"", "It's done"),
            (r"'It\'s done'", "It's done"),
            (r"'one\ntwo\u00e9\x41'", "one\ntwo\u{e9}A"),
            ("`Save all`", "Save all"),
            ("`two\r\nlines`", "two\nlines"),
            (r"`a \`b\``", "a `b`"),
        ] {
            let unit = format!("show('Other')\nshow({source})\n");
            assert_eq!(spelled(&unit, &[source]), [text], "{source}");
        }
    }

    #[test]
    fn a_template_is_read_as_its_tag_gives_it() {
        for (source, text) in [
            (r"String.raw`C:\temp ${n}`", "C:\\temp \0"),
            (r"String['raw']`one\ntwo`", "one\\ntwo"),
            (r"(String as any).raw`one\ntwo`", "one\\ntwo"),
            ("String.raw`two\r\nlines\rin all`", "two\nlines\nin all"),
            (r"('In ' + String.raw`C:\new`)", "In C:\\new"),
            // Any other reads the escapes, or may.
            (r"html`one\ntwo`", "one\ntwo"),
            (r"String.dedent`one\ntwo`", "one\ntwo"),
            (r"tags.raw`one\ntwo`", "one\ntwo"),
        ] {
            let unit = format!("show({source})\n");
            assert_eq!(spelled(&unit, &[source]), [text], "{source}");
        }
        // What that gives is a value of the text it is added to.
        let unit = r"show('In ' + html`one\ntwo`)";
        let value = r"'In ' + html`one\ntwo`";
        assert_eq!(spelled(unit, &[value]), ["In \0", "one\ntwo"]);
        // Of a part, what that spells is as its template is.
        let unit = r"b.innerHTML = String.raw`<b>C:\new</b>`";
        assert_eq!(spelled(unit, &[r"C:\new"]), ["\0C:\\new\0"]);
    }

    #[test]
    fn each_text_of_an_expression_is_read_with_a_mark_for_each_value_in_it() {
        for (value, texts) in [
            (
                "open ? 'Close' : `Open ${count} of ${all ?? 'none'} now`",
                &["Close", "Open \0 of \0 now", "none"][..],
            ),
            // What is added to one text is a part of it.
            (
                "'<a href=\"' + url + '\">Open</a>'",
                &["<a href=\"\0\">Open</a>"],
            ),
            (
                "`<a href=\"${url}\">` + label + `</a> ${`by ${name}`}`",
                &["<a href=\"\0\">\0</a> by \0"],
            ),
            ("('One ' + (two as string)) + `three`", &["One \0three"]),
            (
                "'One ' + (more ? ' two ' + count : 'none') + ' three'",
                &["One \0 three", " two \0", "none"],
            ),
            // Each other is a text of its own.
            ("pick('One', `two ${three}`)", &["One", "two \0"]),
            ("['One', 'two'].join(' and ')", &["One", "two", " and "]),
            ("'One' < two", &["One"]),
            ("html`<b>${one} it</b>`", &["<b>\0 it</b>"]),
            // A name, a number, and a string with no letter spell no text.
            ("name + 12 + ', '", &[]),
        ] {
            let unit = format!("a.title = {value}\n");
            assert_eq!(spelled(&unit, &[value]), texts, "{value}");
        }
    }

    #[test]
    fn of_a_string_that_holds_a_place_only_what_is_there_is_read() {
        let unit = concat!(
            "a.innerHTML = '<h1>It\\'s on</h1><p>Read on</p>'\n",
            "b.innerHTML = `<b title=\"Rename ${name}\">Rename</b> <i>Later</i>`\n",
        );
        for (places, text) in [
            (vec!["It\\'s on"], "\0It's on\0"),
            (vec!["Read on"], "\0Read on\0"),
            (vec!["Read on", "It\\'s on"], "\0It's on\0Read on\0"),
            (vec!["Rename ${name}"], "\0Rename \0"),
            (vec!["Rename</b> <i>Later"], "\0Rename</b> <i>Later\0"),
        ] {
            assert_eq!(spelled(unit, &places), [text], "{places:?}");
        }
    }

    #[test]
    fn a_place_in_another_is_read_once() {
        let unit = "a.title = `Open ${count ? 'now' : 'later'}`\n";
        let all = "`Open ${count ? 'now' : 'later'}`";
        assert_eq!(
            spelled(unit, &["'later'", all, "'now'"]),
            ["Open \0", "now", "later"]
        );
        // In one string, that is one text still.
        assert_eq!(
            spelled(
                "a('<p>Read <b>on</b></p>')\n",
                &["on", "'<p>Read <b>on</b></p>'"]
            ),
            ["<p>Read <b>on</b></p>"]
        );
        // One right after another is another.
        assert_eq!(
            spelled("a('<b>One</b>Two')\n", &["One", "</b>Two"]),
            ["\0One\0</b>Two"]
        );
    }

    #[test]
    fn no_part_is_empty_or_runs_back() {
        let of = |ranges: &[(u64, u64)]| {
            let ranges = ranges.iter();
            let ranges = ranges.map(|&(start, end)| ByteRange::new(start, end).unwrap());
            ranges.collect::<Vec<_>>()
        };
        for (places, others, parts) in [
            // One that starts, or ends, where what is around it does.
            (&[(2, 9)][..], &[(2, 4)][..], &[(4, 9)][..]),
            (&[(2, 9)], &[(6, 9)], &[(2, 6)]),
            (&[(2, 9)], &[(2, 9)], &[(2, 9)]),
            // One that starts in another and ends after it.
            (&[(2, 6)], &[(4, 9)], &[(2, 4)]),
            (&[(4, 9)], &[(2, 6)], &[(4, 9)]),
            (&[(2, 6), (4, 9)], &[], &[(2, 9)]),
        ] {
            assert_eq!(
                innermost(&of(places), &of(others)),
                parts,
                "{places:?} {others:?}"
            );
        }
    }

    #[test]
    fn what_is_in_a_place_and_is_told_of_on_its_own_is_no_part_of_that() {
        let template = "`<li title=\"A draft\">${state} ${row ? 'one' : 'two'} it</li>`";
        let all = format!("rows.map((row) => {template}).join('end')");
        let unit = format!("a.innerHTML = {all}\n");
        let whole = "<li title=\"A draft\">\0 \0 it</li>";
        for (places, others, texts) in [
            (vec![&*all], vec![], vec![whole, "one", "two", "end"]),
            // What is left of the template on either side of one.
            (
                vec![&all],
                vec!["A draft"],
                vec!["<li title=\"\0\">\0 \0 it</li>", "one", "two", "end"],
            ),
            (vec![&all], vec!["'two'", "'end'"], vec![whole, "one"]),
            // A place in one of those is a place all the same.
            (vec![&all, "'one'"], vec![template], vec!["one", "end"]),
            // So is one that two diagnostics tell of.
            (
                vec![&all, template],
                vec![template],
                vec![whole, "one", "two", "end"],
            ),
            // And one of those that no place is around has none.
            (vec!["'one'"], vec!["'two'"], vec!["one"]),
        ] {
            assert_eq!(
                spelled_but(&unit, &places, &others),
                texts,
                "{places:?} {others:?}"
            );
        }
        // Two places in one of those, one right after the other, are two.
        assert_eq!(
            spelled_but(
                "a('<b>One</b>Two')\n",
                &["One", "</b>Two"],
                &["<b>One</b>Two"]
            ),
            ["\0One\0</b>Two"]
        );
    }

    #[test]
    fn what_no_program_can_read_spells_nothing() {
        let unit = "a = tag`\\u{110000} is none`\n";
        assert!(spelled(unit, &["`\\u{110000} is none`"]).is_empty());
        assert_eq!(spelled(unit, &["is none"]), ["\0is none"]);
        assert!(spelled("a = 'Never ends\n", &["Never ends"]).is_empty());
        assert!(spelled("a = 'Save'\n", &[]).is_empty());
    }

    #[test]
    fn a_long_sum_is_read_in_as_little_of_the_stack_as_a_short_one() {
        let sum = vec!["'So'"; 40_000].join(" + ");
        let unit = format!("a = {sum}\n");
        assert_eq!(spelled(&unit, &[&sum]), ["So".repeat(40_000)]);
    }
}
