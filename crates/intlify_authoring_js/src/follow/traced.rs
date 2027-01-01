// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! What is traced to explicit authoring.
//!
//! A value an `intent()` or `noIntent()` call gives was localized, or
//! excluded, where it was authored, so a sink takes it as it is. A value is
//! traced only through these forms: such a call; a read of a `const`
//! initialized with a traced value; a read, by a static property name, of an
//! object literal every property of which is a traced value or another such
//! object literal, a table, or of a `const` holding one; a direct call, by
//! name, of a function, a declaration or a `const` function expression or
//! arrow function, neither async nor a generator, every `return` of which
//! gives a traced value; and a conditional expression both branches of which
//! are traced. A name that a unit imports from another unit holds what it
//! holds there.
//!
//! What a name or a value holds is settled once all that it is made of is, so
//! neither the order of the declarations matters, nor that of the units, nor
//! how long a chain of names is. What is made of itself is never settled, and
//! so is not traced.

use std::collections::{BTreeMap, BTreeSet};
use std::iter::repeat;
use std::mem::take;
use std::ops::Range;
use std::sync::Arc;

use oxc_ast::ast::{Expression, IdentifierReference};
use oxc_semantic::Scoping;
use oxc_span::GetSpan;

use super::facts::{Facts, Is, NameId, Value, ValueId};
use super::gather::{facts, value_symbol};
use crate::binding::IntrinsicSymbols;
use crate::parse::Parsed;
use crate::syntax::transparent;

/// What a name holds, as far as a value at a sink is traced through it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Traced {
    /// A value an `intent()` or `noIntent()` call gave.
    Value,
    /// A function every `return` of which gives such a value.
    Function,
    /// An object literal of such values and further such objects.
    Table(Table),
}

/// What an object literal holds, by property name. Its clones share it, so
/// that a table many others hold is there once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Table {
    entries: Arc<BTreeMap<String, Traced>>,
    /// Whether it holds text, itself or in a table in it.
    holds_text: bool,
}

impl Drop for Table {
    /// Drops the tables in it one after another, not each by the one around
    /// it: they may be as deep as the unit has names.
    fn drop(&mut self) {
        let alone = |table: &mut Self| Arc::get_mut(&mut table.entries).map(take);
        let mut dropped = Vec::from_iter(alone(self));
        while let Some(entries) = dropped.pop() {
            for held in entries.into_values() {
                if let Traced::Table(mut table) = held {
                    dropped.extend(alone(&mut table));
                }
            }
        }
    }
}

impl From<BTreeMap<String, Traced>> for Traced {
    fn from(entries: BTreeMap<String, Traced>) -> Self {
        let holds_text = entries
            .values()
            .any(|held| matches!(held, Self::Value) || held.holds_text());
        Self::Table(Table {
            entries: Arc::new(entries),
            holds_text,
        })
    }
}

impl Traced {
    /// What a table holds at the property `name`, if it holds anything
    /// there.
    pub(crate) fn member(&self, name: &str) -> Option<&Self> {
        match self {
            Self::Table(table) => table.entries.get(name),
            _ => None,
        }
    }

    /// What a table holds, by property name. Nothing else has members.
    pub(crate) fn members(&self) -> impl Iterator<Item = (&str, &Self)> {
        let table = match self {
            Self::Table(table) => Some(table),
            _ => None,
        };
        table
            .into_iter()
            .flat_map(|table| table.entries.iter())
            .map(|(name, held)| (name.as_str(), held))
    }

    /// Whether this is a table that holds text, itself or in a table in it.
    pub(crate) fn holds_text(&self) -> bool {
        matches!(self, Self::Table(table) if table.holds_text)
    }

    const fn is_function(&self) -> bool {
        matches!(self, Self::Function)
    }
}

/// What the values and the names of one unit hold, for those that hold
/// something traced.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Traces {
    /// Where each expression is that gives a traced value.
    values: BTreeSet<(u32, u32)>,
    /// By where the name is declared first.
    names: BTreeMap<u32, Traced>,
}

