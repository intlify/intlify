// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Reading a message under the profile.
//!
//! Declarations are read in order and kept, each with what its expression
//! reads and the function it applies, so a target can evaluate each once.
//! A variable resolves to its declaration or parameter, the slot of the
//! parameter it stands for and, once `:number` or `:integer` applies, that
//! function and its options. A `.local` declaration without a function only
//! renames what its operand resolves to. Annotating a value that already
//! resolved through a numeric function is not supported, so each formatted
//! value has exactly one annotation and nothing is composed. A placeholder
//! keeps the variable it names as written, which its fallback value shows.

use std::collections::{BTreeSet, HashMap};

use intlify_authoring::{
    Declaration as SourceDeclaration, Expression, Function as SourceFunction,
    MarkupForm as SourceMarkupForm, MarkupPart, MessageBody, MessageProjection, PatternPart, Value,
    Variant as SourceVariant, VariantKey,
};

use unicode_normalization::UnicodeNormalization;

use crate::dates::date_time_literal;
use crate::model::{
    Body, Category, DateFunction, DateTimeFormat, DateTimeOptions, Declaration, Format, Formatting,
    Function, Isolation, Key, Kind, Literal, Markup, MarkupForm, MarkupOption, MarkupValue,
    NumberFormat, NumberOptions, Operand, OptionName, Part, Placeholder, Prepared, RuntimeOptions,
    Select, Selector, VariableOption, Variant,
};
use crate::options::{
    composed, composed_date, date_options, date_set_names, direction, in_order, number_options,
    set_date_option, set_names, set_option, unicode_options, Variables,
};
use crate::unsupported::Unsupported;

/// The kind of each of `parameters`, the canonical parameter names of the
/// source `message`, by the function the message applies to it, directly or
/// through renaming declarations: number for `:number` or `:integer`, text
/// for `:string`, and text or number when it applies none.
///
/// # Errors
///
/// Returns why the message is outside the profile when reading it fails
/// before every kind is known, such as a placeholder naming a variable that
/// is neither declared nor a parameter, or when it formats one parameter
/// both as text and as a number.
pub fn source_kinds(
    message: &MessageProjection,
    parameters: &[String],
) -> Result<Vec<Kind>, Unsupported> {
    let mut reader = Reader::new(parameters, None);
    reader.message(message)?;
    (0..parameters.len())
        .map(|slot| {
            let kinds: Vec<Kind> = [
                (&reader.strings, Kind::Text),
                (&reader.numbers, Kind::Number),
                (&reader.amounts, Kind::Amount),
                (&reader.dates, Kind::DateTime),
            ]
            .into_iter()
            .filter_map(|(slots, kind)| slots.contains(&slot).then_some(kind))
            .collect();
            match kinds.as_slice() {
                [] => Ok(Kind::TextOrNumber),
                [kind] => Ok(*kind),
                _ => Err(Unsupported::Kinds {
                    name: parameters[slot].clone(),
                    kinds,
                }),
            }
        })
        .collect()
}

/// Check `message` against the profile, with `parameters` its canonical
/// parameter names and `kinds` their kinds as the source message fixes them,
/// and give its prepared form.
///
/// # Errors
///
/// Returns the first reason the message is outside the profile, in
/// declaration order and then in the order of the body.
///
/// # Panics
///
/// Panics when `kinds` does not hold one kind per parameter.
pub fn prepare(
    message: &MessageProjection,
    parameters: &[String],
    kinds: &[Kind],
) -> Result<Prepared, Unsupported> {
    assert_eq!(
        parameters.len(),
        kinds.len(),
        "one kind per parameter is required"
    );
    let mut reader = Reader::new(parameters, Some(kinds));
    let body = reader.message(message)?;
    Ok(Prepared {
        kinds: kinds.to_vec(),
        literals: reader.literals,
        declarations: reader.declarations,
        body,
    })
}

/// Compare a translation with its source message, both under
/// `parameters`, the source's canonical parameter names, by the rules a
/// translation keeps beyond the kinds [`prepare`] checks: it selects on a
/// parameter by ordinal rules where the source does, and sets
/// `select=ordinal` on none the source does not. It applies to a parameter
/// only functions the source applies to it, `:number` and `:integer` in
/// each other's place, and reads it without one only where that formats it
/// as the source does. Every value it shows or selects on is one the source
/// does: shifted by the same offsets, in order, and in the same currency.
/// It gives the parameters the source leaves unannotated that the
/// translation formats with a numeric function, which a call may give text
/// that fails in this locale alone.
///
/// # Errors
///
/// Returns why reading either message fails, or, for the first parameter
/// the two disagree on, [`Unsupported::Ordinal`],
/// [`Unsupported::FunctionOf`], [`Unsupported::Unannotated`], or
/// [`Unsupported::MeaningOption`].
pub fn compare_translation(
    source: &MessageProjection,
    translation: &MessageProjection,
    parameters: &[String],
) -> Result<Vec<String>, Unsupported> {
    let mut read_source = Reader::new(parameters, None);
    read_source.message(source)?;
    let mut read_translation = Reader::new(parameters, None);
    read_translation.message(translation)?;
    let ordinal = |slot: usize| read_source.ordinals.contains(&slot);
    for &(slot, selects_ordinal) in &read_translation.selections {
        if selects_ordinal != ordinal(slot) {
            return Err(Unsupported::Ordinal(parameters[slot].clone()));
        }
    }
    if let Some(&slot) = read_translation
        .ordinals
        .iter()
        .find(|slot| !ordinal(**slot))
    {
        return Err(Unsupported::Ordinal(parameters[slot].clone()));
    }
    let source_uses = |slot: usize| {
        read_source
            .uses
            .iter()
            .filter(move |used| used.slot == slot)
    };
    // The values the source shows or selects on: the value after each of
    // its annotations, and the value as it is, which a placeholder without
    // one reads; for a date and time function, those its own expressions
    // show, each in the time zone it resolves. A value the translation shows
    // or selects on is one of them.
    let as_it_is = Meaning::default();
    let source_meanings = |slot: usize, function: Option<&'static str>| {
        source_uses(slot)
            .filter(move |source| function.is_none_or(|function| source.function == function))
            .map(|source| &source.meaning)
            .chain((function.is_none() && read_source.raw.contains(&slot)).then_some(&as_it_is))
    };
    let changed = |slot: usize, meaning: &Meaning, function: Option<&'static str>| {
        if source_meanings(slot, function).any(|source| source == meaning) {
            return None;
        }
        let kept = |same: fn(&Meaning, &Meaning) -> bool| {
            source_meanings(slot, function).any(|source| same(source, meaning))
        };
        let option = if !kept(|source, meaning| source.offsets == meaning.offsets) {
            "add or subtract"
        } else if !kept(|source, meaning| {
            source.offsets == meaning.offsets && source.currency == meaning.currency
        }) {
            "currency"
        } else {
            "timeZone"
        };
        Some(Unsupported::MeaningOption {
            name: parameters[slot].clone(),
            option: option.to_owned(),
        })
    };
    for used in &read_translation.uses {
        let function_of = || Unsupported::FunctionOf {
            name: parameters[used.slot].clone(),
            function: used.function.to_owned(),
        };
        if source_uses(used.slot).next().is_none() {
            // The source leaves it unannotated or formats it as text: a
            // translation may give it `:number` or `:integer`, with a
            // warning, and no other numeric function.
            if !used.plain() {
                return Err(function_of());
            }
            continue;
        }
        let same = source_uses(used.slot)
            .any(|source| source.function == used.function || (source.plain() && used.plain()));
        if !same {
            return Err(function_of());
        }
        if let Some(failure) = changed(
            used.slot,
            &used.meaning,
            used.dated().then_some(used.function),
        ) {
            return Err(failure);
        }
    }
    // Nor may it drop one: where both apply a date and time function to a
    // parameter, each time zone the source's expressions of it resolve, the
    // translation's resolve too, in any order and as often as it likes.
    for source in read_source.uses.iter().filter(|source| source.dated()) {
        let mut same = read_translation
            .uses
            .iter()
            .filter(|used| used.slot == source.slot && used.function == source.function)
            .peekable();
        if same.peek().is_some() && !same.any(|used| used.meaning == source.meaning) {
            return Err(Unsupported::MeaningOption {
                name: parameters[source.slot].clone(),
                option: "timeZone".to_owned(),
            });
        }
    }
    // Each variant keeps the markup of some variant of the source, at any
    // position and in any order.
    if let Some(markup) = read_translation
        .markups
        .iter()
        .find(|markup| !read_source.markups.contains(markup))
    {
        return Err(Unsupported::MarkupMismatch(markup.join(" ")));
    }
    for &slot in &read_translation.raw {
        let Some(first) = source_uses(slot).next() else {
            continue;
        };
        // A placeholder without an annotation formats a number as `:number`
        // and an amount as `:currency` do, so it keeps the source's function
        // where the source reads the value so too, applies one of those, or
        // takes an amount.
        let kept = read_source.raw.contains(&slot)
            || read_source.amounts.contains(&slot)
            || source_uses(slot).any(Use::plain);
        if !kept {
            return Err(Unsupported::Unannotated {
                name: parameters[slot].clone(),
                function: first.function.to_owned(),
            });
        }
        if let Some(failure) = changed(slot, &as_it_is, None) {
            return Err(failure);
        }
    }
    Ok(read_translation
        .numbers
        .iter()
        .filter(|slot| !read_source.numbers.contains(slot) && !read_source.strings.contains(slot))
        .map(|slot| parameters[*slot].clone())
        .collect())
}

/// What a variable or a literal operand resolves to.
#[derive(Debug, Clone)]
struct Binding {
    /// What an expression naming the variable reads; for a literal, set when
    /// the function applied to it says how it is taken.
    operand: Operand,
    /// The slot of the parameter the variable stands for, or `None` for a
    /// literal.
    slot: Option<usize>,
    /// The function the value resolved through, if any.
    format: Option<Format>,
    /// The literal the value is, through declarations that only rename it.
    literal: Option<String>,
    /// The isolate a `u:dir` the value resolved through names, if any.
    isolation: Option<Isolation>,
    /// Where the `select` of the value's numeric function comes from.
    select: SelectFrom,
    /// The declaration whose resolved options the value carries, when a
    /// call gives any.
    runtime: Option<usize>,
    /// What the options that fix a value's meaning made of it on its way.
    meaning: Meaning,
    /// What the declarations on its way did to the value itself, in order:
    /// each truncation by `:integer`, written `:integer`, and each amount
    /// `:offset` added or subtracted, written as [`Meaning`] writes it. A
    /// markup option carries the value as it is, where a placeholder shows
    /// it, so it compares these, and a placeholder only the offsets.
    steps: Vec<String>,
    /// The literal the value was read from, through declarations that
    /// annotate it or only rename it, if any.
    constant: Option<String>,
}

/// The text the message fixes for the value of `bound`: a literal it only
/// renames, or one a declaration annotates with `:string`, which keeps its
/// text. An option a variable with such a value gives is the message's, as
/// a literal is.
fn fixed_text(bound: &Binding) -> Option<&str> {
    match (&bound.literal, &bound.format) {
        (Some(literal), _) => Some(literal),
        (None, Some(Format::Text)) => bound.constant.as_deref(),
        _ => None,
    }
}

/// What the options that fix a value's meaning made of it, through every
/// annotation it resolved through: each amount `:offset` added or
/// subtracted, in order, as each applies to the value the one before
/// resolved to, the currency the last `:currency` that set one set, and the
/// `timeZone` the last date and time function that set one set, each written
/// as [`Reader::option_value`] writes it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Meaning {
    offsets: Vec<String>,
    currency: Option<String>,
    zone: Option<String>,
}

/// How a function takes a literal operand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Taken {
    /// As text.
    Text,
    /// As MF2's number literal.
    Number,
    /// As MF2's date/time literal.
    DateTime,
}

/// Where the `select` of a numeric value comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum SelectFrom {
    /// The default, for a value no annotation set it on.
    #[default]
    Default,
    /// A literal on the value's own annotation.
    Literal,
    /// A literal on the annotation of the value it annotates, which MF2
    /// does not select on.
    Operand,
}

/// A function an expression applies: its format, the isolate its `u:dir`
/// names, if any, where its `select` comes from, and the options of its
/// value a call gives.
struct Applied {
    format: Format,
    isolation: Option<Isolation>,
    select: SelectFrom,
    runtime: RuntimeOptions,
    meaning: Meaning,
}

/// An expression as read: what its fallback value shows, what its operand
/// resolves to, and the function it applies, if any.
struct Read {
    source: String,
    binding: Binding,
    applied: Option<Applied>,
}

/// One reading of a message.
struct Reader<'m> {
    parameters: &'m [String],
    /// The kinds to check numeric functions against; absent while the kinds
    /// of a source message are being found.
    kinds: Option<&'m [Kind]>,
    declared: HashMap<String, Binding>,
    literals: Vec<Literal>,
    declarations: Vec<Declaration>,
    /// The slots a numeric function applies to.
    numbers: BTreeSet<usize>,
    /// The slots `:string` applies to.
    strings: BTreeSet<usize>,
    /// The slots `:currency` applies to without a currency, as amounts.
    amounts: BTreeSet<usize>,
    /// The slots a date and time function applies to.
    dates: BTreeSet<usize>,
    /// The slots a numeric function with `select=ordinal` applies to.
    ordinals: BTreeSet<usize>,
    /// The slot each selector on a parameter selects on, and whether by
    /// ordinal rules.
    selections: Vec<(usize, bool)>,
    /// Each numeric function the message applies to a parameter.
    uses: Vec<Use>,
    /// The slots a placeholder reads without a function.
    raw: BTreeSet<usize>,
    /// The markup of each pattern, in reading order, each written as
    /// `{#name option=value}`, `{/name}`, or `{#name/}` with its options by
    /// name, and sorted: what a translation's variant keeps of a source
    /// variant.
    markups: Vec<Vec<String>>,
}

/// `text` as the inside of an MF2 quoted literal: `\\` and `|` escaped.
fn quoted_literal(text: &str) -> String {
    text.replace('\\', "\\\\").replace('|', "\\|")
}

/// A function a message applies to a parameter, by name, and what the
/// options that fix a value's meaning made of the value it resolves to:
/// every `add=1` or `subtract=$n` of `:offset` on its way, the last
/// `currency=USD` or `currency=$code` of `:currency`, and the `timeZone` a
/// date and time expression resolves, `timeZone=utc` or `timeZone=$zone`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Use {
    slot: usize,
    function: &'static str,
    meaning: Meaning,
}

impl Use {
    /// Whether the function is one of the two that format a plain number,
    /// which a translation may use in place of each other.
    fn plain(&self) -> bool {
        matches!(self.function, "number" | "integer")
    }

    /// Whether the function is one of the date and time functions, whose
    /// expressions each keep the time zone they resolve.
    fn dated(&self) -> bool {
        matches!(self.function, "date" | "time" | "datetime")
    }
}

/// What a value that carried `previous` means after a function with
/// `options`: an `add` or `subtract` among them applies after those before
/// it, and a `currency` replaces the one before. Each option value is
/// written as `written` gives it, with whether it is a literal, whose
/// currency is compared in capitals.
fn meaning_of(
    options: &[intlify_authoring::Opt],
    written: impl Fn(&Value) -> (String, bool),
    previous: &Meaning,
) -> Meaning {
    let mut meaning = previous.clone();
    for option in options {
        let name = option.name.as_str();
        if !matches!(name, "add" | "subtract" | "currency") {
            continue;
        }
        let written = match written(&option.value) {
            (value, true) if name == "currency" => value.to_ascii_uppercase(),
            (value, _) => value,
        };
        if name == "currency" {
            meaning.currency = Some(written);
        } else {
            meaning.offsets.push(format!("{name}={written}"));
        }
    }
    meaning
}

