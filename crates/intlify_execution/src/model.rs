// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The prepared form of a message the profile admits.

/// The kind of a parameter, which the source message fixes: by the function
/// the source annotates it with, or by its having none.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    /// A string, which `:string` takes.
    Text,
    /// A finite number, which `:number`, `:integer`, `:percent`, `:offset`,
    /// and `:currency` with a `currency` option take.
    Number,
    /// A string or a finite number, which a placeholder without an
    /// annotation formats by its type.
    TextOrNumber,
    /// An amount of money: a finite number with its currency, which
    /// `:currency` without a `currency` option takes.
    Amount,
    /// A date, a time, or both: an instant or a floating value, which
    /// `:date`, `:time`, and `:datetime` take.
    DateTime,
}

impl Kind {
    /// The kind's name, as generated code and messages spell it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Number => "number",
            Self::TextOrNumber => "text-or-number",
            Self::Amount => "amount",
            Self::DateTime => "date-time",
        }
    }

    /// What a source message takes for a parameter of this kind, as a
    /// failure names it.
    #[must_use]
    pub const fn noun(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Number => "a number",
            Self::TextOrNumber => "text or a number",
            Self::Amount => "an amount",
            Self::DateTime => "a date or a time",
        }
    }
}

/// A message the profile admits, ready for a target to generate code from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prepared {
    /// The kind of each parameter, in canonical parameter order.
    pub kinds: Vec<Kind>,
    /// Each literal an expression reads, as the function applied to it
    /// takes it.
    pub literals: Vec<Literal>,
    /// Each declaration, in source order. A target evaluates one when an
    /// expression first reads it, and at most once per call.
    pub declarations: Vec<Declaration>,
    /// What the message formats to.
    pub body: Body,
}

impl Prepared {
    /// The slot of the parameter whose value `operand` reads, directly or
    /// through declarations, or `None` when it reads a literal.
    #[must_use]
    pub fn slot_of(&self, operand: Operand) -> Option<usize> {
        let mut operand = operand;
        loop {
            match operand {
                Operand::Parameter(slot) => return Some(slot),
                Operand::Declared(index) => operand = self.declarations[index].operand,
                Operand::Literal(_) => return None,
            }
        }
    }
}

/// What an expression's operand reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Operand {
    /// The call's value of the parameter in this slot.
    Parameter(usize),
    /// The value of the declaration at this position, which reads an
    /// earlier one, a parameter, or a literal.
    Declared(usize),
    /// The literal at this position.
    Literal(usize),
}

/// A literal operand, as the function applied to it takes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Literal {
    /// Text, already decoded: the operand of `:string` or of an expression
    /// without a function.
    Text(String),
    /// A finite number, written as MF2's number literal: the operand of a
    /// numeric function.
    Number(String),
    /// A date, a time, or both, read from MF2's date/time literal: the
    /// operand of a date and time function.
    DateTime(DateTimeValue),
}

/// A Date-time value: an instant, or a floating date-time, date, or time.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DateTimeValue {
    /// Which kind of value it is.
    pub kind: DateTimeKind,
    /// For an instant, the milliseconds since the epoch; for a floating
    /// value, those of its fields read as UTC, with 00:00:00 for a date and
    /// 1970-01-01 for a time.
    pub ms: i64,
    /// The time zone an instant carries, as an offset such as `+09:00`, or
    /// `UTC`; none for a floating value.
    pub zone: Option<String>,
}

/// The kinds of a Date-time value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DateTimeKind {
    /// A point on the time line.
    Instant,
    /// A floating date and time.
    LocalDateTime,
    /// A floating date.
    LocalDate,
    /// A floating time.
    LocalTime,
}

impl DateTimeKind {
    /// The number the generated code and the binding give the kind.
    #[must_use]
    pub const fn code(self) -> u8 {
        match self {
            Self::Instant => 0,
            Self::LocalDateTime => 1,
            Self::LocalDate => 2,
            Self::LocalTime => 3,
        }
    }
}

/// One `.input` or `.local` declaration: the expression its variable
/// resolves to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Declaration {
    /// What the expression reads.
    pub operand: Operand,
    /// The function and options the expression applies, when it is
    /// annotated. Without one, the declaration only renames its operand.
    pub function: Option<Format>,
    /// The options of its value a call gives. When there are any, a target
    /// resolves them where it evaluates the declaration, and every
    /// expression that reads its value takes them from there.
    pub runtime: RuntimeOptions,
}

