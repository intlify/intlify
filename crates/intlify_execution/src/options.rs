// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The options of `:number` and `:integer`, and the `u:` options every
//! function takes.
//!
//! An option takes a literal, or a variable whose value a call gives;
//! `select` takes only a literal. A digit option takes the MF2 digit size, a
//! number from 0 to 99 without leading zeros, limited further to what every
//! locale service accepts: integer and significant digits from 1 to 21. A
//! minimum may not exceed its maximum. `:integer` has no fraction or minimum
//! significant digits, and none of the rounding options. `:percent` has no
//! `select`, minimum integer digits, or rounding increment, and does not
//! take them from the value it annotates. A rounding
//! increment other than 1 rounds to one number of fraction digits, so it
//! takes no significant digits and no rounding priority but `auto`.
//! `u:dir` names the isolate of the value, and `u:id` does not affect plain
//! text.

use intlify_authoring::{Opt, Value};

use crate::dates::{calendar_identifier, is_time_zone_option};
use crate::model::{
    CurrencyDisplay, CurrencySign, DateFields, DateFunction, DateLength, DateTimeOptions,
    FractionDigits, Function, Grouping, Isolation, NumberOptions, Offset, OptionName, RoundingMode,
    RoundingPriority, Select, SignDisplay, TimePrecision, TimeZoneStyle, TrailingZeroDisplay,
    ROUNDING_INCREMENTS,
};
use crate::unsupported::Unsupported;

/// The options `:integer` takes; `:number` takes these and the fraction and
/// minimum significant digits.
const INTEGER_OPTIONS: [&str; 5] = [
    "select",
    "signDisplay",
    "useGrouping",
    "minimumIntegerDigits",
    "maximumSignificantDigits",
];

/// The options `:percent` takes.
const PERCENT_OPTIONS: [&str; 9] = [
    "signDisplay",
    "useGrouping",
    "minimumFractionDigits",
    "maximumFractionDigits",
    "minimumSignificantDigits",
    "maximumSignificantDigits",
    "trailingZeroDisplay",
    "roundingPriority",
    "roundingMode",
];

/// The options `:currency` takes.
const CURRENCY_OPTIONS: [&str; 12] = [
    "currency",
    "currencySign",
    "currencyDisplay",
    "useGrouping",
    "minimumIntegerDigits",
    "fractionDigits",
    "minimumSignificantDigits",
    "maximumSignificantDigits",
    "trailingZeroDisplay",
    "roundingPriority",
    "roundingIncrement",
    "roundingMode",
];

/// Whether `function` takes the option `name`; [`set_option`] knows the
/// options `:number` takes, none of which belongs to another function only.
fn takes(function: Function, name: &str) -> bool {
    match function {
        Function::Number => !matches!(
            name,
            "add"
                | "subtract"
                | "currency"
                | "currencySign"
                | "currencyDisplay"
                | "fractionDigits"
                | "timeZone"
                | "hour12"
                | "calendar"
        ),
        Function::Currency => CURRENCY_OPTIONS.contains(&name),
        Function::Integer => INTEGER_OPTIONS.contains(&name),
        Function::Percent => PERCENT_OPTIONS.contains(&name),
        Function::Offset => matches!(name, "add" | "subtract"),
    }
}

/// An option whose value a variable gives, by the variable's name.
pub(crate) type Variables = Vec<(OptionName, String)>;

/// Read the options of `function`: those set with a literal, and those whose
/// value a variable gives, in source order.
pub(crate) fn number_options(
    function: Function,
    options: &[Opt],
) -> Result<(NumberOptions, Variables), Unsupported> {
    let mut read = NumberOptions::default();
    let mut variables = Vec::new();
    for option in options {
        let name = option.name.as_str();
        if is_unicode(name) {
            continue;
        }
        if !takes(function, name) {
            return Err(unknown(function, name));
        }
        match &option.value {
            Value::Literal(literal) => set_option(&mut read, function, name, &literal.value)?,
            Value::Variable(_) if name == "select" => return Err(Unsupported::SelectVariable),
            Value::Variable(variable) => {
                let option = OptionName::from_name(name).ok_or_else(|| unknown(function, name))?;
                variables.push((option, variable.name.clone()));
            }
        }
    }
    in_order(&read, function)?;
    Ok((read, variables))
}

