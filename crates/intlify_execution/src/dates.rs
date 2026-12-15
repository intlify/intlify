// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! MF2's date/time literal, and the literal values of the date and time
//! options a message checks when it is prepared.
//!
//! A date/time literal is an ISO 8601 date, or a date and time with
//! seconds, up to three fraction digits, and an optional offset, in the
//! form the MF2 specification gives, naming a date that exists. With an
//! offset, it is an instant; without one, a floating date-time, or a
//! floating date when it has no time.

use crate::model::{DateTimeKind, DateTimeValue};
use crate::time_zones::is_time_zone;

const MS_PER_DAY: i64 = 86_400_000;

/// The Date-time `text` is, as MF2's date/time literal, or `None`.
pub(crate) fn date_time_literal(text: &str) -> Option<DateTimeValue> {
    let bytes = text.as_bytes();
    let number = |range: std::ops::Range<usize>| -> Option<i64> {
        let slice = bytes.get(range)?;
        if slice.is_empty() || !slice.iter().all(u8::is_ascii_digit) {
            return None;
        }
        std::str::from_utf8(slice).ok()?.parse().ok()
    };
    if bytes.len() < 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let year = number(0..4)?;
    let month = number(5..7)?;
    let day = number(8..10)?;
    if year == 0 || !(1..=12).contains(&month) || day < 1 || day > days_in_month(year, month) {
        return None;
    }
    let date = days_from_civil(year, month, day) * MS_PER_DAY;
    if bytes.len() == 10 {
        return Some(DateTimeValue {
            kind: DateTimeKind::LocalDate,
            ms: date,
            zone: None,
        });
    }
    if bytes.len() < 19 || bytes[10] != b'T' || bytes[13] != b':' || bytes[16] != b':' {
        return None;
    }
    let (hour, minute, second) = (number(11..13)?, number(14..16)?, number(17..19)?);
    if hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    let mut at = 19;
    let mut millisecond = 0;
    if bytes.get(at) == Some(&b'.') {
        let digits = bytes[at + 1..]
            .iter()
            .take_while(|byte| byte.is_ascii_digit())
            .count();
        if !(1..=3).contains(&digits) {
            return None;
        }
        let fraction = number(at + 1..at + 1 + digits)?;
        millisecond = fraction * 10_i64.pow(3 - u32::try_from(digits).ok()?);
        at += 1 + digits;
    }
    let local = date + ((hour * 60 + minute) * 60 + second) * 1000 + millisecond;
    let rest = &text[at..];
    if rest.is_empty() {
        return Some(DateTimeValue {
            kind: DateTimeKind::LocalDateTime,
            ms: local,
            zone: None,
        });
    }
    let offset = if rest == "Z" {
        0
    } else {
        offset_minutes(rest)?
    };
    Some(DateTimeValue {
        kind: DateTimeKind::Instant,
        ms: local - offset * 60_000,
        zone: Some(if rest == "Z" {
            "UTC".to_owned()
        } else {
            rest.to_owned()
        }),
    })
}

/// The minutes of an offset in the literal's form, `+09:00`, up to
/// `+14:00`, or `None`.
fn offset_minutes(text: &str) -> Option<i64> {
    let bytes = text.as_bytes();
    if bytes.len() != 6 || bytes[3] != b':' || !matches!(bytes[0], b'+' | b'-') {
        return None;
    }
    let digits = |range: std::ops::Range<usize>| -> Option<i64> {
        let slice = &bytes[range];
        slice
            .iter()
            .all(u8::is_ascii_digit)
            .then(|| std::str::from_utf8(slice).ok()?.parse().ok())
            .flatten()
    };
    let (hours, minutes) = (digits(1..3)?, digits(4..6)?);
    if minutes > 59 || hours > 14 || (hours == 14 && minutes != 0) {
        return None;
    }
    let total = hours * 60 + minutes;
    Some(if bytes[0] == b'-' { -total } else { total })
}

/// Whether `text` is a `timeZone` a message may write: `input`, `UTC`, an
/// offset from UTC as RFC 3339 writes it, or an IANA name the build knows.
pub(crate) fn is_time_zone_option(text: &str) -> bool {
    text == "input" || is_numeric_offset(text) || is_time_zone(text)
}

/// Whether `text` is an RFC 3339 numeric offset: a sign, an hour from 00 to
/// 23, a colon, and a minute from 00 to 59.
fn is_numeric_offset(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() == 6
        && matches!(bytes[0], b'+' | b'-')
        && bytes[3] == b':'
        && [1, 2, 4, 5].iter().all(|at| bytes[*at].is_ascii_digit())
        && (bytes[1] - b'0') * 10 + (bytes[2] - b'0') <= 23
        && (bytes[4] - b'0') * 10 + (bytes[5] - b'0') <= 59
}

