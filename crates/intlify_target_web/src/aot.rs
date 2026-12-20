// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The ahead-of-time module of one locale, and the services module the
//! locale modules share.
//!
//! Each message becomes one function over the call's values, in slot order,
//! and the call's format context. The runtime has already checked each
//! value against the kind its parameter takes: a slot holds a string or a
//! finite number of that kind, `undefined` when the call gave the parameter
//! no value, or `null` when it gave a value of another kind. A function
//! never throws for a value. Where a value fails, the function records the
//! MF2 error of the expression with `context.fail(type, slot)`, the
//! expression resolves to its fallback value, such as `{$count}` for the
//! variable it names as written or `{|42|}` for a literal, and the rest of
//! the message formats as usual; the runtime decides afterwards whether the
//! call fails or returns the text. A failure of an expression that reads a
//! literal names the slot `-1`. A function records nothing else and calls
//! nothing an application gives it.
//!
//! The function follows MF2's resolution. A declaration is evaluated where
//! the code first reads it, and at most once on each path, so a failure in
//! it is recorded once, and a declaration nothing reads records nothing. A
//! missing value is an unresolved variable where an expression reads the
//! parameter; a value of another kind is a bad operand where a function
//! applies to it or a placeholder formats it. A function does not apply to
//! a value that has already failed, and a selector on one is a bad selector
//! that matches only the catch-all. A pattern is one concatenation, split
//! where a declaration is first read after a placeholder, so failures are
//! recorded in the order the expressions are written. A message with
//! variants first chooses its variant and then returns that variant's
//! pattern. Literal text, keys, names, and fallback values are written as
//! JSON strings, so no message content becomes code.
//!
//! A message has a function for each form its uses ask for. A text
//! function returns the text, where markup is the empty string. A parts
//! function returns the parts, in pattern order: each literal text run and
//! each formatted or fallback value as a string, a value with its isolating
//! characters, and each markup as `[form, name, options]`, its form `0` for
//! open, `1` for close, and `2` for standalone, its options, omitted when it
//! has none, as an array of each name followed by its value. A literal
//! option is text from the definition; a variable option is the call's
//! string or number, never formatted, or `undefined` once it fails, which
//! leaves the option out. A parts function creates no node; the binding
//! assembles the parts. A message asked for in both forms has its parts
//! function, and its text joins the strings of those parts, so the two
//! come from one evaluation.
//!
//! Numbers are formatted and plural categories found with the engine's
//! `Intl.NumberFormat` and `Intl.PluralRules`, for the locale each definition
//! is written in and with options from the profile's closed set. Creating
//! one costs far more than using it, so a locale module creates none itself:
//! the services module creates each the first time a message uses it, and
//! keeps it by locale and options for every locale module, including one
//! whose messages are written in another module's locale. A service the
//! platform refuses to create is an unsupported operation where a message
//! uses it. The modules take, when they load, the few built-in functions
//! they call later, and the services module gives the engine its own copy
//! of each options object, which has no prototype, so application code that
//! changes a built-in or `Object.prototype` afterwards cannot change how a
//! message formats.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use intlify_execution::{
    Body, CurrencyDisplay, CurrencySign, DateFields, DateFunction, DateLength, DateTimeFormat,
    Format, Formatting, Function, Grouping, Isolation, Key, Literal, MarkupForm, MarkupValue,
    NumberFormat, Offset, Operand, OptionName, Part, Placeholder, Prepared, RoundingMode,
    RoundingPriority, RuntimeOptions, Select, TimePrecision, TrailingZeroDisplay,
};

use crate::intl;

/// One message of a locale module.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocaleMessage {
    /// The message, prepared under the number and plural profile.
    pub prepared: Prepared,
    /// The parameter names its slots stand for.
    pub parameters: Vec<String>,
    /// The locale its definition is written in, which formats its numbers
    /// and selects its variants.
    pub locale: String,
    /// Whether a use formats the message to text, which gives it a text
    /// function.
    pub text: bool,
    /// For a message a use assembles into DOM nodes, which gives it a parts
    /// function, the markup names of its source message, which the binding
    /// reads the use's mapping under; `None` for a message no use
    /// assembles.
    pub markup: Option<Vec<String>>,
}

/// A message whose numbers or plural forms would be found for a locale the
/// engine's `Intl` does not accept, so it would throw when first formatted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefusedLocale {
    /// The message's position among the module's messages.
    pub message: usize,
    /// The locale its definition is written in.
    pub locale: String,
}

/// Emit the ECMAScript module that formats `messages` for `locale`.
///
/// The module exports `locale`, `parameters` and `kinds` (each message's
/// parameter names and their kinds, which the runtime checks the supplied
/// values against before calling), and `messages`, each message's text
/// function in handle order, or `null` for a message no use formats to
/// text. Each function takes the checked values as an array in slot order
/// and the call's format context, and returns the text, with the fallback
/// value of each expression whose value failed (see the module
/// documentation). When a use assembles some message into DOM nodes, it
/// also exports `parts`, each message's parts function or `null`, and
/// `markup`, the markup names of each such message's source or `null`. A
/// module whose messages format a number or find a plural category imports
/// what it uses from `services_module`, the specifier of the module
/// [`emit_services_module`] generates.
///
/// # Errors
///
/// A message that formats a number or finds a plural category for a locale
/// the engine's `Intl` does not accept is refused, since creating its
/// service would throw when the message is first formatted.
pub fn emit_locale_module(
    locale: &str,
    messages: &[LocaleMessage],
    services_module: &str,
) -> Result<String, RefusedLocale> {
    if let Some(index) = messages
        .iter()
        .position(|message| refuses_locale(&message.prepared, &message.locale))
    {
        return Err(RefusedLocale {
            message: index,
            locale: messages[index].locale.clone(),
        });
    }
    let mut services = Services::default();
    let functions: Vec<String> = messages
        .iter()
        .enumerate()
        .map(|(index, message)| functions(index, message, &mut services))
        .collect();

    let mut out = String::new();
    let _ = writeln!(
        out,
        "// Generated by intlify for the locale {}. Do not edit.",
        quote(locale)
    );
    out.push_str(&services.import(services_module));
    let _ = writeln!(out, "export const locale = {}", quote(locale));
    let _ = writeln!(
        out,
        "export const parameters = {}",
        lists(messages.iter().map(|message| &message.parameters[..]))
    );
    let _ = writeln!(
        out,
        "export const kinds = {}",
        lists(messages.iter().map(|message| {
            message
                .prepared
                .kinds
                .iter()
                .map(|kind| kind.as_str())
                .collect::<Vec<_>>()
        }))
    );
    out.push_str(&services.declarations());
    for function in functions {
        out.push_str(&function);
    }
    let entries = |name: &str, present: &dyn Fn(&LocaleMessage) -> bool| {
        let entries: Vec<String> = messages
            .iter()
            .enumerate()
            .map(|(index, message)| {
                if present(message) {
                    format!("{name}{index}")
                } else {
                    "null".to_owned()
                }
            })
            .collect();
        format!("[{}]", entries.join(", "))
    };
    let _ = writeln!(
        out,
        "export const messages = {}",
        entries("message", &|message| message.text)
    );
    if messages.iter().any(|message| message.markup.is_some()) {
        let _ = writeln!(
            out,
            "export const parts = {}",
            entries("parts", &|message| message.markup.is_some())
        );
        let markup: Vec<String> = messages
            .iter()
            .map(|message| {
                message
                    .markup
                    .as_ref()
                    .map_or_else(|| "null".to_owned(), |names| list(names))
            })
            .collect();
        let _ = writeln!(out, "export const markup = [{}]", markup.join(", "));
    }
    Ok(out)
}

/// Whether a build refuses `prepared` for `locale`: the message constructs
/// a locale service, and the engine's `Intl` does not accept `locale`, so
/// creating the service would throw when the message is first formatted.
#[must_use]
pub fn refuses_locale(prepared: &Prepared, locale: &str) -> bool {
    uses_services(prepared) && !intl::accepts(locale)
}

/// Whether `prepared` constructs a locale service: a number it may format,
/// which a placeholder that formats its value by its type may, or a selector
/// that finds a plural category.
fn uses_services(prepared: &Prepared) -> bool {
    let formats = |parts: &[Part]| {
        parts.iter().any(|part| match part {
            Part::Placeholder(placeholder) => placeholder.format != Formatting::Text,
            Part::Text(_) | Part::Markup(_) => false,
        })
    };
    match &prepared.body {
        Body::Pattern(parts) => formats(parts),
        Body::Match {
            selectors,
            variants,
        } => {
            selectors.iter().any(|selector| {
                matches!(&selector.format, Format::Number(format) if format.options.select != Select::Exact)
            }) || variants.iter().any(|variant| formats(&variant.parts))
        }
    }
}

/// The form a function returns a message in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Form {
    /// One string, where markup is the empty string.
    Text,
    /// The parts, as the module documentation describes them.
    Parts,
}

impl Form {
    /// The prefix of the name of a function of this form.
    const fn prefix(self) -> &'static str {
        match self {
            Self::Text => "message",
            Self::Parts => "parts",
        }
    }
}

/// The functions of message `index` that its uses ask for, with the tables
/// they choose from: a text function, a parts function, or a parts function
/// and a text function joining its strings.
fn functions(index: usize, message: &LocaleMessage, services: &mut Services) -> String {
    match (message.text, message.markup.is_some()) {
        (false, false) => String::new(),
        (true, false) => function(index, message, Form::Text, services),
        (false, true) => function(index, message, Form::Parts, services),
        (true, true) => {
            let mut out = function(index, message, Form::Parts, services);
            services.helpers.insert(Helper::Joined);
            let _ = writeln!(
                out,
                "function message{index}(slots, context) {{\n  return joined(parts{index}(slots, context))\n}}"
            );
            out
        }
    }
}

/// The function of message `index` in `form`, with the tables it chooses
/// from.
fn function(index: usize, message: &LocaleMessage, form: Form, services: &mut Services) -> String {
    let mut writer = Writer {
        prepared: &message.prepared,
        locale: &message.locale,
        services,
        form,
        evaluated: vec![false; message.prepared.declarations.len()],
        flagged: flagged(&message.prepared),
        resolved: 0,
        read_ahead: 0,
    };
    let name = form.prefix();
    let mut out = String::new();
    match &message.prepared.body {
        Body::Pattern(parts) => {
            let _ = writeln!(out, "function {name}{index}(slots, context) {{");
            writer.hoist(&mut out);
            writer.pattern(parts, "  ", &mut out);
            out.push_str("}\n");
        }
        Body::Match {
            selectors,
            variants,
        } => {
            writer.services.helpers.insert(Helper::Choose);
            let _ = writeln!(
                out,
                "const variants{index} = {}",
                keys(variants.iter().map(|variant| &variant.keys[..]))
            );
            let _ = writeln!(out, "function {name}{index}(slots, context) {{");
            writer.hoist(&mut out);
            let mut integers = Vec::with_capacity(selectors.len());
            let mut categories = Vec::with_capacity(selectors.len());
            for (position, selector) in selectors.iter().enumerate() {
                let operand = Operand::Declared(selector.declaration);
                writer.evaluate(operand, "  ", &mut out);
                let slot = slot_of(writer.prepared, operand);
                let declaration = selector.declaration;
                let Format::Number(format) = &selector.format else {
                    // A text selector matches its keys exactly, in NFC.
                    writer.services.helpers.insert(Helper::TextKeyOf);
                    let _ = writeln!(
                        out,
                        "  const key{position} = textKeyOf(v{declaration}, {slot}, context)"
                    );
                    integers.push(format!("key{position} ?? null"));
                    categories.push("null".to_owned());
                    continue;
                };
                // `:percent` selects on the value a hundred times over,
                // in decimal, as it formats it.
                let selected = if format.function == Function::Percent {
                    writer.services.helpers.insert(Helper::Hundredfold);
                    let _ = writeln!(out, "  const s{position} = hundredfold(v{declaration})");
                    format!("s{position}")
                } else {
                    format!("v{declaration}")
                };
                // The key an integer value matches, which for `:percent` is
                // the value a hundred times over, found in decimal too.
                let key = format.integer_keys_apply().then(|| {
                    if format.function == Function::Percent {
                        writer.services.helpers.insert(Helper::HundredfoldKey);
                        format!("hundredfoldKey(v{declaration})")
                    } else {
                        writer.services.helpers.insert(Helper::IntegerKey);
                        format!("integerKey({selected})")
                    }
                });
                if let Some(carrier) = selector.runtime {
                    // The options a call gave the value select too.
                    let rules = if format.options.select == Select::Exact {
                        "null".to_owned()
                    } else {
                        writer.services.plural_families(writer.locale, format)
                    };
                    writer.services.helpers.insert(Helper::CategoryWith);
                    let _ = writeln!(
                        out,
                        "  const category{position} = categoryWith({selected}, o{carrier}, {rules}, {slot}, context)"
                    );
                    integers.push(key.map_or_else(
                        || "null".to_owned(),
                        |key| {
                            writer.services.helpers.insert(Helper::IntegerKeyWith);
                            format!(
                                "category{position} === undefined ? null : integerKeyWith({key}, o{carrier}, {rules})"
                            )
                        },
                    ));
                    categories.push(format!("category{position} ?? null"));
                    continue;
                }
                let rules = if format.options.select == Select::Exact {
                    "null".to_owned()
                } else {
                    writer.services.plural_rules(writer.locale, format)
                };
                writer.services.helpers.insert(Helper::CategoryOf);
                let _ = writeln!(
                    out,
                    "  const category{position} = categoryOf({selected}, {rules}, {slot}, context)"
                );
                integers.push(key.map_or_else(
                    || "null".to_owned(),
                    |key| format!("category{position} === undefined ? null : {key}"),
                ));
                categories.push(format!("category{position} ?? null"));
            }
            let _ = writeln!(
                out,
                "  switch (choose(variants{index}, [{}], [{}])) {{",
                integers.join(", "),
                categories.join(", ")
            );
            let selected = writer.evaluated.clone();
            let last = variants.len().saturating_sub(1);
            for (position, variant) in variants.iter().enumerate() {
                writer.evaluated.clone_from(&selected);
                let label = if position == last {
                    "    default:".to_owned()
                } else {
                    format!("    case {position}:")
                };
                let mut body = String::new();
                writer.pattern(&variant.parts, "      ", &mut body);
                if body.lines().count() == 1 {
                    let _ = write!(out, "{label}\n{body}");
                } else {
                    let _ = write!(out, "{label} {{\n{body}    }}\n");
                }
            }
            out.push_str("  }\n}\n");
        }
    }
    out
}

/// Writes the statements of one message's function, evaluating each
/// declaration where the code first reads it on the path being written.
struct Writer<'a> {
    prepared: &'a Prepared,
    locale: &'a str,
    services: &'a mut Services,
    /// The form the function returns the message in.
    form: Form,
    /// Whether each declaration is already evaluated on this path.
    evaluated: Vec<bool>,
    /// Whether each declaration is evaluated behind a flag, as `flagged`
    /// finds them.
    flagged: Vec<bool>,
    /// How many placeholders have resolved options of their own so far.
    resolved: usize,
    /// How many markup options in parts were read ahead of the markup so
    /// far, each into a variable of its own.
    read_ahead: usize,
}

