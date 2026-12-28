# Functions and their options

A message formats a value with a function, as in `{$count :number}`, and an option says how, as in `{$year :number useGrouping=never}`. A declaration takes the same, as in `.input {$count :integer signDisplay=always}`. [The README](../README.md#numbers-and-plural-forms) shows the functions in use; this page lists every option each takes, and its values. An option or a value that is not here stops the build. Where an option is not written, the first of its values applies, unless its row says otherwise.

A value of letters, digits, `-`, `.`, and `_` is written bare, and any other is quoted: `timeZone=UTC`, `timeZone=|Asia/Tokyo|`. A variable gives an option its value too, as in `minimumFractionDigits=$digits`, but for `select`, `fields`, `dateFields`, `length`, `dateLength`, `precision`, `timePrecision`, and `timeZoneStyle`, which take only a literal.

## Numbers

| Option | Of | Values | What it does |
| --- | --- | --- | --- |
| `select` | `:number`, `:integer` | `plural`, `ordinal`, `exact` | Which form chooses a variant: that of a count (`1 day`, `2 days`), that of a rank (`1st`, `2nd`), or none, so only a number written as a key does. |
| `useGrouping` | `:number`, `:integer`, `:percent`, `:currency` | `auto`, `always`, `min2`, `never` | Whether the digits are in groups, as in `1,000`: as the locale does, always, from `10,000` up, or never, as for a year. |
| `signDisplay` | `:number`, `:integer`, `:percent` | `auto`, `always`, `exceptZero`, `negative`, `never` | When a sign is written: for a negative number, `-0` included; for every number; for every number but zero; for a negative number, but not for `-0`; or never. |
| `minimumIntegerDigits` | `:number`, `:integer`, `:currency` | 1 to 21 | At least so many digits before the decimal separator, with zeros in front: `07` with 2. |
| `minimumFractionDigits` | `:number`, `:percent` | 0 to 99 | At least so many digits after it, with zeros at the end. |
| `maximumFractionDigits` | `:number`, `:percent` | 0 to 99 | At most so many digits after it, rounding the value. Without it, 3 for `:number` and none for `:percent`, or as many as `minimumFractionDigits` where that is more. |
| `minimumSignificantDigits` | `:number`, `:percent`, `:currency` | 1 to 21 | At least so many digits from the first that is not zero, with zeros at the end. Without it, 1 where `maximumSignificantDigits` is written; without either, only the digits on each side of the decimal separator are counted, unless `roundingPriority` is `morePrecision`. |
| `maximumSignificantDigits` | `:number`, `:integer`, `:percent`, `:currency` | 1 to 21 | At most so many digits from the first that is not zero, rounding the value. Without it, 21 where `minimumSignificantDigits` is written. |
| `trailingZeroDisplay` | `:number`, `:percent`, `:currency` | `auto`, `stripIfInteger` | Whether a whole number keeps the zeros the other options ask for after the decimal separator, or loses them. |
| `roundingPriority` | `:number`, `:percent`, `:currency` | `auto`, `morePrecision`, `lessPrecision` | Where both fraction and significant digits are given: which of them counts, the significant ones, those that keep more, or those that keep less. The last two count both even where only one is given, so give both: `morePrecision` with `maximumFractionDigits=2` alone writes all of `1.23456`, as 21 significant digits keep more. |
| `roundingIncrement` | `:number`, `:currency` | 1, 2, 5, 10, 20, 25, 50, 100, 200, 250, 500, 1000, 2000, 2500, 5000 | Rounds the last digits to a multiple of this, as a price to 5 cents. |
| `roundingMode` | `:number`, `:percent`, `:currency` | `halfExpand`, `ceil`, `floor`, `expand`, `trunc`, `halfCeil`, `halfFloor`, `halfTrunc`, `halfEven` | Which way a value is rounded: to the nearest, a half away from zero, without it. |
| `currency` | `:currency` | A code of three letters, such as `EUR` | The currency of a number. Without it, the value is an `Amount`, which holds its own. |
| `currencyDisplay` | `:currency` | `symbol`, `narrowSymbol`, `code`, `name` | How the currency is named, as British English names the US dollar: `US$`, `$`, `USD`, or `US dollars`. |
| `currencySign` | `:currency` | `standard`, `accounting` | A negative amount with a sign, or as the locale's accounts write it, such as `(€5.00)`. |
| `fractionDigits` | `:currency` | `auto`, 0 to 99 | How many digits after the decimal separator: as the currency has, or exactly so many. |
| `add`, `subtract` | `:offset` | 0 to 99 | The number added to the value, or taken from it, before it is written or chooses a variant. Exactly one of the two. |

## Dates and times

`:datetime` writes a date and a time, and names the options of each after it.

| Of `:date` | Of `:time` | Of `:datetime` | Values | What it does |
| --- | --- | --- | --- | --- |
| `fields` |  | `dateFields` | `year-month-day`, `year-month-day-weekday`, `month-day`, `month-day-weekday`, `day-weekday`, `weekday` | Which parts of the date are written. The locale orders them. |
| `length` |  | `dateLength` | `medium`, `long`, `short` | How the month and the weekday are written: in English `Dec` and `Thu`, `December` and `Thursday`, or `12` and `Thu`. |
|  | `precision` | `timePrecision` | `minute`, `hour`, `second` | The smallest part of the time that is written. |
|  | `timeZoneStyle` | `timeZoneStyle` | `short`, `long` | Writes the name of the time zone too, such as `GMT+9` or `Japan Standard Time`. Without it, no name is written. |
|  | `hour12` | `hour12` | `true`, `false` | The hours of a 12-hour or of a 24-hour clock. Without it, as the locale counts them. |
| `timeZone` | `timeZone` | `timeZone` | `UTC`, a name such as `Asia/Tokyo`, an offset such as `+09:00`, or `input` | The time zone an instant is shown in; `input` is that of the value itself. Without it, the Localizer's. |
| `calendar` | `calendar` | `calendar` | A calendar's identifier, such as `japanese` | The calendar the date is counted in. Without it, the locale's. |

## Text

`:string` takes no options of its own. It chooses a variant by the text of the value.

## Every function

`u:dir` says which way the value reads: `auto`, `ltr`, `rtl`, or `inherit`. `u:id` names the placeholder, which changes nothing in the text.
