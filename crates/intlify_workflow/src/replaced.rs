// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Where a part of a source is once the source was edited.

use std::ops::Range;

use intlify_authoring::ByteRange;
use intlify_authoring_identity::{Replacement, SourceEdit};

use crate::sayings::part;

/// What an edit replaced: the bytes each of its replacements took from the
/// source before the edit, and those it wrote in the source after it, in
/// order.
pub(crate) struct Replaced<'a> {
    pub(crate) edit: &'a SourceEdit,
    took: Vec<Range<u64>>,
    wrote: Vec<Range<u64>>,
}

impl<'a> Replaced<'a> {
    pub(crate) fn by(edit: &'a SourceEdit) -> Self {
        // Replacements are in `before` order, so each one's text starts after
        // every earlier one's, shifted by what they removed and inserted.
        let (mut removed, mut inserted) = (0, 0);
        let (took, wrote) = edit
            .replacements()
            .iter()
            .map(|replacement| {
                let range = replacement.range();
                let length = replacement.text().len() as u64;
                let start = range.start() - removed + inserted;
                removed += range.end() - range.start();
                inserted += length;
                (range.start()..range.end(), start..start + length)
            })
            .unzip();
        Self { edit, took, wrote }
    }

    /// The bytes after the edit that are where `old` was before it: those of
    /// `old` it carried, and what it wrote in place of some, or at an end.
    pub(crate) fn reach(&self, old: ByteRange) -> Range<u64> {
        // The replacements that share a byte with `old` or touch an end.
        let first = self.took.partition_point(|took| took.end < old.start());
        let after = self.took.partition_point(|took| took.start <= old.end());
        let on = first..after;
        let start = on
            .clone()
            .next()
            .filter(|first| self.took[*first].start <= old.start())
            .map_or_else(
                || self.carried(old.start(), first),
                |at| self.wrote[at].start,
            );
        let end = on
            .last()
            .filter(|last| self.took[*last].end >= old.end())
            .map_or_else(|| self.carried(old.end(), after), |at| self.wrote[at].end);
        start..end
    }

    /// The bytes after the edit that may be those of `old`, as many as it has:
    /// from its first one on, and up to its last one, each where the edit left
    /// that one.
    ///
    /// One edit can be told in two ways: `'Small', ` written before `'Large'`
    /// is `Small', '` written after the first quote of it, too.
    pub(crate) fn by_ends(&self, old: ByteRange) -> impl Iterator<Item = Range<u64>> {
        let length = old.end() - old.start();
        let before = self.took.partition_point(|took| took.end <= old.start());
        let next = self.took.get(before);
        let is_left = next.is_none_or(|took| took.start > old.start());
        let start = is_left.then(|| self.carried(old.start(), before));
        let before = self.took.partition_point(|took| took.start < old.end());
        let last = self.took[..before].last();
        let is_left = last.is_none_or(|took| took.end < old.end());
        let end = is_left.then(|| self.carried(old.end(), before));
        let start = start.map(|start| start..start + length);
        let end = end.and_then(|end| Some(end.checked_sub(length)?..end));
        start.into_iter().chain(end)
    }

    /// Where a byte is now that no replacement took, `before` of which come
    /// before it.
    fn carried(&self, byte: u64, before: usize) -> u64 {
        match before.checked_sub(1) {
            Some(last) => byte - self.took[last].end + self.wrote[last].end,
            None => byte,
        }
    }

    /// The lines of the source `before` that the edit changed, and those it
    /// wrote for them, as the bytes of each, in order.
    pub(crate) fn lines(&self, before: &str) -> Vec<(Range<u64>, Range<u64>)> {
        let texts = self.edit.replacements().iter().map(Replacement::text);
        let ranges = self.took.iter().zip(&self.wrote);
        texts
            .zip(ranges)
            .map(|(text, (took, wrote))| {
                // What the line has before the replacement and after it, in
                // both sources.
                let start = part(before, 0, took.start);
                let lead = (start.len() - start.rfind('\n').map_or(0, |at| at + 1)) as u64;
                let ends_line = |text: &str| text.is_empty() || text.ends_with('\n');
                let is_whole = lead == 0 && ends_line(part(before, 0, took.end)) && ends_line(text);
                let rest = part(before, took.end, before.len() as u64);
                let rest = rest.find('\n').map_or(rest.len(), |at| at + 1) as u64;
                let rest = if is_whole { 0 } else { rest };
                let lines = |range: &Range<u64>| range.start - lead..range.end + rest;
                (lines(took), lines(wrote))
            })
            .collect()
    }
}