/// Set the option `name` of `function` from the literal `value`.
pub(crate) fn set_option(
    read: &mut NumberOptions,
    function: Function,
    name: &str,
    value: &str,
) -> Result<(), Unsupported> {
    let bad = || Unsupported::OptionValue {
        option: name.to_owned(),
        value: value.to_owned(),
    };
    match name {
        "select" => read.select = select(value).ok_or_else(bad)?,
        "useGrouping" => read.use_grouping = Some(grouping(value).ok_or_else(bad)?),
        "signDisplay" => read.sign_display = Some(sign_display(value).ok_or_else(bad)?),
        "minimumIntegerDigits" => {
            read.minimum_integer_digits = Some(digits(value, 1, 21).ok_or_else(bad)?);
        }
        "minimumFractionDigits" => {
            read.minimum_fraction_digits = Some(digits(value, 0, 99).ok_or_else(bad)?);
        }
        "maximumFractionDigits" => {
            read.maximum_fraction_digits = Some(digits(value, 0, 99).ok_or_else(bad)?);
        }
        "minimumSignificantDigits" => {
            read.minimum_significant_digits = Some(digits(value, 1, 21).ok_or_else(bad)?);
        }
        "maximumSignificantDigits" => {
            read.maximum_significant_digits = Some(digits(value, 1, 21).ok_or_else(bad)?);
        }
        "trailingZeroDisplay" => {
            read.trailing_zero_display = Some(
                keyword(
                    &TrailingZeroDisplay::ALL,
                    TrailingZeroDisplay::as_str,
                    value,
                )
                .ok_or_else(bad)?,
            );
        }
        "roundingPriority" => {
            read.rounding_priority = Some(
                keyword(&RoundingPriority::ALL, RoundingPriority::as_str, value).ok_or_else(bad)?,
            );
        }
        "roundingIncrement" => {
            read.rounding_increment = Some(increment(value).ok_or_else(bad)?);
        }
        "roundingMode" => {
            read.rounding_mode =
                Some(keyword(&RoundingMode::ALL, RoundingMode::as_str, value).ok_or_else(bad)?);
        }
        "add" | "subtract" => {
            if read.offset.is_some() {
                return Err(Unsupported::Offset);
            }
            let amount = digits(value, 0, 99).ok_or_else(bad)?;
            read.offset = Some(if name == "add" {
                Offset::Add(amount)
            } else {
                Offset::Subtract(amount)
            });
        }
        "currency" => read.currency = Some(currency_code(value).ok_or_else(bad)?),
        "currencySign" => {
            read.currency_sign =
                Some(keyword(&CurrencySign::ALL, CurrencySign::as_str, value).ok_or_else(bad)?);
        }
        // `never` is MF2's, but not a display the Web targets represent.
        "currencyDisplay" => {
            read.currency_display = Some(
                keyword(&CurrencyDisplay::ALL, CurrencyDisplay::as_str, value).ok_or_else(bad)?,
            );
        }
        "fractionDigits" => {
            read.fraction_digits = Some(if value == "auto" {
                FractionDigits::Auto
            } else {
                FractionDigits::Digits(digits(value, 0, 99).ok_or_else(bad)?)
            });
        }
        _ => return Err(unknown(function, name)),
    }
    Ok(())
}

/// The names of the options `read` sets.
pub(crate) fn set_names(read: &NumberOptions) -> Vec<OptionName> {
    [
        (
            read.minimum_integer_digits.is_some(),
            OptionName::MinimumIntegerDigits,
        ),
        (
            read.minimum_fraction_digits.is_some(),
            OptionName::MinimumFractionDigits,
        ),
        (
            read.maximum_fraction_digits.is_some(),
            OptionName::MaximumFractionDigits,
        ),
        (
            read.minimum_significant_digits.is_some(),
            OptionName::MinimumSignificantDigits,
        ),
        (
            read.maximum_significant_digits.is_some(),
            OptionName::MaximumSignificantDigits,
        ),
        (read.use_grouping.is_some(), OptionName::UseGrouping),
        (read.sign_display.is_some(), OptionName::SignDisplay),
        (
            read.trailing_zero_display.is_some(),
            OptionName::TrailingZeroDisplay,
        ),
        (
            read.rounding_priority.is_some(),
            OptionName::RoundingPriority,
        ),
        (
            read.rounding_increment.is_some(),
            OptionName::RoundingIncrement,
        ),
        (read.rounding_mode.is_some(), OptionName::RoundingMode),
        (read.currency.is_some(), OptionName::Currency),
        (read.currency_sign.is_some(), OptionName::CurrencySign),
        (read.currency_display.is_some(), OptionName::CurrencyDisplay),
        (read.fraction_digits.is_some(), OptionName::FractionDigits),
    ]
    .into_iter()
    .filter_map(|(set, name)| set.then_some(name))
    .collect()
}

/// Whether the date and time function `date` takes the option `name`.
fn date_takes(date: DateFunction, name: &str) -> bool {
    match date {
        DateFunction::Date => matches!(name, "fields" | "length" | "timeZone" | "calendar"),
        DateFunction::Time => matches!(
            name,
            "precision" | "timeZoneStyle" | "timeZone" | "hour12" | "calendar"
        ),
        DateFunction::DateTime => matches!(
            name,
            "dateFields"
                | "dateLength"
                | "timePrecision"
                | "timeZoneStyle"
                | "timeZone"
                | "hour12"
                | "calendar"
        ),
    }
}

/// Read the options of the date and time function `date`: those set with a
/// literal, and the override options whose value a variable gives. An
/// option that shapes the result takes only a literal.
pub(crate) fn date_options(
    date: DateFunction,
    options: &[Opt],
) -> Result<(DateTimeOptions, Variables), Unsupported> {
    let mut read = DateTimeOptions::default();
    let mut variables = Vec::new();
    for option in options {
        let name = option.name.as_str();
        if is_unicode(name) {
            continue;
        }
        if !date_takes(date, name) {
            return Err(Unsupported::Option {
                function: date.as_str().to_owned(),
                option: name.to_owned(),
            });
        }
        match &option.value {
            Value::Literal(literal) => set_date_option(&mut read, date, name, &literal.value)?,
            Value::Variable(variable) => match OptionName::from_name(name) {
                Some(
                    option @ (OptionName::TimeZone | OptionName::Hour12 | OptionName::Calendar),
                ) => variables.push((option, variable.name.clone())),
                _ => {
                    return Err(Unsupported::ShapeVariable {
                        function: date.as_str().to_owned(),
                        option: name.to_owned(),
                    })
                }
            },
        }
    }
    Ok((read, variables))
}