/// The options of an expression's value that a call gives through
/// variables, resolved at each call when the expression's operand has a
/// value.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct RuntimeOptions {
    /// The declaration whose resolved options the value it annotates
    /// carries, if any.
    pub inherited: Option<usize>,
    /// The inherited options the expression does not take: those its own
    /// annotation sets with a literal, and those `:integer` does not take.
    pub dropped: Vec<OptionName>,
    /// The options the expression's own annotation reads from variables, in
    /// source order.
    pub own: Vec<VariableOption>,
}

impl RuntimeOptions {
    /// Whether the value has no options a call gives.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.inherited.is_none() && self.own.is_empty()
    }
}

/// An option a variable sets: the value of a parameter, or of a
/// declaration, which is read only when the expression's operand has a
/// value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct VariableOption {
    /// The option.
    pub option: OptionName,
    /// What the option reads: a parameter or a declaration, never a literal,
    /// which sets the option when the message is prepared.
    pub operand: Operand,
}

/// An option a variable may set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum OptionName {
    /// `minimumIntegerDigits`.
    MinimumIntegerDigits,
    /// `minimumFractionDigits`.
    MinimumFractionDigits,
    /// `maximumFractionDigits`.
    MaximumFractionDigits,
    /// `minimumSignificantDigits`.
    MinimumSignificantDigits,
    /// `maximumSignificantDigits`.
    MaximumSignificantDigits,
    /// `useGrouping`.
    UseGrouping,
    /// `signDisplay`.
    SignDisplay,
    /// `trailingZeroDisplay`.
    TrailingZeroDisplay,
    /// `roundingPriority`.
    RoundingPriority,
    /// `roundingIncrement`.
    RoundingIncrement,
    /// `roundingMode`.
    RoundingMode,
    /// `add` of `:offset`.
    Add,
    /// `subtract` of `:offset`.
    Subtract,
    /// `currency` of `:currency`.
    Currency,
    /// `currencySign`.
    CurrencySign,
    /// `currencyDisplay`.
    CurrencyDisplay,
    /// `fractionDigits` of `:currency`.
    FractionDigits,
    /// `timeZone` of the date and time functions.
    TimeZone,
    /// `hour12` of `:time` and `:datetime`.
    Hour12,
    /// `calendar` of the date and time functions.
    Calendar,
    /// `u:dir`.
    Direction,
    /// `u:id`.
    Id,
}

impl OptionName {
    /// Every option a variable may set.
    pub const ALL: [Self; 22] = [
        Self::MinimumIntegerDigits,
        Self::MinimumFractionDigits,
        Self::MaximumFractionDigits,
        Self::MinimumSignificantDigits,
        Self::MaximumSignificantDigits,
        Self::UseGrouping,
        Self::SignDisplay,
        Self::TrailingZeroDisplay,
        Self::RoundingPriority,
        Self::RoundingIncrement,
        Self::RoundingMode,
        Self::Add,
        Self::Subtract,
        Self::Currency,
        Self::CurrencySign,
        Self::CurrencyDisplay,
        Self::FractionDigits,
        Self::TimeZone,
        Self::Hour12,
        Self::Calendar,
        Self::Direction,
        Self::Id,
    ];

    /// The option's name, as MF2 and `Intl` spell it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MinimumIntegerDigits => "minimumIntegerDigits",
            Self::MinimumFractionDigits => "minimumFractionDigits",
            Self::MaximumFractionDigits => "maximumFractionDigits",
            Self::MinimumSignificantDigits => "minimumSignificantDigits",
            Self::MaximumSignificantDigits => "maximumSignificantDigits",
            Self::UseGrouping => "useGrouping",
            Self::SignDisplay => "signDisplay",
            Self::TrailingZeroDisplay => "trailingZeroDisplay",
            Self::RoundingPriority => "roundingPriority",
            Self::RoundingIncrement => "roundingIncrement",
            Self::RoundingMode => "roundingMode",
            Self::Add => "add",
            Self::Subtract => "subtract",
            Self::Currency => "currency",
            Self::CurrencySign => "currencySign",
            Self::CurrencyDisplay => "currencyDisplay",
            Self::FractionDigits => "fractionDigits",
            Self::TimeZone => "timeZone",
            Self::Hour12 => "hour12",
            Self::Calendar => "calendar",
            Self::Direction => "u:dir",
            Self::Id => "u:id",
        }
    }

    /// The option named `name`, if a variable may set it.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|option| option.as_str() == name)
    }

    /// Whether setting the option keeps integer keys from matching.
    #[must_use]
    pub const fn keeps_integer_keys_from_matching(self) -> bool {
        matches!(
            self,
            Self::MinimumIntegerDigits
                | Self::MinimumFractionDigits
                | Self::MinimumSignificantDigits
                | Self::MaximumSignificantDigits
        )
    }
}