/// Whether `bytes` share one with `range`, or, when there are none, are
/// between two of it, as where an edit only took bytes.
pub(crate) const fn meets(range: ByteRange, bytes: &Range<u64>) -> bool {
    range.start() < bytes.end && bytes.start < range.end()
}

#[cfg(test)]
mod tests {
    use intlify_authoring_identity::Replacement;

    use super::*;

    fn range(start: u64, end: u64) -> ByteRange {
        ByteRange::new(start, end).unwrap()
    }

    /// The edit that writes each text in place of the bytes before it.
    fn edit(replacements: &[(u64, u64, &str)]) -> SourceEdit {
        let replacements = replacements
            .iter()
            .map(|(start, end, text)| Replacement::new(range(*start, *end), text))
            .collect();
        SourceEdit::new(None, None, replacements)
    }

    /// What is where the bytes 10 to 20 were, once `replacements` were made.
    fn reach(replacements: &[(u64, u64, &str)]) -> Range<u64> {
        Replaced::by(&edit(replacements)).reach(range(10, 20))
    }

    #[test]
    fn a_range_no_replacement_meets_is_carried_by_those_before_it() {
        assert_eq!(reach(&[]), 10..20);
        assert_eq!(reach(&[(0, 2, "12345"), (4, 5, ""), (30, 31, "1")]), 12..22);
    }

    #[test]
    fn a_range_replaced_whole_is_what_was_written_for_it() {
        assert_eq!(reach(&[(0, 0, "12"), (8, 25, "1234567")]), 10..17);
        assert_eq!(reach(&[(10, 20, "")]), 10..10);
    }

    #[test]
    fn a_range_changed_inside_holds_the_change() {
        assert_eq!(reach(&[(12, 13, "1234"), (15, 16, "")]), 10..22);
    }

    #[test]
    fn a_range_replaced_at_one_end_is_what_is_left_of_it_and_what_was_written() {
        assert_eq!(reach(&[(5, 12, "123")]), 5..16);
        assert_eq!(reach(&[(5, 12, "123"), (14, 15, "")]), 5..15);
        assert_eq!(reach(&[(18, 25, "123")]), 10..21);
        assert_eq!(reach(&[(13, 14, "12"), (18, 25, "123")]), 10..22);
    }

    #[test]
    fn what_is_written_at_an_end_of_a_range_is_with_it() {
        assert_eq!(reach(&[(10, 10, "123")]), 10..23);
        assert_eq!(reach(&[(8, 10, "123")]), 8..21);
        assert_eq!(reach(&[(20, 20, "123")]), 10..23);
        assert_eq!(reach(&[(20, 24, "123")]), 10..23);
    }

    #[test]
    fn what_is_written_apart_from_a_range_is_not_with_it() {
        assert_eq!(reach(&[(5, 9, "123")]), 9..19);
        assert_eq!(reach(&[(21, 24, "123")]), 10..20);
    }

    #[test]
    fn a_range_is_as_long_as_it_was_from_each_end_that_is_left() {
        for (replacements, from_start, to_end) in [
            (vec![], Some(10..20), Some(10..20)),
            (
                vec![(0, 2, "12345"), (30, 31, "1")],
                Some(13..23),
                Some(13..23),
            ),
            // Beside it.
            (vec![(10, 10, "123")], Some(13..23), Some(13..23)),
            (vec![(8, 10, "123")], Some(11..21), Some(11..21)),
            (vec![(20, 20, "123")], Some(10..20), Some(10..20)),
            (vec![(4, 5, ""), (20, 24, "1")], Some(9..19), Some(9..19)),
            // In it.
            (vec![(11, 11, "123")], Some(10..20), Some(13..23)),
            (vec![(4, 5, ""), (19, 19, "1")], Some(9..19), Some(10..20)),
            (
                vec![(11, 12, ""), (18, 19, "123")],
                Some(10..20),
                Some(11..21),
            ),
            // One end of it, or both, and all of what is before it.
            (vec![(8, 11, "")], None, Some(7..17)),
            (vec![(10, 11, "123")], None, Some(12..22)),
            (vec![(19, 24, "123")], Some(10..20), None),
            (vec![(19, 20, "123")], Some(10..20), None),
            (vec![(8, 11, ""), (19, 20, "123")], None, None),
            (vec![(5, 25, "123")], None, None),
            (vec![(0, 19, "")], None, None),
        ] {
            let ends = Replaced::by(&edit(&replacements)).by_ends(range(10, 20));
            let of = from_start.into_iter().chain(to_end);
            assert!(ends.eq(of), "{replacements:?}");
        }
    }