impl Writer<'_> {
    /// Write, at the top of the function, the variables of each declaration
    /// evaluated behind a flag: its value, its options when a call gives
    /// any, and the flag.
    fn hoist(&self, out: &mut String) {
        for (index, declaration) in self.prepared.declarations.iter().enumerate() {
            if self.flagged[index] {
                let options = if declaration.runtime.is_empty() {
                    String::new()
                } else {
                    format!(", o{index}")
                };
                let _ = writeln!(out, "  let v{index}{options}, e{index} = false");
            }
        }
    }

    /// Write the statements evaluating what `operand` reads that this path
    /// has not evaluated yet, each declaration after the one it reads. A
    /// declaration evaluated behind a flag is evaluated where the flag says
    /// it is not yet, so it is evaluated once however the path reached it.
    fn evaluate(&mut self, operand: Operand, indent: &str, out: &mut String) {
        let Operand::Declared(index) = operand else {
            return;
        };
        if self.evaluated[index] {
            return;
        }
        let prepared = self.prepared;
        let declaration = &prepared.declarations[index];
        let flagged = self.flagged[index];
        let inner = if flagged {
            let _ = writeln!(out, "{indent}if (e{index} === false) {{");
            let _ = writeln!(out, "{indent}  e{index} = true");
            format!("{indent}  ")
        } else {
            indent.to_owned()
        };
        self.evaluate(declaration.operand, &inner, out);
        let slot = slot_of(prepared, declaration.operand);
        let mut value = self.read(declaration.operand);
        if let Some(format) = &declaration.function {
            value = self.apply(format, &value, &slot);
        }
        let keyword = if flagged { "" } else { "const " };
        let kind = match &declaration.function {
            Some(Format::Text) => "string",
            Some(Format::Number(format)) if format.function == Function::Currency => "currency",
            Some(Format::DateTime(_)) => "date",
            _ => "number",
        };
        match declaration.function.as_ref().and_then(offset_of) {
            // The value an offset shifts is checked first, and the amount a
            // call gives resolved only when it is a number.
            Some(delta) if !declaration.runtime.is_empty() => {
                self.services.helpers.insert(Helper::Offset);
                let _ = writeln!(out, "{inner}const u{index} = {value}");
                self.resolve_options(
                    &format!("o{index}"),
                    !flagged,
                    &format!("u{index}"),
                    kind,
                    &declaration.runtime,
                    &inner,
                    out,
                );
                let _ = writeln!(
                    out,
                    "{inner}{keyword}v{index} = offset(u{index}, o{index}, {delta})"
                );
            }
            Some(delta) => {
                self.services.helpers.insert(Helper::Offset);
                let _ = writeln!(
                    out,
                    "{inner}{keyword}v{index} = offset({value}, null, {delta})"
                );
            }
            None => {
                // A date declaration whose own time zone is `input`, written
                // or given by a call, resolves it once, as it is evaluated.
                let input = match &declaration.function {
                    Some(Format::DateTime(format)) => {
                        format.options.time_zone.as_deref() == Some("input")
                            || declaration
                                .runtime
                                .own
                                .iter()
                                .any(|variable| variable.option == OptionName::TimeZone)
                    }
                    _ => false,
                };
                let checked = if input {
                    format!("u{index}")
                } else {
                    format!("v{index}")
                };
                if input {
                    let _ = writeln!(out, "{inner}const u{index} = {value}");
                } else {
                    let _ = writeln!(out, "{inner}{keyword}v{index} = {value}");
                }
                if !declaration.runtime.is_empty() {
                    self.resolve_options(
                        &format!("o{index}"),
                        !flagged,
                        &checked,
                        kind,
                        &declaration.runtime,
                        &inner,
                        out,
                    );
                }
                if let (true, Some(Format::DateTime(format))) = (input, &declaration.function) {
                    self.services.helpers.insert(Helper::InputZone);
                    let options = if declaration.runtime.is_empty() {
                        "null".to_owned()
                    } else {
                        format!("o{index}")
                    };
                    let zone = format
                        .options
                        .time_zone
                        .as_deref()
                        .map_or_else(|| "null".to_owned(), quote);
                    let _ = writeln!(
                        out,
                        "{inner}{keyword}v{index} = inputZone(u{index}, {options}, {zone}, {slot}, context)"
                    );
                }
            }
        }
        if flagged {
            let _ = writeln!(out, "{indent}}}");
        }
        self.evaluated[index] = true;
    }

    /// Write, after `indent`, the statements that set `target`, declared
    /// unless `declare` is false, to the options `runtime` resolves when
    /// `value` is a `kind`, and to `null` when it is not: MF2 resolves an
    /// expression's options only once its operand has a value. A
    /// declaration an option reads that this path has not evaluated is
    /// evaluated there, behind its flag.
    #[allow(clippy::too_many_arguments)]
    fn resolve_options(
        &mut self,
        target: &str,
        declare: bool,
        value: &str,
        kind: &str,
        runtime: &RuntimeOptions,
        indent: &str,
        out: &mut String,
    ) {
        let pending: Vec<usize> = runtime
            .own
            .iter()
            .filter_map(|variable| match variable.operand {
                Operand::Declared(index) if !self.evaluated[index] => Some(index),
                _ => None,
            })
            .collect();
        if pending.is_empty() {
            let keyword = if declare { "const " } else { "" };
            let options = self.options(runtime);
            let _ = writeln!(
                out,
                "{indent}{keyword}{target} = {} ? {options} : null",
                has_value(value, kind)
            );
            return;
        }
        let keyword = if declare { "let " } else { "" };
        let _ = writeln!(out, "{indent}{keyword}{target} = null");
        let _ = writeln!(out, "{indent}if ({}) {{", has_value(value, kind));
        // What the block evaluates, it may not: a later read evaluates it
        // again behind its flag.
        let before = self.evaluated.clone();
        let inner = format!("{indent}  ");
        for index in pending {
            self.evaluate(Operand::Declared(index), &inner, out);
        }
        let options = self.options(runtime);
        let _ = writeln!(out, "{inner}{target} = {options}");
        let _ = writeln!(out, "{indent}}}");
        self.evaluated = before;
    }

    /// The expression resolving `runtime`: the options carried from the
    /// declaration it inherits, less those it drops, and each of its own a
    /// call gives that holds a value the option takes.
    fn options(&mut self, runtime: &RuntimeOptions) -> String {
        self.services.helpers.insert(Helper::OptionsOf);
        let inherited = runtime
            .inherited
            .map_or_else(|| "null".to_owned(), |carrier| format!("o{carrier}"));
        let dropped: Vec<String> = runtime
            .dropped
            .iter()
            .map(|option| quote(option.as_str()))
            .collect();
        let mut own = Vec::with_capacity(runtime.own.len() * 2);
        for variable in &runtime.own {
            let slot = slot_of(self.prepared, variable.operand);
            let value = self.read(variable.operand);
            let checked = match variable.option {
                OptionName::MinimumIntegerDigits
                | OptionName::MinimumSignificantDigits
                | OptionName::MaximumSignificantDigits => {
                    self.services.helpers.insert(Helper::DigitsOption);
                    format!("digitsOption({value}, 1, 21, {slot}, context)")
                }
                OptionName::MinimumFractionDigits
                | OptionName::MaximumFractionDigits
                | OptionName::Add
                | OptionName::Subtract => {
                    self.services.helpers.insert(Helper::DigitsOption);
                    format!("digitsOption({value}, 0, 99, {slot}, context)")
                }
                OptionName::SignDisplay => {
                    self.services.helpers.insert(Helper::KeywordOption);
                    format!(
                        "keywordOption({value}, [\"auto\", \"always\", \"exceptZero\", \"negative\", \"never\"], {slot}, context)"
                    )
                }
                OptionName::TrailingZeroDisplay => self.keyword_option(
                    &value,
                    &TrailingZeroDisplay::ALL.map(TrailingZeroDisplay::as_str),
                    &slot,
                ),
                OptionName::RoundingPriority => self.keyword_option(
                    &value,
                    &RoundingPriority::ALL.map(RoundingPriority::as_str),
                    &slot,
                ),
                OptionName::RoundingMode => {
                    self.keyword_option(&value, &RoundingMode::ALL.map(RoundingMode::as_str), &slot)
                }
                OptionName::RoundingIncrement => {
                    self.services.helpers.insert(Helper::IncrementOption);
                    format!("incrementOption({value}, {slot}, context)")
                }
                OptionName::Currency => {
                    self.services.helpers.insert(Helper::CurrencyOption);
                    format!("currencyOption({value}, {slot}, context)")
                }
                OptionName::TimeZone => {
                    self.services.helpers.insert(Helper::ZoneOption);
                    format!("zoneOption({value}, {slot}, context)")
                }
                OptionName::Hour12 => {
                    self.services.helpers.insert(Helper::Hour12Option);
                    format!("hour12Option({value}, {slot}, context)")
                }
                OptionName::Calendar => {
                    self.services.helpers.insert(Helper::CalendarOption);
                    format!("calendarOption({value}, {slot}, context)")
                }
                OptionName::CurrencySign => {
                    self.keyword_option(&value, &CurrencySign::ALL.map(CurrencySign::as_str), &slot)
                }
                OptionName::CurrencyDisplay => self.keyword_option(
                    &value,
                    &CurrencyDisplay::ALL.map(CurrencyDisplay::as_str),
                    &slot,
                ),
                OptionName::FractionDigits => {
                    self.services.helpers.insert(Helper::DigitsOption);
                    self.services.helpers.insert(Helper::FractionOption);
                    format!("fractionOption({value}, {slot}, context)")
                }
                OptionName::UseGrouping => {
                    self.services.helpers.insert(Helper::GroupingOption);
                    format!("groupingOption({value}, {slot}, context)")
                }
                OptionName::Direction => {
                    self.services.helpers.insert(Helper::KeywordOption);
                    format!(
                        "keywordOption({value}, [\"ltr\", \"rtl\", \"auto\", \"inherit\"], {slot}, context)"
                    )
                }
                OptionName::Id => {
                    self.services.helpers.insert(Helper::IdOption);
                    format!("idOption({value}, {slot}, context)")
                }
            };
            own.push(quote(variable.option.as_str()));
            own.push(checked);
        }
        format!(
            "optionsOf({inherited}, [{}], [{}])",
            dropped.join(", "),
            own.join(", ")
        )
    }

    /// The expression checking that `value` is one of `allowed`.
    fn keyword_option(&mut self, value: &str, allowed: &[&str], slot: &str) -> String {
        self.services.helpers.insert(Helper::KeywordOption);
        let allowed: Vec<String> = allowed.iter().map(|keyword| quote(keyword)).collect();
        format!(
            "keywordOption({value}, [{}], {slot}, context)",
            allowed.join(", ")
        )
    }

    /// Whether reading `operand` evaluates a declaration first.
    fn evaluates(&self, operand: Operand) -> bool {
        matches!(operand, Operand::Declared(index) if !self.evaluated[index])
    }

    /// The expression reading `operand`: the parameter's value, which is an
    /// unresolved variable when the call gave none, the declaration's, or the
    /// literal, as a string or as a number.
    fn read(&mut self, operand: Operand) -> String {
        match operand {
            Operand::Parameter(slot) => {
                self.services.helpers.insert(Helper::Input);
                format!("input(slots, {slot}, context)")
            }
            Operand::Declared(index) => format!("v{index}"),
            Operand::Literal(index) => match &self.prepared.literals[index] {
                Literal::Text(text) => quote(text),
                // MF2's number literal is a JavaScript one.
                Literal::Number(number) => number.clone(),
                Literal::DateTime(value) => format!(
                    "{{ __proto__: null, kind: {}, ms: {}, zone: {} }}",
                    value.kind.code(),
                    value.ms,
                    value
                        .zone
                        .as_deref()
                        .map_or_else(|| "undefined".to_owned(), quote)
                ),
            },
        }
    }

    /// The function of `format` applied to `value`, whose parameter is in
    /// `slot`.
    fn apply(&mut self, format: &Format, value: &str, slot: &str) -> String {
        match format {
            Format::Text => {
                self.services.helpers.insert(Helper::String);
                format!("string({value}, {slot}, context)")
            }
            Format::Number(NumberFormat {
                function: Function::Number | Function::Percent | Function::Offset,
                ..
            }) => {
                self.services.helpers.insert(Helper::Numeric);
                format!("numeric({value}, {slot}, context)")
            }
            Format::Number(NumberFormat {
                function: Function::Integer,
                ..
            }) => {
                self.services.helpers.insert(Helper::Integer);
                format!("integer({value}, {slot}, context)")
            }
            Format::Number(NumberFormat {
                function: Function::Currency,
                ..
            }) => {
                self.services.helpers.insert(Helper::Priced);
                format!("priced({value}, {slot}, context)")
            }
            Format::DateTime(format) => {
                self.services.helpers.insert(Helper::Dated);
                // A floating time has no date to show and no time zone to
                // be placed in, as a placeholder of the same function finds.
                let time_alone = format.function == DateFunction::Time
                    && format.options.time_zone_style.is_none();
                format!("dated({value}, {time_alone}, {slot}, context)")
            }
        }
    }

    /// Whether `placeholder` resolves options of its own, which it does in
    /// statements of its own before the text is concatenated.
    fn resolves(placeholder: &Placeholder) -> bool {
        !placeholder.runtime.own.is_empty() || !placeholder.runtime.dropped.is_empty()
    }

    /// The expression of `placeholder`, between its isolate and U+2069.
    /// One that resolves options of its own first writes, after `indent`,
    /// the statements that read its value and then resolve them.
    fn placeholder(&mut self, placeholder: &Placeholder, indent: &str, out: &mut String) -> String {
        let slot = slot_of(self.prepared, placeholder.operand);
        let mut value = self.read(placeholder.operand);
        let fallback = quote(&format!("{{{}}}", placeholder.source));
        let integer = placeholder.annotated
            && matches!(&placeholder.format, Formatting::Number(format) if format.function == Function::Integer);
        // An offset the placeholder's own annotation applies.
        let shift = match &placeholder.format {
            Formatting::Number(format) if placeholder.annotated => {
                offset_of(&Format::Number(format.clone()))
            }
            _ => None,
        };
        let checked = |writer: &mut Self, value: &str| {
            writer.apply(
                &Format::Number(NumberFormat {
                    function: Function::Number,
                    options: intlify_execution::NumberOptions::default(),
                }),
                value,
                &slot,
            )
        };
        let options = if Self::resolves(placeholder) {
            if integer {
                value = self.apply(
                    &Format::Number(NumberFormat {
                        function: Function::Integer,
                        options: intlify_execution::NumberOptions::default(),
                    }),
                    &value,
                    &slot,
                );
            }
            if shift.is_some() {
                value = checked(self, &value);
            }
            let index = self.resolved;
            self.resolved += 1;
            let kind = match &placeholder.format {
                Formatting::Text => "string",
                Formatting::Number(format) if format.function == Function::Currency => "currency",
                Formatting::DateTime(_) => "date",
                _ => "number",
            };
            let _ = writeln!(out, "{indent}const x{index} = {value}");
            self.resolve_options(
                &format!("y{index}"),
                true,
                &format!("x{index}"),
                kind,
                &placeholder.runtime,
                indent,
                out,
            );
            value = match &shift {
                Some(delta) => {
                    self.services.helpers.insert(Helper::Offset);
                    format!("offset(x{index}, y{index}, {delta})")
                }
                None => format!("x{index}"),
            };
            Some(format!("y{index}"))
        } else {
            if let Some(delta) = &shift {
                let checked = checked(self, &value);
                self.services.helpers.insert(Helper::Offset);
                value = format!("offset({checked}, null, {delta})");
            }
            placeholder
                .runtime
                .inherited
                .map(|carrier| format!("o{carrier}"))
        };
        let isolate = match placeholder.isolation {
            Isolation::FirstStrong => "\\u2068",
            Isolation::LeftToRight => "\\u2066",
            Isolation::RightToLeft => "\\u2067",
        };
        let opening = match &options {
            Some(options) => {
                self.services.helpers.insert(Helper::Isolate);
                format!("isolate({options}, \"{isolate}\")")
            }
            None => format!("\"{isolate}\""),
        };
        if let Formatting::DateTime(format) = &placeholder.format {
            self.services.helpers.insert(Helper::When);
            // A floating value shown with a time zone is placed in it.
            let place = if format.options.time_zone_style.is_some() {
                self.services.places = true;
                "placedIn"
            } else {
                "null"
            };
            let formats = self.services.date_families(self.locale, format);
            let options = options.as_deref().unwrap_or("null");
            let zone = format
                .options
                .time_zone
                .as_deref()
                .map_or_else(|| "null".to_owned(), quote);
            let shows = match format.function {
                DateFunction::Date => 1,
                DateFunction::Time => 2,
                DateFunction::DateTime => 3,
            };
            return format!(
                "{opening} + when({formats}, {value}, {options}, {zone}, {shows}, {place}, {slot}, {fallback}, context) + \"\\u2069\""
            );
        }
        if let Formatting::Number(format) = &placeholder.format {
            if format.function == Function::Currency {
                // An amount's currency, or one a call gives, is known only
                // at run time, so a currency always takes its service from
                // a family.
                self.services.helpers.insert(Helper::Money);
                let formats = self.services.number_families(self.locale, format);
                let options = options.as_deref().unwrap_or("null");
                let priced = format.options.currency.is_some();
                return format!(
                    "{opening} + money({formats}, {value}, {options}, {priced}, {slot}, {fallback}, context) + \"\\u2069\""
                );
            }
        }
        if let (Some(options), Formatting::Number(format)) = (&options, &placeholder.format) {
            self.services.helpers.insert(Helper::NumberWith);
            let formats = self.services.number_families(self.locale, format);
            return format!(
                "{opening} + numberWith({formats}, {value}, {options}, {slot}, {fallback}, context) + \"\\u2069\""
            );
        }
        let resolved = options.is_some() && Self::resolves(placeholder);
        let formatted = match &placeholder.format {
            Formatting::DateTime(_) => unreachable!("a date and time placeholder returned above"),
            // `text` checks the value itself, which also applies `:string`.
            Formatting::Text => {
                self.services.helpers.insert(Helper::Text);
                format!("text({value}, {slot}, {fallback}, context)")
            }
            Formatting::ByType => {
                self.services.helpers.insert(Helper::Shown);
                let formatter = self
                    .services
                    .number_format(self.locale, &NumberFormat::unannotated());
                format!("shown({formatter}, {value}, {slot}, {fallback}, context)")
            }
            Formatting::Number(format) => {
                // `number` checks the value itself; only `:integer` changes
                // it before it is formatted, unless it already did.
                if integer && !resolved {
                    value = self.apply(&Format::Number(format.clone()), &value, &slot);
                }
                self.services.helpers.insert(Helper::Number);
                let formatter = self.services.number_format(self.locale, format);
                format!("number({formatter}, {value}, {slot}, {fallback}, context)")
            }
        };
        format!("{opening} + {formatted} + \"\\u2069\"")
    }

    /// Write the statements of a pattern, ending in its `return`: of one
    /// concatenation in text form, or of one array of parts. Either is
    /// split before a declaration evaluated after an expression that may
    /// record a failure, so failures are recorded in the order they are
    /// written.
    fn pattern(&mut self, parts: &[Part], indent: &str, out: &mut String) {
        let form = self.form;
        let mut pending: Vec<String> = Vec::new();
        let mut pending_placeholder = false;
        let mut started = false;
        // What is written so far, before a declaration first read here is
        // evaluated, so failures are recorded in reading order.
        let flush = |pending: &mut Vec<String>, started: &mut bool, out: &mut String| {
            let _ = match (form, *started) {
                (Form::Text, false) => {
                    writeln!(out, "{indent}let written = {}", pending.join(" + "))
                }
                (Form::Text, true) => writeln!(out, "{indent}written += {}", pending.join(" + ")),
                (Form::Parts, false) => {
                    writeln!(out, "{indent}const written = [{}]", pending.join(", "))
                }
                (Form::Parts, true) => {
                    writeln!(out, "{indent}written.push({})", pending.join(", "))
                }
            };
            *started = true;
            pending.clear();
        };
        for part in parts {
            match part {
                Part::Text(text) => pending.push(quote(text)),
                Part::Placeholder(placeholder) => {
                    if self.evaluates(placeholder.operand) || Self::resolves(placeholder) {
                        if pending_placeholder {
                            flush(&mut pending, &mut started, out);
                        }
                        self.evaluate(placeholder.operand, indent, out);
                    }
                    let expression = self.placeholder(placeholder, indent, out);
                    pending.push(expression);
                    pending_placeholder = true;
                }
                // Markup resolves alike in both forms: text shows none of
                // it, and parts carry it with its options.
                Part::Markup(markup) => {
                    let mut options = Vec::with_capacity(markup.options.len() * 2);
                    // In parts, the options read so far wait in the markup,
                    // which is written after its last option: those that may
                    // record a failure are read ahead of a declaration a later
                    // option evaluates, as text reads them.
                    let mut waiting = Vec::new();
                    for option in &markup.options {
                        let operand = match &option.value {
                            MarkupValue::Literal(value) => {
                                options.push(quote(&option.name));
                                options.push(quote(value));
                                continue;
                            }
                            MarkupValue::Variable(operand) => *operand,
                        };
                        if self.evaluates(operand) {
                            if pending_placeholder {
                                flush(&mut pending, &mut started, out);
                            }
                            for at in waiting.drain(..) {
                                let variable = format!("m{}", self.read_ahead);
                                self.read_ahead += 1;
                                let _ = writeln!(out, "{indent}const {variable} = {}", options[at]);
                                options[at] = variable;
                            }
                            self.evaluate(operand, indent, out);
                        }
                        let slot = slot_of(self.prepared, operand);
                        let value = self.read(operand);
                        pending_placeholder = true;
                        if form == Form::Text {
                            self.services.helpers.insert(Helper::Unmarked);
                            pending.push(format!("unmarked({value}, {slot}, context)"));
                        } else {
                            self.services.helpers.insert(Helper::Marked);
                            options.push(quote(&option.name));
                            waiting.push(options.len());
                            options.push(format!("marked({value}, {slot}, context)"));
                        }
                    }
                    if form == Form::Parts {
                        let shape = match markup.form {
                            MarkupForm::Open => 0,
                            MarkupForm::Close => 1,
                            MarkupForm::Standalone => 2,
                        };
                        let name = quote(&markup.name);
                        pending.push(if options.is_empty() {
                            format!("[{shape}, {name}]")
                        } else {
                            format!("[{shape}, {name}, [{}]]", options.join(", "))
                        });
                    }
                }
            }
        }
        let rest = pending.join(if form == Form::Text { " + " } else { ", " });
        let value = match (form, started, rest.is_empty()) {
            (Form::Text, false, true) => "\"\"".to_owned(),
            (Form::Text, false, false) => rest,
            (_, true, true) => "written".to_owned(),
            (Form::Text, true, false) => format!("written + {rest}"),
            (Form::Parts, false, _) => format!("[{rest}]"),
            (Form::Parts, true, false) => {
                let _ = writeln!(out, "{indent}written.push({rest})");
                "written".to_owned()
            }
        };
        let _ = writeln!(out, "{indent}return {value}");
    }
}