/// A function an expression applies, which also says how its value is
/// formatted and selected on.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Format {
    /// `:string`: text, formatted as it is and selected on by string keys.
    Text,
    /// `:number` or `:integer`, with its options.
    Number(NumberFormat),
    /// `:date`, `:time`, or `:datetime`, with its options.
    DateTime(DateTimeFormat),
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

/// One selector of a message: the value it selects on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selector {
    /// The declaration whose value is selected on.
    pub declaration: usize,
    /// The function and options the value resolved through.
    pub format: Format,
    /// The declaration whose resolved options the value carries, if a call
    /// gives any.
    pub runtime: Option<usize>,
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
    /// A key of a `:string` selector, in NFC, which matches a value that is
    /// the same text in NFC.
    Text(String),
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
    /// A placeholder, whose value is formatted into the text.
    Placeholder(Placeholder),
    /// Markup, which text output omits and parts output lists.
    Markup(Markup),
}

/// A markup part: its form, its name, and the options it resolves, `u:id`
/// left out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Markup {
    /// Open, close, or standalone.
    pub form: MarkupForm,
    /// The name, as the message writes it.
    pub name: String,
    /// The options, in source order.
    pub options: Vec<MarkupOption>,
}

/// Which side of a markup pair a part is, or a standalone markup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkupForm {
    /// `{#name}`.
    Open,
    /// `{/name}`.
    Close,
    /// `{#name/}`.
    Standalone,
}

/// One option of markup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkupOption {
    /// The option's name.
    pub name: String,
    /// Its value.
    pub value: MarkupValue,
}

/// The value of a markup option: a literal, which is text, or what a
/// variable reads, whose value has to be text or a number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MarkupValue {
    /// A literal, as text.
    Literal(String),
    /// A parameter or a declaration, read when the markup resolves.
    Variable(Operand),
}

/// A placeholder: an expression whose value is formatted into the text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placeholder {
    /// What the expression reads.
    pub operand: Operand,
    /// What the placeholder shows between braces when its value fails: the
    /// variable its operand names, as written, such as `$name`, or its
    /// literal operand between bars, such as `|42|`.
    pub source: String,
    /// The isolate the value is shown in.
    pub isolation: Isolation,
    /// How the value is formatted.
    pub format: Formatting,
    /// Whether the placeholder's own annotation applies the format's
    /// function, rather than a declaration it reads or the parameter's
    /// kind.
    pub annotated: bool,
    /// The options of its value a call gives.
    pub runtime: RuntimeOptions,
}

/// The isolate a placeholder shows its value in: the one `u:dir` names, or
/// first-strong isolation when it names none or `auto` or `inherit`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Isolation {
    /// U+2068 FIRST STRONG ISOLATE.
    #[default]
    FirstStrong,
    /// U+2066 LEFT-TO-RIGHT ISOLATE, for `u:dir=ltr`.
    LeftToRight,
    /// U+2067 RIGHT-TO-LEFT ISOLATE, for `u:dir=rtl`.
    RightToLeft,
}

/// How a placeholder formats its value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Formatting {
    /// As text, inserted as it is.
    Text,
    /// By the value's type: text as it is, and a number as
    /// [`NumberFormat::unannotated`] writes it. A parameter the source leaves
    /// unannotated formats so.
    ByType,
    /// As a number in this format.
    Number(NumberFormat),
    /// As a date, a time, or both, in this format.
    DateTime(DateTimeFormat),
}

/// A date and time function and its options.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DateTimeFormat {
    /// The function.
    pub function: DateFunction,
    /// Its literal options, composed with the override options of the value
    /// it annotates.
    pub options: DateTimeOptions,
}

