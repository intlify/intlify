// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Where a declaration is, for a reader, from the captured bytes.

use std::collections::BTreeMap;
use std::fmt;

use intlify_authoring::{ByteRange, Occurrence, SourceSnapshot};

use crate::sources::CapturedUnit;

/// Where a declaration is, for a reader.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    /// The file below the project root.
    pub path: String,
    /// The line, from 1.
    pub line: usize,
    /// The column in characters, from 1.
    pub column: usize,
    /// The declaration's source text, shortened.
    pub text: String,
}

impl Place {
    /// The place without its text, as `path:line:column`.
    #[must_use]
    pub fn location(&self) -> String {
        format!("{}:{}:{}", self.path, self.line, self.column)
    }
}

impl fmt::Display for Place {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}  {}", self.location(), self.text)
    }
}

/// Turns occurrences into places, from the captured bytes.
pub(crate) struct Places<'a> {
    units: BTreeMap<&'a str, &'a CapturedUnit>,
}

impl<'a> Places<'a> {
    pub(crate) fn new(units: &'a [CapturedUnit]) -> Self {
        Self {
            units: units
                .iter()
                .map(|unit| (unit.snapshot.unit().as_str(), unit))
                .collect(),
        }
    }

    pub(crate) fn of(&self, occurrence: &Occurrence) -> Place {
        self.at(occurrence.source(), Some(occurrence.range()))
    }

    /// The captured path of the unit named `unit`.
    pub(crate) fn path(&self, unit: &str) -> Option<&'a str> {
        self.units.get(unit).map(|captured| captured.path.as_str())
    }

    /// The place of `range` in the unit `source` names, when that unit is
    /// captured as it is; otherwise, or without a range, only the unit's
    /// name, at line 0.
    pub(crate) fn at(&self, source: &SourceSnapshot, range: Option<ByteRange>) -> Place {
        let unit = source.unit().as_str();
        match (self.units.get(unit), range) {
            (Some(captured), Some(range)) if source == &captured.snapshot => {
                place_in(&captured.path, &captured.bytes, range)
            }
            _ => Place {
                path: unit.to_owned(),
                line: 0,
                column: 0,
                text: String::new(),
            },
        }
    }
}

/// The place of `range` in `bytes`, the contents of the file at `path`.
pub(crate) fn place_in(path: &str, bytes: &[u8], range: ByteRange) -> Place {
    let text = String::from_utf8_lossy(bytes);
    let start = (range.start() as usize).min(text.len());
    let end = (range.end() as usize).min(text.len()).max(start);
    let before = &text[..start];
    let line = before.matches('\n').count() + 1;
    let column = before
        .rsplit_once('\n')
        .map_or(before, |(_, last)| last)
        .chars()
        .count()
        + 1;
    let mut excerpt: String = text[start..end].chars().take(48).collect();
    if text[start..end].chars().count() > 48 {
        excerpt.push('…');
    }
    Place {
        path: path.to_owned(),
        line,
        column,
        text: excerpt.replace('\n', "\\n"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn range(start: u64, end: u64) -> ByteRange {
        ByteRange::new(start, end).unwrap()
    }

    #[test]
    fn a_place_counts_lines_and_characters_from_one() {
        let text = "a\nsave.textContent = '保存'\n";
        let start = text.find('\'').unwrap() as u64;
        let place = place_in("src/app.ts", text.as_bytes(), range(start, start + 8));
        assert_eq!(
            place,
            Place {
                path: "src/app.ts".to_owned(),
                line: 2,
                column: 20,
                text: "'保存'".to_owned(),
            }
        );
        assert_eq!(place.to_string(), "src/app.ts:2:20  '保存'");
        assert_eq!(place_in("x", b"abc", range(0, 0)).column, 1);
    }

    #[test]
    fn a_long_declaration_is_shortened_on_one_line() {
        let text = format!("x = `{}\nmore`", "a".repeat(60));
        let place = place_in("src/app.ts", text.as_bytes(), range(4, text.len() as u64));
        assert_eq!(place.text.chars().count(), 49);
        assert!(place.text.ends_with('…'));
        assert!(!place.text.contains('\n'));
    }
}