/// A helper function a locale module declares once, when a message calls
/// it, in this order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Helper {
    /// An expression reads a parameter.
    Input,
    /// A declaration applies `:string`.
    String,
    /// A declaration applies `:number`.
    Numeric,
    /// An expression applies `:integer`.
    Integer,
    /// A placeholder inserts text.
    Text,
    /// A placeholder formats a value by its type.
    Shown,
    /// A placeholder formats a number.
    Number,
    /// A placeholder formats a number with options a call gives.
    NumberWith,
    /// A placeholder's isolate may come from a `u:dir` a call gives.
    Isolate,
    /// A call gives an option a value.
    OptionsOf,
    /// A call gives a digit size option a value.
    DigitsOption,
    /// A call gives a keyword option a value.
    KeywordOption,
    /// A call gives `useGrouping` a value.
    GroupingOption,
    /// A call gives `roundingIncrement` a value.
    IncrementOption,
    /// `:offset` shifts a value.
    Offset,
    /// A call gives `currency` a value.
    CurrencyOption,
    /// A call gives `fractionDigits` a value.
    FractionOption,
    /// A declaration applies `:currency`.
    Priced,
    /// A placeholder formats a currency.
    Money,
    /// A variable option of markup in text output.
    Unmarked,
    /// A variable option of markup in parts output.
    Marked,
    /// A call gives `timeZone` a value.
    ZoneOption,
    /// A call gives `hour12` a value.
    Hour12Option,
    /// A call gives `calendar` a value.
    CalendarOption,
    /// A declaration applies a date and time function.
    Dated,
    /// A date declaration resolves `timeZone=input` on its value.
    InputZone,
    /// A placeholder formats a date, a time, or both.
    When,
    /// A call gives `u:id` a value.
    IdOption,
    /// A selector matches text keys.
    TextKeyOf,
    /// A selector finds a category.
    CategoryOf,
    /// A selector finds a category with options a call gives.
    CategoryWith,
    /// A `:percent` selector selects on its value a hundred times over.
    Hundredfold,
    /// A `:percent` selector matches integer keys in decimal.
    HundredfoldKey,
    /// A selector matches integer keys.
    IntegerKey,
    /// A selector matches integer keys unless options a call gives prevent it.
    IntegerKeyWith,
    /// A message chooses among variants.
    Choose,
    /// A text function joins the strings of its message's parts.
    Joined,
}

impl Helper {
    /// The helper's declaration.
    const fn source(self) -> &'static str {
        match self {
            Self::Input => INPUT,
            Self::String => STRING,
            Self::Numeric => NUMERIC,
            Self::Integer => INTEGER,
            Self::Text => TEXT,
            Self::Shown => SHOWN,
            Self::Number => NUMBER,
            Self::NumberWith => NUMBER_WITH,
            Self::Isolate => ISOLATE,
            Self::OptionsOf => OPTIONS_OF,
            Self::DigitsOption => DIGITS_OPTION,
            Self::KeywordOption => KEYWORD_OPTION,
            Self::GroupingOption => GROUPING_OPTION,
            Self::IncrementOption => INCREMENT_OPTION,
            Self::Offset => OFFSET,
            Self::CurrencyOption => CURRENCY_OPTION,
            Self::FractionOption => FRACTION_OPTION,
            Self::Priced => PRICED,
            Self::Money => MONEY,
            Self::Unmarked => UNMARKED,
            Self::Marked => MARKED,
            Self::ZoneOption => ZONE_OPTION,
            Self::Hour12Option => HOUR12_OPTION,
            Self::CalendarOption => CALENDAR_OPTION,
            Self::Dated => DATED,
            Self::InputZone => INPUT_ZONE,
            Self::When => WHEN,
            Self::IdOption => ID_OPTION,
            Self::TextKeyOf => TEXT_KEY_OF,
            Self::CategoryOf => CATEGORY_OF,
            Self::CategoryWith => CATEGORY_WITH,
            Self::Hundredfold => HUNDREDFOLD,
            Self::HundredfoldKey => HUNDREDFOLD_KEY,
            Self::IntegerKey => INTEGER_KEY,
            Self::IntegerKeyWith => INTEGER_KEY_WITH,
            Self::Choose => CHOOSE,
            Self::Joined => JOINED,
        }
    }
}

/// Whether each declaration of `prepared` is evaluated behind a flag: each
/// an option reads, which is evaluated only when the expression's operand
/// has a value, and each such a declaration reads. Each is declared at the
/// top of the function, so a later read finds what that evaluation set.
fn flagged(prepared: &Prepared) -> Vec<bool> {
    fn read_by(runtime: &RuntimeOptions, pending: &mut Vec<usize>) {
        for variable in &runtime.own {
            if let Operand::Declared(index) = variable.operand {
                pending.push(index);
            }
        }
    }
    let mut pending = Vec::new();
    for declaration in &prepared.declarations {
        read_by(&declaration.runtime, &mut pending);
    }
    let patterns: Vec<&[Part]> = match &prepared.body {
        Body::Pattern(parts) => vec![parts],
        Body::Match { variants, .. } => variants.iter().map(|variant| &variant.parts[..]).collect(),
    };
    for part in patterns.into_iter().flatten() {
        if let Part::Placeholder(placeholder) = part {
            read_by(&placeholder.runtime, &mut pending);
        }
    }
    let mut flagged = vec![false; prepared.declarations.len()];
    while let Some(index) = pending.pop() {
        if flagged[index] {
            continue;
        }
        flagged[index] = true;
        let declaration = &prepared.declarations[index];
        if let Operand::Declared(operand) = declaration.operand {
            pending.push(operand);
        }
        pending.extend(declaration.runtime.inherited);
        read_by(&declaration.runtime, &mut pending);
    }
    flagged
}

/// The condition that `value`, the operand of an expression, has a value
/// of `kind`: `string` or `number`, for `currency` a number or an amount,
/// and for `date` a Date-time, which is an object.
fn has_value(value: &str, kind: &str) -> String {
    match kind {
        "currency" => format!(
            "(typeof {value} === \"number\" || ({value} !== null && typeof {value} === \"object\"))"
        ),
        "date" => format!("({value} !== null && typeof {value} === \"object\")"),
        _ => format!("typeof {value} === \"{kind}\""),
    }
}

/// The amount `:offset` adds as written in `format`, negative where it
/// subtracts, as a call's `subtract` is: `-0` for `subtract=0`, which keeps
/// a negative zero negative. It is `null` when a call gives the amount, and
/// nothing when `format` is not `:offset`.
fn offset_of(format: &Format) -> Option<String> {
    match format {
        Format::Number(NumberFormat {
            function: Function::Offset,
            options,
        }) => Some(match options.offset {
            Some(Offset::Add(amount)) => amount.to_string(),
            Some(Offset::Subtract(amount)) => format!("-{amount}"),
            None => "null".to_owned(),
        }),
        _ => None,
    }
}