/// Set the option `name` of the date and time function `date` from the
/// literal `value`.
pub(crate) fn set_date_option(
    read: &mut DateTimeOptions,
    date: DateFunction,
    name: &str,
    value: &str,
) -> Result<(), Unsupported> {
    let bad = || Unsupported::OptionValue {
        option: name.to_owned(),
        value: value.to_owned(),
    };
    match name {
        "fields" | "dateFields" => {
            read.fields =
                Some(keyword(&DateFields::ALL, DateFields::as_str, value).ok_or_else(bad)?);
        }
        "length" | "dateLength" => {
            read.length =
                Some(keyword(&DateLength::ALL, DateLength::as_str, value).ok_or_else(bad)?);
        }
        "precision" | "timePrecision" => {
            read.precision =
                Some(keyword(&TimePrecision::ALL, TimePrecision::as_str, value).ok_or_else(bad)?);
        }
        "timeZoneStyle" => {
            read.time_zone_style =
                Some(keyword(&TimeZoneStyle::ALL, TimeZoneStyle::as_str, value).ok_or_else(bad)?);
        }
        "timeZone" if is_time_zone_option(value) => read.time_zone = Some(value.to_owned()),
        "hour12" if value == "true" || value == "false" => read.hour12 = Some(value == "true"),
        "calendar" => read.calendar = Some(calendar_identifier(value).ok_or_else(bad)?),
        "timeZone" | "hour12" => return Err(bad()),
        _ => {
            return Err(Unsupported::Option {
                function: date.as_str().to_owned(),
                option: name.to_owned(),
            })
        }
    }
    Ok(())
}

/// The options of a date and time function applied to a value that resolved
/// through one with `previous`: only the override options carry, and `own`
/// override them, as MF2 composes them.
pub(crate) fn composed_date(previous: &DateTimeOptions, own: &DateTimeOptions) -> DateTimeOptions {
    DateTimeOptions {
        time_zone: own.time_zone.clone().or_else(|| previous.time_zone.clone()),
        hour12: own.hour12.or(previous.hour12),
        calendar: own.calendar.clone().or_else(|| previous.calendar.clone()),
        ..own.clone()
    }
}

/// The names of the override options `read` sets with a literal.
pub(crate) fn date_set_names(read: &DateTimeOptions) -> Vec<OptionName> {
    [
        (read.time_zone.is_some(), OptionName::TimeZone),
        (read.hour12.is_some(), OptionName::Hour12),
        (read.calendar.is_some(), OptionName::Calendar),
    ]
    .into_iter()
    .filter_map(|(set, name)| set.then_some(name))
    .collect()
}

/// Whether `name` is a `u:` option every function takes.
fn is_unicode(name: &str) -> bool {
    matches!(name, "u:dir" | "u:id")
}

/// The isolate `options` name with a literal `u:dir`, and the `u:` options
/// whose value a variable gives. `u:id` does not affect plain text.
pub(crate) fn unicode_options(
    options: &[Opt],
) -> Result<(Option<Isolation>, Variables), Unsupported> {
    let mut isolation = None;
    let mut variables = Vec::new();
    for option in options {
        let name = option.name.as_str();
        let Some(option_name) = OptionName::from_name(name).filter(|_| is_unicode(name)) else {
            continue;
        };
        match &option.value {
            Value::Literal(literal) if option_name == OptionName::Direction => {
                isolation = direction(&literal.value)?;
            }
            Value::Literal(_) => {}
            Value::Variable(variable) => variables.push((option_name, variable.name.clone())),
        }
    }
    Ok((isolation, variables))
}

/// The isolate the literal `u:dir` value `value` names: left-to-right or
/// right-to-left for `ltr` and `rtl`, first-strong for `auto`, and none for
/// `inherit`, which keeps the isolate of the value it annotates.
pub(crate) fn direction(value: &str) -> Result<Option<Isolation>, Unsupported> {
    match value {
        "ltr" => Ok(Some(Isolation::LeftToRight)),
        "rtl" => Ok(Some(Isolation::RightToLeft)),
        "auto" => Ok(Some(Isolation::FirstStrong)),
        "inherit" => Ok(None),
        _ => Err(Unsupported::OptionValue {
            option: "u:dir".to_owned(),
            value: value.to_owned(),
        }),
    }
}

/// The options of `function` applied to a value that resolved through a
/// numeric function with `previous`: `own` override them, `select` is
/// never taken from them, `:integer` does not take their fraction digits
/// and minimum significant digits, and `:percent` their minimum integer
/// digits and rounding increment, as MF2 composes them.
pub(crate) fn composed(
    previous: &NumberOptions,
    own: &NumberOptions,
    function: Function,
) -> Result<NumberOptions, Unsupported> {
    let integer = function == Function::Integer;
    let percent = function == Function::Percent;
    let taken = |own: Option<u8>, previous: Option<u8>, dropped: bool| {
        own.or(if dropped { None } else { previous })
    };
    let read = NumberOptions {
        select: own.select,
        minimum_integer_digits: taken(
            own.minimum_integer_digits,
            previous.minimum_integer_digits,
            percent,
        ),
        minimum_fraction_digits: taken(
            own.minimum_fraction_digits,
            previous.minimum_fraction_digits,
            integer,
        ),
        maximum_fraction_digits: taken(
            own.maximum_fraction_digits,
            previous.maximum_fraction_digits,
            integer,
        ),
        minimum_significant_digits: taken(
            own.minimum_significant_digits,
            previous.minimum_significant_digits,
            integer,
        ),
        maximum_significant_digits: taken(
            own.maximum_significant_digits,
            previous.maximum_significant_digits,
            false,
        ),
        use_grouping: own.use_grouping.or(previous.use_grouping),
        sign_display: own.sign_display.or(previous.sign_display),
        trailing_zero_display: own.trailing_zero_display.or(previous.trailing_zero_display),
        rounding_priority: own.rounding_priority.or(previous.rounding_priority),
        rounding_increment: own
            .rounding_increment
            .or(previous.rounding_increment.filter(|_| !percent)),
        rounding_mode: own.rounding_mode.or(previous.rounding_mode),
        // An offset is applied to the value, which carries it no further.
        offset: own.offset,
        currency: own.currency.clone().or_else(|| previous.currency.clone()),
        currency_sign: own.currency_sign.or(previous.currency_sign),
        currency_display: own.currency_display.or(previous.currency_display),
        fraction_digits: own.fraction_digits.or(previous.fraction_digits),
    };
    in_order(&read, function)?;
    Ok(read)
}

