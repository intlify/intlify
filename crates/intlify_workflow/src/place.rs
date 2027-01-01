// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Where a declaration is, for a reader, from the captured bytes.

use std::borrow::Cow;
use std::cell::OnceCell;
use std::collections::BTreeMap;
use std::fmt::{self, Write as _};
use std::ops::Range;

use intlify_authoring::{ByteRange, Occurrence, SourceSnapshot};

use crate::names::composed;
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

/// Whether `one` and `other`, each a place as `path:line:column`, are the
/// same, however each spells the path. A reader gives a place as an editor or
/// a shell passes it on.
pub(crate) fn is_same(one: &str, other: &str) -> bool {
    composed(one) == composed(other)
}

/// Where a message was that is declared there no more.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Former {
    /// The place, as `path:line:column`.
    pub location: String,
    /// Whether the file is still read, and neither gone nor excluded now.
    pub is_read: bool,
}

impl fmt::Display for Former {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.location)?;
        if !self.is_read {
            f.write_str(", in a file no longer read")?;
        }
        Ok(())
    }
}

/// Turns occurrences into places, from the captured bytes.
pub(crate) struct Places<'a> {
    units: BTreeMap<&'a str, Captured<'a>>,
}

/// A captured unit, and its lines once a place in it was asked for.
struct Captured<'a> {
    unit: &'a CapturedUnit,
    lines: OnceCell<Lines<'a>>,
}

impl<'a> Captured<'a> {
    fn lines(&self) -> &Lines<'a> {
        self.lines.get_or_init(|| Lines::new(&self.unit.bytes))
    }
}

impl<'a> Places<'a> {
    pub(crate) fn new(units: &'a [CapturedUnit]) -> Self {
        Self {
            units: units
                .iter()
                .map(|unit| {
                    let lines = OnceCell::new();
                    (unit.snapshot.unit().as_str(), Captured { unit, lines })
                })
                .collect(),
        }
    }

    pub(crate) fn of(&self, occurrence: &Occurrence) -> Place {
        self.at(occurrence.source(), Some(occurrence.range()))
    }

    /// The captured path of the unit named `unit`.
    pub(crate) fn path(&self, unit: &str) -> Option<&'a str> {
        self.units
            .get(unit)
            .map(|captured| captured.unit.path.as_str())
    }

    /// The place of `range` in the unit `source` names, when that unit is
    /// captured as it is; without a range, its file, at line 0; and the
    /// unit's name, at line 0, when it is not captured.
    pub(crate) fn at(&self, source: &SourceSnapshot, range: Option<ByteRange>) -> Place {
        match (self.captured(source), range) {
            (Some(captured), Some(range)) => captured.lines().place(&captured.unit.path, range),
            (captured, _) => Place {
                path: captured
                    .map_or(source.unit().as_str(), |captured| &captured.unit.path)
                    .to_owned(),
                line: 0,
                column: 0,
                text: String::new(),
            },
        }
    }

    /// The place [`Self::at`] gives, with all of its text, as the source
    /// holds it.
    pub(crate) fn whole(&self, source: &SourceSnapshot, range: ByteRange) -> Place {
        Place {
            text: self.text(source, range).to_owned(),
            ..self.at(source, Some(range))
        }
    }

    /// All of the text of `range` in the unit `source` names, as the source
    /// holds it; empty when that unit is not captured as it is.
    pub(crate) fn text(&self, source: &SourceSnapshot, range: ByteRange) -> &str {
        self.captured(source)
            .map_or("", |captured| captured.lines().text(range))
    }

    /// The unit `source` names, when it is captured as it is.
    fn captured(&self, source: &SourceSnapshot) -> Option<&Captured<'a>> {
        self.units
            .get(source.unit().as_str())
            .filter(|captured| source == &captured.unit.snapshot)
    }
}

/// How many bytes apart the offsets are whose characters are counted ahead.
const STEP: usize = 1024;

/// The most characters of a declaration a place shows.
const SHOWN: usize = 48;

/// The lines of a file, found once, so that the place of each of many
/// offsets is found without reading what comes before it again.
pub(crate) struct Lines<'a> {
    text: Cow<'a, str>,
    /// Where each line starts.
    starts: Vec<usize>,
    /// How many characters come before each [`STEP`]th byte.
    characters: Vec<usize>,
}

impl<'a> Lines<'a> {
    /// The lines of `bytes`, the contents of a file.
    pub(crate) fn new(bytes: &'a [u8]) -> Self {
        Self::of(String::from_utf8_lossy(bytes))
    }

    /// The lines of `text`.
    pub(crate) fn of(text: Cow<'a, str>) -> Self {
        let bytes = text.as_bytes();
        let starts = std::iter::once(0)
            .chain(text.match_indices('\n').map(|(at, _)| at + 1))
            .collect();
        let characters = std::iter::once(0)
            .chain(bytes.chunks(STEP).scan(0, |before, chunk| {
                *before += characters_in(chunk);
                Some(*before)
            }))
            .collect();
        Self {
            text,
            starts,
            characters,
        }
    }