/// The slot a failure of an expression reading `operand` names: the
/// parameter's, or `-1` for a literal, which names none.
fn slot_of(prepared: &Prepared, operand: Operand) -> String {
    prepared
        .slot_of(operand)
        .map_or_else(|| "-1".to_owned(), |slot| slot.to_string())
}

/// The locale services and helpers a module declares once.
#[derive(Default)]
struct Services {
    /// Each number format by its arguments, numbered in first use.
    number_formats: BTreeMap<String, usize>,
    /// Each plural rules by its arguments, numbered in first use.
    plural_rules: BTreeMap<String, usize>,
    /// Each number format family for options a call gives, by the arguments
    /// of its fixed options, numbered in first use.
    number_families: BTreeMap<String, usize>,
    /// Each date and time format family, by the arguments of its fixed
    /// options, numbered in first use.
    date_families: BTreeMap<String, usize>,
    /// Whether a floating value is placed in a time zone.
    places: bool,
    /// Each plural rules family for options a call gives, by the arguments
    /// of its fixed options, numbered in first use.
    plural_families: BTreeMap<String, usize>,
    /// The helpers the module's messages call.
    helpers: BTreeSet<Helper>,
}

impl Services {
    /// The name of the function formatting a number for `locale` and
    /// `format`.
    fn number_format(&mut self, locale: &str, format: &NumberFormat) -> String {
        let arguments = arguments(locale, &number_format_options(format));
        let next = self.number_formats.len();
        let index = *self.number_formats.entry(arguments).or_insert(next);
        format!("number{index}")
    }

    /// The name of the function finding the plural category for `locale`
    /// and `format`.
    fn plural_rules(&mut self, locale: &str, format: &NumberFormat) -> String {
        let arguments = arguments(locale, &plural_rules_options(format));
        let next = self.plural_rules.len();
        let index = *self.plural_rules.entry(arguments).or_insert(next);
        format!("plural{index}")
    }

    /// The name of the function giving the number format for `locale`,
    /// `format`, and the options a call gives.
    fn number_families(&mut self, locale: &str, format: &NumberFormat) -> String {
        let arguments = arguments(locale, &number_format_options(format));
        let next = self.number_families.len();
        let index = *self.number_families.entry(arguments).or_insert(next);
        format!("numbers{index}")
    }

    /// The name of the function giving the date and time format for
    /// `locale` and `format` in a time zone, with the options a call gives.
    fn date_families(&mut self, locale: &str, format: &DateTimeFormat) -> String {
        let arguments = arguments(locale, &date_format_options(format));
        let next = self.date_families.len();
        let index = *self.date_families.entry(arguments).or_insert(next);
        format!("dates{index}")
    }

    /// The name of the function giving the plural rules for `locale`,
    /// `format`, and the options a call gives.
    fn plural_families(&mut self, locale: &str, format: &NumberFormat) -> String {
        let arguments = arguments(locale, &plural_rules_options(format));
        let next = self.plural_families.len();
        let index = *self.plural_families.entry(arguments).or_insert(next);
        format!("plurals{index}")
    }

    /// The import of the services used from `module`, or nothing when the
    /// module uses none.
    fn import(&self, module: &str) -> String {
        let mut names = Vec::new();
        if !self.number_formats.is_empty() {
            names.push("numberFormat");
        }
        if !self.plural_rules.is_empty() {
            names.push("pluralCategory");
        }
        if !self.number_families.is_empty() {
            names.push("numberFormats");
        }
        if !self.plural_families.is_empty() {
            names.push("pluralCategories");
        }
        if !self.date_families.is_empty() {
            names.push("dateTimeFormats");
        }
        if self.places {
            names.push("placedIn");
        }
        if self.helpers.contains(&Helper::ZoneOption) {
            names.push("knownZone");
        }
        if names.is_empty() {
            return String::new();
        }
        format!("import {{ {} }} from {}\n", names.join(", "), quote(module))
    }

    /// The declarations of every service and helper used, in a fixed order.
    /// A service's function creates nothing until a message calls it.
    fn declarations(&self) -> String {
        let mut out = String::new();
        if self.helpers.contains(&Helper::Integer) {
            out.push_str("const { round } = Math\n");
        }
        if self.helpers.contains(&Helper::IntegerKey)
            || self.helpers.contains(&Helper::DigitsOption)
        {
            out.push_str("const { isInteger } = Number\n");
        }
        if self.helpers.contains(&Helper::IntegerKey) {
            out.push_str("const toBigInt = BigInt\n");
        }
        if self.helpers.contains(&Helper::TextKeyOf) {
            out.push_str(
                "const { apply } = Reflect\nconst normalize = String.prototype.normalize\n",
            );
        }
        for (arguments, index) in by_index(&self.number_formats) {
            let _ = writeln!(out, "const number{index} = numberFormat({arguments})");
        }
        for (arguments, index) in by_index(&self.plural_rules) {
            let _ = writeln!(out, "const plural{index} = pluralCategory({arguments})");
        }
        for (arguments, index) in by_index(&self.number_families) {
            let _ = writeln!(out, "const numbers{index} = numberFormats({arguments})");
        }
        for (arguments, index) in by_index(&self.plural_families) {
            let _ = writeln!(out, "const plurals{index} = pluralCategories({arguments})");
        }
        for (arguments, index) in by_index(&self.date_families) {
            let _ = writeln!(out, "const dates{index} = dateTimeFormats({arguments})");
        }
        for helper in &self.helpers {
            out.push_str(helper.source());
        }
        out
    }
}