impl<'m> Reader<'m> {
    fn new(parameters: &'m [String], kinds: Option<&'m [Kind]>) -> Self {
        Self {
            parameters,
            kinds,
            declared: HashMap::new(),
            literals: Vec::new(),
            declarations: Vec::new(),
            numbers: BTreeSet::new(),
            strings: BTreeSet::new(),
            amounts: BTreeSet::new(),
            dates: BTreeSet::new(),
            ordinals: BTreeSet::new(),
            selections: Vec::new(),
            uses: Vec::new(),
            raw: BTreeSet::new(),
            markups: Vec::new(),
        }
    }

    fn message(&mut self, message: &MessageProjection) -> Result<Body, Unsupported> {
        for declaration in &*message.declarations {
            self.declare(declaration)?;
        }
        match &message.body {
            MessageBody::Pattern(pattern) => Ok(Body::Pattern(self.pattern(&pattern.parts)?)),
            MessageBody::Match(matcher) => {
                let selectors = matcher
                    .selectors
                    .iter()
                    .map(|name| self.selector(name))
                    .collect::<Result<Vec<_>, _>>()?;
                let variants = matcher
                    .variants
                    .iter()
                    .map(|variant| self.variant(variant, &selectors))
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(Body::Match {
                    selectors,
                    variants,
                })
            }
        }
    }

    fn declare(&mut self, declaration: &SourceDeclaration) -> Result<(), Unsupported> {
        // Attributes never affect formatting.
        let (name, read) = match declaration {
            SourceDeclaration::Input(input) => {
                let binding = self.resolve(&input.name)?;
                let applied = match &input.function {
                    Some(function) => Some(self.annotate(&binding, &input.name, function)?),
                    None => None,
                };
                let read = Read {
                    source: format!("${}", input.name),
                    binding,
                    applied,
                };
                (input.name.clone(), read)
            }
            SourceDeclaration::Local(local) => {
                (local.name.clone(), self.expression(&local.expression)?)
            }
        };
        let taken = match &read.applied {
            Some(Applied {
                format: Format::Number(_),
                ..
            }) => Taken::Number,
            Some(Applied {
                format: Format::DateTime(_),
                ..
            }) => Taken::DateTime,
            _ => Taken::Text,
        };
        let operand = self.operand_of(&read.binding, taken);
        let index = self.declarations.len();
        // A declaration resolves options of its own when a call gives some,
        // or when it does not take all those of the value it annotates;
        // otherwise its value carries those of that value.
        let (runtime, carried) = match &read.applied {
            Some(applied)
                if !applied.runtime.own.is_empty() || !applied.runtime.dropped.is_empty() =>
            {
                (applied.runtime.clone(), Some(index))
            }
            _ => (RuntimeOptions::default(), read.binding.runtime),
        };
        self.declarations.push(Declaration {
            operand,
            function: read.applied.as_ref().map(|applied| applied.format.clone()),
            runtime,
        });
        let meaning = read.applied.as_ref().map_or_else(
            || read.binding.meaning.clone(),
            |applied| applied.meaning.clone(),
        );
        // What the declaration does to the value it reads: `:integer`
        // truncates it, and the offsets its function adds come after those
        // of that value, as `meaning_of` adds them.
        let mut steps = read.binding.steps.clone();
        if let Some(applied) = &read.applied {
            if matches!(&applied.format, Format::Number(format) if format.function == Function::Integer)
            {
                steps.push(":integer".to_owned());
            }
            steps.extend(
                applied.meaning.offsets[read.binding.meaning.offsets.len()..]
                    .iter()
                    .cloned(),
            );
        }
        let (format, isolation, literal, select) = match read.applied {
            Some(applied) => (
                Some(applied.format),
                applied.isolation.or(read.binding.isolation),
                None,
                applied.select,
            ),
            None => (
                read.binding.format,
                read.binding.isolation,
                read.binding.literal,
                read.binding.select,
            ),
        };
        let binding = Binding {
            operand: Operand::Declared(index),
            slot: read.binding.slot,
            format,
            literal,
            isolation,
            select,
            runtime: carried,
            meaning,
            steps,
            constant: read.binding.constant,
        };
        self.declared.insert(name, binding);
        Ok(())
    }

    /// What `expression` reads, and the function it applies. Attributes
    /// never affect formatting.
    fn expression(&mut self, expression: &Expression) -> Result<Read, Unsupported> {
        let (source, binding, name) = match &expression.operand {
            Some(Value::Variable(variable)) => (
                format!("${}", variable.name),
                self.resolve(&variable.name)?,
                variable.name.as_str(),
            ),
            Some(Value::Literal(literal)) => (
                format!("|{}|", escaped(&literal.value)),
                Binding {
                    // Set when the function applied to it is known.
                    operand: Operand::Literal(usize::MAX),
                    slot: None,
                    format: None,
                    literal: Some(literal.value.clone()),
                    isolation: None,
                    select: SelectFrom::Default,
                    runtime: None,
                    meaning: Meaning::default(),
                    steps: Vec::new(),
                    constant: Some(literal.value.clone()),
                },
                literal.value.as_str(),
            ),
            None => return Err(Unsupported::NoOperand),
        };
        let applied = match &expression.function {
            Some(function) => Some(self.annotate(&binding, name, function)?),
            None => None,
        };
        Ok(Read {
            source,
            binding,
            applied,
        })
    }

    fn resolve(&self, name: &str) -> Result<Binding, Unsupported> {
        if let Some(binding) = self.declared.get(name) {
            return Ok(binding.clone());
        }
        self.parameters
            .iter()
            .position(|parameter| parameter == name)
            .map(|slot| Binding {
                operand: Operand::Parameter(slot),
                slot: Some(slot),
                format: None,
                literal: None,
                isolation: None,
                select: SelectFrom::Default,
                runtime: None,
                meaning: Meaning::default(),
                steps: Vec::new(),
                constant: None,
            })
            .ok_or_else(|| Unsupported::UnknownVariable(name.to_owned()))
    }

    /// What an expression reads of `binding`: its operand, or, for a value
    /// that is a literal, the literal as the function that applies to it
    /// takes it: a number for a numeric function, a Date-time for a date
    /// and time function, and text otherwise. Declarations that only rename
    /// a literal are not read.
    fn operand_of(&mut self, binding: &Binding, taken: Taken) -> Operand {
        let Some(literal) = &binding.literal else {
            return binding.operand;
        };
        self.literals.push(match taken {
            Taken::Number => Literal::Number(literal.clone()),
            // A date and time function took it only once it was one.
            Taken::DateTime => date_time_literal(literal)
                .map_or_else(|| Literal::Text(literal.clone()), Literal::DateTime),
            Taken::Text => Literal::Text(literal.clone()),
        });
        Operand::Literal(self.literals.len() - 1)
    }

    /// The function `function` applies to the value `name` resolved to:
    /// its format, the isolate its `u:dir` names, and the options of its
    /// value a call gives. A numeric function over a value that already
    /// resolved through one composes with it, as MF2 composes their options;
    /// `:string` and the numeric functions do not annotate each other's
    /// values.
    fn annotate(
        &mut self,
        binding: &Binding,
        name: &str,
        function: &SourceFunction,
    ) -> Result<Applied, Unsupported> {
        let numeric = match function.name.as_str() {
            "number" => Some(Function::Number),
            "integer" => Some(Function::Integer),
            "percent" => Some(Function::Percent),
            "offset" => Some(Function::Offset),
            "currency" => Some(Function::Currency),
            "date" | "time" | "datetime" => return self.annotate_date(binding, name, function),
            "string" => None,
            other => return Err(Unsupported::Function(other.to_owned())),
        };
        let previous = match (&binding.format, numeric) {
            (None, _) => None,
            (Some(Format::Number(previous)), Some(_)) => Some(previous),
            (Some(_), _) => return Err(Unsupported::Reannotated(name.to_owned())),
        };
        let (mut isolation, mut variables) = unicode_options(&function.options)?;
        let kind = self
            .kinds
            .zip(binding.slot)
            .map(|(kinds, slot)| kinds[slot]);
        let parameter = || self.parameters[binding.slot.unwrap_or_default()].clone();
        let Some(numeric) = numeric else {
            if kind == Some(Kind::Number) {
                return Err(Unsupported::NumberParameter(parameter()));
            }
            if kind == Some(Kind::Amount) {
                return Err(Unsupported::AmountParameter(parameter()));
            }
            if kind == Some(Kind::DateTime) {
                return Err(Unsupported::DateTimeParameter(parameter()));
            }
            if let Some(option) = function
                .options
                .iter()
                .find(|option| !matches!(option.name.as_str(), "u:dir" | "u:id"))
            {
                return Err(Unsupported::Option {
                    function: "string".to_owned(),
                    option: option.name.clone(),
                });
            }
            let mut fixed = NumberOptions::default();
            let own = self.variables(variables, &mut fixed, &mut isolation, Function::Number)?;
            self.strings.extend(binding.slot);
            let runtime = runtime_options(binding, isolation.is_some(), &[], own);
            return Ok(Applied {
                format: Format::Text,
                isolation,
                select: SelectFrom::Default,
                runtime,
                meaning: binding.meaning.clone(),
            });
        };
        if kind == Some(Kind::Text) {
            return Err(Unsupported::TextParameter(parameter()));
        }
        if kind == Some(Kind::Amount) && numeric != Function::Currency {
            return Err(Unsupported::AmountParameter(parameter()));
        }
        if kind == Some(Kind::DateTime) {
            return Err(Unsupported::DateTimeParameter(parameter()));
        }
        // A currency value is not a numeric operand of the other functions.
        if previous.is_some_and(|previous| previous.function == Function::Currency)
            && numeric != Function::Currency
        {
            return Err(Unsupported::Reannotated(name.to_owned()));
        }
        if let Some(literal) = &binding.literal {
            if !is_number_literal(literal) {
                return Err(Unsupported::BadOperand(literal.clone()));
            }
        }
        let (mut own, numeric_variables) = number_options(numeric, &function.options)?;
        variables.extend(numeric_variables);
        // In the order the options are written.
        variables.sort_by_key(|(option, _)| {
            function
                .options
                .iter()
                .position(|written| written.name == option.as_str())
        });
        let own_variables = self.variables(variables, &mut own, &mut isolation, numeric)?;
        in_order(&own, numeric)?;
        if numeric == Function::Offset {
            // Exactly one of `add` and `subtract`, a literal or a variable.
            let variables = own_variables
                .iter()
                .filter(|variable| {
                    matches!(variable.option, OptionName::Add | OptionName::Subtract)
                })
                .count();
            if usize::from(own.offset.is_some()) + variables != 1 {
                return Err(Unsupported::Offset);
            }
        }
        let set = function
            .options
            .iter()
            .any(|option| option.name == "select");
        let mut dropped = set_names(&own);
        match numeric {
            Function::Integer => dropped.extend([
                OptionName::MinimumFractionDigits,
                OptionName::MaximumFractionDigits,
                OptionName::MinimumSignificantDigits,
            ]),
            Function::Percent => dropped.extend([
                OptionName::MinimumIntegerDigits,
                OptionName::RoundingIncrement,
            ]),
            Function::Number | Function::Offset | Function::Currency => {}
        }
        let (options, select) = match previous {
            None if set => (own, SelectFrom::Literal),
            None => (own, SelectFrom::Default),
            Some(previous) => {
                let select = match (set, binding.select) {
                    (true, _) => SelectFrom::Literal,
                    (false, SelectFrom::Default) => SelectFrom::Default,
                    // `:percent` discards the `select` of the value it
                    // annotates, and always selects by plural rules.
                    (false, _) if numeric == Function::Percent => SelectFrom::Default,
                    (false, _) => SelectFrom::Operand,
                };
                (composed(&previous.options, &own, numeric)?, select)
            }
        };
        if numeric == Function::Currency {
            let priced = options.currency.is_some()
                || own_variables
                    .iter()
                    .any(|variable| variable.option == OptionName::Currency)
                || self.carries_currency(binding.runtime);
            let operand = || match &binding.literal {
                Some(literal) => format!("|{literal}|"),
                None => format!("${}", parameter()),
            };
            match (kind, priced) {
                (Some(Kind::Amount), true) => {
                    return Err(Unsupported::CurrencyOverride(parameter()));
                }
                (Some(Kind::Amount), false) => {}
                (Some(_), false) => return Err(Unsupported::NoCurrency(operand())),
                (None, false) if binding.literal.is_some() => {
                    return Err(Unsupported::NoCurrency(operand()));
                }
                (None, false) => self.amounts.extend(binding.slot),
                (_, true) => self.numbers.extend(binding.slot),
            }
        } else {
            self.numbers.extend(binding.slot);
        }
        if options.select == Select::Ordinal && select == SelectFrom::Literal {
            self.ordinals.extend(binding.slot);
        }
        let meaning = meaning_of(
            &function.options,
            |value| self.option_value(value),
            &binding.meaning,
        );
        if let Some(slot) = binding.slot {
            self.uses.push(Use {
                slot,
                function: numeric.as_str(),
                meaning: meaning.clone(),
            });
        }
        let runtime = runtime_options(binding, isolation.is_some(), &dropped, own_variables);
        Ok(Applied {
            format: Format::Number(NumberFormat {
                function: numeric,
                options,
            }),
            isolation,
            select,
            runtime,
            meaning,
        })
    }

    /// The options `variables` set when the expression is resolved. A
    /// variable whose text the message fixes, as [`fixed_text`] finds it,
    /// sets its option as the literal does, in `fixed` or `isolation`; any
    /// other is read then, through the declaration it names, if any.
    fn variables(
        &self,
        variables: Variables,
        fixed: &mut NumberOptions,
        isolation: &mut Option<Isolation>,
        function: Function,
    ) -> Result<Vec<VariableOption>, Unsupported> {
        let mut own = Vec::with_capacity(variables.len());
        for (option, variable) in variables {
            let bound = self.resolve(&variable)?;
            self.not_a_date(&bound, &variable)?;
            match fixed_text(&bound) {
                Some(literal) => match option {
                    OptionName::Direction => *isolation = direction(literal)?.or(*isolation),
                    OptionName::Id => {}
                    _ => set_option(fixed, function, option.as_str(), literal)?,
                },
                None => own.push(VariableOption {
                    option,
                    operand: bound.operand,
                }),
            }
        }
        Ok(own)
    }

    /// What the option value `value` stands for where a translation is
    /// compared with its source, and whether it is a literal: a literal by
    /// its value, and a variable by what its declarations read, a parameter
    /// by its name or a literal by its value, with what they did to it on
    /// the way in parentheses with it, so that an offset whose amount is
    /// itself shifted never reads as two offsets. A declaration's own name
    /// says nothing: another message may give it another value.
    fn option_value(&self, value: &Value) -> (String, bool) {
        let (read, literal, steps) = self.option_read(value);
        if steps.is_empty() {
            (read, literal)
        } else {
            (format!("({read} {})", steps.join(" ")), literal)
        }
    }

    /// What the option value `value` reads, as [`Self::option_value`] finds
    /// it, apart from what the declarations on the way did to it: the
    /// literal's value or the parameter's name, whether it is a literal,
    /// and those steps.
    fn option_read(&self, value: &Value) -> (String, bool, &[String]) {
        let name = match value {
            Value::Literal(literal) => return (literal.value.clone(), true, &[]),
            Value::Variable(variable) => &variable.name,
        };
        let Some(bound) = self.declared.get(name) else {
            return (format!("${name}"), false, &[]);
        };
        let mut operand = bound.operand;
        while let Operand::Declared(index) = operand {
            operand = self.declarations[index].operand;
        }
        let (read, literal) = match operand {
            Operand::Parameter(slot) => (format!("${}", self.parameters[slot]), false),
            Operand::Literal(index) => match &self.literals[index] {
                Literal::Text(text) | Literal::Number(text) => (text.clone(), true),
                // A Date-time is refused as an option value before it is
                // written; it is written all the same, never failing.
                Literal::DateTime(value) => (format!("{value:?}"), true),
            },
            Operand::Declared(_) => unreachable!("every declaration read was followed"),
        };
        (read, literal, &bound.steps)
    }