/// Whether `Intl` takes `options` of `function` together: no minimum
/// exceeds its maximum, and a rounding increment other than 1 rounds
/// fraction digits only, to one number of them. Fraction digits are those
/// `function` formats with, so `fractionDigits` of `:currency` sets both.
/// Without a maximum, the maximum fraction digits of such an increment are
/// the minimum, as ECMA-402 now defaults them.
pub(crate) fn in_order(options: &NumberOptions, function: Function) -> Result<(), Unsupported> {
    let (minimum_fraction, maximum_fraction) = options.fraction_bounds(function);
    ordered(
        minimum_fraction,
        maximum_fraction,
        "minimumFractionDigits",
        "maximumFractionDigits",
    )?;
    ordered(
        options.minimum_significant_digits,
        options.maximum_significant_digits,
        "minimumSignificantDigits",
        "maximumSignificantDigits",
    )?;
    if options
        .rounding_increment
        .is_none_or(|increment| increment == 1)
    {
        return Ok(());
    }
    let with = |conflict: String| Err(Unsupported::IncrementWith(conflict));
    if options.minimum_significant_digits.is_some() {
        return with("minimumSignificantDigits".to_owned());
    }
    if options.maximum_significant_digits.is_some() {
        return with("maximumSignificantDigits".to_owned());
    }
    if let Some(priority) = options
        .rounding_priority
        .filter(|priority| *priority != RoundingPriority::Auto)
    {
        return with(format!("roundingPriority={}", priority.as_str()));
    }
    match (minimum_fraction, maximum_fraction) {
        (minimum, Some(maximum)) if minimum.unwrap_or(0) != maximum => with(format!(
            "minimumFractionDigits={} and maximumFractionDigits={maximum}, which differ",
            minimum.unwrap_or(0)
        )),
        _ => Ok(()),
    }
}

fn unknown(function: Function, option: &str) -> Unsupported {
    Unsupported::Option {
        function: function.as_str().to_owned(),
        option: option.to_owned(),
    }
}

fn select(value: &str) -> Option<Select> {
    [Select::Plural, Select::Ordinal, Select::Exact]
        .into_iter()
        .find(|select| select.as_str() == value)
}

fn grouping(value: &str) -> Option<Grouping> {
    [
        Grouping::Auto,
        Grouping::Always,
        Grouping::Never,
        Grouping::Min2,
    ]
    .into_iter()
    .find(|grouping| grouping.as_str() == value)
}

fn sign_display(value: &str) -> Option<SignDisplay> {
    [
        SignDisplay::Auto,
        SignDisplay::Always,
        SignDisplay::ExceptZero,
        SignDisplay::Negative,
        SignDisplay::Never,
    ]
    .into_iter()
    .find(|sign| sign.as_str() == value)
}

/// The member of `values` spelled `value`.
fn keyword<T: Copy>(values: &[T], spelling: fn(T) -> &'static str, value: &str) -> Option<T> {
    values.iter().copied().find(|item| spelling(*item) == value)
}

/// A currency code: three ASCII letters, in capitals whatever their case.
fn currency_code(value: &str) -> Option<String> {
    (value.len() == 3 && value.bytes().all(|byte| byte.is_ascii_alphabetic()))
        .then(|| value.to_ascii_uppercase())
}

/// A rounding increment: one of the values `Intl` takes, written in digits.
fn increment(value: &str) -> Option<u16> {
    if value.is_empty()
        || !value.bytes().all(|byte| byte.is_ascii_digit())
        || value.starts_with('0')
    {
        return None;
    }
    let increment = value.parse::<u16>().ok()?;
    ROUNDING_INCREMENTS
        .contains(&increment)
        .then_some(increment)
}

/// A digit size from `low` to `high`: `0`, or one or two digits without a
/// leading zero.
fn digits(value: &str, low: u8, high: u8) -> Option<u8> {
    let well_formed = matches!(value.as_bytes(), [b'0'..=b'9'] | [b'1'..=b'9', b'0'..=b'9']);
    if !well_formed {
        return None;
    }
    let digits = value.parse::<u8>().ok()?;
    (low..=high).contains(&digits).then_some(digits)
}