/// The Unicode calendar identifier `text` is, in lowercase, or `None`: one
/// or more subtags of three to eight ASCII letters and digits. The aliases
/// `islamicc` and `ethiopic-amete-alem` are given as the names `Intl`
/// resolves them to, so a calendar it honours is never reported as ignored.
pub(crate) fn calendar_identifier(text: &str) -> Option<String> {
    let well_formed = text.split('-').all(|subtag| {
        (3..=8).contains(&subtag.len()) && subtag.bytes().all(|b| b.is_ascii_alphanumeric())
    });
    if !well_formed {
        return None;
    }
    Some(match text.to_ascii_lowercase().as_str() {
        "islamicc" => "islamic-civil".to_owned(),
        "ethiopic-amete-alem" => "ethioaa".to_owned(),
        lower => lower.to_owned(),
    })
}

fn is_leap(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        2 if is_leap(year) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// The days from 1970-01-01 to a date of the proleptic Gregorian calendar.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let of_era = year - era * 400;
    let of_year = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
    let of_era_days = of_era * 365 + of_era / 4 - of_era / 100 + of_year;
    era * 146_097 + of_era_days - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    fn value(kind: DateTimeKind, ms: i64, zone: Option<&str>) -> DateTimeValue {
        DateTimeValue {
            kind,
            ms,
            zone: zone.map(str::to_owned),
        }
    }

    #[test]
    fn a_date_is_a_floating_date_at_midnight() {
        assert_eq!(
            date_time_literal("2026-12-14"),
            Some(value(DateTimeKind::LocalDate, 1_797_206_400_000, None))
        );
        assert_eq!(
            date_time_literal("1970-01-01"),
            Some(value(DateTimeKind::LocalDate, 0, None))
        );
    }

    #[test]
    fn a_date_and_time_without_an_offset_is_floating() {
        assert_eq!(
            date_time_literal("2026-12-14T03:04:05.6"),
            Some(value(DateTimeKind::LocalDateTime, 1_797_217_445_600, None))
        );
    }

    #[test]
    fn a_date_and_time_with_an_offset_is_an_instant_in_that_offset() {
        assert_eq!(
            date_time_literal("2026-12-14T03:04:05Z"),
            Some(value(DateTimeKind::Instant, 1_797_217_445_000, Some("UTC")))
        );
        assert_eq!(
            date_time_literal("2026-12-14T12:04:05+09:00"),
            Some(value(
                DateTimeKind::Instant,
                1_797_217_445_000,
                Some("+09:00")
            ))
        );
        assert_eq!(
            date_time_literal("2026-12-13T14:04:05.123-13:00"),
            Some(value(
                DateTimeKind::Instant,
                1_797_217_445_123,
                Some("-13:00")
            ))
        );
    }

    #[test]
    fn what_is_not_the_literal_or_names_no_date_is_refused() {
        for text in [
            "0000-01-01",
            "2026-02-29",
            "1900-02-29",
            "2026-13-01",
            "2026-04-31",
            "2026-1-01",
            "2026-12-14T03:04",
            "2026-12-14T24:00:00",
            "2026-12-14T03:04:05.1234",
            "2026-12-14T03:04:05+15:00",
            "2026-12-14T03:04:05+14:30",
            "2026-12-14T03:04:05z",
            "2026-12-14 03:04:05",
            "03:04:05",
            "",
        ] {
            assert_eq!(date_time_literal(text), None, "{text}");
        }
        assert!(date_time_literal("2024-02-29").is_some());
        assert!(date_time_literal("2000-02-29").is_some());
    }

    #[test]
    fn a_time_zone_option_is_input_utc_an_offset_or_a_known_name() {
        for text in [
            "input",
            "UTC",
            "utc",
            "+09:00",
            "-23:59",
            "Asia/Tokyo",
            "Etc/GMT-14",
        ] {
            assert!(is_time_zone_option(text), "{text}");
        }
        for text in ["Input", "+24:00", "+0900", "Asia/Nowhere", "Z", ""] {
            assert!(!is_time_zone_option(text), "{text}");
        }
    }

    #[test]
    fn a_calendar_is_a_well_formed_identifier_in_lowercase() {
        assert_eq!(calendar_identifier("gregory").as_deref(), Some("gregory"));
        assert_eq!(
            calendar_identifier("Islamic-Umalqura").as_deref(),
            Some("islamic-umalqura")
        );
        for text in ["ab", "abcdefghi", "greg_ory", "", "-greg"] {
            assert_eq!(calendar_identifier(text), None, "{text}");
        }
    }

    #[test]
    fn a_calendar_alias_is_given_as_the_name_intl_resolves_it_to() {
        assert_eq!(
            calendar_identifier("IslamicC").as_deref(),
            Some("islamic-civil")
        );
        assert_eq!(
            calendar_identifier("ethiopic-amete-alem").as_deref(),
            Some("ethioaa")
        );
    }
}
