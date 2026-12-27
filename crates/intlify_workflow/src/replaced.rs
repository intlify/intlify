// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Where a part of a source is once the source was edited.

use std::ops::Range;

use intlify_authoring::ByteRange;
use intlify_authoring_identity::SourceEdit;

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

    /// Where `old` starts after the edit, unless that took a byte of it or wrote
    /// one in it.
    pub(crate) fn kept(&self, old: ByteRange) -> Option<u64> {
        let before = self.took.partition_point(|took| took.end <= old.start());
        let next = self.took.get(before);
        let is_kept = next.is_none_or(|took| old.end() <= took.start);
        is_kept.then(|| self.carried(old.start(), before))
    }

    /// Where a byte is now that no replacement took, `before` of which come
    /// before it.
    fn carried(&self, byte: u64, before: usize) -> u64 {
        match before.checked_sub(1) {
            Some(last) => byte - self.took[last].end + self.wrote[last].end,
            None => byte,
        }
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
    fn a_range_is_kept_where_the_edit_changed_no_byte_of_it() {
        for (replacements, kept) in [
            (vec![], Some(10)),
            (vec![(0, 2, "12345"), (30, 31, "1")], Some(13)),
            // Beside it.
            (vec![(10, 10, "123")], Some(13)),
            (vec![(8, 10, "123")], Some(11)),
            (vec![(20, 20, "123")], Some(10)),
            (vec![(4, 5, ""), (20, 24, "1")], Some(9)),
            // In it, at an end of it, and all of it.
            (vec![(11, 11, "123")], None),
            (vec![(4, 5, ""), (19, 19, "1")], None),
            (vec![(12, 13, "")], None),
            (vec![(8, 11, "")], None),
            (vec![(19, 24, "123")], None),
            (vec![(5, 25, "123")], None),
        ] {
            let start = Replaced::by(&edit(&replacements)).kept(range(10, 20));
            assert_eq!(start, kept, "{replacements:?}");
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
}