impl Traces {
    /// What is traced in a unit that is read alone.
    pub(crate) fn alone(parsed: &Parsed<'_>, intrinsics: &IntrinsicSymbols) -> Self {
        let facts = facts(parsed, intrinsics);
        traces(&[&facts], []).pop().unwrap_or_default()
    }

    /// Whether `expression` gives a value traced to explicit authoring.
    pub(crate) fn traced(&self, expression: &Expression<'_>) -> bool {
        let span = transparent(expression).span();
        self.values.contains(&(span.start, span.end))
    }

    /// Whether some name holds a table that holds text.
    pub(crate) fn any_table_holds_text(&self) -> bool {
        self.names.values().any(Traced::holds_text)
    }

    /// What the name `identifier` reads holds, if anything traced.
    pub(crate) fn named(
        &self,
        identifier: &IdentifierReference<'_>,
        scoping: &Scoping,
    ) -> Option<&Traced> {
        let symbol = value_symbol(identifier, scoping)?;
        self.names.get(&scoping.symbol_span(symbol).start)
    }
}

#[cfg(test)]
impl Traces {
    /// What the name declared first at `start` holds.
    pub(crate) fn at(&self, start: u32) -> Option<&Traced> {
        self.names.get(&start)
    }
}

/// A name that one of the units imports from another of them, each by its
/// place among the units.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Import<'n> {
    pub(crate) by: usize,
    pub(crate) local: &'n str,
    pub(crate) from: usize,
    /// The name it has at the top level of the unit that declares it.
    pub(crate) name: &'n str,
}

/// What is traced in each of `units`, which import `imports` from each other.
pub(crate) fn traces<'n>(
    units: &[&Facts],
    imports: impl IntoIterator<Item = Import<'n>>,
) -> Vec<Traces> {
    let mut settling = Settling::new(units, imports);
    settling.settle();
    settling.traces(units)
}

/// Settles what each value and each name of some units holds, each once all
/// that it is made of is settled.
///
/// A value or a name has its place among those of all units: the values come
/// first, unit by unit, and then the names.
struct Settling<'f> {
    /// Each value, with the first places of its unit.
    values: Vec<(&'f Value, First)>,
    first: Vec<First>,
    /// Whether what each value holds is asked for, if that is a table.
    is_read: Vec<bool>,
    /// What each value and each name holds, of those settled so far.
    held: Vec<Option<Traced>>,
    /// How many of the parts that each value is made of are not settled.
    left: Vec<u32>,
    wholes: Wholes,
    /// Those settled whose wholes have not learnt of it yet.
    settled: Vec<u32>,
}

/// The places of the first value and of the first name of a unit.
#[derive(Debug, Clone, Copy)]
struct First {
    value: u32,
    name: u32,
}

impl First {
    const fn value(self, value: ValueId) -> u32 {
        self.value + value.0
    }

    const fn name(self, name: NameId) -> u32 {
        self.name + name.0
    }
}

/// The wholes of each part: the values that are made of it, and the names that
/// are given it.
struct Wholes {
    /// Where those of each part start in `all`, which is where those of the one
    /// before it end.
    starts: Vec<u32>,
    all: Vec<u32>,
}

impl Wholes {
    /// Those of `count` things, of which `parts` says each that is a part, with
    /// one of its wholes.
    fn of(count: usize, parts: &[(u32, u32)]) -> Self {
        let mut starts = vec![0; count + 1];
        for (part, _) in parts {
            starts[*part as usize] += 1;
        }
        let mut end = 0;
        for start in &mut starts {
            end += *start;
            *start = end;
        }
        // Each is put before those that are there, from the last of them on.
        let mut all = vec![0; parts.len()];
        for (part, whole) in parts.iter().rev() {
            let start = &mut starts[*part as usize];
            *start -= 1;
            all[*start as usize] = *whole;
        }
        Self { starts, all }
    }

    /// Where the wholes of `part` are in `all`.
    fn range(&self, part: u32) -> Range<usize> {
        let part = part as usize;
        self.starts[part] as usize..self.starts[part + 1] as usize
    }
}