/// The date and time functions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DateFunction {
    /// `:date`: a date.
    Date,
    /// `:time`: a time.
    Time,
    /// `:datetime`: a date and a time.
    DateTime,
}

impl DateFunction {
    /// The function's name, without the colon.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Date => "date",
            Self::Time => "time",
            Self::DateTime => "datetime",
        }
    }

    /// Whether the function shows a date.
    #[must_use]
    pub const fn shows_date(self) -> bool {
        !matches!(self, Self::Time)
    }

    /// Whether the function shows a time.
    #[must_use]
    pub const fn shows_time(self) -> bool {
        !matches!(self, Self::Date)
    }
}

/// The options of a date and time function, as literals. `None` keeps MF2's
/// default.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct DateTimeOptions {
    /// `fields` of `:date`, or `dateFields` of `:datetime`.
    pub fields: Option<DateFields>,
    /// `length` of `:date`, or `dateLength` of `:datetime`.
    pub length: Option<DateLength>,
    /// `precision` of `:time`, or `timePrecision` of `:datetime`.
    pub precision: Option<TimePrecision>,
    /// `timeZoneStyle` of `:time` and `:datetime`.
    pub time_zone_style: Option<TimeZoneStyle>,
    /// `timeZone`: `input`, `UTC`, an offset, or an IANA name.
    pub time_zone: Option<String>,
    /// `hour12` of `:time` and `:datetime`.
    pub hour12: Option<bool>,
    /// `calendar`: a Unicode calendar identifier.
    pub calendar: Option<String>,
}

/// The fields a date shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DateFields {
    /// `weekday`.
    Weekday,
    /// `day-weekday`.
    DayWeekday,
    /// `month-day`.
    MonthDay,
    /// `month-day-weekday`.
    MonthDayWeekday,
    /// `year-month-day`, the default.
    YearMonthDay,
    /// `year-month-day-weekday`.
    YearMonthDayWeekday,
}

impl DateFields {
    /// Every value.
    pub const ALL: [Self; 6] = [
        Self::Weekday,
        Self::DayWeekday,
        Self::MonthDay,
        Self::MonthDayWeekday,
        Self::YearMonthDay,
        Self::YearMonthDayWeekday,
    ];

    /// The option value.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Weekday => "weekday",
            Self::DayWeekday => "day-weekday",
            Self::MonthDay => "month-day",
            Self::MonthDayWeekday => "month-day-weekday",
            Self::YearMonthDay => "year-month-day",
            Self::YearMonthDayWeekday => "year-month-day-weekday",
        }
    }
}

/// The length of a date.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DateLength {
    /// `long`.
    Long,
    /// `medium`, the default.
    Medium,
    /// `short`.
    Short,
}

impl DateLength {
    /// Every value.
    pub const ALL: [Self; 3] = [Self::Long, Self::Medium, Self::Short];

    /// The option value.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Long => "long",
            Self::Medium => "medium",
            Self::Short => "short",
        }
    }
}

/// The precision of a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TimePrecision {
    /// `hour`.
    Hour,
    /// `minute`, the default.
    Minute,
    /// `second`.
    Second,
}

impl TimePrecision {
    /// Every value.
    pub const ALL: [Self; 3] = [Self::Hour, Self::Minute, Self::Second];

    /// The option value.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Hour => "hour",
            Self::Minute => "minute",
            Self::Second => "second",
        }
    }
}

/// How a time zone is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TimeZoneStyle {
    /// `long`.
    Long,
    /// `short`.
    Short,
}

impl TimeZoneStyle {
    /// Every value.
    pub const ALL: [Self; 2] = [Self::Long, Self::Short];