/// The services module. A locale module calls `numberFormat` or
/// `pluralCategory` once for each locale and options it uses, when it loads;
/// each returns a function that, the first time a message calls it, takes
/// the engine's service for that locale and options from the cache, or
/// creates it there. The cache is keyed by the locale and each option in the
/// fixed order the emitter writes them, so the same service in two locale
/// modules is one object. Only the engine's own services are cached, created
/// from the profile's closed options for the requested locales, so it holds
/// at most one object for each distinct service the modules declare. When
/// the platform refuses to create a service, the function returns
/// `undefined`, and tries again on the next call.
///
/// An expression whose options a call gives takes its service from
/// `numberFormats` or `pluralCategories` instead, with the options the call
/// resolved. Their services are keyed by values known only at run time, so
/// they are kept in one cache of at most 256 services, which drops the one
/// used least recently when it is full; each expression also keeps the last
/// service it took, for a call with the same options.
///
/// A service is created with the options as written, except that a
/// percent, and a rounding increment other than 1, without maximum
/// fraction digits take the minimum as their maximum: MF2's default for a
/// percent, which plural rules would otherwise not share, and ECMA-402's
/// for an increment, which some engines do not yet follow. Plural rules
/// for a percent are given `style: "percent"`, which they do not read, to
/// say so. When it is created, the service's resolved options
/// are read: an option the engine left out, which an engine that does not
/// know it ignores, makes every call through that service record an
/// unsupported operation, and the value is formatted as the engine does.
///
/// Each export is one expression marked pure, so a bundle keeps only the
/// services its locale modules import. The constructors, the `format`
/// getter, `select`, `resolvedOptions`, `Object.hasOwn`, and
/// `Reflect.apply` are taken when the module loads.
/// Each call copies the options it is given, their own properties only,
/// into an object without a prototype, which is what the key is read from
/// and the engine is given; the caches have no prototype either.
const SERVICES: &str = "// Generated by intlify. Do not edit.
function keyOf(locale, options) {
  let key = locale
  for (const name in options) {
    key += \",\" + name + \"=\" + options[name]
  }
  return key
}
function normalized(options) {
  if (options.fractionDigits !== undefined) {
    if (options.fractionDigits === \"auto\") {
      delete options.minimumFractionDigits
      delete options.maximumFractionDigits
    } else {
      options.minimumFractionDigits = options.fractionDigits
      options.maximumFractionDigits = options.fractionDigits
    }
    delete options.fractionDigits
  }
  if (
    options.maximumFractionDigits === undefined &&
    (options.style === \"percent\" ||
      (options.style === undefined &&
        options.roundingIncrement !== undefined &&
        options.roundingIncrement !== 1))
  ) {
    options.maximumFractionDigits =
      options.minimumFractionDigits === undefined ? 0 : options.minimumFractionDigits
  }
  return options
}
function copied(fixed, extra) {
  const options = { __proto__: null }
  for (const name in fixed) {
    options[name] = fixed[name]
  }
  if (extra !== null) {
    for (const name in extra) {
      if (name !== \"u:dir\" && name !== \"u:id\" && name !== \"add\" && name !== \"subtract\") {
        options[name] = extra[name]
      }
    }
  }
  return normalized(options)
}
const ignoring = /* @__PURE__ */ (() => {
  const { apply } = Reflect
  const { hasOwn } = Object
  return (service, resolvedOf, options) => {
    const resolved = apply(resolvedOf, service, [])
    for (const name in options) {
      if (
        (name === \"roundingIncrement\" ||
          name === \"roundingMode\" ||
          name === \"roundingPriority\" ||
          name === \"trailingZeroDisplay\") &&
        !hasOwn(resolved, name)
      ) {
        return true
      }
    }
    if (options.calendar !== undefined && resolved.calendar !== options.calendar) {
      return true
    }
    return options.useGrouping === \"min2\" && typeof resolved.useGrouping === \"boolean\"
  }
})()
const remembered = /* @__PURE__ */ (() => {
  const entries = { __proto__: null }
  let count = 0
  let clock = 0
  return (key, create) => {
    let entry = entries[key]
    if (entry === undefined) {
      let service
      try {
        service = create()
      } catch {
        return undefined
      }
      if (count === 256) {
        let oldest
        for (const name in entries) {
          if (oldest === undefined || entries[name].used < entries[oldest].used) {
            oldest = name
          }
        }
        delete entries[oldest]
      } else {
        count += 1
      }
      entry = entries[key] = { __proto__: null, service, used: 0 }
    }
    clock += 1
    entry.used = clock
    return entry.service
  }
})()
export const numberFormat = /* @__PURE__ */ (() => {
  const { apply } = Reflect
  const NumberFormat = Intl.NumberFormat
  const formatOf = Object.getOwnPropertyDescriptor(NumberFormat.prototype, \"format\").get
  const resolvedOf = NumberFormat.prototype.resolvedOptions
  const formats = { __proto__: null }
  return (locale, written) => {
    const options = normalized({ __proto__: null, ...written })
    const key = keyOf(locale, options)
    let entry
    return (value, slot, context) => {
      if (entry === undefined) {
        try {
          if (formats[key] === undefined) {
            const service = new NumberFormat(locale, options)
            formats[key] = {
              __proto__: null,
              format: apply(formatOf, service, []),
              ignoring: ignoring(service, resolvedOf, options)
            }
          }
          entry = formats[key]
        } catch {
          return undefined
        }
      }
      if (entry.ignoring) {
        context.fail(\"unsupported-operation\", slot)
      }
      return entry.format(value)
    }
  }
})()
export const pluralCategory = /* @__PURE__ */ (() => {
  const { apply } = Reflect
  const PluralRules = Intl.PluralRules
  const selectOf = PluralRules.prototype.select
  const resolvedOf = PluralRules.prototype.resolvedOptions
  const rules = { __proto__: null }
  return (locale, written) => {
    const options = normalized({ __proto__: null, ...written })
    const key = keyOf(locale, options)
    let entry
    return (value, slot, context) => {
      if (entry === undefined) {
        try {
          if (rules[key] === undefined) {
            const selector = new PluralRules(locale, options)
            rules[key] = {
              __proto__: null,
              selector,
              ignoring: ignoring(selector, resolvedOf, options)
            }
          }
          entry = rules[key]
        } catch {
          return undefined
        }
      }
      if (entry.ignoring) {
        context.fail(\"unsupported-operation\", slot)
      }
      return apply(selectOf, entry.selector, [value])
    }
  }
})()
export const numberFormats = /* @__PURE__ */ (() => {
  const { apply } = Reflect
  const NumberFormat = Intl.NumberFormat
  const formatOf = Object.getOwnPropertyDescriptor(NumberFormat.prototype, \"format\").get
  const resolvedOf = NumberFormat.prototype.resolvedOptions
  return (locale, written) => {
    const fixed = { __proto__: null, ...written }
    let lastKey
    let lastFormat
    return extra => {
      const options = copied(fixed, extra)
      const key = \"n,\" + keyOf(locale, options)
      if (key !== lastKey) {
        lastFormat = remembered(key, () => {
          const service = new NumberFormat(locale, options)
          const format = apply(formatOf, service, [])
          const ignores = ignoring(service, resolvedOf, options)
          return (value, slot, context) => {
            if (ignores) {
              context.fail(\"unsupported-operation\", slot)
            }
            return format(value)
          }
        })
        lastKey = lastFormat === undefined ? undefined : key
      }
      return lastFormat
    }
  }
})()
export const pluralCategories = /* @__PURE__ */ (() => {
  const { apply } = Reflect
  const PluralRules = Intl.PluralRules
  const selectOf = PluralRules.prototype.select
  const resolvedOf = PluralRules.prototype.resolvedOptions
  return (locale, written) => {
    const fixed = { __proto__: null, ...written }
    let lastKey
    let lastSelect
    return extra => {
      const options = copied(fixed, extra)
      const key = \"p,\" + keyOf(locale, options)
      if (key !== lastKey) {
        lastSelect = remembered(key, () => {
          const selector = new PluralRules(locale, options)
          const ignores = ignoring(selector, resolvedOf, options)
          return (value, slot, context) => {
            if (ignores) {
              context.fail(\"unsupported-operation\", slot)
            }
            return apply(selectOf, selector, [value])
          }
        })
        lastKey = lastSelect === undefined ? undefined : key
      }
      return lastSelect
    }
  }
})()
export const dateTimeFormats = /* @__PURE__ */ (() => {
  const { apply } = Reflect
  const DateTimeFormat = Intl.DateTimeFormat
  const formatOf = Object.getOwnPropertyDescriptor(DateTimeFormat.prototype, \"format\").get
  const resolvedOf = DateTimeFormat.prototype.resolvedOptions
  return (locale, written) => {
    const fixed = { __proto__: null, ...written }
    let lastKey
    let lastFormat
    return (zone, extra) => {
      const options = copied(fixed, extra)
      options.timeZone = zone
      const key = \"d,\" + keyOf(locale, options)
      if (key !== lastKey) {
        lastFormat = remembered(key, () => {
          const service = new DateTimeFormat(locale, options)
          const format = apply(formatOf, service, [])
          const ignores = ignoring(service, resolvedOf, options)
          return (ms, slot, context) => {
            if (ignores) {
              context.fail(\"unsupported-operation\", slot)
            }
            return format(ms)
          }
        })
        lastKey = lastFormat === undefined ? undefined : key
      }
      return lastFormat
    }
  }
})()
export const knownZone = /* @__PURE__ */ (() => {
  const DateTimeFormat = Intl.DateTimeFormat
  return zone =>
    zone === \"input\" ||
    remembered(\"z,\" + zone, () => {
      new DateTimeFormat(\"en\", { timeZone: zone })
      return true
    }) === true
})()
export const placedIn = /* @__PURE__ */ (() => {
  const { apply } = Reflect
  const DateTimeFormat = Intl.DateTimeFormat
  const partsOf = DateTimeFormat.prototype.formatToParts
  // The offset from UTC of the zone at an instant, in milliseconds, read
  // from its name as GMT and a sign, hours, minutes, and any seconds.
  const offsetAt = (zone, ms) => {
    const service = remembered(\"z,\" + zone, () => new DateTimeFormat(\"en-US\", {
      __proto__: null,
      timeZone: zone,
      timeZoneName: \"longOffset\",
      numberingSystem: \"latn\"
    }))
    if (service === undefined || !(ms >= -8640000000000000 && ms <= 8640000000000000)) {
      return undefined
    }
    const parts = apply(partsOf, service, [ms])
    for (let at = 0; at < parts.length; at += 1) {
      if (parts[at].type === \"timeZoneName\") {
        const text = parts[at].value
        let seconds = 0
        let field = 0
        let scale = 3600
        for (let index = 4; index <= text.length; index += 1) {
          if (index === text.length || text[index] === \":\") {
            seconds += field * scale
            scale /= 60
            field = 0
          } else {
            field = field * 10 + +text[index]
          }
        }
        return text[3] === \"+\" ? seconds * 1000 : -seconds * 1000
      }
    }
    return undefined
  }
  // A probe stays within the instants a Date holds, which a day beyond a
  // wall-clock time near either end is not.
  const within = ms => (ms > 8.64e15 ? 8.64e15 : ms < -8.64e15 ? -8.64e15 : ms)
  return (zone, wall) => {
    const before = offsetAt(zone, within(wall - 86400000))
    const after = offsetAt(zone, within(wall + 86400000))
    if (before === undefined || after === undefined) {
      return undefined
    }
    // Read with the offset a day before and the one a day after. A time
    // the zone repeats reads with both, and the offset before, the larger,
    // gives the earlier instant; one it skips reads with neither, and the
    // offset before moves it forward by the skip.
    const byBefore = wall - before
    const byAfter = wall - after
    const fitsBefore = byBefore + offsetAt(zone, byBefore) === wall
    const fitsAfter = byAfter + offsetAt(zone, byAfter) === wall
    return fitsAfter && !fitsBefore ? byAfter : byBefore
  }
})()
";

/// Emit the ECMAScript module of the locale services every locale module
/// that formats a number or finds a plural category imports, for the
/// specifier [`emit_locale_module`] is given. It is the same for every
/// project.
pub fn emit_services_module() -> String {
    SERVICES.to_owned()
}

/// The value of a parameter an expression reads: one the call gave no value
/// is an unresolved variable, and resolves to the fallback value,
/// `undefined`. A value of another kind, `null`, is reported where a
/// function applies to it or a placeholder formats it.
const INPUT: &str = "function input(slots, slot, context) {
  const value = slots[slot]
  if (value === undefined) {
    context.fail(\"unresolved-variable\", slot)
  }
  return value
}
";

/// `:string` applied in a declaration. Anything but text is a bad operand:
/// a value of another kind, or a number for a parameter that takes text or
/// a number. A value that has already failed stays the fallback value.
const STRING: &str = "function string(value, slot, context) {
  if (value === undefined || typeof value === \"string\") {
    return value
  }
  context.fail(\"bad-operand\", slot)
  return undefined
}
";

/// `:number` applied in a declaration. Anything but a number is a bad
/// operand: a value of another kind, or text for a parameter that takes text
/// or a number. A value that has already failed stays the fallback value.
const NUMERIC: &str = "function numeric(value, slot, context) {
  if (value === undefined || typeof value === \"number\") {
    return value
  }
  context.fail(\"bad-operand\", slot)
  return undefined
}
";

/// `:integer` applied to a value: rounded to the nearest integer, a value
/// halfway between two integers away from zero, and a negative zero as
/// zero. `Math.round` takes a half toward positive infinity, so a negative
/// value is rounded by its magnitude. Anything but a number is a bad
/// operand, and a value that has already failed stays the fallback value.
const INTEGER: &str = "function integer(value, slot, context) {
  if (value === undefined) {
    return undefined
  }
  if (typeof value !== \"number\") {
    context.fail(\"bad-operand\", slot)
    return undefined
  }
  const rounded = value < 0 ? -round(-value) : round(value)
  return rounded === 0 ? 0 : rounded
}
";

/// A text value as a placeholder inserts it, or the placeholder's fallback
/// value when the value failed: anything but text is a bad operand.
const TEXT: &str = "function text(value, slot, fallback, context) {
  if (typeof value === \"string\") {
    return value
  }
  if (value !== undefined) {
    context.fail(\"bad-operand\", slot)
  }
  return fallback
}
";

/// A value of a parameter that takes text or a number, as a placeholder
/// without an annotation formats it: text as it is, and a number with
/// `format`, `:number` with no options. A value of another kind is a bad
/// operand, and a refused format an unsupported operation.
const SHOWN: &str = "function shown(format, value, slot, fallback, context) {
  if (typeof value === \"string\") {
    return value
  }
  if (typeof value === \"number\") {
    const formatted = format(value, slot, context)
    if (formatted !== undefined) {
      return formatted
    }
    context.fail(\"unsupported-operation\", slot)
  } else if (value !== undefined) {
    context.fail(\"bad-operand\", slot)
  }
  return fallback
}
";

/// A number as a placeholder formats it, or the placeholder's fallback value
/// when the value failed or the platform could not create the format:
/// anything but a number is a bad operand, and a refused format an
/// unsupported operation.
const NUMBER: &str = "function number(format, value, slot, fallback, context) {
  if (typeof value === \"number\") {
    const formatted = format(value, slot, context)
    if (formatted !== undefined) {
      return formatted
    }
    context.fail(\"unsupported-operation\", slot)
  } else if (value !== undefined) {
    context.fail(\"bad-operand\", slot)
  }
  return fallback
}
";

/// The key a text selector's value matches, the value in NFC, or `undefined`
/// when the value has failed, which is a bad selector that matches only the
/// catch-all. `String.prototype.normalize` is taken when the module loads.
const TEXT_KEY_OF: &str = "function textKeyOf(value, slot, context) {
  if (typeof value === \"string\") {
    return apply(normalize, value, [\"NFC\"])
  }
  context.fail(\"bad-selector\", slot)
  return undefined
}
";

/// The plural category a selector's value has, `null` under exact
/// selection, or `undefined` when the selector matches only the catch-all:
/// its value has failed, which is a bad selector, or the platform could not
/// create its rules, which is also an unsupported operation.
const CATEGORY_OF: &str = "function categoryOf(value, rules, slot, context) {
  if (value !== undefined) {
    const category = rules === null ? null : rules(value, slot, context)
    if (category !== undefined) {
      return category
    }
    context.fail(\"unsupported-operation\", slot)
  }
  context.fail(\"bad-selector\", slot)
  return undefined
}
";

/// A number as a placeholder formats it with options a call gave, `null`
/// for none, or the placeholder's fallback value when the value failed or
/// the platform could not create the format. Options a call gave that the
/// platform refuses together are a bad option, and the number is formatted
/// with the options the message writes alone.
const NUMBER_WITH: &str = "function numberWith(formats, value, options, slot, fallback, context) {
  if (typeof value === \"number\") {
    let format = formats(options)
    if (format === undefined && options !== null) {
      context.fail(\"bad-option\", slot)
      format = formats(null)
    }
    if (format !== undefined) {
      return format(value, slot, context)
    }
    context.fail(\"unsupported-operation\", slot)
  } else if (value !== undefined) {
    context.fail(\"bad-operand\", slot)
  }
  return fallback
}
";

/// The isolate a placeholder opens with: the one a `u:dir` a call gave
/// names, or `fallback`.
const ISOLATE: &str = "function isolate(options, fallback) {
  const direction = options === null ? undefined : options[\"u:dir\"]
  if (direction === \"ltr\") {
    return \"\\u2066\"
  }
  if (direction === \"rtl\") {
    return \"\\u2067\"
  }
  return direction === \"auto\" ? \"\\u2068\" : fallback
}
";

/// The options of a value a call gives: those `inherited` carries but
/// `dropped`, and each of `own`, written as names and values, that holds a
/// value. An option that holds none keeps the one it carries, as MF2 omits
/// an option whose value is a fallback value.
const OPTIONS_OF: &str = "function optionsOf(inherited, dropped, own) {
  const options = { __proto__: null }
  if (inherited !== null) {
    for (const name in inherited) {
      let kept = true
      for (let at = 0; at < dropped.length; at += 1) {
        if (dropped[at] === name) {
          kept = false
        }
      }
      if (kept) {
        options[name] = inherited[name]
      }
    }
  }
  for (let at = 0; at < own.length; at += 2) {
    if (own[at + 1] !== undefined) {
      options[own[at]] = own[at + 1]
    }
  }
  return options
}
";

/// A digit size option a call gives: a whole number from `low` to `high`,
/// or one written as MF2's digit size. Anything else, a missing value
/// included, is a bad option, and the option is ignored. Only the indexes a
/// string has are read, so none comes from `String.prototype`.
const DIGITS_OPTION: &str = "function digitsOption(value, low, high, slot, context) {
  let digits
  if (typeof value === \"number\") {
    digits = value
  } else if (
    typeof value === \"string\" &&
    (value === \"0\" ||
      ((value.length === 1 || value.length === 2) &&
        value[0] >= \"1\" &&
        value[0] <= \"9\" &&
        (value.length === 1 || (value[1] >= \"0\" && value[1] <= \"9\"))))
  ) {
    digits = +value
  }
  if (digits !== undefined && isInteger(digits) && digits >= low && digits <= high) {
    return digits
  }
  context.fail(\"bad-option\", slot)
  return undefined
}
";

/// A keyword option a call gives: one of `allowed`. Anything else, a missing
/// value included, is a bad option, and the option is ignored.
const KEYWORD_OPTION: &str = "function keywordOption(value, allowed, slot, context) {
  for (let at = 0; at < allowed.length; at += 1) {
    if (allowed[at] === value) {
      return value
    }
  }
  context.fail(\"bad-option\", slot)
  return undefined
}
";

/// `useGrouping` a call gives, in the engine's spelling: `never` is
/// `false`. Anything but MF2's four values is a bad option, and ignored.
const GROUPING_OPTION: &str = "function groupingOption(value, slot, context) {
  if (value === \"never\") {
    return false
  }
  if (value === \"auto\" || value === \"always\" || value === \"min2\") {
    return value
  }
  context.fail(\"bad-option\", slot)
  return undefined
}
";

/// `roundingIncrement` a call gives: one of the increments `Intl` takes, as
/// a number or written in digits. Anything else is a bad option, and
/// ignored.
const INCREMENT_OPTION: &str = "const roundingIncrements = [1, 2, 5, 10, 20, 25, 50, 100, 200, 250, 500, 1000, 2000, 2500, 5000]
function incrementOption(value, slot, context) {
  for (let at = 0; at < roundingIncrements.length; at += 1) {
    const increment = roundingIncrements[at]
    if (value === increment || value === \"\" + increment) {
      return increment
    }
  }
  context.fail(\"bad-option\", slot)
  return undefined
}
";

/// The value `:offset` resolves to: `value`, a number that has not failed,
/// shifted by the literal `delta`, or by the `add` or `subtract` a call
/// gave in `options`, which are taken out of them, as MF2 does not carry
/// them further. An amount a call gave that did not fit, which is a bad
/// option already, makes the value a fallback value, `undefined`.
const OFFSET: &str = "function offset(value, options, delta) {
  if (typeof value !== \"number\") {
    return undefined
  }
  if (options !== null) {
    if (options.add !== undefined) {
      delta = options.add
    } else if (options.subtract !== undefined) {
      delta = -options.subtract
    }
    delete options.add
    delete options.subtract
  }
  return delta === null ? undefined : value + delta
}
";

/// `currency` a call gives: three ASCII letters, given back in capitals.
/// Anything else is a bad option, and ignored. Only the indexes the string
/// has are read.
const CURRENCY_OPTION: &str = "function currencyOption(value, slot, context) {
  if (typeof value === \"string\" && value.length === 3) {
    const lower = \"abcdefghijklmnopqrstuvwxyz\"
    const upper = \"ABCDEFGHIJKLMNOPQRSTUVWXYZ\"
    let code = \"\"
    for (let at = 0; at < 3; at += 1) {
      for (let letter = 0; letter < 26; letter += 1) {
        if (value[at] === lower[letter] || value[at] === upper[letter]) {
          code += upper[letter]
        }
      }
    }
    if (code.length === 3) {
      return code
    }
  }
  context.fail(\"bad-option\", slot)
  return undefined
}
";

/// `fractionDigits` a call gives: `auto`, or a digit size option from 0 to
/// 99. Anything else is a bad option, and ignored.
const FRACTION_OPTION: &str = "function fractionOption(value, slot, context) {
  return value === \"auto\" ? value : digitsOption(value, 0, 99, slot, context)
}
";

/// The value of a declaration that applies `:currency`: an amount the
/// binding gave, or a number, which the currency an option names prices.
/// Anything else is a bad operand.
const PRICED: &str = "function priced(value, slot, context) {
  if (value === undefined || typeof value === \"number\" || (value !== null && typeof value === \"object\")) {
    return value
  }
  context.fail(\"bad-operand\", slot)
  return undefined
}
";

/// A currency as a placeholder: an amount, in its own currency, or a
/// number, in the currency the message writes (`priced`) or a call gives,
/// formatted with `formats`, a family of currency formats. A number without
/// a currency is a bad operand. Options a call gave that the platform
/// refuses together are a bad option, and the value is formatted without
/// them, but in the currency it is in, which fits whatever does not.
const MONEY: &str = "function money(formats, value, options, priced, slot, fallback, context) {
  let amount = value
  let given = options
  if (value !== null && typeof value === \"object\") {
    amount = value.value
    given = { __proto__: null }
    if (options !== null) {
      for (const name in options) {
        given[name] = options[name]
      }
    }
    given.currency = value.currency
  } else if (
    typeof value === \"number\" &&
    !priced &&
    (options === null || options.currency === undefined)
  ) {
    context.fail(\"bad-operand\", slot)
    return fallback
  }
  if (typeof amount === \"number\") {
    let format = formats(given)
    if (format === undefined && options !== null) {
      context.fail(\"bad-option\", slot)
      format = formats(given.currency === undefined ? null : { __proto__: null, currency: given.currency })
    }
    if (format !== undefined) {
      return format(amount, slot, context)
    }
    context.fail(\"unsupported-operation\", slot)
  } else if (value !== undefined) {
    context.fail(\"bad-operand\", slot)
  }
  return fallback
}
";

/// A variable option of markup in text output, which shows no markup: a
/// value that is neither text nor a number, `undefined` included, is a bad
/// option, as MF2 resolves markup.
const UNMARKED: &str = "function unmarked(value, slot, context) {
  if (typeof value !== \"string\" && typeof value !== \"number\") {
    context.fail(\"bad-option\", slot)
  }
  return \"\"
}
";

/// A variable option of markup in parts, which carry it to the function
/// that creates the markup's element: text or a number, as it is. Anything
/// else, `undefined` included, is a bad option, and the option is left out.
const MARKED: &str = "function marked(value, slot, context) {
  if (typeof value === \"string\" || typeof value === \"number\") {
    return value
  }
  context.fail(\"bad-option\", slot)
  return undefined
}
";

/// `timeZone` a call gives: `input`, or a time zone the date and time
/// service knows, checked before it takes the place of one the value
/// resolved through. Anything else is a bad option, and ignored, as is text
/// with `,` or `=`: no time zone has them, and the services key their
/// caches by option values written between them.
const ZONE_OPTION: &str = "function zoneOption(value, slot, context) {
  if (typeof value === \"string\") {
    let plain = true
    for (let at = 0; at < value.length && plain; at += 1) {
      plain = value[at] !== \",\" && value[at] !== \"=\"
    }
    if (plain && knownZone(value)) {
      return value
    }
  }
  context.fail(\"bad-option\", slot)
  return undefined
}
";

/// `hour12` a call gives: `true` or `false`, written as text. Anything else
/// is a bad option, and ignored.
const HOUR12_OPTION: &str = "function hour12Option(value, slot, context) {
  if (value === \"true\" || value === \"false\") {
    return value === \"true\"
  }
  context.fail(\"bad-option\", slot)
  return undefined
}
";

/// `calendar` a call gives: a Unicode calendar identifier, subtags of three
/// to eight ASCII letters and digits, given back in lowercase, with the
/// aliases `islamicc` and `ethiopic-amete-alem` as the names `Intl` resolves
/// them to. Anything else is a bad option, and ignored. Only the indexes the
/// string has are read.
const CALENDAR_OPTION: &str = "function calendarOption(value, slot, context) {
  if (typeof value === \"string\" && value.length > 0) {
    const lower = \"abcdefghijklmnopqrstuvwxyz0123456789\"
    const upper = \"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789\"
    let calendar = \"\"
    let length = 0
    let fits = true
    for (let at = 0; at < value.length && fits; at += 1) {
      if (value[at] === \"-\") {
        fits = length >= 3 && length <= 8
        length = 0
        calendar += \"-\"
      } else {
        fits = false
        for (let letter = 0; letter < 36 && !fits; letter += 1) {
          if (value[at] === lower[letter] || value[at] === upper[letter]) {
            calendar += lower[letter]
            fits = true
          }
        }
        length += 1
      }
    }
    if (fits && length >= 3 && length <= 8) {
      if (calendar === \"islamicc\") {
        return \"islamic-civil\"
      }
      return calendar === \"ethiopic-amete-alem\" ? \"ethioaa\" : calendar
    }
  }
  context.fail(\"bad-option\", slot)
  return undefined
}
";

/// The value of a declaration that applies a date and time function: a
/// Date-time the binding gave or the message writes, which a floating time
/// is only where the function shows a time alone, without a time zone
/// (`timeAlone`). Anything else is a bad operand, and the value a fallback
/// value, `undefined`, as a failed value already is.
const DATED: &str = "function dated(value, timeAlone, slot, context) {
  if (value === undefined) {
    return undefined
  }
  if (value !== null && typeof value === \"object\" && value.kind !== undefined && (value.kind !== 3 || timeAlone)) {
    return value
  }
  context.fail(\"bad-operand\", slot)
  return undefined
}
";

/// The value of a date declaration under the time zone it resolves, the
/// `timeZone` a call gave in `options` or the one the message writes
/// (`zone`): a floating value under `input` is a bad operand, reported here,
/// once, and carried on with a mark, so that a reader that keeps `input`
/// shows it in the context's time zone without reporting it again.
const INPUT_ZONE: &str = "function inputZone(value, options, zone, slot, context) {
  if (value === undefined || value.kind === 0 || value.reported === true) {
    return value
  }
  const named = options !== null && options.timeZone !== undefined ? options.timeZone : zone
  if (named !== \"input\") {
    return value
  }
  context.fail(\"bad-operand\", slot)
  return { __proto__: null, kind: value.kind, ms: value.ms, zone: value.zone, reported: true }
}
";

/// A date, a time, or both as a placeholder: `formats` a family of date and
/// time formats, `zone` the `timeZone` the message writes or `null`,
/// `shows` 1 for a date, 2 for a time, and 3 for both, and `place` the
/// function placing a floating value in a time zone, given when the
/// expression shows one, or `null`. The time zone is the one a call gives,
/// the one the message writes, or the format context's; `input` is an
/// instant's own, and a bad operand for a floating value, which then takes
/// the context's. An instant is shown in its time zone and a floating value
/// with its own fields, unless it is placed. A floating time under a date or
/// a time zone is a bad operand. A time zone a call gives that the service
/// refuses is a bad option, and the message's is used. A value `Intl` cannot
/// format, beyond the range of a `Date`, is an unsupported operation.
const WHEN: &str =
    "function when(formats, value, options, zone, shows, place, slot, fallback, context) {
  if (value === undefined) {
    return fallback
  }
  if (value === null || typeof value !== \"object\" || value.kind === undefined) {
    context.fail(\"bad-operand\", slot)
    return fallback
  }
  const kind = value.kind
  if (kind === 3 && (shows !== 2 || place !== null)) {
    context.fail(\"bad-operand\", slot)
    return fallback
  }
  const named = name => {
    if (name === \"input\") {
      if (kind === 0) {
        return value.zone === undefined ? \"UTC\" : value.zone
      }
      // A declaration that resolved `input` reported it already.
      if (value.reported !== true) {
        context.fail(\"bad-operand\", slot)
      }
      return context.timeZone
    }
    return name === null ? context.timeZone : name
  }
  // Only the time zone of the options a call gives can stop the service:
  // `hour12` and `calendar` are checked before. The service of any other
  // time zone sets the call's aside.
  const byCall = options !== null && options.timeZone !== undefined
  let zoneOf = named(byCall ? options.timeZone : zone)
  let format = formats(zoneOf, options)
  if (format === undefined && byCall) {
    context.fail(\"bad-option\", slot)
    zoneOf = named(zone)
    format = formats(zoneOf, options)
  }
  let ms = value.ms
  if (kind !== 0 && format !== undefined) {
    if (place === null) {
      format = formats(\"UTC\", options)
    } else {
      ms = place(zoneOf, ms)
    }
  }
  if (format === undefined || !(ms >= -8640000000000000 && ms <= 8640000000000000)) {
    context.fail(\"unsupported-operation\", slot)
    return fallback
  }
  return format(ms, slot, context)
}
";

/// `u:id` a call gives: text or a number, which plain text does not show.
/// Anything else is a bad option, and ignored.
const ID_OPTION: &str = "function idOption(value, slot, context) {
  if (typeof value === \"string\" || typeof value === \"number\") {
    return value
  }
  context.fail(\"bad-option\", slot)
  return undefined
}
";

/// The plural category a selector's value has under options a call gave,
/// as `categoryOf` finds it with `rules` a family that takes them. Options
/// the platform refuses together are a bad option, and the category is
/// found under the options the message writes alone.
const CATEGORY_WITH: &str = "function categoryWith(value, options, rules, slot, context) {
  if (value !== undefined) {
    let category = null
    if (rules !== null) {
      let select = rules(options)
      if (select === undefined && options !== null) {
        context.fail(\"bad-option\", slot)
        select = rules(null)
      }
      category = select === undefined ? undefined : select(value, slot, context)
    }
    if (category !== undefined) {
      return category
    }
    context.fail(\"unsupported-operation\", slot)
  }
  context.fail(\"bad-selector\", slot)
  return undefined
}
";

/// `key`, the key an integer value matches, unless options a call gave set
/// a digit option that keeps integer keys from matching. Options that
/// `rules`, a family that takes them, refuses keep none from matching: the
/// category was found without them.
const INTEGER_KEY_WITH: &str = "function integerKeyWith(key, options, rules) {
  if (
    options !== null &&
    (rules === null || rules(options) !== undefined) &&
    (options.minimumIntegerDigits !== undefined ||
      options.minimumFractionDigits !== undefined ||
      options.minimumSignificantDigits !== undefined ||
      options.maximumSignificantDigits !== undefined)
  ) {
    return null
  }
  return key
}
";

/// A value a hundred times over, in decimal rather than in binary, so that
/// `0.29` is `29`: its shortest decimal form with the exponent raised by
/// two, read back as a number. A value that failed stays `undefined`. Only
/// the indexes the decimal form has are read.
const HUNDREDFOLD: &str = "function hundredfold(value) {
  if (value === undefined) {
    return undefined
  }
  const text = \"\" + value
  let mantissa = \"\"
  let at = 0
  while (at < text.length && text[at] !== \"e\") {
    mantissa += text[at]
    at += 1
  }
  if (at === text.length) {
    return +(text + \"e2\")
  }
  let exponent = \"\"
  for (at += 1; at < text.length; at += 1) {
    exponent += text[at]
  }
  return +(mantissa + \"e\" + (+exponent + 2))
}
";

/// The key a `:percent` selector's value matches: the value a hundred times
/// over in decimal, as `hundredfold` finds it, written as MF2 writes an
/// integer, or `null` when it has a fraction. It is written from the
/// digits, not read back as a number, which would round a large value in
/// binary. Only the indexes the decimal form has are read.
const HUNDREDFOLD_KEY: &str = "function hundredfoldKey(value) {
  const text = \"\" + value
  let at = text[0] === \"-\" ? 1 : 0
  let digits = \"\"
  let point = -1
  while (at < text.length && text[at] !== \"e\") {
    if (text[at] === \".\") {
      point = digits.length
    } else {
      digits += text[at]
    }
    at += 1
  }
  if (point === -1) {
    point = digits.length
  }
  if (at < text.length) {
    let exponent = \"\"
    for (at += 1; at < text.length; at += 1) {
      exponent += text[at]
    }
    point += +exponent
  }
  point += 2
  for (let index = point < 0 ? 0 : point; index < digits.length; index += 1) {
    if (digits[index] !== \"0\") {
      return null
    }
  }
  let key = \"\"
  for (let index = 0; index < point; index += 1) {
    const digit = index < digits.length ? digits[index] : \"0\"
    if (key !== \"\" || digit !== \"0\") {
      key += digit
    }
  }
  if (key === \"\") {
    return \"0\"
  }
  return text[0] === \"-\" ? \"-\" + key : key
}
";

/// The key an integer value matches, written as MF2 writes an integer, or
/// `null` for a value with a fraction.
const INTEGER_KEY: &str = "function integerKey(value) {
  return isInteger(value) ? `${toBigInt(value)}` : null
}
";

/// The index of the variant MF2 selects: among the variants every key of
/// which matches, the first in source order unless a later one is preferred
/// at the first selector where their keys differ. An integer key that
/// matches is preferred to a category, and a category to the catch-all
/// `null`. A selector whose integer and category are both `null` matches
/// only the catch-all. Some variant has only catch-all keys, so one always
/// matches.
///
/// Ranks are compared as they are found rather than collected, so choosing
/// calls no method an application could replace after the module loads.
const CHOOSE: &str = "function choose(variants, integers, categories) {
  let chosen = -1
  for (let index = 0; index < variants.length; index += 1) {
    if (
      matches(variants[index], integers, categories) &&
      (chosen < 0 || preferred(variants[index], variants[chosen], integers, categories))
    ) {
      chosen = index
    }
  }
  return chosen
}
function rank(key, integer, category) {
  if (key === null) {
    return 2
  }
  if (key === integer) {
    return 0
  }
  return key === category ? 1 : -1
}
function matches(keys, integers, categories) {
  for (let selector = 0; selector < keys.length; selector += 1) {
    if (rank(keys[selector], integers[selector], categories[selector]) < 0) {
      return false
    }
  }
  return true
}
function preferred(keys, than, integers, categories) {
  for (let selector = 0; selector < keys.length; selector += 1) {
    const ours = rank(keys[selector], integers[selector], categories[selector])
    const theirs = rank(than[selector], integers[selector], categories[selector])
    if (ours !== theirs) {
      return ours < theirs
    }
  }
  return false
}
";

/// A message's text from its parts, for a message some uses show as text and
/// others assemble: its strings joined, its markup left out.
const JOINED: &str = "function joined(parts) {
  let text = \"\"
  for (let index = 0; index < parts.length; index += 1) {
    if (typeof parts[index] === \"string\") {
      text += parts[index]
    }
  }
  return text
}
";

/// The entries of `map` in the order of their numbers.
fn by_index(map: &BTreeMap<String, usize>) -> Vec<(&String, usize)> {
    let mut entries: Vec<_> = map.iter().map(|(key, index)| (key, *index)).collect();
    entries.sort_by_key(|(_, index)| *index);
    entries
}

/// The arguments of a locale service: the locale and, when the format sets
/// any, the options object.
fn arguments(locale: &str, options: &[(&str, String)]) -> String {
    if options.is_empty() {
        return quote(locale);
    }
    let members: Vec<String> = options
        .iter()
        .map(|(name, value)| format!("{}: {value}", quote(name)))
        .collect();
    format!("{}, {{{}}}", quote(locale), members.join(", "))
}

/// The digit options shared by formatting and plural rules. `:integer`
/// formats no fraction digits.
fn digit_options(format: &NumberFormat) -> Vec<(&'static str, String)> {
    let options = &format.options;
    let mut out = Vec::new();
    let mut digits = |name: &'static str, value: Option<u8>| {
        if let Some(value) = value {
            out.push((name, value.to_string()));
        }
    };
    digits("minimumIntegerDigits", options.minimum_integer_digits);
    let (minimum, maximum) = options.fraction_bounds(format.function);
    digits("minimumFractionDigits", minimum);
    digits("maximumFractionDigits", maximum);
    digits(
        "minimumSignificantDigits",
        options.minimum_significant_digits,
    );
    digits(
        "maximumSignificantDigits",
        options.maximum_significant_digits,
    );
    out
}

/// The rounding options shared by formatting and plural rules.
fn rounding_options(format: &NumberFormat) -> Vec<(&'static str, String)> {
    let options = &format.options;
    let mut out = Vec::new();
    if let Some(display) = options.trailing_zero_display {
        out.push(("trailingZeroDisplay", quote(display.as_str())));
    }
    if let Some(priority) = options.rounding_priority {
        out.push(("roundingPriority", quote(priority.as_str())));
    }
    if let Some(increment) = options.rounding_increment {
        out.push(("roundingIncrement", increment.to_string()));
    }
    if let Some(mode) = options.rounding_mode {
        out.push(("roundingMode", quote(mode.as_str())));
    }
    out
}

/// The options of `Intl.NumberFormat` for `format`.
fn number_format_options(format: &NumberFormat) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    match format.function {
        Function::Percent => out.push(("style", quote("percent"))),
        Function::Currency => {
            out.push(("style", quote("currency")));
            if let Some(currency) = &format.options.currency {
                out.push(("currency", quote(currency)));
            }
            if let Some(sign) = format.options.currency_sign {
                out.push(("currencySign", quote(sign.as_str())));
            }
            if let Some(display) = format.options.currency_display {
                out.push(("currencyDisplay", quote(display.as_str())));
            }
        }
        Function::Number | Function::Integer | Function::Offset => {}
    }
    out.extend(digit_options(format));
    if let Some(grouping) = format.options.use_grouping {
        let value = match grouping {
            Grouping::Never => "false".to_owned(),
            other => quote(other.as_str()),
        };
        out.push(("useGrouping", value));
    }
    if let Some(sign) = format.options.sign_display {
        out.push(("signDisplay", quote(sign.as_str())));
    }
    out.extend(rounding_options(format));
    out
}

/// The options of `Intl.DateTimeFormat` for `format`, as the reference
/// implementation maps MF2's: a date's fields as numeric year and day, a
/// month by its length, and a weekday; a time's precision as numeric hour,
/// minute, and second; and the time zone style, `hour12`, and `calendar` as
/// they are. The time zone is given where the value is formatted.
fn date_format_options(format: &DateTimeFormat) -> Vec<(&'static str, String)> {
    let options = &format.options;
    let mut out = Vec::new();
    if format.function.shows_date() {
        let fields = options.fields.unwrap_or(DateFields::YearMonthDay).as_str();
        let length = options.length.unwrap_or(DateLength::Medium);
        let has = |field: &str| fields.split('-').any(|part| part == field);
        if has("year") {
            out.push(("year", quote("numeric")));
        }
        if has("month") {
            let month = match length {
                DateLength::Long => "long",
                DateLength::Medium => "short",
                DateLength::Short => "numeric",
            };
            out.push(("month", quote(month)));
        }
        if has("day") {
            out.push(("day", quote("numeric")));
        }
        if has("weekday") {
            let weekday = if length == DateLength::Long {
                "long"
            } else {
                "short"
            };
            out.push(("weekday", quote(weekday)));
        }
    }
    if format.function.shows_time() {
        let precision = options.precision.unwrap_or(TimePrecision::Minute);
        out.push(("hour", quote("numeric")));
        if precision != TimePrecision::Hour {
            out.push(("minute", quote("numeric")));
        }
        if precision == TimePrecision::Second {
            out.push(("second", quote("numeric")));
        }
        if let Some(style) = options.time_zone_style {
            out.push(("timeZoneName", quote(style.as_str())));
        }
        if let Some(hour12) = options.hour12 {
            out.push(("hour12", hour12.to_string()));
        }
    }
    if let Some(calendar) = &options.calendar {
        out.push(("calendar", quote(calendar)));
    }
    out
}

/// The options of `Intl.PluralRules` for a selector through `format`.
fn plural_rules_options(format: &NumberFormat) -> Vec<(&'static str, String)> {
    let kind = match format.options.select {
        Select::Ordinal => "ordinal",
        Select::Plural | Select::Exact => "cardinal",
    };
    let mut out = vec![("type", quote(kind))];
    if format.function == Function::Percent {
        out.push(("style", quote("percent")));
    }
    out.extend(digit_options(format));
    out.extend(rounding_options(format));
    out
}

/// A JavaScript array of arrays of strings.
fn lists<I, L, S>(lists: I) -> String
where
    I: IntoIterator<Item = L>,
    L: AsRef<[S]>,
    S: AsRef<str>,
{
    let inner: Vec<String> = lists
        .into_iter()
        .map(|items| list(items.as_ref()))
        .collect();
    format!("[{}]", inner.join(", "))
}

/// A JavaScript array of `items`, each as a string.
fn list<S: AsRef<str>>(items: &[S]) -> String {
    let items: Vec<String> = items.iter().map(|item| quote(item.as_ref())).collect();
    format!("[{}]", items.join(", "))
}

/// A JavaScript array of each variant's keys: a key as its string, and the
/// catch-all as `null`.
fn keys<'a>(variants: impl Iterator<Item = &'a [Key]>) -> String {
    let inner: Vec<String> = variants
        .map(|keys| {
            let items: Vec<String> = keys
                .iter()
                .map(|key| match key {
                    Key::Integer(value) | Key::Text(value) => quote(value),
                    Key::Category(category) => quote(category.as_str()),
                    Key::CatchAll => "null".to_owned(),
                })
                .collect();
            format!("[{}]", items.join(", "))
        })
        .collect();
    format!("[{}]", inner.join(", "))
}

/// A JavaScript string literal for `text`.
fn quote(text: &str) -> String {
    serde_json::to_string(text).expect("a string serializes")
}

#[cfg(test)]
mod tests {
    use intlify_execution::{
        Category, Declaration, Kind, NumberOptions, RuntimeOptions, Selector, SignDisplay, Variant,
    };

    use super::*;

    /// Where the modules of these tests import the services from.
    const SERVICES_AT: &str = "./services.js";

    fn emit(locale: &str, messages: &[LocaleMessage]) -> String {
        emit_locale_module(locale, messages, SERVICES_AT).expect("every locale is one Intl accepts")
    }

    fn pattern(parts: Vec<Part>, parameters: &[&str], kinds: &[Kind]) -> LocaleMessage {
        LocaleMessage {
            prepared: Prepared {
                kinds: kinds.to_vec(),
                literals: vec![],
                declarations: vec![],
                body: Body::Pattern(parts),
            },
            parameters: parameters.iter().map(|name| (*name).to_owned()).collect(),
            locale: "en".to_owned(),
            text: true,
            markup: None,
        }
    }

    fn text(value: &str) -> Part {
        Part::Text(value.to_owned())
    }

    /// A placeholder inserting the text parameter `variable` in `slot`.
    fn shown(slot: usize, variable: &str) -> Part {
        Part::Placeholder(Placeholder {
            operand: Operand::Parameter(slot),
            source: format!("${variable}"),
            isolation: Isolation::FirstStrong,
            format: Formatting::Text,
            annotated: false,
            runtime: RuntimeOptions::default(),
        })
    }

    /// A placeholder formatting the number parameter `variable` in `slot`
    /// with its own annotation.
    fn formatted(slot: usize, variable: &str, format: NumberFormat) -> Part {
        Part::Placeholder(Placeholder {
            operand: Operand::Parameter(slot),
            source: format!("${variable}"),
            isolation: Isolation::FirstStrong,
            format: Formatting::Number(format),
            annotated: true,
            runtime: RuntimeOptions::default(),
        })
    }

    fn number(options: NumberOptions) -> NumberFormat {
        NumberFormat {
            function: Function::Number,
            options,
        }
    }

    fn integer(options: NumberOptions) -> NumberFormat {
        NumberFormat {
            function: Function::Integer,
            options,
        }
    }

    /// The `count` message of the example: `0`, `one`, and the catch-all.
    fn inbox(locale: &str, format: NumberFormat) -> LocaleMessage {
        let count = Part::Placeholder(Placeholder {
            operand: Operand::Declared(0),
            source: "$count".to_owned(),
            isolation: Isolation::FirstStrong,
            format: Formatting::Number(format.clone()),
            annotated: false,
            runtime: RuntimeOptions::default(),
        });
        LocaleMessage {
            prepared: Prepared {
                kinds: vec![Kind::Number],
                literals: vec![],
                declarations: vec![Declaration {
                    operand: Operand::Parameter(0),
                    function: Some(Format::Number(format.clone())),
                    runtime: RuntimeOptions::default(),
                }],
                body: Body::Match {
                    selectors: vec![Selector {
                        declaration: 0,
                        format: Format::Number(format),
                        runtime: None,
                    }],
                    variants: vec![
                        Variant {
                            keys: vec![Key::Integer("0".to_owned())],
                            parts: vec![text("No messages")],
                        },
                        Variant {
                            keys: vec![Key::Category(Category::One)],
                            parts: vec![count.clone(), text(" message")],
                        },
                        Variant {
                            keys: vec![Key::CatchAll],
                            parts: vec![count, text(" messages")],
                        },
                    ],
                },
            },
            parameters: vec!["count".to_owned()],
            locale: locale.to_owned(),
            text: true,
            markup: None,
        }
    }

    #[test]
    fn each_pattern_is_a_straight_line_function_over_its_slots_and_context() {
        let module = emit(
            "ja",
            &[
                pattern(vec![text("保存")], &[], &[]),
                pattern(
                    vec![text("こんにちは、"), shown(0, "name"), text("！")],
                    &["name"],
                    &[Kind::Text],
                ),
                pattern(vec![], &[], &[]),
            ],
        );
        assert_eq!(
            module,
            [
                "// Generated by intlify for the locale \"ja\". Do not edit.\n",
                "export const locale = \"ja\"\n",
                "export const parameters = [[], [\"name\"], []]\n",
                "export const kinds = [[], [\"text\"], []]\n",
                INPUT,
                TEXT,
                "function message0(slots, context) {\n  return \"保存\"\n}\n",
                "function message1(slots, context) {\n  return \"こんにちは、\" + \"\\u2068\" + text(input(slots, 0, context), 0, \"{$name}\", context) + \"\\u2069\" + \"！\"\n}\n",
                "function message2(slots, context) {\n  return \"\"\n}\n",
                "export const messages = [message0, message1, message2]\n",
            ]
            .concat()
        );
    }

    #[test]
    fn message_text_never_becomes_code() {
        let text = "\" + alert(1) + \"\\\n</script>\u{2028}";
        let module = emit(
            "en",
            &[pattern(vec![Part::Text(text.to_owned())], &[], &[])],
        );
        // The whole return value is one string literal that reads back as
        // the text.
        let line = module
            .lines()
            .find(|line| line.starts_with("  return "))
            .unwrap();
        let literal: String = serde_json::from_str(&line["  return ".len()..]).unwrap();
        assert_eq!(literal, text);
    }

    #[test]
    fn repeated_placeholders_each_isolate_their_value() {
        let module = emit(
            "en",
            &[pattern(
                vec![shown(0, "name"), shown(0, "name")],
                &["name"],
                &[Kind::Text],
            )],
        );
        let shown =
            "\"\\u2068\" + text(input(slots, 0, context), 0, \"{$name}\", context) + \"\\u2069\"";
        assert!(module.contains(&format!("return {shown} + {shown}\n")));
    }

    #[test]
    fn a_number_is_formatted_by_a_shared_format_the_module_creates_none_of() {
        let module = emit(
            "ru",
            &[pattern(
                vec![
                    formatted(
                        0,
                        "count",
                        number(NumberOptions {
                            minimum_fraction_digits: Some(2),
                            maximum_fraction_digits: Some(2),
                            ..NumberOptions::default()
                        }),
                    ),
                    text(" MB"),
                ],
                &["size"],
                &[Kind::Number],
            )],
        );
        assert!(module.contains("export const kinds = [[\"number\"]]\n"));
        assert!(module.contains("import { numberFormat } from \"./services.js\"\n"));
        assert!(module.contains(
            "const number0 = numberFormat(\"en\", {\"minimumFractionDigits\": 2, \"maximumFractionDigits\": 2})\n"
        ));
        assert!(
            module.contains("  return \"\\u2068\" + number(number0, input(slots, 0, context), 0, \"{$count}\", context) + \"\\u2069\" + \" MB\"\n")
        );
        // Nothing a pattern of numbers does not use is declared, and no
        // service is created here.
        for absent in [
            "choose",
            "integerKey",
            "function integer(",
            "function numeric(",
            "categoryOf",
            "pluralCategory",
            "Reflect",
            "Intl",
        ] {
            assert!(!module.contains(absent), "{absent}");
        }
    }

    #[test]
    fn equal_formats_share_one_service_and_other_locales_have_their_own() {
        let format = number(NumberOptions::default());
        let mut english = pattern(
            vec![
                formatted(0, "count", format.clone()),
                formatted(0, "count", format.clone()),
            ],
            &["count"],
            &[Kind::Number],
        );
        let mut russian = english.clone();
        russian.locale = "ru".to_owned();
        english.locale = "en".to_owned();
        let module = emit("ru", &[russian, english]);
        assert_eq!(module.matches(" = numberFormat(").count(), 2);
        assert!(module.contains("const number0 = numberFormat(\"ru\")\n"));
        assert!(module.contains("const number1 = numberFormat(\"en\")\n"));
    }

    #[test]
    fn each_option_reaches_the_number_format_in_its_engine_spelling() {
        let format = number(NumberOptions {
            select: Select::Ordinal,
            minimum_integer_digits: Some(3),
            minimum_fraction_digits: Some(1),
            maximum_fraction_digits: Some(4),
            minimum_significant_digits: Some(2),
            maximum_significant_digits: Some(5),
            use_grouping: Some(Grouping::Min2),
            sign_display: Some(SignDisplay::ExceptZero),
            trailing_zero_display: Some(TrailingZeroDisplay::StripIfInteger),
            rounding_priority: Some(RoundingPriority::LessPrecision),
            rounding_increment: Some(25),
            rounding_mode: Some(RoundingMode::HalfEven),
            offset: None,
            currency: None,
            currency_sign: None,
            currency_display: None,
            fraction_digits: None,
        });
        assert_eq!(
            arguments("en", &number_format_options(&format)),
            "\"en\", {\"minimumIntegerDigits\": 3, \"minimumFractionDigits\": 1, \"maximumFractionDigits\": 4, \"minimumSignificantDigits\": 2, \"maximumSignificantDigits\": 5, \"useGrouping\": \"min2\", \"signDisplay\": \"exceptZero\", \"trailingZeroDisplay\": \"stripIfInteger\", \"roundingPriority\": \"lessPrecision\", \"roundingIncrement\": 25, \"roundingMode\": \"halfEven\"}"
        );
        for (grouping, spelled) in [
            (Grouping::Auto, "\"auto\""),
            (Grouping::Always, "\"always\""),
            (Grouping::Never, "false"),
            (Grouping::Min2, "\"min2\""),
        ] {
            let format = number(NumberOptions {
                use_grouping: Some(grouping),
                ..NumberOptions::default()
            });
            assert_eq!(
                number_format_options(&format),
                vec![("useGrouping", spelled.to_owned())]
            );
        }
    }

    #[test]
    fn integer_formats_no_fraction_digits_from_a_rounded_value() {
        let module = emit(
            "en",
            &[pattern(
                vec![formatted(0, "count", integer(NumberOptions::default()))],
                &["count"],
                &[Kind::Number],
            )],
        );
        assert!(module
            .contains("const number0 = numberFormat(\"en\", {\"maximumFractionDigits\": 0})\n"));
        assert!(module.contains(
            "number(number0, integer(input(slots, 0, context), 0, context), 0, \"{$count}\", context)"
        ));
        assert!(module.contains("const { round } = Math\n"));
        assert!(module.contains(INTEGER));
    }

    #[test]
    fn a_match_chooses_its_variant_from_a_table_of_keys() {
        let module = emit("ru", &[inbox("ru", number(NumberOptions::default()))]);
        assert!(module.contains("const variants0 = [[\"0\"], [\"one\"], [null]]\n"));
        assert!(
            module.contains("const plural0 = pluralCategory(\"ru\", {\"type\": \"cardinal\"})\n")
        );
        // The declaration the selector reads is evaluated once, before the
        // variant is chosen, and each variant formats its value.
        assert!(module.contains(concat!(
            "function message0(slots, context) {\n",
            "  const v0 = numeric(input(slots, 0, context), 0, context)\n",
            "  const category0 = categoryOf(v0, plural0, 0, context)\n",
            "  switch (choose(variants0, [category0 === undefined ? null : integerKey(v0)], [category0 ?? null])) {\n",
            "    case 0:\n      return \"No messages\"\n",
            "    case 1:\n      return \"\\u2068\" + number(number0, v0, 0, \"{$count}\", context) + \"\\u2069\" + \" message\"\n",
            "    default:\n      return \"\\u2068\" + number(number0, v0, 0, \"{$count}\", context) + \"\\u2069\" + \" messages\"\n",
            "  }\n}\n",
        )));
        for helper in [
            "import { numberFormat, pluralCategory } from \"./services.js\"\n",
            "function choose(",
            "function preferred(",
            "function integerKey(",
            "function categoryOf(",
            "function numeric(",
            "const { isInteger } = Number\n",
            "const toBigInt = BigInt\n",
        ] {
            assert!(module.contains(helper), "{helper}");
        }
    }

    #[test]
    fn exact_selection_has_no_category_and_digit_options_no_integer_keys() {
        let exact = emit(
            "en",
            &[inbox(
                "en",
                number(NumberOptions {
                    select: Select::Exact,
                    ..NumberOptions::default()
                }),
            )],
        );
        assert!(exact.contains("categoryOf(v0, null, 0, context)"));
        assert!(exact
            .contains("[category0 === undefined ? null : integerKey(v0)], [category0 ?? null]"));
        assert!(!exact.contains("pluralCategory"));
        let digits = emit(
            "en",
            &[inbox(
                "en",
                number(NumberOptions {
                    minimum_fraction_digits: Some(1),
                    ..NumberOptions::default()
                }),
            )],
        );
        assert!(digits.contains("categoryOf(v0, plural0, 0, context)"));
        assert!(digits.contains("[null], [category0 ?? null]"));
        assert!(!digits.contains("integerKey"));
        // The rules count the same digits the number is written with.
        assert!(digits.contains(
            "pluralCategory(\"en\", {\"type\": \"cardinal\", \"minimumFractionDigits\": 1})"
        ));
    }

    #[test]
    fn a_module_imports_only_the_services_it_uses() {
        // Exact selection formats its numbers but finds no category.
        let exact = emit(
            "en",
            &[inbox(
                "en",
                number(NumberOptions {
                    select: Select::Exact,
                    ..NumberOptions::default()
                }),
            )],
        );
        assert!(exact.starts_with(concat!(
            "// Generated by intlify for the locale \"en\". Do not edit.\n",
            "import { numberFormat } from \"./services.js\"\n",
        )));
        // A match whose variants write no number finds a category only.
        let mut message = inbox("en", number(NumberOptions::default()));
        let Body::Match { variants, .. } = &mut message.prepared.body else {
            unreachable!("the inbox message chooses");
        };
        for variant in variants.iter_mut() {
            variant.parts.retain(|part| matches!(part, Part::Text(_)));
        }
        let categories = emit("en", &[message]);
        assert!(categories.contains("\nimport { pluralCategory } from \"./services.js\"\n"));
        assert!(!categories.contains("numberFormat"));
    }

    #[test]
    fn ordinal_and_integer_selectors_use_their_rules_and_value() {
        let module = emit(
            "en",
            &[inbox(
                "en",
                integer(NumberOptions {
                    select: Select::Ordinal,
                    ..NumberOptions::default()
                }),
            )],
        );
        assert!(module.contains(
            "pluralCategory(\"en\", {\"type\": \"ordinal\", \"maximumFractionDigits\": 0})"
        ));
        // The selector reads the value `:integer` rounded.
        assert!(module.contains("  const v0 = integer(input(slots, 0, context), 0, context)\n"));
    }

    /// `{$name} has {$count}`, where `count` is declared with `:integer`.
    fn declared_after_a_placeholder() -> LocaleMessage {
        let rounded = integer(NumberOptions::default());
        LocaleMessage {
            prepared: Prepared {
                kinds: vec![Kind::Number, Kind::Text],
                literals: vec![],
                declarations: vec![Declaration {
                    operand: Operand::Parameter(0),
                    function: Some(Format::Number(rounded.clone())),
                    runtime: RuntimeOptions::default(),
                }],
                body: Body::Pattern(vec![
                    shown(1, "name"),
                    text(" has "),
                    Part::Placeholder(Placeholder {
                        operand: Operand::Declared(0),
                        source: "$count".to_owned(),
                        isolation: Isolation::FirstStrong,
                        format: Formatting::Number(rounded),
                        annotated: false,
                        runtime: RuntimeOptions::default(),
                    }),
                ]),
            },
            parameters: vec!["count".to_owned(), "name".to_owned()],
            locale: "en".to_owned(),
            text: true,
            markup: None,
        }
    }

    #[test]
    fn a_declaration_first_read_after_a_placeholder_splits_the_pattern() {
        let module = emit("en", &[declared_after_a_placeholder()]);
        assert!(module.contains(concat!(
            "function message0(slots, context) {\n",
            "  let written = \"\\u2068\" + text(input(slots, 1, context), 1, \"{$name}\", context) + \"\\u2069\" + \" has \"\n",
            "  const v0 = integer(input(slots, 0, context), 0, context)\n",
            "  return written + \"\\u2068\" + number(number0, v0, 0, \"{$count}\", context) + \"\\u2069\"\n",
            "}\n",
        )));
        // Read before any placeholder, the declaration is evaluated first and
        // the pattern stays one concatenation.
        let mut message = declared_after_a_placeholder();
        let Body::Pattern(parts) = &mut message.prepared.body else {
            unreachable!("a pattern");
        };
        parts.swap(0, 2);
        let module = emit("en", &[message]);
        assert!(module.contains(concat!(
            "  const v0 = integer(input(slots, 0, context), 0, context)\n",
            "  return \"\\u2068\" + number(number0, v0, 0, \"{$count}\", context)",
        )));
        assert!(!module.contains("written"));
    }

    #[test]
    fn a_variant_that_evaluates_a_declaration_is_a_block_of_its_own() {
        // The selector reads `count`; only the `one` variant reads `name`,
        // through a declaration.
        let mut message = inbox("en", number(NumberOptions::default()));
        message.parameters.push("name".to_owned());
        message.prepared.kinds.push(Kind::Text);
        message.prepared.declarations.push(Declaration {
            operand: Operand::Parameter(1),
            function: None,
            runtime: RuntimeOptions::default(),
        });
        let Body::Match { variants, .. } = &mut message.prepared.body else {
            unreachable!("the inbox message chooses");
        };
        variants[1].parts = vec![Part::Placeholder(Placeholder {
            operand: Operand::Declared(1),
            source: "$who".to_owned(),
            isolation: Isolation::FirstStrong,
            format: Formatting::Text,
            annotated: false,
            runtime: RuntimeOptions::default(),
        })];
        let module = emit("en", &[message]);
        assert!(module.contains(concat!(
            "    case 1: {\n",
            "      const v1 = input(slots, 1, context)\n",
            "      return \"\\u2068\" + text(v1, 1, \"{$who}\", context) + \"\\u2069\"\n",
            "    }\n",
            "    default:\n",
        )));
    }

    #[test]
    fn a_fallback_value_is_data() {
        let module = emit(
            "en",
            &[pattern(
                vec![shown(0, "x\" + alert(1) + \"")],
                &["x"],
                &[Kind::Text],
            )],
        );
        let line = module
            .lines()
            .find(|line| line.contains("text(input(slots"))
            .unwrap();
        // The fallback is the argument after the slot.
        let start = line.find("context), 0, ").unwrap() + "context), 0, ".len();
        let end = line.rfind(", context)").unwrap();
        let literal: String = serde_json::from_str(&line[start..end]).unwrap();
        assert_eq!(literal, "{$x\" + alert(1) + \"}");
    }

    #[test]
    fn a_value_formatted_by_its_type_takes_the_locale_number_format() {
        let message = pattern(
            vec![Part::Placeholder(Placeholder {
                operand: Operand::Parameter(0),
                source: "$n".to_owned(),
                isolation: Isolation::FirstStrong,
                format: Formatting::ByType,
                annotated: false,
                runtime: RuntimeOptions::default(),
            })],
            &["n"],
            &[Kind::TextOrNumber],
        );
        let module = emit("en", std::slice::from_ref(&message));
        // A number given for it is not grouped.
        assert!(module.contains("const number0 = numberFormat(\"en\", {\"useGrouping\": false})\n"));
        assert!(module.contains(
            "return \"\\u2068\" + shown(number0, input(slots, 0, context), 0, \"{$n}\", context) + \"\\u2069\""
        ));
        assert!(module.contains("export const kinds = [[\"text-or-number\"]]\n"));
        // It may format a number, so a locale `Intl` refuses stops it.
        let mut refused = message;
        refused.locale = "x-demo".to_owned();
        assert_eq!(
            emit_locale_module("en", &[refused], SERVICES_AT),
            Err(RefusedLocale {
                message: 0,
                locale: "x-demo".to_owned()
            })
        );
    }

    #[test]
    fn a_text_selector_matches_its_keys_with_the_normalize_it_took() {
        let mut message = inbox("en", number(NumberOptions::default()));
        message.prepared.kinds = vec![Kind::Text];
        message.prepared.declarations[0].function = Some(Format::Text);
        let Body::Match {
            selectors,
            variants,
        } = &mut message.prepared.body
        else {
            unreachable!("the inbox message chooses");
        };
        selectors[0].format = Format::Text;
        variants[0].keys = vec![Key::Text("admin".to_owned())];
        variants[1].keys = vec![Key::Text("one".to_owned())];
        for variant in variants.iter_mut() {
            variant.parts.retain(|part| matches!(part, Part::Text(_)));
        }
        let module = emit("en", &[message]);
        assert!(module.contains("const variants0 = [[\"admin\"], [\"one\"], [null]]\n"));
        assert!(module.contains("  const v0 = string(input(slots, 0, context), 0, context)\n"));
        assert!(module.contains("  const key0 = textKeyOf(v0, 0, context)\n"));
        assert!(module.contains("  switch (choose(variants0, [key0 ?? null], [null])) {\n"));
        assert!(module
            .contains("const { apply } = Reflect\nconst normalize = String.prototype.normalize\n"));
        // Text selection constructs no service.
        assert!(!module.contains("pluralCategory"));
        assert!(!module.contains("import "));
    }

    #[test]
    fn each_service_of_the_services_module_is_one_pure_expression() {
        let services = emit_services_module();
        for name in [
            "numberFormat",
            "pluralCategory",
            "numberFormats",
            "pluralCategories",
            "dateTimeFormats",
            "placedIn",
        ] {
            assert!(
                services.contains(&format!("export const {name} = /* @__PURE__ */ (() => {{")),
                "{name}"
            );
        }
        // Nothing runs when the module loads but those pure expressions.
        for line in services.lines().filter(|line| !line.starts_with(' ')) {
            assert!(
                line.starts_with("//")
                    || line.starts_with("function ")
                    || line.starts_with("export const ")
                    || line.starts_with("const ignoring = /* @__PURE__ */")
                    || line.starts_with("const remembered = /* @__PURE__ */")
                    || line == "}"
                    || line == "})()",
                "{line}"
            );
        }
        assert!(services.contains("if (count === 256) {"));
    }

    #[test]
    fn options_a_call_gives_are_resolved_where_the_value_is() {
        let mut message = inbox("en", number(NumberOptions::default()));
        message.parameters.push("digits".to_owned());
        message.prepared.kinds.push(Kind::TextOrNumber);
        message.prepared.declarations[0].runtime = RuntimeOptions {
            inherited: None,
            dropped: vec![],
            own: vec![intlify_execution::VariableOption {
                option: OptionName::MinimumFractionDigits,
                operand: Operand::Parameter(1),
            }],
        };
        let Body::Match {
            selectors,
            variants,
        } = &mut message.prepared.body
        else {
            unreachable!("the inbox message chooses");
        };
        selectors[0].runtime = Some(0);
        for variant in variants.iter_mut() {
            for part in &mut variant.parts {
                if let Part::Placeholder(placeholder) = part {
                    placeholder.runtime.inherited = Some(0);
                }
            }
        }
        let module = emit("en", &[message]);
        assert!(module.contains(concat!(
            "  const v0 = numeric(input(slots, 0, context), 0, context)\n",
            "  const o0 = typeof v0 === \"number\" ? optionsOf(null, [], [\"minimumFractionDigits\", digitsOption(input(slots, 1, context), 0, 99, 1, context)]) : null\n",
            "  const category0 = categoryWith(v0, o0, plurals0, 0, context)\n",
            "  switch (choose(variants0, [category0 === undefined ? null : integerKeyWith(integerKey(v0), o0, plurals0)], [category0 ?? null])) {\n",
        )));
        assert!(module.contains(
            "isolate(o0, \"\\u2068\") + numberWith(numbers0, v0, o0, 0, \"{$count}\", context) + \"\\u2069\""
        ));
        assert!(
            module.contains("import { numberFormats, pluralCategories } from \"./services.js\"\n")
        );
        assert!(module.contains("const numbers0 = numberFormats(\"en\")\n"));
        assert!(module
            .contains("const plurals0 = pluralCategories(\"en\", {\"type\": \"cardinal\"})\n"));
    }

    #[test]
    fn keys_are_data() {
        let mut message = inbox("en", number(NumberOptions::default()));
        if let Body::Match { variants, .. } = &mut message.prepared.body {
            variants[0].keys = vec![Key::Integer("-12".to_owned())];
        }
        let module = emit("en", &[message]);
        assert!(module.contains("const variants0 = [[\"-12\"], [\"one\"], [null]]\n"));
    }

    #[test]
    fn a_locale_intl_refuses_stops_only_a_message_that_needs_a_service() {
        let refused = |locale: &str, format: NumberFormat| {
            emit_locale_module(
                "en",
                &[pattern(vec![text("Hi")], &[], &[]), inbox(locale, format)],
                SERVICES_AT,
            )
        };
        assert_eq!(
            refused("x-demo", number(NumberOptions::default())),
            Err(RefusedLocale {
                message: 1,
                locale: "x-demo".to_owned()
            })
        );
        // Exact selection and :integer construct no service.
        let exact = NumberOptions {
            select: Select::Exact,
            ..NumberOptions::default()
        };
        let mut message = inbox("x-demo", integer(exact));
        let Body::Match { variants, .. } = &mut message.prepared.body else {
            unreachable!("the inbox message chooses");
        };
        for variant in variants.iter_mut() {
            variant.parts.retain(|part| matches!(part, Part::Text(_)));
            if variant.keys == [Key::Category(Category::One)] {
                variant.keys = vec![Key::Integer("1".to_owned())];
            }
        }
        assert!(emit_locale_module("en", &[message], SERVICES_AT).is_ok());
        let mut text_only = pattern(vec![text("Hi")], &[], &[]);
        text_only.locale = "x-demo".to_owned();
        assert!(emit_locale_module("x-demo", &[text_only], SERVICES_AT).is_ok());
        // A tag the engine has no data for is still one it accepts.
        assert!(refused("en-x-demo", number(NumberOptions::default())).is_ok());
    }
}
