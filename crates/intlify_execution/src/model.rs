// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The prepared form of a message the profile admits.

/// The kind of a parameter, which the source message fixes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    /// A string, inserted as it is.
    Text,
    /// A finite number, formatted for the definition's locale.
    Number,
}

impl Kind {
    /// The kind's name, as generated code and messages spell it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Number => "number",
        }
    }
}

/// A message the profile admits, ready for a target to generate code from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prepared {
    /// The kind of each parameter, in canonical parameter order.
    pub kinds: Vec<Kind>,
    /// What the message formats to.
    pub body: Body,
}

/// The body of a prepared message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Body {
    /// One pattern.
    Pattern(Vec<Part>),
    /// Variants chosen by selectors.
    Match {
        /// Each selector, in source order.
        selectors: Vec<Selector>,
        /// Each variant, in source order, with one key per selector.
        variants: Vec<Variant>,
    },
}

/// One selector of a message: the number it selects on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selector {
    /// The slot of the parameter whose value is selected on.
    pub slot: usize,
    /// The function and options the value resolved through.
    pub format: NumberFormat,
}

/// One variant of a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Variant {
    /// One key per selector, in selector order.
    pub keys: Vec<Key>,
    /// What the variant formats to.
    pub parts: Vec<Part>,
}

/// A variant key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Key {
    /// An integer, written without leading zeros, which matches a value whose
    /// integer representation it is.
    Integer(String),
    /// A plural category, which matches a value of that category.
    Category(Category),
    /// The catch-all `*`, which matches every value.
    CatchAll,
}

/// A plural category name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Category {
    /// `zero`.
    Zero,
    /// `one`.
    One,
    /// `two`.
    Two,
    /// `few`.
    Few,
    /// `many`.
    Many,
    /// `other`.
    Other,
}

impl Category {
    /// Every category, in the order plural rules list them.
    pub const ALL: [Self; 6] = [
        Self::Zero,
        Self::One,
        Self::Two,
        Self::Few,
        Self::Many,
        Self::Other,
    ];

    /// The category's name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Zero => "zero",
            Self::One => "one",
            Self::Two => "two",
            Self::Few => "few",
            Self::Many => "many",
            Self::Other => "other",
        }
    }

    /// The category named `name`, if it is one.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|category| category.as_str() == name)
    }
}

/// One piece of a pattern.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Part {
    /// Literal text, already decoded, with adjacent runs merged.
    Text(String),
    /// The value of the text parameter in this slot, inserted as it is.
    Value(usize),
    /// The value of the number parameter in this slot, formatted.
    Number {
        /// The parameter's slot.
        slot: usize,
        /// How the value is formatted.
        format: NumberFormat,
    },
}

/// How a number is formatted and selected on: the function and its options.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct NumberFormat {
    /// The function.
    pub function: Function,
    /// The function's options.
    pub options: NumberOptions,
}

impl NumberFormat {
    /// `:number` with no options, how a number placeholder without an
    /// annotation is formatted.
    #[must_use]
    pub fn plain() -> Self {
        Self {
            function: Function::Number,
            options: NumberOptions::default(),
        }
    }

    /// Whether an integer key can match a value selected through this
    /// format: no option that changes how the value's digits are written
    /// applies.
    #[must_use]
    pub const fn integer_keys_apply(&self) -> bool {
        let options = &self.options;
        options.minimum_integer_digits.is_none()
            && options.minimum_fraction_digits.is_none()
            && options.minimum_significant_digits.is_none()
            && options.maximum_significant_digits.is_none()
    }
}

/// A numeric function.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Function {
    /// `:number`: the value as it is.
    Number,
    /// `:integer`: the value truncated toward zero.
    Integer,
}

impl Function {
    /// The function's name, without the colon.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Number => "number",
            Self::Integer => "integer",
        }
    }
}

/// The options of a numeric function. An option that is absent keeps the
/// locale service's default.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct NumberOptions {
    /// How the value is selected on.
    pub select: Select,
    /// `minimumIntegerDigits`, from 1 to 21.
    pub minimum_integer_digits: Option<u8>,
    /// `minimumFractionDigits`, from 0 to 99.
    pub minimum_fraction_digits: Option<u8>,
    /// `maximumFractionDigits`, from 0 to 99.
    pub maximum_fraction_digits: Option<u8>,
    /// `minimumSignificantDigits`, from 1 to 21.
    pub minimum_significant_digits: Option<u8>,
    /// `maximumSignificantDigits`, from 1 to 21.
    pub maximum_significant_digits: Option<u8>,
    /// `useGrouping`.
    pub use_grouping: Option<Grouping>,
    /// `signDisplay`.
    pub sign_display: Option<SignDisplay>,
}