impl<'f> Settling<'f> {
    fn new<'n>(units: &[&'f Facts], imports: impl IntoIterator<Item = Import<'n>>) -> Self {
        let values: usize = units.iter().map(|unit| unit.values.len()).sum();
        let names: usize = units.iter().map(|unit| unit.names.len()).sum();
        let count = place(values + names) as usize;
        let mut next = First {
            value: 0,
            name: place(values),
        };
        let mut first = Vec::with_capacity(units.len());
        for unit in units {
            first.push(next);
            next.value += place(unit.values.len());
            next.name += place(unit.names.len());
        }
        let values = units.iter().zip(&first);
        let values = values.flat_map(|(unit, first)| unit.values.iter().zip(repeat(*first)));
        let values: Vec<(&Value, First)> = values.collect();
        let mut left = Vec::with_capacity(values.len());
        let parts = parts(&values, &first, units, imports, &mut left);
        Self {
            is_read: read(&values, &first, units),
            values,
            first,
            held: vec![None; count],
            left,
            wholes: Wholes::of(count, &parts),
            settled: Vec::new(),
        }
    }

    fn settle(&mut self) {
        for value in 0..place(self.values.len()) {
            if self.left[value as usize] == 0 {
                self.hold(value, self.given(value));
            }
        }
        while let Some(part) = self.settled.pop() {
            for at in self.wholes.range(part) {
                let whole = self.wholes.all[at];
                let held = match self.left.get_mut(whole as usize) {
                    Some(left) => {
                        *left -= 1;
                        if *left > 0 {
                            continue;
                        }
                        self.given(whole)
                    }
                    // A name holds what it is given first. It may be given more
                    // where it names two functions, and holds one as soon as
                    // either is traced, whatever the other gives.
                    None => self.held[part as usize].clone(),
                };
                self.hold(whole, held);
            }
        }
    }

    /// Settle what the value or the name `place` holds, if it is not.
    fn hold(&mut self, place: u32, held: Option<Traced>) {
        let settled = &mut self.held[place as usize];
        if held.is_some() && settled.is_none() {
            *settled = held;
            self.settled.push(place);
        }
    }

    /// What the value `place` gives, as far as its parts hold something.
    fn given(&self, place: u32) -> Option<Traced> {
        let (value, first) = self.values[place as usize];
        let held = |value: &ValueId| self.held[first.value(*value) as usize].as_ref();
        let named = |name: &NameId| self.held[first.name(*name) as usize].as_ref();
        let is_text = |value: &ValueId| held(value) == Some(&Traced::Value);
        match &value.is {
            Is::Decided => Some(Traced::Value),
            Is::Name(name) => named(name).filter(|held| !held.is_function()).cloned(),
            Is::Call(name) => named(name)?.is_function().then_some(Traced::Value),
            Is::Member { of, name } => held(of)?.member(name).cloned(),
            Is::Either(values) => values.iter().all(is_text).then_some(Traced::Value),
            Is::Object(_) if !self.is_read[place as usize] => None,
            Is::Object(members) => {
                let member = |(name, value): &(String, ValueId)| {
                    let held = held(value).filter(|held| !held.is_function())?;
                    Some((name.clone(), held.clone()))
                };
                let members: Option<BTreeMap<_, _>> = members.iter().map(member).collect();
                members.map(Traced::from)
            }
            Is::Function(returned) => returned.iter().all(is_text).then_some(Traced::Function),
        }
    }

    /// What was settled, unit by unit.
    fn traces(mut self, units: &[&Facts]) -> Vec<Traces> {
        let mut traces = Vec::with_capacity(units.len());
        for (unit, first) in units.iter().zip(&self.first) {
            let values = unit.values.iter().zip(&self.held[first.value as usize..]);
            let values = values.filter(|(_, held)| **held == Some(Traced::Value));
            let values = values.map(|(value, _)| value.at).collect();
            let names = unit.names.iter();
            let names = names.zip(&mut self.held[first.name as usize..]);
            let names = names.filter_map(|(at, held)| Some((*at, held.take()?)));
            let names = names.collect();
            traces.push(Traces { values, names });
        }
        traces
    }
}