    #[test]
    fn bytes_meet_a_range_they_share_one_with() {
        for (start, end, met) in [
            (0, 4, false),
            (0, 5, true),
            (5, 6, true),
            (8, 12, true),
            (9, 12, false),
        ] {
            assert_eq!(meets(range(4, 9), &(start..end)), met, "{start}..{end}");
        }
    }

    #[test]
    fn where_no_byte_is_left_meets_the_range_around_it() {
        for (at, met) in [(4, false), (5, true), (8, true), (9, false)] {
            assert_eq!(meets(range(4, 9), &(at..at)), met, "{at}");
        }
    }

    /// Assert that the lines `replacements` changed of `before` are those of
    /// `changed`, each next to what is there now.
    fn assert_lines(before: &str, replacements: &[(u64, u64, &str)], changed: &[(&str, &str)]) {
        let bytes = |range: Range<u64>| {
            usize::try_from(range.start).unwrap()..usize::try_from(range.end).unwrap()
        };
        let mut after = before.to_owned();
        for (start, end, text) in replacements.iter().rev() {
            after.replace_range(bytes(*start..*end), text);
        }
        let edit = edit(replacements);
        let lines = Replaced::by(&edit).lines(before);
        let lines: Vec<(&str, &str)> = lines
            .into_iter()
            .map(|(was, is)| (&before[bytes(was)], &after[bytes(is)]))
            .collect();
        assert_eq!(lines, changed, "{replacements:?}");
    }

    #[test]
    fn an_edit_changed_the_whole_of_each_line_it_wrote_some_of() {
        for (replacements, changed) in [
            (vec![(3, 4, "X")], vec![("bcd\n", "bXd\n")]),
            (vec![(14, 14, "X")], vec![("ijk", "ijkX")]),
            (vec![(12, 13, "X")], vec![("ijk", "iXk")]),
            (
                vec![(3, 4, "X"), (6, 7, "YY")],
                vec![("bcd\n", "bXd\n"), ("efgh\n", "YYfgh\n")],
            ),
            // Two lines in one, and one in two.
            (vec![(5, 8, "X")], vec![("bcd\nefgh\n", "bcdXgh\n")]),
            (vec![(5, 6, "")], vec![("bcd\nefgh\n", "bcdefgh\n")]),
            (vec![(4, 4, "X\nY")], vec![("bcd\n", "bcX\nYd\n")]),
            (vec![(6, 6, "X\nY")], vec![("efgh\n", "X\nYefgh\n")]),
            (vec![(6, 8, "X\n")], vec![("efgh\n", "X\ngh\n")]),
        ] {
            assert_lines("a\nbcd\nefgh\nijk", &replacements, &changed);
        }
    }

    #[test]
    fn a_line_that_only_came_or_went_has_none_on_the_other_side() {
        for (replacements, changed) in [
            (vec![(2, 2, "X\n")], vec![("", "X\n")]),
            (vec![(2, 6, "")], vec![("bcd\n", "")]),
            (vec![(11, 14, "")], vec![("ijk", "")]),
            (vec![(2, 6, "X\nY\n")], vec![("bcd\n", "X\nY\n")]),
            (
                vec![(0, 0, "X\n"), (6, 11, "")],
                vec![("", "X\n"), ("efgh\n", "")],
            ),
        ] {
            assert_lines("a\nbcd\nefgh\nijk", &replacements, &changed);
        }
    }
}