fn ordered(
    minimum: Option<u8>,
    maximum: Option<u8>,
    minimum_name: &str,
    maximum_name: &str,
) -> Result<(), Unsupported> {
    match (minimum, maximum) {
        (Some(minimum), Some(maximum)) if minimum > maximum => Err(Unsupported::OptionOrder {
            minimum: minimum_name.to_owned(),
            maximum: maximum_name.to_owned(),
        }),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use intlify_authoring::{LiteralTag, LiteralValue, VariableTag, VariableValue};

    use super::*;

    fn literal(name: &str, value: &str) -> Opt {
        Opt {
            name: name.to_owned(),
            value: Value::Literal(LiteralValue {
                kind: LiteralTag::Value,
                value: value.to_owned(),
            }),
        }
    }

    fn read(function: Function, options: &[(&str, &str)]) -> Result<NumberOptions, Unsupported> {
        let options: Vec<Opt> = options
            .iter()
            .map(|(name, value)| literal(name, value))
            .collect();
        number_options(function, &options).map(|(read, variables)| {
            assert!(variables.is_empty(), "every option is a literal");
            read
        })
    }

    #[test]
    fn no_options_keep_every_default() {
        assert_eq!(read(Function::Number, &[]), Ok(NumberOptions::default()));
        assert_eq!(read(Function::Integer, &[]), Ok(NumberOptions::default()));
    }

    #[test]
    fn every_option_of_number_is_read() {
        let options = read(
            Function::Number,
            &[
                ("select", "ordinal"),
                ("minimumIntegerDigits", "2"),
                ("minimumFractionDigits", "1"),
                ("maximumFractionDigits", "3"),
                ("minimumSignificantDigits", "2"),
                ("maximumSignificantDigits", "21"),
                ("useGrouping", "min2"),
                ("signDisplay", "exceptZero"),
                ("trailingZeroDisplay", "stripIfInteger"),
                ("roundingPriority", "morePrecision"),
                ("roundingIncrement", "1"),
                ("roundingMode", "halfEven"),
            ],
        )
        .unwrap();
        assert_eq!(
            options,
            NumberOptions {
                select: Select::Ordinal,
                minimum_integer_digits: Some(2),
                minimum_fraction_digits: Some(1),
                maximum_fraction_digits: Some(3),
                minimum_significant_digits: Some(2),
                maximum_significant_digits: Some(21),
                use_grouping: Some(Grouping::Min2),
                sign_display: Some(SignDisplay::ExceptZero),
                trailing_zero_display: Some(TrailingZeroDisplay::StripIfInteger),
                rounding_priority: Some(RoundingPriority::MorePrecision),
                rounding_increment: Some(1),
                rounding_mode: Some(RoundingMode::HalfEven),
                offset: None,
                currency: None,
                currency_sign: None,
                currency_display: None,
                fraction_digits: None,
            }
        );
    }

    #[test]
    fn each_rounding_value_intl_takes_is_read() {
        for increment in ROUNDING_INCREMENTS {
            assert_eq!(
                read(
                    Function::Number,
                    &[("roundingIncrement", &increment.to_string())]
                )
                .unwrap()
                .rounding_increment,
                Some(increment)
            );
        }
        for mode in RoundingMode::ALL {
            assert_eq!(
                read(Function::Number, &[("roundingMode", mode.as_str())])
                    .unwrap()
                    .rounding_mode,
                Some(mode)
            );
        }
        for priority in RoundingPriority::ALL {
            assert_eq!(
                read(Function::Number, &[("roundingPriority", priority.as_str())])
                    .unwrap()
                    .rounding_priority,
                Some(priority)
            );
        }
        for display in TrailingZeroDisplay::ALL {
            assert_eq!(
                read(
                    Function::Number,
                    &[("trailingZeroDisplay", display.as_str())]
                )
                .unwrap()
                .trailing_zero_display,
                Some(display)
            );
        }
    }

    #[test]
    fn a_rounding_increment_intl_does_not_take_is_named() {
        for value in ["3", "05", "", "10000", "1.0", "+5", "five"] {
            assert_eq!(
                read(Function::Number, &[("roundingIncrement", value)]),
                Err(Unsupported::OptionValue {
                    option: "roundingIncrement".to_owned(),
                    value: value.to_owned(),
                }),
                "{value:?}"
            );
        }
        assert_eq!(
            read(Function::Number, &[("roundingMode", "halfUp")]),
            Err(Unsupported::OptionValue {
                option: "roundingMode".to_owned(),
                value: "halfUp".to_owned(),
            })
        );
    }

    #[test]
    fn a_rounding_increment_rounds_to_one_number_of_fraction_digits_only() {
        for options in [
            &[("roundingIncrement", "5")][..],
            &[("roundingIncrement", "5"), ("minimumFractionDigits", "2")],
            &[("roundingIncrement", "5"), ("maximumFractionDigits", "0")],
            &[
                ("roundingIncrement", "25"),
                ("minimumFractionDigits", "2"),
                ("maximumFractionDigits", "2"),
            ],
            &[
                ("roundingIncrement", "1"),
                ("maximumSignificantDigits", "2"),
            ],
            &[("roundingIncrement", "5"), ("roundingPriority", "auto")],
        ] {
            assert!(read(Function::Number, options).is_ok(), "{options:?}");
        }
        for (options, conflict) in [
            (
                &[
                    ("roundingIncrement", "5"),
                    ("minimumSignificantDigits", "2"),
                ][..],
                "minimumSignificantDigits",
            ),
            (
                &[
                    ("roundingIncrement", "5"),
                    ("maximumSignificantDigits", "2"),
                ],
                "maximumSignificantDigits",
            ),
            (
                &[
                    ("roundingIncrement", "5"),
                    ("roundingPriority", "lessPrecision"),
                ],
                "roundingPriority=lessPrecision",
            ),
            (
                &[("roundingIncrement", "5"), ("maximumFractionDigits", "2")],
                "minimumFractionDigits=0 and maximumFractionDigits=2, which differ",
            ),
            (
                &[
                    ("roundingIncrement", "5"),
                    ("minimumFractionDigits", "1"),
                    ("maximumFractionDigits", "2"),
                ],
                "minimumFractionDigits=1 and maximumFractionDigits=2, which differ",
            ),
        ] {
            assert_eq!(
                read(Function::Number, options),
                Err(Unsupported::IncrementWith(conflict.to_owned())),
                "{options:?}"
            );
        }
    }

    #[test]
    fn currency_rounds_with_the_fraction_digits_it_formats_with() {
        let previous = read(
            Function::Number,
            &[
                ("minimumFractionDigits", "1"),
                ("maximumFractionDigits", "2"),
            ],
        )
        .unwrap();
        for fraction_digits in ["2", "auto"] {
            let own = read(
                Function::Currency,
                &[
                    ("currency", "USD"),
                    ("fractionDigits", fraction_digits),
                    ("roundingIncrement", "5"),
                ],
            )
            .unwrap();
            assert!(
                composed(&previous, &own, Function::Currency).is_ok(),
                "{fraction_digits}"
            );
        }
        let own = read(
            Function::Currency,
            &[("currency", "USD"), ("roundingIncrement", "5")],
        )
        .unwrap();
        assert_eq!(
            composed(&previous, &own, Function::Currency),
            Err(Unsupported::IncrementWith(
                "minimumFractionDigits=1 and maximumFractionDigits=2, which differ".to_owned()
            ))
        );
    }

    #[test]
    fn each_enumerated_value_is_read() {
        for (value, select) in [
            ("plural", Select::Plural),
            ("ordinal", Select::Ordinal),
            ("exact", Select::Exact),
        ] {
            assert_eq!(
                read(Function::Number, &[("select", value)]).unwrap().select,
                select
            );
        }
        for (value, grouping) in [
            ("auto", Grouping::Auto),
            ("always", Grouping::Always),
            ("never", Grouping::Never),
            ("min2", Grouping::Min2),
        ] {
            assert_eq!(
                read(Function::Number, &[("useGrouping", value)])
                    .unwrap()
                    .use_grouping,
                Some(grouping)
            );
        }
        for (value, sign) in [
            ("auto", SignDisplay::Auto),
            ("always", SignDisplay::Always),
            ("exceptZero", SignDisplay::ExceptZero),
            ("negative", SignDisplay::Negative),
            ("never", SignDisplay::Never),
        ] {
            assert_eq!(
                read(Function::Number, &[("signDisplay", value)])
                    .unwrap()
                    .sign_display,
                Some(sign)
            );
        }
    }

    #[test]
    fn an_unknown_enumerated_value_is_named() {
        for (option, value) in [
            ("select", "cardinal"),
            ("select", "Plural"),
            ("useGrouping", "true"),
            ("useGrouping", "false"),
            ("signDisplay", "exceptzero"),
        ] {
            assert_eq!(
                read(Function::Number, &[(option, value)]),
                Err(Unsupported::OptionValue {
                    option: option.to_owned(),
                    value: value.to_owned(),
                })
            );
        }
    }

    #[test]
    fn digit_options_take_a_digit_size_in_their_range() {
        for (option, value, expected) in [
            ("minimumIntegerDigits", "1", Some(1)),
            ("minimumIntegerDigits", "21", Some(21)),
            ("minimumIntegerDigits", "0", None),
            ("minimumIntegerDigits", "22", None),
            ("minimumFractionDigits", "0", Some(0)),
            ("minimumFractionDigits", "99", Some(99)),
            ("maximumFractionDigits", "0", Some(0)),
            ("maximumFractionDigits", "99", Some(99)),
            ("maximumFractionDigits", "100", None),
            ("minimumSignificantDigits", "1", Some(1)),
            ("minimumSignificantDigits", "0", None),
            ("maximumSignificantDigits", "21", Some(21)),
            ("maximumSignificantDigits", "22", None),
            ("minimumFractionDigits", "01", None),
            ("minimumFractionDigits", "00", None),
            ("minimumFractionDigits", "-1", None),
            ("minimumFractionDigits", "1.0", None),
            ("minimumFractionDigits", "", None),
            ("minimumFractionDigits", "+2", None),
            ("minimumFractionDigits", "２", None),
        ] {
            let read = read(Function::Number, &[(option, value)]);
            match expected {
                Some(digits) => {
                    let options = read.unwrap();
                    let found = match option {
                        "minimumIntegerDigits" => options.minimum_integer_digits,
                        "minimumFractionDigits" => options.minimum_fraction_digits,
                        "maximumFractionDigits" => options.maximum_fraction_digits,
                        "minimumSignificantDigits" => options.minimum_significant_digits,
                        _ => options.maximum_significant_digits,
                    };
                    assert_eq!(found, Some(digits), "{option}={value}");
                }
                None => assert_eq!(
                    read,
                    Err(Unsupported::OptionValue {
                        option: option.to_owned(),
                        value: value.to_owned(),
                    }),
                    "{option}={value}"
                ),
            }
        }
    }

    #[test]
    fn a_minimum_may_not_exceed_its_maximum() {
        assert_eq!(
            read(
                Function::Number,
                &[
                    ("minimumFractionDigits", "3"),
                    ("maximumFractionDigits", "2")
                ]
            ),
            Err(Unsupported::OptionOrder {
                minimum: "minimumFractionDigits".to_owned(),
                maximum: "maximumFractionDigits".to_owned(),
            })
        );
        assert_eq!(
            read(
                Function::Number,
                &[
                    ("minimumSignificantDigits", "4"),
                    ("maximumSignificantDigits", "3")
                ]
            ),
            Err(Unsupported::OptionOrder {
                minimum: "minimumSignificantDigits".to_owned(),
                maximum: "maximumSignificantDigits".to_owned(),
            })
        );
        assert!(read(
            Function::Number,
            &[
                ("minimumFractionDigits", "2"),
                ("maximumFractionDigits", "2")
            ]
        )
        .is_ok());
        assert!(read(
            Function::Number,
            &[
                ("minimumSignificantDigits", "3"),
                ("maximumSignificantDigits", "3")
            ]
        )
        .is_ok());
        // One side alone has nothing to contradict.
        assert!(read(Function::Number, &[("minimumFractionDigits", "9")]).is_ok());
        assert!(read(Function::Number, &[("maximumSignificantDigits", "1")]).is_ok());
    }

    #[test]
    fn integer_takes_only_its_own_options() {
        assert!(read(
            Function::Integer,
            &[
                ("select", "exact"),
                ("signDisplay", "always"),
                ("useGrouping", "never"),
                ("minimumIntegerDigits", "3"),
                ("maximumSignificantDigits", "2"),
            ]
        )
        .is_ok());
        for option in [
            "minimumFractionDigits",
            "maximumFractionDigits",
            "minimumSignificantDigits",
            "trailingZeroDisplay",
            "roundingPriority",
            "roundingIncrement",
            "roundingMode",
        ] {
            assert_eq!(
                read(Function::Integer, &[(option, "1")]),
                Err(Unsupported::Option {
                    function: "integer".to_owned(),
                    option: option.to_owned(),
                })
            );
        }
    }

    #[test]
    fn percent_takes_only_its_own_options() {
        assert!(read(
            Function::Percent,
            &[
                ("signDisplay", "always"),
                ("useGrouping", "never"),
                ("minimumFractionDigits", "1"),
                ("maximumFractionDigits", "2"),
                ("trailingZeroDisplay", "stripIfInteger"),
                ("roundingPriority", "morePrecision"),
                ("roundingMode", "floor"),
            ]
        )
        .is_ok());
        for option in ["select", "minimumIntegerDigits", "roundingIncrement"] {
            assert_eq!(
                read(Function::Percent, &[(option, "1")]),
                Err(Unsupported::Option {
                    function: "percent".to_owned(),
                    option: option.to_owned(),
                })
            );
        }
    }

    #[test]
    fn percent_does_not_take_minimum_integer_digits_or_an_increment_it_annotates() {
        let previous = NumberOptions {
            select: Select::Ordinal,
            minimum_integer_digits: Some(3),
            minimum_fraction_digits: Some(1),
            rounding_increment: Some(5),
            rounding_mode: Some(RoundingMode::Floor),
            ..NumberOptions::default()
        };
        assert_eq!(
            composed(&previous, &NumberOptions::default(), Function::Percent),
            Ok(NumberOptions {
                minimum_fraction_digits: Some(1),
                rounding_mode: Some(RoundingMode::Floor),
                ..NumberOptions::default()
            })
        );
    }

    #[test]
    fn an_unknown_option_is_named_with_its_function() {
        for (function, name) in [(Function::Number, "number"), (Function::Integer, "integer")] {
            for option in ["notation", "style", "minimumfractiondigits"] {
                assert_eq!(
                    read(function, &[(option, "x")]),
                    Err(Unsupported::Option {
                        function: name.to_owned(),
                        option: option.to_owned(),
                    })
                );
            }
        }
    }

    #[test]
    fn an_option_whose_value_is_a_variable_is_read_by_its_name_but_select() {
        let option = Opt {
            name: "maximumFractionDigits".to_owned(),
            value: Value::Variable(VariableValue {
                kind: VariableTag::Value,
                name: "digits".to_owned(),
            }),
        };
        assert_eq!(
            number_options(Function::Number, std::slice::from_ref(&option)),
            Ok((
                NumberOptions::default(),
                vec![(OptionName::MaximumFractionDigits, "digits".to_owned())]
            ))
        );
        let select = Opt {
            name: "select".to_owned(),
            ..option
        };
        assert_eq!(
            number_options(Function::Number, &[select]),
            Err(Unsupported::SelectVariable)
        );
    }

    #[test]
    fn a_numeric_function_takes_no_date_option_from_a_variable() {
        for name in ["timeZone", "hour12", "calendar"] {
            let option = Opt {
                name: name.to_owned(),
                value: Value::Variable(VariableValue {
                    kind: VariableTag::Value,
                    name: "given".to_owned(),
                }),
            };
            for function in [
                Function::Number,
                Function::Integer,
                Function::Percent,
                Function::Currency,
            ] {
                assert_eq!(
                    number_options(function, std::slice::from_ref(&option)),
                    Err(unknown(function, name)),
                    "{name} of {function:?}"
                );
            }
        }
    }

    /// The functions the first table of the package's document is of.
    const NUMERIC: [Function; 5] = [
        Function::Number,
        Function::Integer,
        Function::Percent,
        Function::Offset,
        Function::Currency,
    ];

    /// Those its second table has a column for each of, in their order.
    const DATES: [DateFunction; 3] = [
        DateFunction::Date,
        DateFunction::Time,
        DateFunction::DateTime,
    ];

    /// `packages/intlify/docs/functions.md`.
    fn document() -> String {
        std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../packages/intlify/docs/functions.md"
        ))
        .expect("the package's document of functions is readable")
    }

    /// The rows of the table of the document that starts with `header`, each as
    /// its cells.
    fn documented(header: &str) -> Vec<Vec<String>> {
        let document = document();
        let start = document.find(header).expect("the document has the table");
        document[start..]
            .lines()
            .take_while(|line| line.starts_with('|'))
            .skip(2)
            .map(|line| {
                line.split('|')
                    .skip(1)
                    .map(|cell| cell.trim().to_owned())
                    .collect()
            })
            .collect()
    }

    /// What a cell writes between backticks.
    fn quoted(cell: &str) -> Vec<&str> {
        cell.split('`').skip(1).step_by(2).collect()
    }

    /// Every keyword the option `name` takes, sorted, or `None` for one that
    /// takes a number, a currency, a time zone, or a calendar.
    fn keywords(name: &str) -> Option<Vec<&'static str>> {
        fn all<T: Copy>(values: &[T], spelling: fn(T) -> &'static str) -> Vec<&'static str> {
            values.iter().map(|value| spelling(*value)).collect()
        }
        let mut names = match name {
            "select" => all(
                &[Select::Plural, Select::Ordinal, Select::Exact],
                Select::as_str,
            ),
            "useGrouping" => all(
                &[
                    Grouping::Auto,
                    Grouping::Always,
                    Grouping::Never,
                    Grouping::Min2,
                ],
                Grouping::as_str,
            ),
            "signDisplay" => all(
                &[
                    SignDisplay::Auto,
                    SignDisplay::Always,
                    SignDisplay::ExceptZero,
                    SignDisplay::Negative,
                    SignDisplay::Never,
                ],
                SignDisplay::as_str,
            ),
            "trailingZeroDisplay" => all(&TrailingZeroDisplay::ALL, TrailingZeroDisplay::as_str),
            "roundingPriority" => all(&RoundingPriority::ALL, RoundingPriority::as_str),
            "roundingMode" => all(&RoundingMode::ALL, RoundingMode::as_str),
            "currencyDisplay" => all(&CurrencyDisplay::ALL, CurrencyDisplay::as_str),
            "currencySign" => all(&CurrencySign::ALL, CurrencySign::as_str),
            "fields" | "dateFields" => all(&DateFields::ALL, DateFields::as_str),
            "length" | "dateLength" => all(&DateLength::ALL, DateLength::as_str),
            "precision" | "timePrecision" => all(&TimePrecision::ALL, TimePrecision::as_str),
            "timeZoneStyle" => all(&TimeZoneStyle::ALL, TimeZoneStyle::as_str),
            "hour12" => vec!["false", "true"],
            _ => return None,
        };
        names.sort_unstable();
        Some(names)
    }

    #[test]
    fn the_package_documents_every_option_a_numeric_function_takes() {
        let rows = documented("| Option | Of | Values |");
        for function in NUMERIC {
            let written = format!(":{}", function.as_str());
            let mut listed: Vec<&str> = rows
                .iter()
                .filter(|row| quoted(&row[1]).contains(&written.as_str()))
                .flat_map(|row| quoted(&row[0]))
                .collect();
            listed.sort_unstable();
            let mut taken: Vec<&str> = OptionName::ALL
                .iter()
                .map(|name| name.as_str())
                .chain(["select"])
                .filter(|name| !is_unicode(name) && takes(function, name))
                .collect();
            taken.sort_unstable();
            assert_eq!(listed, taken, "{written}");
        }
    }

    #[test]
    fn the_package_names_every_option_that_takes_only_a_literal() {
        let document = document();
        let (before, _) = document
            .split_once(", which take only a literal")
            .expect("the document says so");
        let (_, named) = before.rsplit_once(", but for ").expect("it names them");
        let given = |name: &str| Opt {
            name: name.to_owned(),
            value: Value::Variable(VariableValue {
                kind: VariableTag::Value,
                name: "given".to_owned(),
            }),
        };
        let numbers = documented("| Option | Of | Values |");
        let dates = documented("| Of `:date` | Of `:time` | Of `:datetime` | Values |");
        // Each option of each function, and whether that refuses a variable.
        let mut options: Vec<(&str, &str, bool)> = Vec::new();
        for name in numbers.iter().flat_map(|row| quoted(&row[0])) {
            for function in NUMERIC.into_iter().filter(|of| takes(*of, name)) {
                let is_refused = number_options(function, &[given(name)]).is_err();
                options.push((function.as_str(), name, is_refused));
            }
        }
        for (column, date) in DATES.into_iter().enumerate() {
            for name in dates.iter().flat_map(|row| quoted(&row[column])) {
                let is_refused = date_options(date, &[given(name)]).is_err();
                options.push((date.as_str(), name, is_refused));
            }
        }
        let named = quoted(named);
        for (function, name, is_refused) in &options {
            assert_eq!(*is_refused, named.contains(name), "{name} of :{function}");
        }
        for name in named {
            assert!(options.iter().any(|option| option.1 == name), "{name}");
        }
    }

    #[test]
    fn the_package_documents_every_value_an_option_of_a_number_takes() {
        for row in documented("| Option | Of | Values |") {
            for name in quoted(&row[0]) {
                let values = quoted(&row[2]);
                let functions: Vec<Function> = NUMERIC
                    .into_iter()
                    .filter(|function| {
                        quoted(&row[1]).contains(&format!(":{}", function.as_str()).as_str())
                    })
                    .collect();
                // The functions of a row take the same values.
                let taken = |value: &str| {
                    let mut each = functions.iter().map(|function| {
                        set_option(&mut NumberOptions::default(), *function, name, value).is_ok()
                    });
                    let is_taken = each.next().expect("the option is of a function");
                    assert!(each.all(|other| other == is_taken), "{name}={value}");
                    is_taken
                };
                for value in &values {
                    assert!(taken(value), "{name}={value}");
                }
                if let Some(all) = keywords(name) {
                    let mut listed = values.clone();
                    listed.sort_unstable();
                    assert_eq!(listed, all, "{name}");
                } else if name == "roundingIncrement" {
                    let listed: Vec<u16> = row[2]
                        .split(", ")
                        .map(|value| value.parse().expect("an increment"))
                        .collect();
                    assert_eq!(listed, ROUNDING_INCREMENTS);
                } else if let Some((least, most)) = row[2]
                    .rsplit(", ")
                    .next()
                    .and_then(|range| range.split_once(" to "))
                {
                    let (least, most): (u8, u8) = (least.parse().unwrap(), most.parse().unwrap());
                    assert!(taken(&least.to_string()), "{name}={least}");
                    assert!(taken(&most.to_string()), "{name}={most}");
                    assert!(!taken(&(most + 1).to_string()), "{name} is up to {most}");
                    if least > 0 {
                        assert!(!taken(&(least - 1).to_string()), "{name} is from {least}");
                    }
                } else {
                    assert_eq!(name, "currency");
                }
            }
        }
    }

    #[test]
    fn the_package_documents_every_option_and_value_of_a_date_or_a_time() {
        let rows = documented("| Of `:date` | Of `:time` | Of `:datetime` | Values |");
        let names = [
            "fields",
            "length",
            "precision",
            "dateFields",
            "dateLength",
            "timePrecision",
            "timeZoneStyle",
            "timeZone",
            "hour12",
            "calendar",
        ];
        for (column, date) in DATES.into_iter().enumerate() {
            let mut listed = Vec::new();
            for row in &rows {
                for name in quoted(&row[column]) {
                    listed.push(name);
                    let mut values = quoted(&row[3]);
                    for value in &values {
                        assert_eq!(
                            set_date_option(&mut DateTimeOptions::default(), date, name, value),
                            Ok(()),
                            "{name}={value}"
                        );
                    }
                    values.sort_unstable();
                    if let Some(all) = keywords(name) {
                        assert_eq!(values, all, "{name}");
                    }
                }
            }
            listed.sort_unstable();
            let mut taken: Vec<&str> = names
                .into_iter()
                .filter(|name| date_takes(date, name))
                .collect();
            taken.sort_unstable();
            assert_eq!(listed, taken, "{}", date.as_str());
        }
    }
}