/// Each part of `values`, and each thing that a name of `units` is given, with
/// the value that is made of it, or the name. How many parts each value is made
/// of is put in `left`.
fn parts<'n>(
    values: &[(&Value, First)],
    first: &[First],
    units: &[&Facts],
    imports: impl IntoIterator<Item = Import<'n>>,
    left: &mut Vec<u32>,
) -> Vec<(u32, u32)> {
    let mut parts = Vec::new();
    for ((value, first), whole) in values.iter().zip(0..) {
        let before = parts.len();
        parts.extend(value.is.parts().map(|part| (first.value(part), whole)));
        parts.extend(value.is.name().map(|name| (first.name(name), whole)));
        left.push(place(parts.len() - before));
    }
    for (unit, first) in units.iter().zip(first) {
        let given = unit.given.iter();
        parts.extend(given.map(|(name, value)| (first.value(*value), first.name(*name))));
    }
    let named = |unit: usize, name: &str| {
        let name = units[unit].top.get(name)?;
        Some(first[unit].name(*name))
    };
    for import in imports {
        let there = named(import.from, import.name);
        parts.extend(there.zip(named(import.by, import.local)));
    }
    parts
}

/// Whether something asks for what each of `values` holds, where it is an
/// object literal: a name is given it, a member of it is read, or it is in
/// another such literal. What holds a table is made for these alone.
fn read(values: &[(&Value, First)], first: &[First], units: &[&Facts]) -> Vec<bool> {
    let mut is_read = vec![false; values.len()];
    for (unit, first) in units.iter().zip(first) {
        for (_, value) in &unit.given {
            is_read[first.value(*value) as usize] = true;
        }
    }
    // A value is after all that it is made of.
    for (place, (value, first)) in values.iter().enumerate().rev() {
        let asks = match &value.is {
            Is::Member { .. } => true,
            Is::Object(_) => is_read[place],
            _ => false,
        };
        if asks {
            for part in value.is.parts() {
                is_read[first.value(part) as usize] = true;
            }
        }
    }
    is_read
}

/// The place of what is added to a list of `len`.
fn place(len: usize) -> u32 {
    u32::try_from(len).expect("fewer values than that are held at one time")
}

#[cfg(test)]
mod tests {
    use oxc_allocator::Allocator;
    use oxc_ast::ast::Statement;

    use super::*;
    use crate::binding;
    use crate::grammar::Grammar;
    use crate::test_support::{bindings, parse, reporter, PRELUDE};