/// The `select` option: which rules a selector matches category keys by.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Select {
    /// Cardinal plural rules, the default.
    #[default]
    Plural,
    /// Ordinal plural rules.
    Ordinal,
    /// No rules: only integer keys and the catch-all match.
    Exact,
}

impl Select {
    /// The option value.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Plural => "plural",
            Self::Ordinal => "ordinal",
            Self::Exact => "exact",
        }
    }
}

/// The `useGrouping` option.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Grouping {
    /// `auto`: the locale's grouping.
    Auto,
    /// `always`: group every number.
    Always,
    /// `never`: no grouping separators.
    Never,
    /// `min2`: group only numbers of at least two groups.
    Min2,
}

impl Grouping {
    /// The option value.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Always => "always",
            Self::Never => "never",
            Self::Min2 => "min2",
        }
    }
}

/// The `signDisplay` option.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SignDisplay {
    /// `auto`: a sign for negative numbers, including negative zero.
    Auto,
    /// `always`: a sign for every number.
    Always,
    /// `exceptZero`: a sign for every number but zero.
    ExceptZero,
    /// `negative`: a sign for negative numbers but negative zero.
    Negative,
    /// `never`: no sign.
    Never,
}

impl SignDisplay {
    /// The option value.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Always => "always",
            Self::ExceptZero => "exceptZero",
            Self::Negative => "negative",
            Self::Never => "never",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_category_is_found_by_its_name_only() {
        for category in Category::ALL {
            assert_eq!(Category::from_name(category.as_str()), Some(category));
        }
        assert_eq!(Category::from_name("One"), None);
        assert_eq!(Category::from_name("1"), None);
        assert_eq!(Category::from_name(""), None);
    }

    #[test]
    fn names_are_the_spellings_of_the_specification() {
        assert_eq!(
            [Kind::Text.as_str(), Kind::Number.as_str()],
            ["text", "number"]
        );
        assert_eq!(
            [Function::Number.as_str(), Function::Integer.as_str()],
            ["number", "integer"]
        );
        assert_eq!(
            [
                Select::Plural.as_str(),
                Select::Ordinal.as_str(),
                Select::Exact.as_str()
            ],
            ["plural", "ordinal", "exact"]
        );
        assert_eq!(Select::default(), Select::Plural);
        assert_eq!(
            [
                Grouping::Auto.as_str(),
                Grouping::Always.as_str(),
                Grouping::Never.as_str(),
                Grouping::Min2.as_str()
            ],
            ["auto", "always", "never", "min2"]
        );
        assert_eq!(
            [
                SignDisplay::Auto.as_str(),
                SignDisplay::Always.as_str(),
                SignDisplay::ExceptZero.as_str(),
                SignDisplay::Negative.as_str(),
                SignDisplay::Never.as_str()
            ],
            ["auto", "always", "exceptZero", "negative", "never"]
        );
    }

    #[test]
    fn integer_keys_apply_unless_a_digit_option_changes_the_digits() {
        assert!(NumberFormat::plain().integer_keys_apply());
        let with = |options: NumberOptions| NumberFormat {
            function: Function::Number,
            options,
        };
        assert!(with(NumberOptions {
            maximum_fraction_digits: Some(0),
            use_grouping: Some(Grouping::Never),
            sign_display: Some(SignDisplay::Always),
            select: Select::Exact,
            ..NumberOptions::default()
        })
        .integer_keys_apply());
        for options in [
            NumberOptions {
                minimum_integer_digits: Some(2),
                ..NumberOptions::default()
            },
            NumberOptions {
                minimum_fraction_digits: Some(0),
                ..NumberOptions::default()
            },
            NumberOptions {
                minimum_significant_digits: Some(1),
                ..NumberOptions::default()
            },
            NumberOptions {
                maximum_significant_digits: Some(3),
                ..NumberOptions::default()
            },
        ] {
            assert!(!with(options).integer_keys_apply());
        }
    }
}