    /// The option value.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Long => "long",
            Self::Short => "short",
        }
    }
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
    /// `:number` with no options, how a placeholder without an annotation
    /// formats a parameter the source fixes as a number.
    #[must_use]
    pub fn plain() -> Self {
        Self {
            function: Function::Number,
            options: NumberOptions::default(),
        }
    }

    /// `:number` with `useGrouping=never`, how a placeholder formats a
    /// number given for a parameter the source leaves unannotated: without
    /// grouping, so a year or an identifier reads as written, in the
    /// locale's digits and with its decimal separator.
    #[must_use]
    pub fn unannotated() -> Self {
        Self {
            function: Function::Number,
            options: NumberOptions {
                use_grouping: Some(Grouping::Never),
                ..NumberOptions::default()
            },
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
    /// `:integer`: the value rounded to the nearest integer, a value
    /// halfway between two integers away from zero.
    Integer,
    /// `:percent`: the value a hundred times over, as a percent, which
    /// selects by plural rules on that value.
    Percent,
    /// `:offset`: the value with a small integer added or subtracted.
    Offset,
    /// `:currency`: an amount, or a number in the currency an option names.
    Currency,
}

impl Function {
    /// The function's name, without the colon.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Number => "number",
            Self::Integer => "integer",
            Self::Percent => "percent",
            Self::Offset => "offset",
            Self::Currency => "currency",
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
    /// `trailingZeroDisplay`.
    pub trailing_zero_display: Option<TrailingZeroDisplay>,
    /// `roundingPriority`.
    pub rounding_priority: Option<RoundingPriority>,
    /// `roundingIncrement`, one of [`ROUNDING_INCREMENTS`].
    pub rounding_increment: Option<u16>,
    /// `roundingMode`.
    pub rounding_mode: Option<RoundingMode>,
    /// A literal `add` or `subtract` of `:offset`. It is applied to the
    /// value where `:offset` annotates it, and is not carried to later
    /// annotations.
    pub offset: Option<Offset>,
    /// `currency`: an ISO 4217 code of three letters, in capitals.
    pub currency: Option<String>,
    /// `currencySign`.
    pub currency_sign: Option<CurrencySign>,
    /// `currencyDisplay`.
    pub currency_display: Option<CurrencyDisplay>,
    /// `fractionDigits` of `:currency`: the currency's own, or this many.
    pub fraction_digits: Option<FractionDigits>,
}

impl NumberOptions {
    /// The minimum and maximum fraction digits `function` formats with under
    /// these options: `:integer` none beyond the minimum, and `:currency`
    /// both from its `fractionDigits`, or the currency's own for `auto`, in
    /// place of those it took from the value it annotates.
    #[must_use]
    pub const fn fraction_bounds(&self, function: Function) -> (Option<u8>, Option<u8>) {
        match (function, self.fraction_digits) {
            (Function::Integer, _) => (self.minimum_fraction_digits, Some(0)),
            (Function::Currency, Some(FractionDigits::Digits(digits))) => {
                (Some(digits), Some(digits))
            }
            (Function::Currency, Some(FractionDigits::Auto)) => (None, None),
            _ => (self.minimum_fraction_digits, self.maximum_fraction_digits),
        }
    }
}

/// The `currencySign` option.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CurrencySign {
    /// `standard`: a minus sign for a negative amount.
    Standard,
    /// `accounting`: the locale's accounting form, such as parentheses.
    Accounting,
}

impl CurrencySign {
    /// Every value.
    pub const ALL: [Self; 2] = [Self::Standard, Self::Accounting];

    /// The option value.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::Accounting => "accounting",
        }
    }
}

/// The `currencyDisplay` option, but for `never`, which the Web targets do
/// not represent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CurrencyDisplay {
    /// `symbol`: the currency's symbol, the default.
    Symbol,
    /// `narrowSymbol`: its narrow symbol.
    NarrowSymbol,
    /// `code`: its code.
    Code,
    /// `name`: its name.
    Name,
}

impl CurrencyDisplay {
    /// Every value.
    pub const ALL: [Self; 4] = [Self::Symbol, Self::NarrowSymbol, Self::Code, Self::Name];

    /// The option value.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Symbol => "symbol",
            Self::NarrowSymbol => "narrowSymbol",
            Self::Code => "code",
            Self::Name => "name",
        }
    }
}

/// A literal `add` or `subtract` of `:offset`, by how much: subtracting
/// zero keeps a negative zero negative, as adding zero does not.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Offset {
    /// `add`: adds this amount.
    Add(u8),
    /// `subtract`: subtracts this amount.
    Subtract(u8),
}

/// The `fractionDigits` option of `:currency`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FractionDigits {
    /// `auto`: the digits the currency uses.
    Auto,
    /// Exactly this many digits.
    Digits(u8),
}

/// The values `roundingIncrement` takes.
pub const ROUNDING_INCREMENTS: [u16; 15] = [
    1, 2, 5, 10, 20, 25, 50, 100, 200, 250, 500, 1000, 2000, 2500, 5000,
];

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