    /// The date and time function `function`, named `name`, applied to
    /// `binding`: a Date-time it formats with its options, which only a
    /// later date and time function annotates again, carrying only the
    /// override options.
    fn annotate_date(
        &mut self,
        binding: &Binding,
        name: &str,
        function: &SourceFunction,
    ) -> Result<Applied, Unsupported> {
        let date = match function.name.as_str() {
            "date" => DateFunction::Date,
            "time" => DateFunction::Time,
            _ => DateFunction::DateTime,
        };
        let previous = match &binding.format {
            None => None,
            Some(Format::DateTime(previous)) => Some(previous.options.clone()),
            Some(_) => return Err(Unsupported::Reannotated(name.to_owned())),
        };
        let kind = self
            .kinds
            .zip(binding.slot)
            .map(|(kinds, slot)| kinds[slot]);
        if kind.is_some_and(|kind| kind != Kind::DateTime) {
            return Err(Unsupported::NotDateTime(
                self.parameters[binding.slot.unwrap_or_default()].clone(),
            ));
        }
        if let Some(text) = &binding.literal {
            date_time_literal(text).ok_or_else(|| Unsupported::DateLiteral(text.clone()))?;
        }
        let (mut isolation, mut variables) = unicode_options(&function.options)?;
        let (mut own, date_variables) = date_options(date, &function.options)?;
        variables.extend(date_variables);
        variables.sort_by_key(|(option, _)| {
            function
                .options
                .iter()
                .position(|written| written.name == option.as_str())
        });
        let own_variables = self.date_variables(variables, &mut own, &mut isolation, date)?;
        // The literal a value was read from has no time zone of its own
        // without an offset, whether the expression reads it or a
        // declaration that annotates it.
        if own.time_zone.as_deref() == Some("input") {
            if let Some(constant) = &binding.constant {
                if date_time_literal(constant).is_some_and(|value| value.zone.is_none()) {
                    return Err(Unsupported::InputTimeZone(constant.clone()));
                }
            }
        }
        let dropped = date_set_names(&own);
        let options = match &previous {
            None => own,
            Some(previous) => composed_date(previous, &own),
        };
        let meaning = Meaning {
            zone: self
                .zone_of(&function.options)
                .or_else(|| binding.meaning.zone.clone()),
            ..binding.meaning.clone()
        };
        self.dates.extend(binding.slot);
        if let Some(slot) = binding.slot {
            self.uses.push(Use {
                slot,
                function: date.as_str(),
                meaning: meaning.clone(),
            });
        }
        let runtime = runtime_options(binding, isolation.is_some(), &dropped, own_variables);
        Ok(Applied {
            format: Format::DateTime(DateTimeFormat {
                function: date,
                options,
            }),
            isolation,
            select: SelectFrom::Default,
            runtime,
            meaning,
        })
    }

    /// The override options `variables` of the date and time function
    /// `date` set when the expression is resolved; a variable whose text the
    /// message fixes, as [`fixed_text`] finds it, sets its option as the
    /// literal does.
    fn date_variables(
        &self,
        variables: Variables,
        fixed: &mut DateTimeOptions,
        isolation: &mut Option<Isolation>,
        date: DateFunction,
    ) -> Result<Vec<VariableOption>, Unsupported> {
        let mut own = Vec::with_capacity(variables.len());
        for (option, variable) in variables {
            let bound = self.resolve(&variable)?;
            self.not_a_date(&bound, &variable)?;
            match fixed_text(&bound) {
                Some(literal) => match option {
                    OptionName::Direction => *isolation = direction(literal)?.or(*isolation),
                    OptionName::Id => {}
                    _ => set_date_option(fixed, date, option.as_str(), literal)?,
                },
                None => own.push(VariableOption {
                    option,
                    operand: bound.operand,
                }),
            }
        }
        Ok(own)
    }

    /// Refuse `bound`, the value of `variable`, as an option value when it
    /// is a Date-time.
    fn not_a_date(&self, bound: &Binding, variable: &str) -> Result<(), Unsupported> {
        let date_kind = self
            .kinds
            .zip(bound.slot)
            .is_some_and(|(kinds, slot)| kinds[slot] == Kind::DateTime);
        if date_kind || matches!(bound.format, Some(Format::DateTime(_))) {
            return Err(Unsupported::DateTimeParameter(variable.to_owned()));
        }
        Ok(())
    }

    /// The `timeZone` among `options`, written as [`Self::option_value`]
    /// writes it, a literal in lowercase.
    fn zone_of(&self, options: &[intlify_authoring::Opt]) -> Option<String> {
        let option = options.iter().find(|option| option.name == "timeZone")?;
        let (value, literal) = self.option_value(&option.value);
        Some(format!(
            "timeZone={}",
            if literal {
                value.to_ascii_lowercase()
            } else {
                value
            }
        ))
    }

    /// Whether the options a declaration resolves at a call, and those it
    /// carries in turn, include a currency.
    fn carries_currency(&self, carrier: Option<usize>) -> bool {
        let mut carrier = carrier;
        while let Some(index) = carrier {
            let runtime = &self.declarations[index].runtime;
            if runtime
                .own
                .iter()
                .any(|variable| variable.option == OptionName::Currency)
            {
                return true;
            }
            carrier = runtime.inherited;
        }
        false
    }

    /// A selector on `name`, which has to resolve through a declaration that
    /// applies a function, and not take its `select` from the value that
    /// function annotates.
    fn selector(&mut self, name: &str) -> Result<Selector, Unsupported> {
        let binding = self.resolve(name)?;
        if let Some(Format::Number(format)) = &binding.format {
            if format.function == Function::Currency {
                return Err(Unsupported::CurrencySelector(name.to_owned()));
            }
        }
        if let Some(Format::DateTime(_)) = &binding.format {
            return Err(Unsupported::DateSelector(name.to_owned()));
        }
        if binding.select == SelectFrom::Operand {
            return Err(Unsupported::InheritedSelect(name.to_owned()));
        }
        if let (Some(slot), Some(Format::Number(format))) = (binding.slot, &binding.format) {
            self.selections
                .push((slot, format.options.select == Select::Ordinal));
        }
        match (binding.operand, binding.format) {
            (Operand::Declared(declaration), Some(format)) => Ok(Selector {
                declaration,
                format,
                runtime: binding.runtime,
            }),
            _ => Err(Unsupported::Selector(name.to_owned())),
        }
    }

    fn variant(
        &mut self,
        variant: &SourceVariant,
        selectors: &[Selector],
    ) -> Result<Variant, Unsupported> {
        let keys = variant
            .keys
            .iter()
            .zip(selectors)
            .map(|(key, selector)| match key {
                VariantKey::Literal(literal) => key_of(&literal.value, &selector.format),
                VariantKey::CatchAll(_) => Ok(Key::CatchAll),
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Variant {
            keys,
            parts: self.pattern(&variant.parts)?,
        })
    }

    fn pattern(&mut self, parts: &[PatternPart]) -> Result<Vec<Part>, Unsupported> {
        let mut read = Vec::with_capacity(parts.len());
        self.markups.push(Vec::new());
        for part in parts {
            match part {
                PatternPart::Text(text) => match read.last_mut() {
                    Some(Part::Text(previous)) => previous.push_str(&text.value),
                    _ => read.push(Part::Text(text.value.clone())),
                },
                PatternPart::Expression(expression) => {
                    let expression = self.expression(expression)?;
                    read.push(Part::Placeholder(self.placeholder(expression)));
                }
                PatternPart::Markup(markup) => read.push(Part::Markup(self.markup(markup)?)),
            }
        }
        if let Some(markups) = self.markups.last_mut() {
            markups.sort();
        }
        Ok(read)
    }

    /// The markup `markup`: its form, name, and options. `u:id` is left out,
    /// as it shows nowhere, and `u:dir` refused, which MF2 makes a bad option
    /// of markup whatever its value. A variable option reads a parameter or
    /// a declaration, whose value has to be text or a number when the markup
    /// resolves; one that renames a literal gives the literal.
    fn markup(&mut self, markup: &MarkupPart) -> Result<Markup, Unsupported> {
        let mut options = Vec::with_capacity(markup.options.len());
        let mut written = Vec::with_capacity(markup.options.len());
        for option in &*markup.options {
            match option.name.as_str() {
                "u:dir" => return Err(Unsupported::MarkupDirection(markup.name.clone())),
                "u:id" => continue,
                _ => {}
            }
            let value = match &option.value {
                Value::Literal(literal) => MarkupValue::Literal(literal.value.clone()),
                Value::Variable(variable) => {
                    let bound = self.resolve(&variable.name)?;
                    self.not_a_date(&bound, &variable.name)?;
                    match &bound.literal {
                        Some(literal) => MarkupValue::Literal(literal.clone()),
                        None => MarkupValue::Variable(bound.operand),
                    }
                }
            };
            // A literal is compared by its value, and a variable by what it
            // reads, never by a declaration's own name, which another message
            // may give another value. What the declarations on the way did to
            // the value, each truncation and each offset, is written in
            // parentheses with it, as no option list is.
            written.push(match (&value, &option.value) {
                (MarkupValue::Variable(_), Value::Variable(_)) => {
                    let (read, literal, steps) = self.option_read(&option.value);
                    let read = if literal {
                        format!("|{}|", quoted_literal(&read))
                    } else {
                        read
                    };
                    if steps.is_empty() {
                        format!(" {}={read}", option.name)
                    } else {
                        format!(" {}=({read} {})", option.name, steps.join(" "))
                    }
                }
                (MarkupValue::Literal(literal), _) => {
                    format!(" {}=|{}|", option.name, quoted_literal(literal))
                }
                (MarkupValue::Variable(_), Value::Literal(_)) => {
                    unreachable!("a literal option is a literal value")
                }
            });
            options.push(MarkupOption {
                name: option.name.clone(),
                value,
            });
        }
        written.sort();
        let form = match markup.form {
            SourceMarkupForm::Open => MarkupForm::Open,
            SourceMarkupForm::Close => MarkupForm::Close,
            SourceMarkupForm::Standalone => MarkupForm::Standalone,
        };
        let (sigil, end) = match form {
            MarkupForm::Open => ("#", ""),
            MarkupForm::Close => ("/", ""),
            MarkupForm::Standalone => ("#", "/"),
        };
        if let Some(markups) = self.markups.last_mut() {
            markups.push(format!(
                "{{{sigil}{}{}{end}}}",
                markup.name,
                written.concat()
            ));
        }
        Ok(Markup {
            form,
            name: markup.name.clone(),
            options,
        })
    }

    /// The placeholder of `expression`: formatted with its own annotation's
    /// format or the one it resolved through, or, unannotated, as text for a
    /// literal and by its parameter's kind: a number with `:number`'s
    /// defaults, text as it is, and a parameter that takes either by the
    /// value's type. It is isolated as the last `u:dir` it resolved through
    /// names.
    fn placeholder(&mut self, expression: Read) -> Placeholder {
        let Read {
            source,
            binding,
            applied,
        } = expression;
        let annotated = applied.is_some();
        if !annotated && binding.format.is_none() && binding.literal.is_none() {
            self.raw.extend(binding.slot);
        }
        let (format, isolation, runtime) = match applied {
            Some(applied) => (
                Some(applied.format),
                applied.isolation.or(binding.isolation),
                applied.runtime,
            ),
            None => (
                binding.format.clone(),
                binding.isolation,
                RuntimeOptions {
                    inherited: binding.runtime,
                    ..RuntimeOptions::default()
                },
            ),
        };
        let format = match format {
            Some(Format::Text) => Formatting::Text,
            Some(Format::Number(format)) => Formatting::Number(format),
            Some(Format::DateTime(format)) => Formatting::DateTime(format),
            None if binding.literal.is_some() => Formatting::Text,
            None => match self
                .kinds
                .zip(binding.slot)
                .map(|(kinds, slot)| kinds[slot])
            {
                Some(Kind::Text) => Formatting::Text,
                Some(Kind::Number) => Formatting::Number(NumberFormat::plain()),
                Some(Kind::Amount) => Formatting::Number(NumberFormat {
                    function: Function::Currency,
                    options: NumberOptions::default(),
                }),
                Some(Kind::DateTime) => Formatting::DateTime(DateTimeFormat {
                    function: DateFunction::DateTime,
                    options: DateTimeOptions::default(),
                }),
                Some(Kind::TextOrNumber) | None => Formatting::ByType,
            },
        };
        let taken = match &format {
            Formatting::Number(_) => Taken::Number,
            Formatting::DateTime(_) => Taken::DateTime,
            _ => Taken::Text,
        };
        let operand = self.operand_of(&binding, taken);
        Placeholder {
            operand,
            source,
            isolation: isolation.unwrap_or_default(),
            format,
            annotated,
            runtime,
        }
    }
}

/// The options of a value a call gives, for an expression over `binding`
/// whose own annotation sets `dropped` with literals, and `u:dir` when
/// `direction` is set, and reads `own` from variables.
fn runtime_options(
    binding: &Binding,
    direction: bool,
    dropped: &[OptionName],
    own: Vec<VariableOption>,
) -> RuntimeOptions {
    let Some(inherited) = binding.runtime else {
        return RuntimeOptions {
            inherited: None,
            dropped: Vec::new(),
            own,
        };
    };
    let mut dropped = dropped.to_vec();
    if direction {
        dropped.push(OptionName::Direction);
    }
    RuntimeOptions {
        inherited: Some(inherited),
        dropped,
        own,
    }
}

/// `text` as MF2 writes it between bars: with each `\\` and `|` escaped.
fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        if matches!(character, '\\' | '|') {
            out.push('\\');
        }
        out.push(character);
    }
    out
}

/// Whether `text` is MF2's number literal of a finite number: an optional
/// `-`, `0` or digits without a leading zero, optional fraction digits, and
/// an optional exponent.
fn is_number_literal(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut at = usize::from(bytes.first() == Some(&b'-'));
    let digits = |at: &mut usize| {
        let start = *at;
        while bytes.get(*at).is_some_and(u8::is_ascii_digit) {
            *at += 1;
        }
        *at - start
    };
    let integer = at;
    match digits(&mut at) {
        0 => return false,
        1 => {}
        _ if bytes[integer] == b'0' => return false,
        _ => {}
    }
    if bytes.get(at) == Some(&b'.') {
        at += 1;
        if digits(&mut at) == 0 {
            return false;
        }
    }
    if matches!(bytes.get(at), Some(b'e' | b'E')) {
        at += 1;
        if matches!(bytes.get(at), Some(b'-' | b'+')) {
            at += 1;
        }
        if digits(&mut at) == 0 {
            return false;
        }
    }
    at == bytes.len() && text.parse::<f64>().is_ok_and(f64::is_finite)
}

/// The key a literal key value is under a selector of `format`: any text, in
/// NFC, for `:string`, and for a numeric function an integer, a plural
/// category, or neither.
fn key_of(value: &str, format: &Format) -> Result<Key, Unsupported> {
    if *format == Format::Text {
        return Ok(Key::Text(value.nfc().collect()));
    }
    if is_integer(value) {
        return Ok(Key::Integer(value.to_owned()));
    }
    Category::from_name(value)
        .map(Key::Category)
        .ok_or_else(|| Unsupported::Key(value.to_owned()))
}