    /// Give `read` what is traced in `text`, after the intrinsics' import.
    fn reading<T>(text: &str, read: impl FnOnce(&Parsed<'_>, &Traces) -> T) -> T {
        let text = format!("{PRELUDE}{text}");
        let allocator = Allocator::default();
        let parsed = parse(&allocator, &text, Grammar::TsModule);
        let mut reporter = reporter(&text);
        let intrinsics = binding::scan(parsed.program, &bindings(), &mut reporter).unwrap();
        read(&parsed, &Traces::alone(&parsed, &intrinsics))
    }

    /// Whether the value the last statement of `text` assigns to `sink` is
    /// traced.
    fn traced(text: &str) -> bool {
        reading(text, |parsed, traces| {
            let Some(Statement::ExpressionStatement(last)) = parsed.program.body.last() else {
                panic!("the text ends with `sink = value`");
            };
            let Expression::AssignmentExpression(assignment) = &last.expression else {
                panic!("the text ends with `sink = value`");
            };
            traces.traced(&assignment.right)
        })
    }

    /// Whether what `text` has once, as `value`, is traced there.
    fn is_traced(text: &str, value: &str) -> bool {
        assert_eq!(text.matches(value).count(), 1, "{value} in {text}");
        let start = PRELUDE.len() + text.find(value).unwrap();
        let at = [start, start + value.len()].map(|at| u32::try_from(at).unwrap());
        reading(text, |_, traces| traces.values.contains(&at.into()))
    }

    /// What the first binding named `name` in `text` holds.
    fn held_by(text: &str, name: &str) -> Option<Traced> {
        reading(text, |parsed, traces| {
            let scoping = parsed.semantic.scoping();
            let symbol = scoping
                .symbol_ids()
                .find(|symbol| scoping.symbol_name(*symbol) == name)
                .expect("the name is bound");
            traces.at(scoping.symbol_span(symbol).start).cloned()
        })
    }

    const TABLE: &str = "const t = { save: intent('Save'), form: { title: intent('Title') } }\n";

    #[test]
    fn a_call_of_intent_or_no_intent_is_traced() {
        assert!(traced("sink = intent('Save')\n"));
        assert!(traced("sink = noIntent(name, 'Server text')\n"));
    }

    #[test]
    fn a_call_of_another_intrinsic_is_not_traced() {
        assert!(!traced("sink = mf2('Save')\n"));
    }

    #[test]
    fn an_optional_call_is_not_followed() {
        assert!(!traced(
            "const label = () => intent('Save')\nsink = label?.()\n"
        ));
    }

    #[test]
    fn an_optional_call_or_member_is_not_followed_where_more_is_read_of_it() {
        let label = "const label = () => intent('Save')\nsink = label?.()()\n";
        assert!(!is_traced(label, "label?.()"));
        let save = format!("{TABLE}sink = t?.save.length\n");
        assert!(!is_traced(&save, "t?.save"));
    }

    #[test]
    fn a_value_is_read_wherever_it_is() {
        for place in [
            "sink(HERE)",
            "sink?.(HERE)",
            "new Sink(HERE)",
            "HERE()",
            "HERE.length",
            "HERE['length']",
            "HERE ? 1 : 2",
            "flag ? HERE : 2",
            "flag ? 1 : HERE",
            "sink = t[HERE]",
            "sink = { [HERE]: 1 }",
            "sink = { [HERE]: intent('Save') }",
            "sink = { ...HERE }",
            "sink = { count: HERE, ...rest }",
            "sink = { ...rest, count: HERE }",
            "sink = { count: 1, show() { sink(HERE) } }",
            "sink = HERE + name",
            "sink = name + HERE",
            "sink = name + HERE + name",
            "sink = name - (name + HERE) * name",
            "sink = [HERE]",
            "sink = [...HERE]",
            "sink = `${HERE}`",
            "sink = (given = HERE) => given",
            "sink = (given = HERE) => { }",
            "sink = function (given = HERE) { }",
            "sink = async () => HERE",
            "sink = class { title = HERE }",
            "sink = class { static { sink(HERE) } }",
            "function label(given = HERE) { }",
            "function label() { sink(HERE); return 1 }",
            "class Label { title() { return HERE } }",
            "const { save = HERE } = t",
            "let [save = HERE] = t",
            "let save = HERE",
            "if (HERE) { }",
            "export default HERE",
        ] {
            let text = place.replace("HERE", "intent('Here')");
            assert!(is_traced(&text, "intent('Here')"), "{place}");
        }
    }

    #[test]
    fn a_call_through_parentheses_is_followed() {
        assert!(traced(
            "const label = () => intent('Save')\nsink = (label)()\n"
        ));
    }

    #[test]
    fn a_value_is_traced_through_what_changes_nothing_as_it_runs() {
        assert!(traced("sink = (intent('Save') as string)\n"));
        assert!(traced(
            "const label = (() => intent('Save')) satisfies Label\nsink = label()!\n"
        ));
    }

    #[test]
    fn what_an_operator_gives_is_not_followed() {
        for made in [
            "save || save",
            "save ?? save",
            "flag && save",
            "save + save",
        ] {
            let text = format!("const save = intent('Save')\nsink = {made}\n");
            assert!(!traced(&text), "{made}");
        }
        assert!(!traced("sink = (flag, intent('Save'))\n"));
        assert!(!traced("sink = other = intent('Save')\n"));
    }

    #[test]
    fn a_call_of_a_value_or_a_table_is_not_traced() {
        assert!(!traced("const save = intent('Save')\nsink = save()\n"));
        assert!(!traced(&format!("{TABLE}sink = t()\n")));
    }

    #[test]
    fn a_name_that_is_given_something_else_is_not_traced() {
        for given in [
            "let label = intent('Save')",
            "var label = intent('Save')",
            "const { label } = { label: intent('Save') }",
            "const { label = intent('Save') } = {}",
        ] {
            assert!(!traced(&format!("{given}\nsink = label\n")), "{given}");
        }
    }

    #[test]
    fn what_is_written_to_the_name_of_a_function_is_not_read() {
        let text = "function label() { return intent('Save') }\n\
                    label = () => name\nsink = label()\n";
        assert!(traced(text));
    }

    #[test]
    fn a_unit_that_runs_code_it_is_given_is_read_as_another() {
        let text = "function show(given) { eval(given) }\nsink = t.save\n";
        assert!(traced(&format!("{TABLE}{text}")));
    }

    #[test]
    fn a_name_is_read_as_the_innermost_scope_around_it_declares_it() {
        for (around, inside) in [
            ("const label = intent('A')", "const label = name"),
            ("const label = intent('A')", "let label = intent('B')"),
            ("const label = intent('A')", "function label() {}"),
            ("const label = name", "const label = intent('B')"),
        ] {
            let text = format!("{around}\nfunction show() {{ {inside}; return label }}\n");
            let is_inside = inside == "const label = intent('B')";
            assert_eq!(
                traced(&format!("{text}sink = show()\n")),
                is_inside,
                "{text}"
            );
            assert_eq!(
                traced(&format!("{text}sink = label\n")),
                !is_inside,
                "{text}"
            );
        }
        let text = "const label = intent('A')\n\
                    function show(label) { return label }\nsink = show(1)\n";
        assert!(!traced(text));
    }

    #[test]
    fn a_const_that_holds_a_function_is_not_followed() {
        assert!(!traced(
            "function label() { return intent('Save') }\nconst alias = label\nsink = alias()\n"
        ));
    }

    #[test]
    fn a_table_member_read_by_its_name_is_traced() {
        assert!(traced(&format!("{TABLE}sink = t.form.title\n")));
    }

    /// A chain of tables that starts at `first`, each of which holds the one
    /// before it twice, so that a copy of each would double with every line.
    fn doubled(first: &str) -> String {
        let chain = (1..=60).map(|level| {
            let before = level - 1;
            format!("const t{level} = {{ left: t{before}, right: t{before} }}\n")
        });
        format!("const t0 = {first}\n{}", chain.collect::<String>())
    }

    #[test]
    fn a_table_that_others_hold_many_times_is_there_once() {
        let text = doubled("{ save: intent('Save') }");
        let path = ".left.right".repeat(30);
        assert!(traced(&format!("{text}sink = t60{path}.save\n")));
        assert!(!traced(&format!("{text}sink = t60{path}.cancel\n")));
        assert!(held_by(&text, "t60").unwrap().holds_text());
    }

    #[test]
    fn a_table_of_tables_without_text_is_told_from_one_with_text() {
        assert!(!held_by(&doubled("{}"), "t60").unwrap().holds_text());
    }

    #[test]
    fn a_table_may_be_in_any_number_of_others() {
        let around = |held, _| BTreeMap::from([("save".to_owned(), held)]).into();
        let table = (0..100_000).fold(Traced::Value, around);
        assert!(table.holds_text());
        drop(table);
    }

    /// How many values hold a table in `text`.
    fn tables(text: &str) -> usize {
        let text = format!("{PRELUDE}{text}");
        let allocator = Allocator::default();
        let parsed = parse(&allocator, &text, Grammar::TsModule);
        let mut reporter = reporter(&text);
        let intrinsics = binding::scan(parsed.program, &bindings(), &mut reporter).unwrap();
        let facts = facts(&parsed, &intrinsics);
        let mut settling = Settling::new(&[&facts], []);
        settling.settle();
        let held = settling.held[..facts.values.len()].iter().flatten();
        held.filter(|held| matches!(held, Traced::Table(_))).count()
    }

    #[test]
    fn a_table_is_made_only_of_a_literal_that_something_asks_for() {
        const LITERAL: &str = "{ form: { title: intent('Title') } }";
        for (text, count) in [
            (format!("const t = {LITERAL}\n"), 2),
            (format!("sink = ({LITERAL}).form.title\n"), 3),
            (format!("sink({LITERAL})\n"), 0),
            (format!("const rows = [{LITERAL}]\n"), 0),
            (format!("sink = flag ? {LITERAL} : {LITERAL}\n"), 0),
            (format!("const rows = () => ({LITERAL})\n"), 0),
            (format!("const t = {{ form: {LITERAL}, at: 1 }}\n"), 0),
        ] {
            assert_eq!(tables(&text), count, "{text}");
        }
    }

    #[test]
    fn the_wholes_of_each_part_are_those_it_is_said_with() {
        let parts = [(3, 1), (0, 2), (3, 0), (1, 1), (3, 4)];
        let wholes = Wholes::of(5, &parts);
        let of = |part| wholes.all[wholes.range(part)].to_vec();
        assert_eq!(
            [0, 1, 2, 3, 4].map(of),
            [vec![2], vec![1], vec![], vec![1, 0, 4], vec![]]
        );
        assert_eq!(Wholes::of(1, &[]).range(0), 0..0);
    }

    #[test]
    fn an_optional_member_is_not_followed() {
        assert!(!traced(&format!("{TABLE}sink = t?.save\n")));
    }

    #[test]
    fn a_member_read_by_a_string_is_not_followed() {
        assert!(!traced(&format!("{TABLE}sink = t['save']\n")));
    }

    #[test]
    fn a_member_a_table_lacks_is_not_traced() {
        assert!(!traced(&format!("{TABLE}sink = t.cancel\n")));
    }

    #[test]
    fn a_member_of_a_value_is_not_traced() {
        assert!(!traced("const save = intent('Save')\nsink = save.length\n"));
    }

    #[test]
    fn a_table_itself_is_no_value() {
        assert!(!traced(&format!("{TABLE}sink = t.form\n")));
    }

    #[test]
    fn a_conditional_is_traced_only_when_both_branches_are() {
        assert!(traced(
            "const save = intent('Save')\nsink = flag ? save : intent('Cancel')\n"
        ));
        assert!(!traced(
            "const save = intent('Save')\nsink = flag ? save : other\n"
        ));
        assert!(!traced(
            "const save = intent('Save')\nsink = flag ? other : save\n"
        ));
    }

    #[test]
    fn a_conditional_of_tables_is_no_table() {
        assert!(!traced(&format!(
            "{TABLE}const u = flag ? t : t\nsink = u.save\n"
        )));
    }

    #[test]
    fn the_last_of_two_members_of_one_name_counts() {
        let members = |first: &str, last: &str| {
            traced(&format!(
                "const t = {{ save: {first}, save: {last} }}\nsink = t.save\n"
            ))
        };
        assert!(members("{}", "intent('Save')"));
        assert!(!members("intent('Save')", "{}"));
    }

    #[test]
    fn an_object_that_holds_something_else_is_no_table() {
        for member in [
            "count: 3",
            "mark: '…'",
            "close: 'Close'",
            "close() { return intent('Close') }",
            "get close() { return intent('Close') }",
            "set close(given) {}",
        ] {
            let text = format!("const t = {{ save: intent('Save'), {member} }}\nsink = t.save\n");
            assert!(!traced(&text), "{member}");
        }
    }

    #[test]
    fn an_object_with_a_spread_or_a_computed_name_is_no_table() {
        assert!(!traced(
            "const t = { ...rest, save: intent('Save') }\nsink = t.save\n"
        ));
        assert!(!traced(
            "const t = { ['save']: intent('Save') }\nsink = t.save\n"
        ));
    }

    #[test]
    fn an_object_with_a_function_member_is_no_table() {
        assert!(!traced(
            "function label() { return intent('Save') }\nconst t = { save: intent('Save'), label }\nsink = t.save\n"
        ));
    }

    #[test]
    fn a_generator_or_an_async_function_is_not_followed() {
        assert!(!traced(
            "function* label() { return intent('Save') }\nsink = label()\n"
        ));
        assert!(!traced(
            "async function label() { return intent('Save') }\nsink = label()\n"
        ));
        assert!(!traced(
            "const label = async () => intent('Save')\nsink = label()\n"
        ));
    }

    #[test]
    fn a_concise_arrow_that_gives_a_table_is_not_followed() {
        assert!(!traced(&format!(
            "{TABLE}const label = () => t\nsink = label()\n"
        )));
    }

    #[test]
    fn a_function_that_gives_a_table_is_not_followed() {
        for read in ["sink = table().save", "const u = table()\nsink = u.save"] {
            let text = format!("{TABLE}function table() {{ return t }}\n{read}\n");
            assert!(!traced(&text), "{read}");
        }
    }

    #[test]
    fn a_const_function_that_returns_other_text_is_not_followed() {
        assert!(!traced(
            "const label = function () { return 'Save' }\nsink = label()\n"
        ));
        assert!(!traced(
            "const label = () => { return 'Save' }\nsink = label()\n"
        ));
    }

    #[test]
    fn a_function_that_returns_nothing_gives_nothing() {
        for label in [
            "function label() { intent('Save') }",
            "const label = function () { intent('Save') }",
            "const label = () => { intent('Save') }",
        ] {
            assert!(!traced(&format!("{label}\nsink = label()\n")), "{label}");
        }
    }

    #[test]
    fn a_const_inside_a_const_function_is_followed() {
        assert!(traced(
            "const label = () => { const text = intent('Save'); return text }\nsink = label()\n"
        ));
    }

    #[test]
    fn a_function_declared_inside_a_function_is_followed() {
        assert!(traced(
            "function outer() { function inner() { return intent('Save') } return inner() }\nsink = outer()\n"
        ));
    }

    #[test]
    fn a_function_expression_is_followed_by_its_const_not_by_its_own_name() {
        let text = "const label = function own() { return intent('Save') }\n";
        assert_eq!(held_by(text, "label"), Some(Traced::Function));
        assert_eq!(held_by(text, "own"), None);
    }

    #[test]
    fn a_return_without_a_value_is_not_traced() {
        assert!(!traced(
            "function label(flag) { if (flag) return; return intent('Save') }\nsink = label(true)\n"
        ));
    }

    #[test]
    fn a_function_is_followed_by_what_it_returns_wherever_it_does() {
        assert!(traced(
            "function label(flag) { if (flag) return intent('Save') }\nsink = label(true)\n"
        ));
        assert!(!traced("function label() {}\nsink = label()\n"));
    }

    #[test]
    fn one_of_the_functions_of_one_name_is_enough() {
        let save = "intent('Save')";
        for [first, last] in [[save, "other"], ["other", save], [save, save]] {
            let text = format!(
                "function outer() {{\n  function label() {{ return {first} }}\n  function label() {{ return {last} }}\n  return label()\n}}\nsink = outer()\n"
            );
            assert!(traced(&text), "{first}, {last}");
        }
    }

    #[test]
    fn what_is_made_of_itself_is_not_traced() {
        assert!(!traced(
            "const a = flag ? b : intent('A')\nconst b = flag ? a : intent('B')\nsink = a\n"
        ));
        assert!(!traced(
            "function label() { return flag ? label() : intent('Save') }\nsink = label()\n"
        ));
    }

    #[test]
    fn a_name_is_traced_through_any_number_of_others_in_any_order() {
        let chain = |each: fn(usize) -> String| (1..=3_000).map(each).collect::<String>();
        let down = chain(|name| format!("const c{} = c{name}\n", name - 1));
        assert!(traced(&format!(
            "{down}const c3000 = intent('Save')\nsink = c0\n"
        )));
        let up = chain(|name| format!("function f{name}() {{ return f{}() }}\n", name - 1));
        assert!(traced(&format!(
            "{up}function f0() {{ return intent('Save') }}\nsink = f3000()\n"
        )));
    }

    #[test]
    fn a_const_of_a_namespace_is_traced_in_it() {
        let text = "namespace Words { const save = intent('Save'); export const title = save }\n";
        assert_eq!(held_by(text, "title"), Some(Traced::Value));
        assert_eq!(held_by(text, "Words"), None);
    }

    #[test]
    fn the_returns_of_functions_inside_a_function_do_not_count() {
        assert!(traced(
            "function label() {\n  function inner() { return 1 }\n  const arrow = () => { return 2 }\n  class Inner { method() { return 3 } }\n  return intent('Save')\n}\nsink = label()\n"
        ));
    }
}