    /// The line and the column of the byte offset `at`, both from 1, the
    /// column counted in characters.
    pub(crate) fn line_and_column(&self, at: usize) -> (usize, usize) {
        let line = self.starts.partition_point(|start| *start <= at);
        let start = self.starts[line - 1];
        (line, self.before(at) - self.before(start) + 1)
    }

    /// How many characters come before the byte offset `at`.
    fn before(&self, at: usize) -> usize {
        let step = at / STEP;
        self.characters[step] + characters_in(&self.text.as_bytes()[step * STEP..at])
    }

    /// The place of `range` in the file, whose path is `path`.
    pub(crate) fn place(&self, path: &str, range: ByteRange) -> Place {
        let (line, column) = self.line_and_column(self.held(range).start);
        Place {
            path: path.to_owned(),
            line,
            column,
            text: excerpt(self.text(range)),
        }
    }

    /// The text of `range`.
    fn text(&self, range: ByteRange) -> &str {
        &self.text[self.held(range)]
    }

    /// The part of `range` that the file has.
    fn held(&self, range: ByteRange) -> Range<usize> {
        let start = offset(range.start()).min(self.text.len());
        start..offset(range.end()).clamp(start, self.text.len())
    }
}

fn offset(at: u64) -> usize {
    usize::try_from(at).unwrap_or(usize::MAX)
}

/// How many characters start in `bytes`, a part of UTF-8 text.
fn characters_in(bytes: &[u8]) -> usize {
    bytes.iter().filter(|byte| (**byte & 0xc0) != 0x80).count()
}

/// The place of `range` in `bytes`, the contents of the file at `path`.
pub(crate) fn place_in(path: &str, bytes: &[u8], range: ByteRange) -> Place {
    Lines::new(bytes).place(path, range)
}

/// What comes after the start of a text of which there is more.
pub(crate) const SHORTENED: char = '…';

/// The start of `text`, as a place shows it: on one line, and with
/// [`SHORTENED`] after it when there is more.
pub(crate) fn excerpt(text: &str) -> String {
    let mut shown: String = text.chars().take(SHOWN).collect();
    if shown.len() < text.len() {
        shown.push(SHORTENED);
    }
    on_one_line(&shown)
}