/// Whether `value` is an integer as MF2 writes one: `0`, or digits without a
/// leading zero after an optional `-`.
fn is_integer(value: &str) -> bool {
    let digits = value.strip_prefix('-').unwrap_or(value);
    match digits.as_bytes() {
        [b'0'] => digits.len() == value.len(),
        [b'1'..=b'9', rest @ ..] => rest.iter().all(u8::is_ascii_digit),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{
        CurrencyDisplay, CurrencySign, DateFields, DateLength, DateTimeKind, DateTimeValue,
        FractionDigits, Grouping, NumberOptions, Offset, RoundingMode, Select, SignDisplay,
        TimePrecision, TimeZoneStyle,
    };
    use crate::test_support::analyzed;

    fn kinds_of(mf2: &str) -> Result<Vec<Kind>, Unsupported> {
        let (message, parameters) = analyzed(mf2);
        source_kinds(&message, &parameters)
    }

    /// Prepare the source `mf2` under the kinds it fixes itself.
    fn source(mf2: &str) -> Result<Prepared, Unsupported> {
        let (message, parameters) = analyzed(mf2);
        let kinds = source_kinds(&message, &parameters)?;
        prepare(&message, &parameters, &kinds)
    }

    /// Prepare the translation `mf2` under `kinds`.
    fn translated(mf2: &str, kinds: &[Kind]) -> Result<Prepared, Unsupported> {
        let (message, parameters) = analyzed(mf2);
        prepare(&message, &parameters, kinds)
    }

    fn number(options: NumberOptions) -> NumberFormat {
        NumberFormat {
            function: Function::Number,
            options,
        }
    }

    fn text(value: &str) -> Part {
        Part::Text(value.to_owned())
    }

    fn integer(options: NumberOptions) -> NumberFormat {
        NumberFormat {
            function: Function::Integer,
            options,
        }
    }

    /// A placeholder reading `operand` through the variable `variable`.
    fn placeholder(operand: Operand, variable: &str, format: Formatting, annotated: bool) -> Part {
        Part::Placeholder(Placeholder {
            operand,
            source: format!("${variable}"),
            isolation: Isolation::FirstStrong,
            format,
            annotated,
            runtime: RuntimeOptions::default(),
        })
    }

    /// A placeholder inserting the text parameter in `slot` as it is.
    fn value(slot: usize, variable: &str) -> Part {
        placeholder(Operand::Parameter(slot), variable, Formatting::Text, false)
    }

    /// A placeholder formatting the parameter in `slot` by the value's type.
    fn by_type(slot: usize, variable: &str) -> Part {
        placeholder(
            Operand::Parameter(slot),
            variable,
            Formatting::ByType,
            false,
        )
    }

    /// The first placeholder of `prepared`, a pattern.
    fn first_placeholder(prepared: Prepared) -> Placeholder {
        let Body::Pattern(parts) = prepared.body else {
            panic!("a pattern");
        };
        parts
            .into_iter()
            .find_map(|part| match part {
                Part::Placeholder(placeholder) => Some(placeholder),
                Part::Text(_) | Part::Markup(_) => None,
            })
            .expect("a placeholder")
    }

    /// The date and time format of the first placeholder of the source
    /// `mf2`.
    fn date_format(mf2: &str) -> DateTimeFormat {
        let Formatting::DateTime(format) = first_placeholder(source(mf2).unwrap()).format else {
            panic!("a date and time");
        };
        format
    }

    #[test]
    fn a_parameter_without_an_annotation_takes_text_or_a_number() {
        assert_eq!(kinds_of("Hello {$name}!"), Ok(vec![Kind::TextOrNumber]));
        assert_eq!(
            kinds_of(".input {$name}\n{{Hello {$name}!}}"),
            Ok(vec![Kind::TextOrNumber])
        );
        assert_eq!(kinds_of("Save"), Ok(vec![]));
    }

    #[test]
    fn a_string_annotation_makes_its_parameter_text() {
        assert_eq!(kinds_of("Hello {$name :string}!"), Ok(vec![Kind::Text]));
        assert_eq!(
            kinds_of(".input {$role :string}\n.match $role\nadmin {{A}}\n* {{B}}"),
            Ok(vec![Kind::Text])
        );
        assert_eq!(
            kinds_of(".local $who = {$name}\n{{{$who :string}}}"),
            Ok(vec![Kind::Text])
        );
    }

    #[test]
    fn a_parameter_formatted_as_text_and_as_a_number_has_no_kind() {
        assert_eq!(
            kinds_of("{$x :string} and {$x :number}"),
            Err(Unsupported::Kinds {
                name: "x".to_owned(),
                kinds: vec![Kind::Text, Kind::Number],
            })
        );
    }

    #[test]
    fn a_numeric_function_makes_its_parameter_a_number() {
        assert_eq!(kinds_of("Total: {$count :number}"), Ok(vec![Kind::Number]));
        assert_eq!(kinds_of("Total: {$count :integer}"), Ok(vec![Kind::Number]));
        assert_eq!(
            kinds_of(".input {$count :number}\n{{Total: {$count}}}"),
            Ok(vec![Kind::Number])
        );
        assert_eq!(
            kinds_of("{$count :number} by {$name}"),
            Ok(vec![Kind::Number, Kind::TextOrNumber])
        );
    }

    #[test]
    fn a_numeric_function_through_a_renaming_local_makes_the_parameter_a_number() {
        assert_eq!(
            kinds_of(".local $total = {$count}\n{{Total: {$total :number}}}"),
            Ok(vec![Kind::Number])
        );
        assert_eq!(
            kinds_of(".local $a = {$count}\n.local $b = {$a :integer}\n{{{$b}}}"),
            Ok(vec![Kind::Number])
        );
        // A local that only renames annotates nothing.
        assert_eq!(
            kinds_of(".local $who = {$name}\n{{Hello {$who}!}}"),
            Ok(vec![Kind::TextOrNumber])
        );
    }

    #[test]
    fn a_selector_makes_its_parameter_a_number() {
        assert_eq!(
            kinds_of(".input {$count :number}\n.match $count\none {{One}}\n* {{Many}}"),
            Ok(vec![Kind::Number])
        );
    }

    #[test]
    fn finding_kinds_fails_where_reading_the_message_fails() {
        assert_eq!(
            kinds_of("{$size :unit unit=meter}"),
            Err(Unsupported::Function("unit".to_owned()))
        );
    }

    #[test]
    fn a_pattern_of_text_and_values_is_prepared_as_it_was() {
        assert_eq!(
            source("Hello {$name}, {$name}!"),
            Ok(Prepared {
                kinds: vec![Kind::TextOrNumber],
                literals: vec![],
                declarations: vec![],
                body: Body::Pattern(vec![
                    text("Hello "),
                    by_type(0, "name"),
                    text(", "),
                    by_type(0, "name"),
                    text("!"),
                ]),
            })
        );
        assert_eq!(
            source("Save"),
            Ok(Prepared {
                kinds: vec![],
                literals: vec![],
                declarations: vec![],
                body: Body::Pattern(vec![text("Save")]),
            })
        );
    }

    #[test]
    fn adjacent_text_runs_are_merged() {
        // A literal placeholder is not text: its value is isolated.
        let prepared = source("a{|{|}b").unwrap();
        assert_eq!(prepared.literals, vec![Literal::Text("{".to_owned())]);
        assert_eq!(
            prepared.body,
            Body::Pattern(vec![
                text("a"),
                Part::Placeholder(Placeholder {
                    operand: Operand::Literal(0),
                    source: "|{|".to_owned(),
                    isolation: Isolation::FirstStrong,
                    format: Formatting::Text,
                    annotated: false,
                    runtime: RuntimeOptions::default(),
                }),
                text("b"),
            ])
        );
        let prepared = source("a\\{b").unwrap();
        assert_eq!(prepared.body, Body::Pattern(vec![text("a{b")]));
        // Runs the parser gives apart are one run.
        let message: MessageProjection = serde_json::from_value(serde_json::json!({
            "declarations": [],
            "body": {
                "kind": "pattern",
                "parts": [
                    { "kind": "text", "value": "a" },
                    { "kind": "text", "value": "b" },
                    { "kind": "expression", "operand": { "kind": "variable", "name": "x" }, "attributes": [] },
                    { "kind": "text", "value": "c" },
                    { "kind": "text", "value": "d" }
                ]
            }
        }))
        .unwrap();
        assert_eq!(
            prepare(&message, &["x".to_owned()], &[Kind::Text])
                .unwrap()
                .body,
            Body::Pattern(vec![text("ab"), value(0, "x"), text("cd")])
        );
    }

    #[test]
    fn an_annotated_placeholder_formats_with_its_options() {
        assert_eq!(
            source("{$size :number minimumFractionDigits=2 maximumFractionDigits=2} MB"),
            Ok(Prepared {
                kinds: vec![Kind::Number],
                literals: vec![],
                declarations: vec![],
                body: Body::Pattern(vec![
                    placeholder(
                        Operand::Parameter(0),
                        "size",
                        Formatting::Number(number(NumberOptions {
                            minimum_fraction_digits: Some(2),
                            maximum_fraction_digits: Some(2),
                            ..NumberOptions::default()
                        })),
                        true,
                    ),
                    text(" MB"),
                ]),
            })
        );
    }

    #[test]
    fn an_unannotated_number_placeholder_formats_with_the_defaults() {
        let prepared = source("{$count :number} = {$count}").unwrap();
        assert_eq!(
            prepared.body,
            Body::Pattern(vec![
                placeholder(
                    Operand::Parameter(0),
                    "count",
                    Formatting::Number(NumberFormat::plain()),
                    true,
                ),
                text(" = "),
                placeholder(
                    Operand::Parameter(0),
                    "count",
                    Formatting::Number(NumberFormat::plain()),
                    false,
                ),
            ])
        );
    }

    #[test]
    fn a_declared_format_applies_where_the_variable_is_used() {
        let prepared =
            source(".input {$count :integer useGrouping=never}\n{{{$count} items}}").unwrap();
        let format = integer(NumberOptions {
            use_grouping: Some(Grouping::Never),
            ..NumberOptions::default()
        });
        assert_eq!(
            prepared.declarations,
            vec![Declaration {
                operand: Operand::Parameter(0),
                function: Some(Format::Number(format.clone())),
                runtime: RuntimeOptions::default(),
            }]
        );
        assert_eq!(
            prepared.body,
            Body::Pattern(vec![
                placeholder(
                    Operand::Declared(0),
                    "count",
                    Formatting::Number(format),
                    false
                ),
                text(" items"),
            ])
        );
    }

    #[test]
    fn a_declaration_is_kept_with_what_it_reads_and_the_function_it_applies() {
        let prepared =
            source(".input {$count :integer}\n.local $n = {$count}\n.local $m = {$n}\n{{{$m}}}")
                .unwrap();
        let truncated = integer(NumberOptions::default());
        assert_eq!(
            prepared.declarations,
            vec![
                Declaration {
                    operand: Operand::Parameter(0),
                    function: Some(Format::Number(truncated.clone())),
                    runtime: RuntimeOptions::default(),
                },
                Declaration {
                    operand: Operand::Declared(0),
                    function: None,
                    runtime: RuntimeOptions::default(),
                },
                Declaration {
                    operand: Operand::Declared(1),
                    function: None,
                    runtime: RuntimeOptions::default(),
                },
            ]
        );
        assert_eq!(
            prepared.body,
            Body::Pattern(vec![placeholder(
                Operand::Declared(2),
                "m",
                Formatting::Number(truncated),
                false
            )])
        );
        // However many declarations a value passes through, it stands for
        // one parameter.
        assert_eq!(prepared.slot_of(Operand::Declared(2)), Some(0));
        assert_eq!(prepared.slot_of(Operand::Parameter(0)), Some(0));
    }

    #[test]
    fn a_placeholder_keeps_the_variable_it_names_and_where_its_function_applies() {
        // The declaration applies the function; the placeholder names the
        // local variable, not the parameter.
        let prepared = source(".local $foo = {$bar :number}\n{{bar {$foo}}}").unwrap();
        assert_eq!(
            prepared.declarations,
            vec![Declaration {
                operand: Operand::Parameter(0),
                function: Some(Format::Number(NumberFormat::plain())),
                runtime: RuntimeOptions::default(),
            }]
        );
        assert_eq!(
            prepared.body,
            Body::Pattern(vec![
                text("bar "),
                placeholder(
                    Operand::Declared(0),
                    "foo",
                    Formatting::Number(NumberFormat::plain()),
                    false
                ),
            ])
        );
        // A declaration that only renames leaves the function to the
        // placeholder.
        let prepared = source(".local $y = {$x}\n{{{$y :integer}}}").unwrap();
        assert_eq!(
            prepared.declarations,
            vec![Declaration {
                operand: Operand::Parameter(0),
                function: None,
                runtime: RuntimeOptions::default(),
            }]
        );
        assert_eq!(
            prepared.body,
            Body::Pattern(vec![placeholder(
                Operand::Declared(0),
                "y",
                Formatting::Number(integer(NumberOptions::default())),
                true
            )])
        );
        // A parameter without an annotation, through a declaration, is
        // formatted by its value's type.
        let prepared = source(".input {$name}\n{{Hi {$name}}}").unwrap();
        assert_eq!(
            prepared.body,
            Body::Pattern(vec![
                text("Hi "),
                placeholder(Operand::Declared(0), "name", Formatting::ByType, false),
            ])
        );
    }

    #[test]
    fn a_literal_operand_is_text_unless_a_numeric_function_takes_it() {
        let prepared = source("{42 :number} {|horse| :string} {foo}").unwrap();
        assert_eq!(
            prepared.literals,
            vec![
                Literal::Number("42".to_owned()),
                Literal::Text("horse".to_owned()),
                Literal::Text("foo".to_owned()),
            ]
        );
        let Body::Pattern(parts) = prepared.body else {
            panic!("a pattern");
        };
        let shown: Vec<(Operand, &str, &Formatting, bool)> = parts
            .iter()
            .filter_map(|part| match part {
                Part::Placeholder(placeholder) => Some((
                    placeholder.operand,
                    placeholder.source.as_str(),
                    &placeholder.format,
                    placeholder.annotated,
                )),
                Part::Text(_) | Part::Markup(_) => None,
            })
            .collect();
        assert_eq!(
            shown,
            [
                (
                    Operand::Literal(0),
                    "|42|",
                    &Formatting::Number(NumberFormat::plain()),
                    true
                ),
                (Operand::Literal(1), "|horse|", &Formatting::Text, true),
                (Operand::Literal(2), "|foo|", &Formatting::Text, false),
            ]
        );
        // A declaration applies its function to the literal; one that only
        // renames a literal is not read where a numeric function takes it.
        let prepared =
            source(".local $x = {1.25 :integer}\n.local $y = {|42|}\n{{{$x} {$y :number}}}")
                .unwrap();
        assert_eq!(
            prepared.literals,
            vec![
                Literal::Number("1.25".to_owned()),
                Literal::Text("42".to_owned()),
                Literal::Number("42".to_owned()),
            ]
        );
        assert_eq!(prepared.declarations[0].operand, Operand::Literal(0));
        assert_eq!(prepared.slot_of(Operand::Declared(0)), None);
        let Body::Pattern(parts) = prepared.body else {
            panic!("a pattern");
        };
        let Part::Placeholder(y) = &parts[2] else {
            panic!("a placeholder");
        };
        assert_eq!((y.operand, y.source.as_str()), (Operand::Literal(2), "$y"));
        // A literal's fallback escapes backslashes and bars.
        let prepared = source("{|C:\\\\ a\\|b| :string}").unwrap();
        let Body::Pattern(parts) = prepared.body else {
            panic!("a pattern");
        };
        let Part::Placeholder(placeholder) = &parts[0] else {
            panic!("a placeholder");
        };
        assert_eq!(placeholder.source, "|C:\\\\ a\\|b|");
    }

    #[test]
    fn number_literals_are_those_of_mf2_with_a_finite_value() {
        for literal in ["0", "-0", "42", "-1.5", "0.42e+1", "1E3", "1e-7", "12.50"] {
            assert!(is_number_literal(literal), "{literal}");
        }
        for literal in [
            "", "-", "01", "1.", ".5", "1e", "1e+", "+1", "0x1", "1_000", "１", "1e400", "- 1",
        ] {
            assert!(!is_number_literal(literal), "{literal}");
        }
        assert_eq!(escaped("C:\\"), "C:\\\\");
        assert_eq!(escaped("a|b"), "a\\|b");
    }

    #[test]
    fn u_dir_names_the_isolate_of_the_value_and_its_readers() {
        let isolation = |mf2: &str| {
            let prepared = source(mf2).unwrap();
            let Body::Pattern(parts) = prepared.body else {
                panic!("a pattern");
            };
            parts
                .iter()
                .find_map(|part| match part {
                    Part::Placeholder(placeholder) => Some(placeholder.isolation),
                    Part::Text(_) | Part::Markup(_) => None,
                })
                .unwrap()
        };
        assert_eq!(
            isolation("{$name :string u:dir=rtl}"),
            Isolation::RightToLeft
        );
        assert_eq!(
            isolation("{$n :number u:dir=ltr u:id=count}"),
            Isolation::LeftToRight
        );
        assert_eq!(
            isolation("{$name :string u:dir=auto}"),
            Isolation::FirstStrong
        );
        assert_eq!(
            isolation("{$name :string u:dir=inherit}"),
            Isolation::FirstStrong
        );
        assert_eq!(isolation("{$name}"), Isolation::FirstStrong);
        // A declaration's isolate carries to the placeholders that read it.
        assert_eq!(
            isolation(".local $w = {world :string u:dir=ltr}\n{{hello {$w}}}"),
            Isolation::LeftToRight
        );
    }

    #[test]
    fn attributes_never_affect_a_message() {
        assert_eq!(
            source("{$name @translate=no}").unwrap().body,
            source("{$name}").unwrap().body
        );
        assert!(source(".input {$name @x}\n{{{$name}}}").is_ok());
    }

    #[test]
    fn a_numeric_function_over_a_numeric_value_composes_with_it() {
        let format_of = |mf2: &str| {
            let prepared = source(mf2).unwrap();
            let Body::Pattern(parts) = prepared.body else {
                panic!("a pattern");
            };
            parts
                .iter()
                .find_map(|part| match part {
                    Part::Placeholder(placeholder) => Some(placeholder.format.clone()),
                    Part::Text(_) | Part::Markup(_) => None,
                })
                .unwrap()
        };
        // The placeholder's own options override the declaration's.
        assert_eq!(
            format_of(
                ".input {$n :number minimumFractionDigits=2 signDisplay=always}\n{{{$n :number minimumFractionDigits=1}}}"
            ),
            Formatting::Number(number(NumberOptions {
                minimum_fraction_digits: Some(1),
                sign_display: Some(SignDisplay::Always),
                ..NumberOptions::default()
            }))
        );
        // `:integer` takes none of the fraction digits and minimum
        // significant digits.
        assert_eq!(
            format_of(
                ".input {$n :number minimumFractionDigits=2 maximumFractionDigits=3 minimumSignificantDigits=2 maximumSignificantDigits=4 useGrouping=never}\n{{{$n :integer}}}"
            ),
            Formatting::Number(integer(NumberOptions {
                maximum_significant_digits: Some(4),
                use_grouping: Some(Grouping::Never),
                ..NumberOptions::default()
            }))
        );
        // A value truncated by `:integer` keeps its value under `:number`.
        let prepared =
            source(".local $x = {1.25 :integer}\n.local $y = {$x :number}\n{{{$y}}}").unwrap();
        assert_eq!(prepared.declarations[1].operand, Operand::Declared(0));
        assert_eq!(
            prepared.declarations[1].function,
            Some(Format::Number(NumberFormat::plain()))
        );
        // A selector may set its own select on a value whose select was set.
        assert!(source(
            ".local $sel = {1 :integer select=exact}\n.local $ok = {$sel :integer select=plural}\n.match $ok\n1 {{one}}\n* {{other}}"
        )
        .is_ok());
    }

    #[test]
    fn percent_makes_its_parameter_a_number_and_selects_by_plural_rules() {
        assert_eq!(kinds_of("{$share :percent}"), Ok(vec![Kind::Number]));
        // The ordinal `select` of the value it annotates is discarded.
        let prepared = source(
            ".input {$n :number select=ordinal}\n.local $p = {$n :percent}\n.match $p\none {{one}}\n* {{other}}",
        )
        .unwrap();
        let Body::Match { selectors, .. } = prepared.body else {
            panic!("a match");
        };
        let Format::Number(format) = &selectors[0].format else {
            panic!("a number");
        };
        assert_eq!(format.function, Function::Percent);
        assert_eq!(format.options.select, Select::Plural);
    }

    #[test]
    fn offset_takes_exactly_one_of_add_and_subtract() {
        for mf2 in [
            "{$n :offset add=1}",
            "{$n :offset subtract=99}",
            "{$n :offset add=$a}",
            ".local $a = {2}\n{{{$n :offset subtract=$a}}}",
        ] {
            assert!(source(mf2).is_ok(), "{mf2}");
        }
        for mf2 in [
            "{$n :offset}",
            "{$n :offset add=1 subtract=1}",
            "{$n :offset add=$a subtract=1}",
            "{$n :offset add=$a subtract=$s}",
        ] {
            assert_eq!(source(mf2).err(), Some(Unsupported::Offset), "{mf2}");
        }
        assert_eq!(
            source("{$n :offset add=100}").err(),
            Some(Unsupported::OptionValue {
                option: "add".to_owned(),
                value: "100".to_owned(),
            })
        );
        assert_eq!(
            source("{$n :offset add=1 minimumFractionDigits=1}").err(),
            Some(Unsupported::Option {
                function: "offset".to_owned(),
                option: "minimumFractionDigits".to_owned(),
            })
        );
        assert_eq!(kinds_of("{$n :offset add=1}"), Ok(vec![Kind::Number]));
    }

    #[test]
    fn an_offset_is_not_carried_to_later_annotations() {
        let prepared =
            source(".local $o = {$n :offset add=1 }\n{{{$o :number minimumFractionDigits=1}}}")
                .unwrap();
        let Body::Pattern(parts) = prepared.body else {
            panic!("a pattern");
        };
        let Part::Placeholder(placeholder) = &parts[0] else {
            panic!("a placeholder");
        };
        let Formatting::Number(format) = &placeholder.format else {
            panic!("a number");
        };
        assert_eq!(format.function, Function::Number);
        assert_eq!(format.options.offset, None);
        assert_eq!(format.options.minimum_fraction_digits, Some(1));
        let Some(Format::Number(declared)) = &prepared.declarations[0].function else {
            panic!("a number");
        };
        assert_eq!(declared.options.offset, Some(Offset::Add(1)));
    }

    #[test]
    fn currency_takes_an_amount_or_a_number_with_a_currency() {
        assert_eq!(kinds_of("{$price :currency}"), Ok(vec![Kind::Amount]));
        assert_eq!(
            kinds_of("{$n :currency currency=usd}"),
            Ok(vec![Kind::Number])
        );
        assert_eq!(
            kinds_of("{$n :currency currency=$code}"),
            Ok(vec![Kind::TextOrNumber, Kind::Number])
        );
        // One parameter both an amount and a number has no kind.
        assert_eq!(
            kinds_of("{$p :currency} or {$p :currency currency=EUR}"),
            Err(Unsupported::Kinds {
                name: "p".to_owned(),
                kinds: vec![Kind::Number, Kind::Amount],
            })
        );
        let prepared = source("{$n :currency currency=usd}").unwrap();
        let Body::Pattern(parts) = prepared.body else {
            panic!("a pattern");
        };
        let Part::Placeholder(placeholder) = &parts[0] else {
            panic!("a placeholder");
        };
        let Formatting::Number(format) = &placeholder.format else {
            panic!("a number");
        };
        assert_eq!(format.function, Function::Currency);
        assert_eq!(format.options.currency.as_deref(), Some("USD"));
    }

    #[test]
    fn currency_refuses_what_the_message_fixes_wrongly() {
        for (mf2, kinds, reason) in [
            (
                "{$price :currency currency=EUR}",
                &[Kind::Amount][..],
                Unsupported::CurrencyOverride("price".to_owned()),
            ),
            (
                "{$n :currency}",
                &[Kind::Number],
                Unsupported::NoCurrency("$n".to_owned()),
            ),
            (
                "{$price :number}",
                &[Kind::Amount],
                Unsupported::AmountParameter("price".to_owned()),
            ),
            (
                "{$price :string}",
                &[Kind::Amount],
                Unsupported::AmountParameter("price".to_owned()),
            ),
        ] {
            assert_eq!(translated(mf2, kinds).err(), Some(reason), "{mf2}");
        }
        assert_eq!(
            source("{42 :currency}").err(),
            Some(Unsupported::NoCurrency("|42|".to_owned()))
        );
        assert_eq!(
            source(".input {$p :currency}\n.match $p\n* {{x}}").err(),
            Some(Unsupported::CurrencySelector("p".to_owned()))
        );
        assert_eq!(
            source(".input {$p :currency}\n{{{$p :number}}}").err(),
            Some(Unsupported::Reannotated("p".to_owned()))
        );
        for (option, value) in [
            ("currencyDisplay", "never"),
            ("currency", "EURO"),
            ("currency", "E1R"),
            ("fractionDigits", "x"),
            ("currencySign", "negative"),
        ] {
            assert_eq!(
                source(&format!("{{$p :currency {option}={value}}}")).err(),
                Some(Unsupported::OptionValue {
                    option: option.to_owned(),
                    value: value.to_owned(),
                }),
                "{option}={value}"
            );
        }
        assert_eq!(
            source("{$p :number currency=EUR}").err(),
            Some(Unsupported::Option {
                function: "number".to_owned(),
                option: "currency".to_owned(),
            })
        );
    }

    #[test]
    fn currency_composes_its_options_across_annotations() {
        let prepared = source(
            ".input {$p :currency currencySign=accounting fractionDigits=0}\n{{{$p :currency currencyDisplay=code}}}",
        )
        .unwrap();
        let Body::Pattern(parts) = prepared.body else {
            panic!("a pattern");
        };
        let Part::Placeholder(placeholder) = &parts[0] else {
            panic!("a placeholder");
        };
        let Formatting::Number(format) = &placeholder.format else {
            panic!("a number");
        };
        assert_eq!(format.options.currency_sign, Some(CurrencySign::Accounting));
        assert_eq!(format.options.currency_display, Some(CurrencyDisplay::Code));
        assert_eq!(
            format.options.fraction_digits,
            Some(FractionDigits::Digits(0))
        );
    }

    #[test]
    fn date_and_time_functions_make_their_parameter_a_date_time() {
        assert_eq!(kinds_of("{$at :date}"), Ok(vec![Kind::DateTime]));
        assert_eq!(
            kinds_of("{$at :time} {$at :datetime}"),
            Ok(vec![Kind::DateTime])
        );
        assert_eq!(
            kinds_of(".local $d = {$at}\n{{{$d :date}}}"),
            Ok(vec![Kind::DateTime])
        );
        // A variable an option reads is no date.
        assert_eq!(
            kinds_of("{$at :time timeZone=$zone}"),
            Ok(vec![Kind::DateTime, Kind::TextOrNumber])
        );
        // One parameter both a date and something else has no kind.
        for (mf2, other) in [
            ("{$at :date} {$at :number}", Kind::Number),
            ("{$at :date} {$at :string}", Kind::Text),
            ("{$at :date} {$at :currency}", Kind::Amount),
        ] {
            assert_eq!(
                kinds_of(mf2),
                Err(Unsupported::Kinds {
                    name: "at".to_owned(),
                    kinds: vec![other, Kind::DateTime],
                }),
                "{mf2}"
            );
        }
    }

    #[test]
    fn a_date_placeholder_formats_with_its_options() {
        assert_eq!(
            date_format(
                "{$at :datetime dateFields=month-day dateLength=long timePrecision=second \
                 timeZoneStyle=short timeZone=|Asia/Tokyo| hour12=false calendar=Japanese}"
            ),
            DateTimeFormat {
                function: DateFunction::DateTime,
                options: DateTimeOptions {
                    fields: Some(DateFields::MonthDay),
                    length: Some(DateLength::Long),
                    precision: Some(TimePrecision::Second),
                    time_zone_style: Some(TimeZoneStyle::Short),
                    time_zone: Some("Asia/Tokyo".to_owned()),
                    hour12: Some(false),
                    calendar: Some("japanese".to_owned()),
                },
            }
        );
        assert_eq!(
            date_format("{$at :date fields=weekday length=short}"),
            DateTimeFormat {
                function: DateFunction::Date,
                options: DateTimeOptions {
                    fields: Some(DateFields::Weekday),
                    length: Some(DateLength::Short),
                    ..DateTimeOptions::default()
                },
            }
        );
        assert_eq!(
            date_format("{$at :time precision=hour}"),
            DateTimeFormat {
                function: DateFunction::Time,
                options: DateTimeOptions {
                    precision: Some(TimePrecision::Hour),
                    ..DateTimeOptions::default()
                },
            }
        );
    }

    #[test]
    fn a_date_function_takes_its_own_options_with_the_values_mf2_gives() {
        for (mf2, function, option) in [
            ("{$at :date precision=second}", "date", "precision"),
            ("{$at :date hour12=true}", "date", "hour12"),
            ("{$at :date timeZoneStyle=long}", "date", "timeZoneStyle"),
            ("{$at :time fields=year-month-day}", "time", "fields"),
            (
                "{$at :datetime fields=year-month-day}",
                "datetime",
                "fields",
            ),
            ("{$at :datetime length=long}", "datetime", "length"),
        ] {
            assert_eq!(
                source(mf2).err(),
                Some(Unsupported::Option {
                    function: function.to_owned(),
                    option: option.to_owned(),
                }),
                "{mf2}"
            );
        }
        for (function, option, value) in [
            ("date", "fields", "year-day"),
            ("date", "length", "full"),
            ("date", "timeZone", "Mars/Olympus"),
            ("date", "timeZone", "+24:00"),
            ("date", "calendar", "ab"),
            ("time", "hour12", "yes"),
            ("time", "precision", "minutes"),
            ("time", "timeZoneStyle", "full"),
        ] {
            assert_eq!(
                source(&format!("{{$at :{function} {option}=|{value}|}}")).err(),
                Some(Unsupported::OptionValue {
                    option: option.to_owned(),
                    value: value.to_owned(),
                }),
                "{function} {option}={value}"
            );
        }
        // The options that shape the text take only a literal.
        for (mf2, function, option) in [
            ("{$at :date fields=$f}", "date", "fields"),
            ("{$at :time timeZoneStyle=$s}", "time", "timeZoneStyle"),
            ("{$at :datetime dateLength=$l}", "datetime", "dateLength"),
        ] {
            assert_eq!(
                source(mf2).err(),
                Some(Unsupported::ShapeVariable {
                    function: function.to_owned(),
                    option: option.to_owned(),
                }),
                "{mf2}"
            );
        }
    }

    #[test]
    fn override_options_take_variables_and_renamed_literals() {
        // The parameters are `at`, `c`, `h`, and `zone`, in that order.
        let placeholder =
            first_placeholder(source("{$at :time timeZone=$zone hour12=$h calendar=$c}").unwrap());
        assert_eq!(
            placeholder.runtime.own,
            vec![
                VariableOption {
                    option: OptionName::TimeZone,
                    operand: Operand::Parameter(3),
                },
                VariableOption {
                    option: OptionName::Hour12,
                    operand: Operand::Parameter(2),
                },
                VariableOption {
                    option: OptionName::Calendar,
                    operand: Operand::Parameter(1),
                },
            ]
        );
        // A variable that only renames a literal sets its option as the
        // literal does, and is checked as one.
        assert_eq!(
            date_format(
                ".local $z = {|asia/tokyo|}\n.local $c = {|IslamicC|}\n\
                 {{{$at :time timeZone=$z calendar=$c}}}"
            )
            .options,
            DateTimeOptions {
                time_zone: Some("asia/tokyo".to_owned()),
                calendar: Some("islamic-civil".to_owned()),
                ..DateTimeOptions::default()
            }
        );
        assert_eq!(
            source(".local $z = {|Mars/Olympus|}\n{{{$at :time timeZone=$z}}}").err(),
            Some(Unsupported::OptionValue {
                option: "timeZone".to_owned(),
                value: "Mars/Olympus".to_owned(),
            })
        );
    }

    #[test]
    fn a_date_literal_is_read_as_mf2_writes_it() {
        assert_eq!(
            source("{|2026-12-14T09:30:00+09:00| :time} {|2026-12-14| :date}")
                .unwrap()
                .literals,
            vec![
                Literal::DateTime(DateTimeValue {
                    kind: DateTimeKind::Instant,
                    ms: 1_797_208_200_000,
                    zone: Some("+09:00".to_owned()),
                }),
                Literal::DateTime(DateTimeValue {
                    kind: DateTimeKind::LocalDate,
                    ms: 1_797_206_400_000,
                    zone: None,
                }),
            ]
        );
        assert_eq!(
            source(".local $d = {|2026-12-14T09:30:00| :datetime}\n{{{$d}}}")
                .unwrap()
                .literals,
            vec![Literal::DateTime(DateTimeValue {
                kind: DateTimeKind::LocalDateTime,
                ms: 1_797_240_600_000,
                zone: None,
            })]
        );
        for literal in ["2026-02-29", "tomorrow", "2026-12-14T09:30"] {
            assert_eq!(
                source(&format!("{{|{literal}| :date}}")).err(),
                Some(Unsupported::DateLiteral(literal.to_owned())),
                "{literal}"
            );
        }
        // `input` is the value's own time zone, which only an instant has.
        assert_eq!(
            source("{|2026-12-14T09:30:00| :time timeZone=input}").err(),
            Some(Unsupported::InputTimeZone("2026-12-14T09:30:00".to_owned()))
        );
        assert!(source("{|2026-12-14T09:30:00Z| :time timeZone=input}").is_ok());
        // So it is where a declaration annotates the literal first.
        assert_eq!(
            source(".local $d = {|2026-12-14| :date}\n{{{$d :date timeZone=input}}}").err(),
            Some(Unsupported::InputTimeZone("2026-12-14".to_owned()))
        );
        assert!(source(
            ".local $d = {|2026-12-14T09:30:00+09:00| :datetime}\n{{{$d :datetime timeZone=input}}}"
        )
        .is_ok());
        // So is `input` that a declaration fixes, renaming it or annotating
        // it with `:string`, which keeps its text.
        for mf2 in [
            ".local $z = {|input|}\n{{{|2026-12-14| :date timeZone=$z}}}",
            ".local $z = {|input| :string}\n{{{|2026-12-14| :date timeZone=$z}}}",
        ] {
            assert_eq!(
                source(mf2).err(),
                Some(Unsupported::InputTimeZone("2026-12-14".to_owned())),
                "{mf2}"
            );
        }
        // A parameter's value is checked when the message is formatted.
        assert!(source("{$at :time timeZone=input}").is_ok());
        assert!(source(".local $d = {$at :date}\n{{{$d :date timeZone=input}}}").is_ok());
    }

    #[test]
    fn date_annotations_compose_only_the_override_options() {
        assert_eq!(
            date_format(
                ".local $d = {$at :datetime dateFields=weekday timePrecision=second \
                 timeZone=UTC hour12=true calendar=japanese}\n{{{$d :time precision=hour}}}"
            ),
            DateTimeFormat {
                function: DateFunction::Time,
                options: DateTimeOptions {
                    precision: Some(TimePrecision::Hour),
                    time_zone: Some("UTC".to_owned()),
                    hour12: Some(true),
                    calendar: Some("japanese".to_owned()),
                    ..DateTimeOptions::default()
                },
            }
        );
        assert_eq!(
            date_format(
                ".local $d = {$at :time timeZone=UTC}\n{{{$d :time timeZone=|Asia/Tokyo|}}}"
            )
            .options
            .time_zone
            .as_deref(),
            Some("Asia/Tokyo")
        );
        // Without an annotation of its own, a placeholder formats as the
        // declaration does.
        assert_eq!(
            date_format(".local $d = {$at :date length=long}\n{{{$d}}}"),
            DateTimeFormat {
                function: DateFunction::Date,
                options: DateTimeOptions {
                    length: Some(DateLength::Long),
                    ..DateTimeOptions::default()
                },
            }
        );
        // Numbers, text, and dates do not annotate each other's values.
        for (mf2, name) in [
            (".local $d = {$at :date}\n{{{$d :number}}}", "d"),
            (".local $d = {$at :date}\n{{{$d :string}}}", "d"),
            (".local $n = {$x :number}\n{{{$n :time}}}", "n"),
        ] {
            assert_eq!(
                source(mf2).err(),
                Some(Unsupported::Reannotated(name.to_owned())),
                "{mf2}"
            );
        }
    }

    #[test]
    fn a_date_is_neither_a_selector_nor_an_option_value() {
        assert_eq!(
            source(".input {$at :date}\n.match $at\n* {{x}}").err(),
            Some(Unsupported::DateSelector("at".to_owned()))
        );
        assert_eq!(
            source(".local $d = {$at :date}\n{{{$n :number minimumFractionDigits=$d}}}").err(),
            Some(Unsupported::DateTimeParameter("d".to_owned()))
        );
        assert_eq!(
            translated(
                "{$n :number minimumFractionDigits=$at}",
                &[Kind::DateTime, Kind::Number]
            )
            .err(),
            Some(Unsupported::DateTimeParameter("at".to_owned()))
        );
        // Text and number functions refuse a Date-time parameter, and date
        // functions a parameter of another kind.
        for mf2 in ["{$at :number}", "{$at :string}", "{$at :percent}"] {
            assert_eq!(
                translated(mf2, &[Kind::DateTime]).err(),
                Some(Unsupported::DateTimeParameter("at".to_owned())),
                "{mf2}"
            );
        }
        for kind in [Kind::Number, Kind::TextOrNumber, Kind::Text, Kind::Amount] {
            assert_eq!(
                translated("{$n :date}", &[kind]).err(),
                Some(Unsupported::NotDateTime("n".to_owned())),
                "{kind:?}"
            );
        }
        // A Date-time parameter read without a function formats as
        // `:datetime` does.
        assert_eq!(
            first_placeholder(translated("{$at}", &[Kind::DateTime]).unwrap()).format,
            Formatting::DateTime(DateTimeFormat {
                function: DateFunction::DateTime,
                options: DateTimeOptions::default(),
            })
        );
    }

    #[test]
    fn integer_takes_the_rounding_options_of_the_number_it_annotates() {
        let prepared =
            source(".input {$n :number roundingMode=floor roundingIncrement=5}\n{{{$n :integer}}}")
                .unwrap();
        let Body::Pattern(parts) = prepared.body else {
            panic!("a pattern");
        };
        let Part::Placeholder(placeholder) = &parts[0] else {
            panic!("a placeholder");
        };
        let Formatting::Number(format) = &placeholder.format else {
            panic!("a number");
        };
        assert_eq!(format.function, Function::Integer);
        assert_eq!(format.options.rounding_mode, Some(RoundingMode::Floor));
        assert_eq!(format.options.rounding_increment, Some(5));
    }

    #[test]
    fn an_option_a_variable_sets_is_read_from_its_parameter_at_each_call() {
        let prepared = source(
            "{$n :number minimumFractionDigits=$digits signDisplay=$sign} {$name :string u:dir=$dir u:id=$id}",
        )
        .unwrap();
        // Parameters only an option reads take text or a number.
        assert_eq!(
            prepared.kinds,
            vec![
                Kind::TextOrNumber,
                Kind::TextOrNumber,
                Kind::TextOrNumber,
                Kind::Number,
                Kind::Text,
                Kind::TextOrNumber
            ]
        );
        let Body::Pattern(parts) = prepared.body else {
            panic!("a pattern");
        };
        let runtime: Vec<RuntimeOptions> = parts
            .iter()
            .filter_map(|part| match part {
                Part::Placeholder(placeholder) => Some(placeholder.runtime.clone()),
                Part::Text(_) | Part::Markup(_) => None,
            })
            .collect();
        assert_eq!(
            runtime,
            vec![
                RuntimeOptions {
                    inherited: None,
                    dropped: vec![],
                    own: vec![
                        VariableOption {
                            option: OptionName::MinimumFractionDigits,
                            operand: Operand::Parameter(0),
                        },
                        VariableOption {
                            option: OptionName::SignDisplay,
                            operand: Operand::Parameter(5),
                        },
                    ],
                },
                RuntimeOptions {
                    inherited: None,
                    dropped: vec![],
                    own: vec![
                        VariableOption {
                            option: OptionName::Direction,
                            operand: Operand::Parameter(1),
                        },
                        VariableOption {
                            option: OptionName::Id,
                            operand: Operand::Parameter(2),
                        },
                    ],
                },
            ]
        );
    }

    /// The options the first placeholder of `prepared`'s pattern sets.
    fn first_placeholder_options(prepared: &Prepared) -> Vec<VariableOption> {
        let Body::Pattern(parts) = &prepared.body else {
            panic!("a pattern");
        };
        parts
            .iter()
            .find_map(|part| match part {
                Part::Placeholder(placeholder) => Some(placeholder.runtime.own.clone()),
                Part::Text(_) | Part::Markup(_) => None,
            })
            .expect("a placeholder")
    }

    #[test]
    fn an_option_reads_the_value_of_a_declaration_that_applies_a_function() {
        let prepared = source(
            ".input {$d :integer}\n.local $s = {$sign :string}\n{{{$n :number minimumFractionDigits=$d signDisplay=$s}}}",
        )
        .unwrap();
        assert_eq!(
            first_placeholder_options(&prepared),
            vec![
                VariableOption {
                    option: OptionName::MinimumFractionDigits,
                    operand: Operand::Declared(0),
                },
                VariableOption {
                    option: OptionName::SignDisplay,
                    operand: Operand::Declared(1),
                },
            ]
        );
        // `$d` is a number, as its declaration fixes, and `$sign` text.
        assert_eq!(prepared.kinds, vec![Kind::Number, Kind::Number, Kind::Text]);
    }

    #[test]
    fn an_option_takes_the_text_a_declaration_fixes_as_a_literal() {
        // `:string` keeps a literal's text, so the message fixes the option.
        let prepared =
            source(".local $s = {|always| :string}\n{{{$n :number signDisplay=$s}}}").unwrap();
        assert_eq!(first_placeholder_options(&prepared), vec![]);
        assert_eq!(
            source(".local $d = {|two| :string}\n{{{$n :number minimumFractionDigits=$d}}}").err(),
            Some(Unsupported::OptionValue {
                option: "minimumFractionDigits".to_owned(),
                value: "two".to_owned(),
            })
        );
    }

    #[test]
    fn an_option_reads_a_renamed_parameter_through_its_declaration() {
        let prepared =
            source(".local $d = {$digits}\n{{{$n :number minimumFractionDigits=$d}}}").unwrap();
        assert_eq!(
            first_placeholder_options(&prepared),
            vec![VariableOption {
                option: OptionName::MinimumFractionDigits,
                operand: Operand::Declared(0),
            }]
        );
    }

    #[test]
    fn options_a_declaration_reads_are_carried_with_its_value() {
        let prepared = source(
            ".input {$n :number minimumFractionDigits=$digits}\n.local $m = {$n}\n.local $i = {$n :integer signDisplay=always}\n.match $m\none {{{$m} {$i}}}\n* {{other}}",
        )
        .unwrap();
        // `$n` resolves its options; `$m` only renames it and carries them;
        // `$i` takes them less those `:integer` drops and those it sets.
        assert_eq!(
            prepared.declarations[0].runtime,
            RuntimeOptions {
                inherited: None,
                dropped: vec![],
                own: vec![VariableOption {
                    option: OptionName::MinimumFractionDigits,
                    operand: Operand::Parameter(0),
                }],
            }
        );
        assert_eq!(prepared.declarations[1].runtime, RuntimeOptions::default());
        assert_eq!(
            prepared.declarations[2].runtime,
            RuntimeOptions {
                inherited: Some(0),
                dropped: vec![
                    OptionName::SignDisplay,
                    OptionName::MinimumFractionDigits,
                    OptionName::MaximumFractionDigits,
                    OptionName::MinimumSignificantDigits,
                ],
                own: vec![],
            }
        );
        let Body::Match {
            selectors,
            variants,
        } = prepared.body
        else {
            panic!("a match");
        };
        assert_eq!(selectors[0].runtime, Some(0));
        let Part::Placeholder(m) = &variants[0].parts[0] else {
            panic!("a placeholder");
        };
        assert_eq!(m.runtime.inherited, Some(0));
        let Part::Placeholder(i) = &variants[0].parts[2] else {
            panic!("a placeholder");
        };
        assert_eq!(i.runtime.inherited, Some(2));
        // A variable that only renames a literal sets its option as the
        // literal does.
        let prepared =
            source(".local $d = {|2|}\n{{{$n :number minimumFractionDigits=$d}}}").unwrap();
        let Body::Pattern(parts) = prepared.body else {
            panic!("a pattern");
        };
        let Part::Placeholder(n) = &parts[0] else {
            panic!("a placeholder");
        };
        assert_eq!(
            n.format,
            Formatting::Number(number(NumberOptions {
                minimum_fraction_digits: Some(2),
                ..NumberOptions::default()
            }))
        );
        assert!(n.runtime.is_empty());
    }

    /// Compare the translation `candidate` with the source `mf2`.
    fn compared(mf2: &str, candidate: &str) -> Result<Vec<String>, Unsupported> {
        let (source, parameters) = analyzed(mf2);
        let (translation, _) = analyzed(candidate);
        compare_translation(&source, &translation, &parameters)
    }

    #[test]
    fn a_translation_keeps_whether_a_parameter_is_an_ordinal() {
        let ordinal = ".input {$rank :number select=ordinal}\n.match $rank\none {{{$rank} one}}\ntwo {{{$rank} two}}\nfew {{{$rank} few}}\n* {{{$rank} other}}";
        // Not selecting on it at all is fine; selecting by other rules is not.
        assert_eq!(compared(ordinal, "{$rank}番目"), Ok(vec![]));
        assert_eq!(
            compared(
                ordinal,
                ".input {$rank :integer select=ordinal}\n.match $rank\n* {{{$rank}.}}"
            ),
            Ok(vec![])
        );
        assert_eq!(
            compared(
                ordinal,
                ".input {$rank :number}\n.match $rank\n* {{{$rank}}}"
            ),
            Err(Unsupported::Ordinal("rank".to_owned()))
        );
        // A translation may not read a count as an ordinal.
        assert_eq!(
            compared("{$n :number} items", "{$n :number select=ordinal} 番目"),
            Err(Unsupported::Ordinal("n".to_owned()))
        );
        // Plural and exact selection are interchangeable.
        assert_eq!(
            compared(
                ".input {$n :number}\n.match $n\none {{one}}\n* {{many}}",
                ".input {$n :number select=exact}\n.match $n\n1 {{一つ}}\n* {{たくさん}}"
            ),
            Ok(vec![])
        );
    }

    #[test]
    fn a_translation_formats_a_parameter_with_the_sources_function() {
        // `:number` and `:integer` take each other's place.
        assert_eq!(
            compared("{$n :integer} left", "{$n :number} 残り"),
            Ok(vec![])
        );
        for (source, candidate, function) in [
            ("{$share :percent}", "{$share :number}", "number"),
            ("{$n :number} left", "{$n :percent} 残り", "percent"),
            ("{$n :number} left", "{$n :offset add=1} 残り", "offset"),
            ("Used by {$name}", "{$name :percent}", "percent"),
        ] {
            assert_eq!(
                compared(source, candidate),
                Err(Unsupported::FunctionOf {
                    name: source
                        .split('$')
                        .nth(1)
                        .unwrap()
                        .split([' ', '}'])
                        .next()
                        .unwrap()
                        .to_owned(),
                    function: function.to_owned(),
                }),
                "{candidate}"
            );
        }
        // A value read through a declaration that applies the function is
        // fine; one read without it is not.
        assert_eq!(
            compared(
                "{$share :percent}",
                ".local $p = {$share :percent}\n{{{$p} です}}"
            ),
            Ok(vec![])
        );
        assert_eq!(
            compared("{$share :percent}", "{$share} です"),
            Err(Unsupported::Unannotated {
                name: "share".to_owned(),
                function: "percent".to_owned(),
            })
        );
        // A plain number may stay unannotated when the source also uses
        // `:offset` on it.
        assert_eq!(
            compared(
                ".input {$n :integer}\n.local $o = {$n :offset subtract=1}\n{{{$n} {$o}}}",
                "{$n} 件"
            ),
            Ok(vec![])
        );
        // So may a value the source also reads without one, and an amount,
        // which a placeholder formats as `:currency` does.
        for (source, candidate) in [
            (
                "{$share :percent} ({$share})",
                "({$share}) {$share :percent}",
            ),
            ("{$price :currency} {$price}", "{$price :currency} {$price}"),
            ("{$price :currency}", "{$price} です"),
        ] {
            assert_eq!(compared(source, candidate), Ok(vec![]), "{candidate}");
        }
        assert_eq!(
            compared("{$n :currency currency=USD}", "{$n} です"),
            Err(Unsupported::Unannotated {
                name: "n".to_owned(),
                function: "currency".to_owned(),
            })
        );
    }

    #[test]
    fn a_translation_keeps_the_options_that_fix_what_a_value_means() {
        let offset = ".local $o = {$n :offset subtract=1}\n{{{$o} others}}";
        assert_eq!(
            compared(
                offset,
                ".local $o = {$n :offset subtract=1}\n{{ほか{$o}人}}"
            ),
            Ok(vec![])
        );
        for candidate in [
            ".local $o = {$n :offset subtract=2}\n{{ほか{$o}人}}",
            ".local $o = {$n :offset add=1}\n{{ほか{$o}人}}",
        ] {
            assert_eq!(
                compared(offset, candidate),
                Err(Unsupported::MeaningOption {
                    name: "n".to_owned(),
                    option: "add or subtract".to_owned(),
                }),
                "{candidate}"
            );
        }
        assert_eq!(
            compared("{$n :currency currency=usd}", "{$n :currency currency=USD}"),
            Ok(vec![])
        );
        assert_eq!(
            compared(
                "{$n :currency currency=$code}",
                "{$n :currency currency=$code}"
            ),
            Ok(vec![])
        );
        assert_eq!(
            compared(
                "{$n :currency currency=USD}",
                ".local $c = {|usd|}\n{{{$n :currency currency=$c}}}"
            ),
            Ok(vec![])
        );
        for candidate in [
            "{$n :currency currency=EUR}",
            ".local $c = {|EUR|}\n{{{$n :currency currency=$c}}}",
        ] {
            assert_eq!(
                compared("{$n :currency currency=USD}", candidate),
                Err(Unsupported::MeaningOption {
                    name: "n".to_owned(),
                    option: "currency".to_owned(),
                }),
                "{candidate}"
            );
        }
        // An amount carries its currency, which neither writes.
        assert_eq!(
            compared(
                "{$price :currency}",
                "{$price :currency currencyDisplay=code}"
            ),
            Ok(vec![])
        );
    }

    #[test]
    fn a_translation_keeps_what_a_value_means_through_its_declarations() {
        // Each offset applies to the value the one before resolved to, so a
        // translation keeps every one on a value's way, in order.
        let offset = ".local $o = {$n :offset subtract=1}\n{{{$o :integer} others}}";
        for candidate in [
            ".local $o = {$n :offset subtract=1}\n.local $x = {$o :offset subtract=1}\n{{ほか{$x}人}}",
            "{{ほか{$n :integer}人}}",
        ] {
            assert_eq!(
                compared(offset, candidate),
                Err(Unsupported::MeaningOption {
                    name: "n".to_owned(),
                    option: "add or subtract".to_owned(),
                }),
                "{candidate}"
            );
        }
        // A repeated placeholder of the same value is the same value, and a
        // declaration that renames a value keeps what it means.
        for candidate in [
            ".local $o = {$n :offset subtract=1}\n{{{$o :integer}人、{$o}人}}",
            ".local $o = {$n :offset subtract=1}\n.local $r = {$o}\n{{ほか{$r :integer}人}}",
        ] {
            assert_eq!(compared(offset, candidate), Ok(vec![]), "{candidate}");
        }
        // A currency is the one the last annotation that sets one sets.
        let priced = "{$n :currency currency=USD}";
        assert_eq!(
            compared(
                priced,
                ".local $c = {$n :currency currency=USD}\n{{{$c :currency currencyDisplay=name}}}"
            ),
            Ok(vec![])
        );
        assert_eq!(
            compared(
                priced,
                ".local $c = {$n :currency currency=USD}\n{{{$c :currency currency=EUR}}}"
            ),
            Err(Unsupported::MeaningOption {
                name: "n".to_owned(),
                option: "currency".to_owned(),
            })
        );
        // A placeholder without an annotation reads the value as it is,
        // which the source may show only so, or not at all.
        assert_eq!(
            compared(
                ".local $o = {$n :offset subtract=1}\n{{{$o} of {$n}}}",
                ".local $o = {$n :offset subtract=1}\n{{{$n}人のうち{$o}人}}"
            ),
            Ok(vec![])
        );
        assert_eq!(
            compared(
                ".input {$n :integer}\n.local $o = {$n :offset subtract=1}\n.match $o\n1 {{one other}}\n* {{{$o} others}}",
                ".local $m = {$n}\n{{ほか{$m}人}}"
            ),
            Ok(vec![])
        );
        assert_eq!(
            compared(offset, ".local $m = {$n}\n{{ほか{$m}人}}"),
            Err(Unsupported::MeaningOption {
                name: "n".to_owned(),
                option: "add or subtract".to_owned(),
            })
        );
    }

    #[test]
    fn a_meaning_option_is_compared_by_what_its_variable_reads() {
        // A declaration's own name says nothing of what it reads.
        let source = ".local $a = {$x}\n{{{$n :offset add=$a} {$x} {$y}}}";
        assert_eq!(
            compared(
                source,
                ".local $a = {$y}\n{{{$n :offset add=$a} {$x} {$y}}}"
            ),
            Err(Unsupported::MeaningOption {
                name: "n".to_owned(),
                option: "add or subtract".to_owned(),
            })
        );
        // Another name for the same parameter or literal is the same value.
        for (source, candidate) in [
            (
                source,
                ".local $b = {$x}\n{{{$n :offset add=$b} {$x} {$y}}}",
            ),
            (
                source,
                ".local $b = {$x}\n.local $a = {$b}\n{{{$n :offset add=$a} {$x} {$y}}}",
            ),
            (
                "{$n :currency currency=$code}",
                ".local $c = {$code}\n{{{$n :currency currency=$c}}}",
            ),
            (
                "{$n :currency currency=USD}",
                ".local $c = {|usd| :string}\n{{{$n :currency currency=$c}}}",
            ),
        ] {
            assert_eq!(compared(source, candidate), Ok(vec![]), "{candidate}");
        }
        // The offsets its declarations applied are part of what it reads.
        assert_eq!(
            compared(
                ".local $a = {$x :offset add=1}\n{{{$n :offset add=$a} {$x}}}",
                ".local $b = {$x :offset add=1}\n.local $a = {$x}\n{{{$n :offset add=$a} {$x} {$b}}}"
            ),
            Err(Unsupported::MeaningOption {
                name: "n".to_owned(),
                option: "add or subtract".to_owned(),
            })
        );
        // So are their truncations, and an offset whose amount is itself
        // shifted is kept apart from two offsets in a row: `$x - ($y + 1)`
        // is not `($x - $y) + 1`.
        let shifted = ".local $d = {$y :offset add=1}\n.local $a = {$x :offset subtract=$d}\n\
                       .local $c = {$x :offset subtract=$y}\n.local $b = {$c :offset add=1}\n";
        for (source, candidate) in [
            (
                ".local $a = {$x :integer}\n{{{$n :offset add=$a}}}".to_owned(),
                ".local $a = {$x :number}\n{{{$n :offset add=$a}}}".to_owned(),
            ),
            (
                format!("{shifted}{{{{{{$n :offset add=$a}} {{$a}} {{$b}}}}}}"),
                format!("{shifted}{{{{{{$n :offset add=$b}} {{$a}} {{$b}}}}}}"),
            ),
        ] {
            assert_eq!(
                compared(&source, &candidate),
                Err(Unsupported::MeaningOption {
                    name: "n".to_owned(),
                    option: "add or subtract".to_owned(),
                }),
                "{candidate}"
            );
        }
    }

    #[test]
    fn a_translation_keeps_the_date_function_and_the_time_zone_of_the_source() {
        for (mf2, candidate) in [
            (
                "{$at :date}",
                "{$at :date fields=year-month-day-weekday length=long calendar=japanese}",
            ),
            (
                "{$at :time timeZone=|Asia/Tokyo|}",
                "{$at :time timeZone=|asia/tokyo| hour12=false precision=second}",
            ),
            (
                "{$at :time timeZone=$zone}",
                "{$at :time timeZone=$zone timeZoneStyle=short}",
            ),
            (
                "{$at :time timeZone=UTC}",
                ".local $z = {|utc|}\n{{{$at :time timeZone=$z}}}",
            ),
            (
                "{$at :time timeZone=$zone}",
                ".local $z = {$zone}\n{{{$at :time timeZone=$z}}}",
            ),
            (
                ".local $d = {$at :date timeZone=UTC}\n{{{$d}}}",
                ".local $d = {$at :date timeZone=UTC}\n{{{$d :date length=long}}}",
            ),
        ] {
            assert_eq!(compared(mf2, candidate), Ok(vec![]), "{candidate}");
        }
        // The time zone decides which moment's wall clock is shown.
        for (mf2, candidate) in [
            ("{$at :time timeZone=|Asia/Tokyo|}", "{$at :time}"),
            (
                "{$at :time timeZone=|Asia/Tokyo|}",
                "{$at :time timeZone=UTC}",
            ),
            ("{$at :time}", "{$at :time timeZone=UTC}"),
            (
                "{$at :time timeZone=$zone}",
                "{$at :time timeZone=|Asia/Tokyo|}",
            ),
            // Each expression keeps its own: the two may not trade them.
            (
                "{$at :date timeZone=UTC} {$at :time}",
                "{$at :date} {$at :time timeZone=UTC}",
            ),
        ] {
            assert_eq!(
                compared(mf2, candidate),
                Err(Unsupported::MeaningOption {
                    name: "at".to_owned(),
                    option: "timeZone".to_owned(),
                }),
                "{candidate}"
            );
        }
        assert_eq!(
            compared("{$at :date}", "{$at :datetime}"),
            Err(Unsupported::FunctionOf {
                name: "at".to_owned(),
                function: "datetime".to_owned(),
            })
        );
        assert_eq!(
            compared("{$at :date}", "{$at}"),
            Err(Unsupported::Unannotated {
                name: "at".to_owned(),
                function: "date".to_owned(),
            })
        );
    }

    #[test]
    fn a_translation_drops_no_time_zone_its_source_resolves() {
        let source = "{$at :time timeZone=UTC} {$at :time timeZone=|Asia/Tokyo|}";
        assert_eq!(
            compared(source, "{$at :time timeZone=UTC} {$at :time timeZone=UTC}"),
            Err(Unsupported::MeaningOption {
                name: "at".to_owned(),
                option: "timeZone".to_owned(),
            })
        );
        // In any order, and as often as it likes.
        for candidate in [
            "{$at :time timeZone=|Asia/Tokyo|} {$at :time timeZone=UTC}",
            "{$at :time timeZone=UTC} {$at :time timeZone=|asia/tokyo|} {$at :time timeZone=UTC}",
        ] {
            assert_eq!(compared(source, candidate), Ok(vec![]), "{candidate}");
        }
        // A function the translation does not apply to the parameter keeps
        // no time zone of its own.
        assert_eq!(
            compared("{$at :date} {$at :time timeZone=UTC}", "{$at :date}"),
            Ok(vec![])
        );
    }

    #[test]
    fn a_numeric_function_on_a_parameter_the_source_leaves_unannotated_is_named() {
        assert_eq!(
            compared("Used by {$name}", "{$name :number} が使用中"),
            Ok(vec!["name".to_owned()])
        );
        assert_eq!(
            compared("Used by {$name}", ".input {$name :integer}\n{{{$name}}}"),
            Ok(vec!["name".to_owned()])
        );
        assert_eq!(compared("Used by {$name}", "{$name :string}"), Ok(vec![]));
        // A parameter the source formats as text is not left unannotated:
        // `prepare` refuses a numeric function on it, so it is not named.
        assert_eq!(
            compared("Used by {$name :string}", "{$name :number} が使用中"),
            Ok(vec![])
        );
        assert_eq!(
            compared("{$n :number} left", "{$n :integer} 残り"),
            Ok(vec![])
        );
    }

    #[test]
    fn a_match_keeps_its_selectors_and_variants_in_source_order() {
        let prepared = source(
            ".input {$count :number select=ordinal}\n.local $n = {$total :integer}\n.match $count $n\n1 0 {{first, none}}\none * {{{$count}st of {$n}}}\n* * {{other}}",
        )
        .unwrap();
        assert_eq!(prepared.kinds, vec![Kind::Number, Kind::Number]);
        let Body::Match {
            selectors,
            variants,
        } = prepared.body
        else {
            panic!("a match");
        };
        let ordinal = number(NumberOptions {
            select: Select::Ordinal,
            ..NumberOptions::default()
        });
        let truncated = integer(NumberOptions::default());
        assert_eq!(
            prepared.declarations,
            vec![
                Declaration {
                    operand: Operand::Parameter(0),
                    function: Some(Format::Number(ordinal.clone())),
                    runtime: RuntimeOptions::default(),
                },
                Declaration {
                    operand: Operand::Parameter(1),
                    function: Some(Format::Number(truncated.clone())),
                    runtime: RuntimeOptions::default(),
                },
            ]
        );
        assert_eq!(
            selectors,
            vec![
                Selector {
                    declaration: 0,
                    format: Format::Number(ordinal.clone()),
                    runtime: None,
                },
                Selector {
                    declaration: 1,
                    format: Format::Number(truncated.clone()),
                    runtime: None,
                },
            ]
        );
        assert_eq!(
            variants
                .iter()
                .map(|variant| variant.keys.clone())
                .collect::<Vec<_>>(),
            vec![
                vec![Key::Integer("1".to_owned()), Key::Integer("0".to_owned())],
                vec![Key::Category(Category::One), Key::CatchAll],
                vec![Key::CatchAll, Key::CatchAll],
            ]
        );
        assert_eq!(
            variants[1].parts,
            vec![
                placeholder(
                    Operand::Declared(0),
                    "count",
                    Formatting::Number(ordinal),
                    false
                ),
                text("st of "),
                placeholder(
                    Operand::Declared(1),
                    "n",
                    Formatting::Number(truncated),
                    false
                ),
            ]
        );
    }

    #[test]
    fn keys_are_integers_categories_or_the_catch_all() {
        let numeric = Format::Number(NumberFormat::plain());
        for key in ["0", "1", "-1", "42", "1000000"] {
            assert_eq!(
                key_of(key, &numeric),
                Ok(Key::Integer(key.to_owned())),
                "{key}"
            );
        }
        for category in Category::ALL {
            assert_eq!(
                key_of(category.as_str(), &numeric),
                Ok(Key::Category(category))
            );
        }
        for key in ["-0", "01", "1.5", "1e3", "+1", "-", "", "One", "１", "a1"] {
            assert_eq!(
                key_of(key, &numeric),
                Err(Unsupported::Key(key.to_owned())),
                "{key}"
            );
        }
    }

    #[test]
    fn a_string_selector_takes_any_key_in_nfc() {
        for key in ["admin", "1", "one", "", "a b"] {
            assert_eq!(
                key_of(key, &Format::Text),
                Ok(Key::Text(key.to_owned())),
                "{key}"
            );
        }
        // D with a dot below and a dot above, in either order or composed.
        for key in ["D\u{323}\u{307}", "D\u{307}\u{323}", "\u{1e0c}\u{307}"] {
            assert_eq!(
                key_of(key, &Format::Text),
                Ok(Key::Text("\u{1e0c}\u{307}".to_owned())),
                "{key:?}"
            );
        }
        let prepared =
            source(".input {$role :string}\n.match $role\nadmin {{A}}\n* {{B}}").unwrap();
        let Body::Match {
            selectors,
            variants,
        } = prepared.body
        else {
            panic!("a match");
        };
        assert_eq!(selectors[0].format, Format::Text);
        assert_eq!(variants[0].keys, vec![Key::Text("admin".to_owned())]);
    }

    #[test]
    fn a_translation_may_change_variants_and_formats_of_a_number_parameter() {
        let kinds = [Kind::Number];
        // Selection the source does not have.
        assert!(translated(
            ".input {$count :number}\n.match $count\n0 {{нет}}\none {{{$count} сообщение}}\nfew {{{$count} сообщения}}\nmany {{{$count} сообщений}}\n* {{{$count} сообщения}}",
            &kinds
        )
        .is_ok());
        // No annotation: the number formats with the defaults.
        assert_eq!(
            translated("{$count} 件", &kinds).unwrap().body,
            Body::Pattern(vec![
                placeholder(
                    Operand::Parameter(0),
                    "count",
                    Formatting::Number(NumberFormat::plain()),
                    false,
                ),
                text(" 件"),
            ])
        );
        // Other options.
        assert!(translated("{$count :integer signDisplay=always}", &kinds).is_ok());
    }

    #[test]
    fn a_translation_may_not_format_a_text_parameter_as_a_number() {
        assert_eq!(
            translated("{$year :number}", &[Kind::Text]),
            Err(Unsupported::TextParameter("year".to_owned()))
        );
        assert_eq!(
            translated(".local $y = {$year}\n{{{$y :integer}}}", &[Kind::Text]),
            Err(Unsupported::TextParameter("year".to_owned()))
        );
        assert_eq!(
            translated(".input {$year :number}\n{{{$year}}}", &[Kind::Text]),
            Err(Unsupported::TextParameter("year".to_owned()))
        );
        // A text parameter stays text when inserted.
        assert_eq!(
            translated("{$year}年", &[Kind::Text]).unwrap().body,
            Body::Pattern(vec![value(0, "year"), text("年")])
        );
    }

    #[test]
    fn a_translation_may_not_format_a_number_parameter_as_text() {
        assert_eq!(
            translated("{$count :string}", &[Kind::Number]),
            Err(Unsupported::NumberParameter("count".to_owned()))
        );
    }

    #[test]
    fn a_translation_may_annotate_a_parameter_the_source_leaves_unannotated() {
        let kinds = [Kind::TextOrNumber];
        assert_eq!(
            translated("{$name :string}", &kinds).unwrap().body,
            Body::Pattern(vec![placeholder(
                Operand::Parameter(0),
                "name",
                Formatting::Text,
                true
            )])
        );
        assert_eq!(
            translated("{$n :integer}", &kinds).unwrap().body,
            Body::Pattern(vec![placeholder(
                Operand::Parameter(0),
                "n",
                Formatting::Number(integer(NumberOptions::default())),
                true
            )])
        );
    }

    #[test]
    fn everything_outside_the_profile_is_named() {
        for (mf2, reason) in [
            (
                "Walked {$distance :unit unit=meter}",
                Unsupported::Function("unit".to_owned()),
            ),
            (
                "{$name :string u:dir=sideways}",
                Unsupported::OptionValue {
                    option: "u:dir".to_owned(),
                    value: "sideways".to_owned(),
                },
            ),
            (
                "{$name :string u:locale=en}",
                Unsupported::Option {
                    function: "string".to_owned(),
                    option: "u:locale".to_owned(),
                },
            ),
            (
                "{$n :number select=$s}",
                Unsupported::SelectVariable,
            ),
            (
                ".local $d = {|sideways|}\n{{{$name :string u:dir=$d}}}",
                Unsupported::OptionValue {
                    option: "u:dir".to_owned(),
                    value: "sideways".to_owned(),
                },
            ),
            (
                "The answer is {|horse| :number}.",
                Unsupported::BadOperand("horse".to_owned()),
            ),
            (
                ".local $x = {|1e400|}\n{{{$x :integer}}}",
                Unsupported::BadOperand("1e400".to_owned()),
            ),
            ("{:number}", Unsupported::NoOperand),
            (
                "Read the {#link u:dir=rtl}documentation{/link}.",
                Unsupported::MarkupDirection("link".to_owned()),
            ),
            (
                "{$count :number notation=compact}",
                Unsupported::Option {
                    function: "number".to_owned(),
                    option: "notation".to_owned(),
                },
            ),
            (
                ".local $d = {|100|}\n{{{$count :number maximumFractionDigits=$d}}}",
                Unsupported::OptionValue {
                    option: "maximumFractionDigits".to_owned(),
                    value: "100".to_owned(),
                },
            ),
            (
                ".input {$count :number}\n.match $count\n1.5 {{half}}\n* {{other}}",
                Unsupported::Key("1.5".to_owned()),
            ),
            (
                ".input {$count :number}\n.match $count\nsome {{some}}\n* {{other}}",
                Unsupported::Key("some".to_owned()),
            ),
            (
                ".input {$count :number}\n{{{$count :string}}}",
                Unsupported::Reannotated("count".to_owned()),
            ),
            (
                ".input {$name :string}\n.local $n = {$name :integer}\n{{{$n}}}",
                Unsupported::Reannotated("name".to_owned()),
            ),
            (
                ".local $sel = {1 :integer select=exact}\n.local $bad = {$sel :integer}\n.match $bad\n1 {{one}}\n* {{other}}",
                Unsupported::InheritedSelect("bad".to_owned()),
            ),
            (
                ".input {$n :number minimumFractionDigits=3}\n{{{$n :number maximumFractionDigits=1}}}",
                Unsupported::OptionOrder {
                    minimum: "minimumFractionDigits".to_owned(),
                    maximum: "maximumFractionDigits".to_owned(),
                },
            ),
        ] {
            assert_eq!(source(mf2), Err(reason), "{mf2}");
        }
    }

    #[test]
    fn the_first_reason_in_reading_order_is_given() {
        // A declaration is read before the body.
        assert_eq!(
            source(".input {$a :unit unit=meter}\n{{{#b}}}"),
            Err(Unsupported::Function("unit".to_owned()))
        );
        // Selectors are read before variants.
        assert_eq!(
            source(".input {$n :number}\n.match $n\nsome {{x}}\n* {{{#b}}}"),
            Err(Unsupported::Key("some".to_owned()))
        );
    }

    #[test]
    fn a_variable_that_is_neither_declared_nor_a_parameter_is_named() {
        let (message, _) = analyzed("Hello {$name}!");
        assert_eq!(
            prepare(&message, &[], &[]),
            Err(Unsupported::UnknownVariable("name".to_owned()))
        );
    }

    #[test]
    fn a_selector_without_an_annotation_is_named() {
        let (message, parameters) = analyzed(".input {$count :number}\n.match $count\n* {{x}}");
        let mut message = message;
        // The parser requires an annotation; drop it to see the check.
        if let SourceDeclaration::Input(input) = &mut message.declarations[0] {
            input.function = None;
        }
        assert_eq!(
            prepare(&message, &parameters, &[Kind::Number]),
            Err(Unsupported::Selector("count".to_owned()))
        );
    }

    #[test]
    #[should_panic(expected = "one kind per parameter is required")]
    fn kinds_must_cover_every_parameter() {
        let (message, parameters) = analyzed("{$a} {$b}");
        let _ = prepare(&message, &parameters, &[Kind::Text]);
    }

    #[test]
    fn markup_keeps_its_form_name_and_options_but_u_id() {
        // The parameters are `t`; `u` renames a literal.
        let prepared = source(
            ".local $u = {|/docs|}\n{{Read the {#link href=$u title=$t u:id=x}docs{/link}{#icon/}.}}",
        )
        .unwrap();
        assert_eq!(prepared.kinds, vec![Kind::TextOrNumber]);
        let Body::Pattern(parts) = prepared.body else {
            panic!("a pattern");
        };
        assert_eq!(
            parts,
            vec![
                text("Read the "),
                Part::Markup(Markup {
                    form: MarkupForm::Open,
                    name: "link".to_owned(),
                    options: vec![
                        MarkupOption {
                            name: "href".to_owned(),
                            value: MarkupValue::Literal("/docs".to_owned()),
                        },
                        MarkupOption {
                            name: "title".to_owned(),
                            value: MarkupValue::Variable(Operand::Parameter(0)),
                        },
                    ],
                }),
                text("docs"),
                Part::Markup(Markup {
                    form: MarkupForm::Close,
                    name: "link".to_owned(),
                    options: vec![],
                }),
                Part::Markup(Markup {
                    form: MarkupForm::Standalone,
                    name: "icon".to_owned(),
                    options: vec![],
                }),
                text("."),
            ]
        );
    }

    #[test]
    fn markup_refuses_u_dir_and_a_date_as_an_option_value() {
        for mf2 in [
            "{#link u:dir=rtl}docs{/link}",
            "{#link u:dir=$d}docs{/link}",
        ] {
            assert_eq!(
                source(mf2).err(),
                Some(Unsupported::MarkupDirection("link".to_owned())),
                "{mf2}"
            );
        }
        assert_eq!(
            source(".local $d = {$at :date}\n{{{#link when=$d}docs{/link}}}").err(),
            Some(Unsupported::DateTimeParameter("d".to_owned()))
        );
    }

    #[test]
    fn a_translation_keeps_the_markup_of_the_source_anywhere_in_any_order() {
        let source = "Read the {#link href=|/docs|}documentation{/link} or {#b}ask us{/b}.";
        for candidate in [
            "{#b}質問{/b}するか、{#link href=|/docs|}資料{/link}を読んでください。",
            ".local $h = {|/docs|}\n{{{#link href=$h}資料{/link}を読むか{#b}質問{/b}}}",
            "{#link href=|/docs| u:id=x}資料{/link}{#b}質問{/b}",
            "{#link href=|/docs| @rel=help}資料{/link}{#b}質問{/b}",
        ] {
            assert_eq!(compared(source, candidate), Ok(vec![]), "{candidate}");
        }
        // Options are named, so they may come in any order.
        assert_eq!(
            compared(
                "{#link href=|/docs| title=$t}docs{/link}",
                "{#link title=$t href=|/docs|}資料{/link}"
            ),
            Ok(vec![])
        );
        for (candidate, markup) in [
            ("資料を読むか{#b}質問{/b}", "{#b} {/b}"),
            (
                "{#a href=|/docs|}資料{/a}{#b}質問{/b}",
                "{#a href=|/docs|} {#b} {/a} {/b}",
            ),
            (
                "{#link href=|/help|}資料{/link}{#b}質問{/b}",
                "{#b} {#link href=|/help|} {/b} {/link}",
            ),
            (
                "{#link}資料{/link}{#b}質問{/b}",
                "{#b} {#link} {/b} {/link}",
            ),
            (
                "{#link href=|/docs|}資料{/link}{#b}質{/b}{#b}問{/b}",
                "{#b} {#b} {#link href=|/docs|} {/b} {/b} {/link}",
            ),
        ] {
            assert_eq!(
                compared(source, candidate),
                Err(Unsupported::MarkupMismatch(markup.to_owned())),
                "{candidate}"
            );
        }
    }

    #[test]
    fn each_variant_of_a_translation_keeps_the_markup_of_some_source_variant() {
        let source = ".input {$n :number}\n.match $n\none {{{#b}one{/b}}}\n* {{{#b}{$n}{/b} and {#i}more{/i}}}";
        assert_eq!(
            compared(
                source,
                ".input {$n :number}\n.match $n\none {{{#b}一{/b}}}\nfew {{{#i}x{/i}{#b}{$n}{/b}}}\n* {{{#b}{$n}{/b}}}"
            ),
            Ok(vec![])
        );
        assert_eq!(
            compared(
                source,
                ".input {$n :number}\n.match $n\none {{{#b}一{/b}}}\n* {{{$n} 件}}"
            ),
            Err(Unsupported::MarkupMismatch(String::new()))
        );
        // A variable option is compared by what it reads: the parameter,
        // under any name a declaration gives it, or a literal.
        for candidate in [
            "{#link href=$url}資料{/link}",
            ".local $u = {$url}\n{{{#link href=$u}資料{/link}}}",
        ] {
            assert_eq!(
                compared("{#link href=$url}docs{/link}", candidate),
                Ok(vec![]),
                "{candidate}"
            );
        }
        assert_eq!(
            compared(
                ".local $h = {|/help| :string}\n{{{#link href=$h}help{/link}}}",
                "{#link href=|/help|}ヘルプ{/link}"
            ),
            Ok(vec![])
        );
        assert_eq!(
            compared(
                ".local $u = {$url}\n{{{#link href=$u}docs{/link} {$other}}}",
                ".local $u = {$other}\n{{{#link href=$u}資料{/link} {$url}}}"
            ),
            Err(Unsupported::MarkupMismatch(
                "{#link href=$other} {/link}".to_owned()
            ))
        );
        // The offsets on the way are kept with the value they shift, apart
        // from the options the markup has: a markup's `a=$p add=$k` is two
        // options, not a value shifted.
        let shifted = ".local $n = {$p :offset add=$k}\n{{{#x a=$n/}}}";
        assert_eq!(
            compared(shifted, ".local $m = {$p :offset add=$k}\n{{{#x a=$m/}}}"),
            Ok(vec![])
        );
        for (candidate, markup) in [
            ("{#x a=$p/}", "{#x a=$p/}"),
            ("{#x a=$p add=$k/}", "{#x a=$p add=$k/}"),
        ] {
            assert_eq!(
                compared(shifted, candidate),
                Err(Unsupported::MarkupMismatch(markup.to_owned())),
                "{candidate}"
            );
        }
        assert_eq!(
            compared(
                "{#link href=$url}docs{/link}",
                "{#link href=|https://example.com|}資料{/link}"
            ),
            Err(Unsupported::MarkupMismatch(
                "{#link href=|https://example.com|} {/link}".to_owned()
            ))
        );
    }

    #[test]
    fn a_markup_option_keeps_what_its_declarations_do_to_its_value() {
        // A markup option carries the value itself, where a placeholder only
        // shows it: `:integer` truncating it in the place of `:number`
        // changes the option, as another name for it does not.
        assert_eq!(
            compared(
                ".local $v = {$p :number}\n{{{#x v=$v/}}}",
                ".local $v = {$p :integer}\n{{{#x v=$v/}}}"
            ),
            Err(Unsupported::MarkupMismatch(
                "{#x v=($p :integer)/}".to_owned()
            ))
        );
        assert_eq!(
            compared(
                ".input {$p :integer}\n{{{#x v=$p/}}}",
                ".local $w = {$p :integer}\n{{{#x v=$w/}}}"
            ),
            Ok(vec![])
        );
        // An offset whose amount is itself shifted is kept apart from two
        // offsets in a row: `$p - ($k + 1)` is not `($p - $k) + 1`.
        let shifted = ".local $d = {$k :offset add=1}\n.local $a = {$p :offset subtract=$d}\n\
                       .local $c = {$p :offset subtract=$k}\n.local $b = {$c :offset add=1}\n";
        assert_eq!(
            compared(
                &format!("{shifted}{{{{{{#x v=$a/}} {{$a}} {{$b}}}}}}"),
                &format!("{shifted}{{{{{{#x v=$b/}} {{$a}} {{$b}}}}}}")
            ),
            Err(Unsupported::MarkupMismatch(
                "{#x v=($p subtract=$k add=1)/}".to_owned()
            ))
        );
        assert_eq!(
            compared(
                &format!("{shifted}{{{{{{#x v=$a/}} {{$a}} {{$b}}}}}}"),
                &format!("{shifted}.local $e = {{$a}}\n{{{{{{#x v=$e/}} {{$a}} {{$b}}}}}}")
            ),
            Ok(vec![])
        );
    }

    #[test]
    fn a_markup_literal_is_written_as_mf2_quotes_it() {
        assert_eq!(quoted_literal("a|b\\c"), "a\\|b\\\\c");
        assert_eq!(
            compared("{#x v=|a\\|b|/}", "{#x v=|a|/}"),
            Err(Unsupported::MarkupMismatch("{#x v=|a|/}".to_owned()))
        );
        // A literal with `|` in it, given or read through a declaration,
        // never reads as two options.
        for source in [
            "{#x v=|a\\| w=\\|b|/}",
            ".local $s = {|a\\| w=\\|b| :string}\n{{{#x v=$s/}}}",
        ] {
            assert_eq!(
                compared(source, "{#x v=|a| w=|b|/}"),
                Err(Unsupported::MarkupMismatch("{#x v=|a| w=|b|/}".to_owned())),
                "{source}"
            );
        }
    }
}