/// The `trailingZeroDisplay` option.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TrailingZeroDisplay {
    /// `auto`: the fraction digits the other options ask for.
    Auto,
    /// `stripIfInteger`: no fraction digits for a value that has none.
    StripIfInteger,
}

impl TrailingZeroDisplay {
    /// Every value.
    pub const ALL: [Self; 2] = [Self::Auto, Self::StripIfInteger];

    /// The option value.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::StripIfInteger => "stripIfInteger",
        }
    }
}

/// The `roundingPriority` option.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RoundingPriority {
    /// `auto`: significant digits when they are set, fraction digits
    /// otherwise.
    Auto,
    /// `morePrecision`: whichever of the two keeps more digits.
    MorePrecision,
    /// `lessPrecision`: whichever of the two keeps fewer digits.
    LessPrecision,
}

impl RoundingPriority {
    /// Every value.
    pub const ALL: [Self; 3] = [Self::Auto, Self::MorePrecision, Self::LessPrecision];

    /// The option value.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::MorePrecision => "morePrecision",
            Self::LessPrecision => "lessPrecision",
        }
    }
}

/// The `roundingMode` option.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RoundingMode {
    /// `ceil`: toward positive infinity.
    Ceil,
    /// `floor`: toward negative infinity.
    Floor,
    /// `expand`: away from zero.
    Expand,
    /// `trunc`: toward zero.
    Trunc,
    /// `halfCeil`: to the nearest, ties toward positive infinity.
    HalfCeil,
    /// `halfFloor`: to the nearest, ties toward negative infinity.
    HalfFloor,
    /// `halfExpand`: to the nearest, ties away from zero, the default.
    HalfExpand,
    /// `halfTrunc`: to the nearest, ties toward zero.
    HalfTrunc,
    /// `halfEven`: to the nearest, ties to an even digit.
    HalfEven,
}

impl RoundingMode {
    /// Every value.
    pub const ALL: [Self; 9] = [
        Self::Ceil,
        Self::Floor,
        Self::Expand,
        Self::Trunc,
        Self::HalfCeil,
        Self::HalfFloor,
        Self::HalfExpand,
        Self::HalfTrunc,
        Self::HalfEven,
    ];

    /// The option value.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ceil => "ceil",
            Self::Floor => "floor",
            Self::Expand => "expand",
            Self::Trunc => "trunc",
            Self::HalfCeil => "halfCeil",
            Self::HalfFloor => "halfFloor",
            Self::HalfExpand => "halfExpand",
            Self::HalfTrunc => "halfTrunc",
            Self::HalfEven => "halfEven",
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
            [
                Kind::Text.as_str(),
                Kind::Number.as_str(),
                Kind::TextOrNumber.as_str()
            ],
            ["text", "number", "text-or-number"]
        );
        assert_eq!(
            [
                Function::Number.as_str(),
                Function::Integer.as_str(),
                Function::Percent.as_str(),
                Function::Offset.as_str()
            ],
            ["number", "integer", "percent", "offset"]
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
    fn an_unannotated_number_differs_from_plain_number_only_in_grouping() {
        let unannotated = NumberFormat::unannotated();
        assert_eq!(unannotated.function, Function::Number);
        assert_eq!(
            unannotated.options,
            NumberOptions {
                use_grouping: Some(Grouping::Never),
                ..NumberOptions::default()
            }
        );
        assert_ne!(unannotated, NumberFormat::plain());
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

    #[test]
    fn fraction_bounds_are_those_the_function_formats_with() {
        let options = NumberOptions {
            minimum_fraction_digits: Some(1),
            maximum_fraction_digits: Some(3),
            ..NumberOptions::default()
        };
        assert_eq!(
            options.fraction_bounds(Function::Number),
            (Some(1), Some(3))
        );
        assert_eq!(
            options.fraction_bounds(Function::Integer),
            (Some(1), Some(0))
        );
        assert_eq!(
            options.fraction_bounds(Function::Currency),
            (Some(1), Some(3))
        );
        let digits = |fraction_digits| NumberOptions {
            fraction_digits: Some(fraction_digits),
            ..options.clone()
        };
        assert_eq!(
            digits(FractionDigits::Digits(2)).fraction_bounds(Function::Currency),
            (Some(2), Some(2))
        );
        assert_eq!(
            digits(FractionDigits::Auto).fraction_bounds(Function::Currency),
            (None, None)
        );
    }
}
