// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The options of `:number` and `:integer`, and the `u:` options every
//! function takes.
//!
//! Every option takes a literal. A digit option takes the MF2 digit size, a
//! number from 0 to 99 without leading zeros, limited further to what every
//! locale service accepts: integer and significant digits from 1 to 21. A
//! minimum may not exceed its maximum. `:integer` has no fraction or minimum
//! significant digits. `u:dir` names the isolate of the value, and `u:id`
//! does not affect plain text.

use intlify_authoring::{Opt, Value};

use crate::model::{Function, Grouping, Isolation, NumberOptions, Select, SignDisplay};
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

/// Read the options of `function`.
pub(crate) fn number_options(
    function: Function,
    options: &[Opt],
) -> Result<NumberOptions, Unsupported> {
    let mut read = NumberOptions::default();
    for option in options {
        let name = option.name.as_str();
        if is_unicode(name) {
            continue;
        }
        if function == Function::Integer && !INTEGER_OPTIONS.contains(&name) {
            return Err(unknown(function, name));
        }
        let value = match &option.value {
            Value::Literal(literal) => literal.value.as_str(),
            Value::Variable(_) => return Err(Unsupported::OptionVariable(name.to_owned())),
        };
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
            _ => return Err(unknown(function, name)),
        }
    }
    in_order(&read)?;
    Ok(read)
}

/// Whether `name` is a `u:` option every function takes.
fn is_unicode(name: &str) -> bool {
    matches!(name, "u:dir" | "u:id")
}

/// The isolate `options` name with `u:dir`: left-to-right or right-to-left
/// for `ltr` and `rtl`, first-strong for `auto`, and none for `inherit`, which
/// keeps the isolate of the value it annotates. `u:id` does not affect plain
/// text; it still takes only a literal here.
pub(crate) fn unicode_options(options: &[Opt]) -> Result<Option<Isolation>, Unsupported> {
    let mut isolation = None;
    for option in options {
        let name = option.name.as_str();
        if !is_unicode(name) {
            continue;
        }
        let value = match &option.value {
            Value::Literal(literal) => literal.value.as_str(),
            Value::Variable(_) => return Err(Unsupported::OptionVariable(name.to_owned())),
        };
        if name == "u:dir" {
            isolation = match value {
                "ltr" => Some(Isolation::LeftToRight),
                "rtl" => Some(Isolation::RightToLeft),
                "auto" => Some(Isolation::FirstStrong),
                "inherit" => None,
                _ => {
                    return Err(Unsupported::OptionValue {
                        option: name.to_owned(),
                        value: value.to_owned(),
                    })
                }
            };
        }
    }
    Ok(isolation)
}

/// The options of `function` applied to a value that resolved through a
/// numeric function with `previous`: `own` override them, `select` is
/// never taken from them, and `:integer` does not take their fraction digits
/// and minimum significant digits, as MF2 composes them.
pub(crate) fn composed(
    previous: &NumberOptions,
    own: &NumberOptions,
    function: Function,
) -> Result<NumberOptions, Unsupported> {
    let integer = function == Function::Integer;
    let taken = |own: Option<u8>, previous: Option<u8>, dropped: bool| {
        own.or(if dropped { None } else { previous })
    };
    let read = NumberOptions {
        select: own.select,
        minimum_integer_digits: taken(
            own.minimum_integer_digits,
            previous.minimum_integer_digits,
            false,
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
    };
    in_order(&read)?;
    Ok(read)
}

/// Whether no minimum of `options` exceeds its maximum.
fn in_order(options: &NumberOptions) -> Result<(), Unsupported> {
    ordered(
        options.minimum_fraction_digits,
        options.maximum_fraction_digits,
        "minimumFractionDigits",
        "maximumFractionDigits",
    )?;
    ordered(
        options.minimum_significant_digits,
        options.maximum_significant_digits,
        "minimumSignificantDigits",
        "maximumSignificantDigits",
    )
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
        number_options(function, &options)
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
            }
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
    fn an_unknown_option_is_named_with_its_function() {
        for (function, name) in [(Function::Number, "number"), (Function::Integer, "integer")] {
            for option in ["roundingMode", "style", "minimumfractiondigits"] {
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
    fn an_option_whose_value_is_a_variable_is_named() {
        let option = Opt {
            name: "maximumFractionDigits".to_owned(),
            value: Value::Variable(VariableValue {
                kind: VariableTag::Value,
                name: "digits".to_owned(),
            }),
        };
        assert_eq!(
            number_options(Function::Number, &[option]),
            Err(Unsupported::OptionVariable(
                "maximumFractionDigits".to_owned()
            ))
        );
    }
}