/// `text` with each line break written as `\n`, as the source spells one,
/// and each other control character as the source would escape it, so that it
/// stays on the line, and in the column, it is shown in.
pub(crate) fn on_one_line(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text.chars().peekable();
    while let Some(ch) = rest.next() {
        match ch {
            // A file with `\r\n` at its line ends reads as one with `\n`.
            '\r' if rest.peek() == Some(&'\n') => {}
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ch if ch.is_control() => {
                let _ = write!(out, "\\x{:02x}", u32::from(ch));
            }
            ch => out.push(ch),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use intlify_authoring::{OwnerIdentity, OwnerKind};
    use intlify_authoring_js::Grammar;

    use super::*;
    use crate::sources::{snapshot_of, unit_of, UnitKind};

    fn range(start: u64, end: u64) -> ByteRange {
        ByteRange::new(start, end).unwrap()
    }

    #[test]
    fn where_a_message_was_says_whether_its_file_is_still_read() {
        let former = |is_read| Former {
            location: "src/user/store.ts:8:19".to_owned(),
            is_read,
        };
        assert_eq!(former(true).to_string(), "src/user/store.ts:8:19");
        assert_eq!(
            former(false).to_string(),
            "src/user/store.ts:8:19, in a file no longer read"
        );
    }

    #[test]
    fn a_place_is_the_same_however_its_path_is_spelled() {
        assert!(is_same("src/caf\u{e9}.ts:2:5", "src/cafe\u{301}.ts:2:5"));
        assert!(!is_same("src/caf\u{e9}.ts:2:5", "src/caf\u{e9}.ts:2:6"));
        assert!(!is_same("src/App.ts:2:5", "src/app.ts:2:5"));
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
        // One that is as long as what is shown is whole.
        let text = "é".repeat(SHOWN);
        let place = place_in("src/app.ts", text.as_bytes(), range(0, text.len() as u64));
        assert_eq!(place.text, text);
    }

    #[test]
    fn each_offset_of_a_long_file_is_placed_as_if_it_were_counted() {
        // Lines of one, two, three and four bytes a character, longer and
        // shorter than a step, and one without a line break at its end.
        let text = format!(
            "{}\n{}\r\n\n{}\n{}",
            "a".repeat(STEP + 1),
            "é日".repeat(STEP),
            "𝒳b".repeat(STEP / 3),
            "end"
        );
        let lines = Lines::of(Cow::Borrowed(&text));
        let (mut line, mut column) = (1, 1);
        for (at, ch) in text.char_indices() {
            assert_eq!(lines.line_and_column(at), (line, column), "{at}");
            (line, column) = if ch == '\n' {
                (line + 1, 1)
            } else {
                (line, column + 1)
            };
        }
        assert_eq!(lines.line_and_column(text.len()), (line, column));
        assert_eq!(Lines::of(Cow::Borrowed("")).line_and_column(0), (1, 1));
    }

    #[test]
    fn many_places_in_one_file_are_found_without_reading_it_for_each() {
        // On one line and on many: read again for each place, either would
        // take minutes.
        for separator in [" ", "\n"] {
            let text = format!("'a'{separator}").repeat(250_000);
            let lines = Lines::of(Cow::Owned(text));
            let started = std::time::Instant::now();
            let mut last = (0, 0);
            for index in 0..250_000 {
                last = lines.line_and_column(index * 4);
            }
            assert!(started.elapsed() < std::time::Duration::from_secs(20));
            let expected = if separator == " " {
                (1, 249_999 * 4 + 1)
            } else {
                (250_000, 1)
            };
            assert_eq!(last, expected);
        }
    }

    #[test]
    fn a_control_character_is_written_as_the_source_escapes_it() {
        for (text, shown) in [
            ("`Four\r\nFive`", "`Four\\nFive`"),
            ("`Four\nFive`", "`Four\\nFive`"),
            ("a\rb\tc", "a\\rb\\tc"),
            ("\u{1b}[31mRed\u{0}\u{9b}", "\\x1b[31mRed\\x00\\x9b"),
            ("日本語 é", "日本語 é"),
        ] {
            assert_eq!(on_one_line(text), shown);
        }
        let place = place_in("src/app.ts", b"`a\r\nb`", range(0, 6));
        assert_eq!(place.text, "`a\\nb`");
    }

    #[test]
    fn a_range_past_the_end_of_a_file_is_what_the_file_has_of_it() {
        let past = place_in("x", b"a\nbc", range(3, 9));
        assert_eq!(past.to_string(), "x:2:2  c");
        let beyond = place_in("x", b"a\nbc", range(7, 9));
        assert_eq!(beyond.to_string(), "x:2:3  ");
    }

    fn unit(path: &str, bytes: &[u8]) -> CapturedUnit {
        let owner = OwnerIdentity::new(OwnerKind::Application, "storefront").unwrap();
        CapturedUnit {
            path: path.to_owned(),
            kind: UnitKind::Script(Grammar::TsModule),
            bytes: bytes.to_vec(),
            snapshot: snapshot_of(&owner, &unit_of(path).unwrap(), Grammar::TsModule, bytes),
        }
    }

    #[test]
    fn a_place_holds_its_text_as_the_source_has_it_when_all_of_it_is_asked_for() {
        let text = format!("x = `{}\n\tmore`", "a".repeat(60));
        let units = [unit("src/app.ts", text.as_bytes())];
        let places = Places::new(&units);
        let (source, range) = (&units[0].snapshot, range(4, text.len() as u64));
        let whole = places.whole(source, range);
        assert_eq!(whole.location(), "src/app.ts:1:5");
        assert_eq!(whole.text, text[4..]);
        assert!(places.at(source, Some(range)).text.ends_with('…'));
    }

    #[test]
    fn all_of_a_text_in_a_unit_that_is_not_captured_is_none() {
        let units = [unit("src/app.ts", b"x = 'Saved'")];
        let places = Places::new(&units);
        for source in [
            unit("src/app.ts", b"x = 'Lost'"),
            unit("src/other.ts", b"x"),
        ] {
            let place = places.whole(&source.snapshot, range(0, 1));
            assert_eq!((place.line, place.text.as_str()), (0, ""));
        }
    }

    #[test]
    fn a_whole_unit_is_named_by_its_file_and_one_not_captured_by_its_name() {
        // A file whose name spells a letter in another way than its unit's.
        let units = [unit("src/cafe\u{301}.ts", b"'a'\n")];
        let places = Places::new(&units);
        let named = |place: Place| (place.location(), place.text);
        let snapshot = &units[0].snapshot;
        assert_eq!(
            named(places.at(snapshot, Some(range(0, 3)))),
            ("src/cafe\u{301}.ts:1:1".to_owned(), "'a'".to_owned())
        );
        assert_eq!(
            named(places.at(snapshot, None)),
            ("src/cafe\u{301}.ts:0:0".to_owned(), String::new())
        );
        // The unit as it was, or another one, has no file here.
        let before = unit("src/cafe\u{301}.ts", b"'b'\n").snapshot;
        assert_eq!(
            named(places.at(&before, Some(range(0, 3)))),
            ("src/caf\u{e9}.ts:0:0".to_owned(), String::new())
        );
    }
}
