// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The `intlify-continuity-edit-replay` verifier profile, revision `0`.
//!
//! A source edit is evidence of continuity only through a verifier. This
//! profile checks two things, and both are required: replaying the edit over
//! the exact before bytes gives exactly the after bytes, and a declaration's
//! range is carried across the edit by rules that leave no room for a guess.
//!
//! A replacement entirely before a range shifts it by the change in length.
//! One entirely after leaves it alone. One strictly inside moves only its
//! end. One that only meets an end leaves the range's bytes as they were,
//! but its text could belong to the range or to its neighbour. One that
//! crosses an end, or meets one while another changes the inside, makes the
//! range's fate unreadable, and one that covers the whole range replaces it.
//! The edit alone never shows which current declaration a met or replaced
//! range became: replacing a literal's quotes and inserting a new message
//! right beside one look the same. Whether such a range continues is the
//! place rule's question, which also compares the declarations' meaning.

use intlify_authoring::{ByteRange, VersionedIdentity};

use super::sources::RetainedSources;
use crate::registry::{ContinuationBasis, SourceEdit};

/// The identity of the one verifier profile this crate implements.
pub const EDIT_REPLAY_PROFILE: &str = "intlify-continuity-edit-replay";

/// The revision of [`EDIT_REPLAY_PROFILE`] this crate implements.
pub const EDIT_REPLAY_REVISION: &str = "0";

/// Return whether a `verified-edit` names the profile this crate implements.
#[must_use]
pub fn is_edit_replay_profile(profile: &VersionedIdentity) -> bool {
    profile.identity().as_str() == EDIT_REPLAY_PROFILE
        && profile.revision().as_str() == EDIT_REPLAY_REVISION
}

/// The basis a continuation one edit carries records: that edit alone, as
/// the change list this profile checks.
pub(crate) fn carried_by(edit: &SourceEdit) -> ContinuationBasis {
    ContinuationBasis::verified_edit(
        VersionedIdentity::literal(EDIT_REPLAY_PROFILE, EDIT_REPLAY_REVISION),
        vec![edit.clone()],
    )
}

/// What one edit does to one range of its before bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RangeFate {
    /// The range survives intact, at this range of the after bytes.
    Moved(ByteRange),
    /// Replacements meet the range only at its ends. Its bytes survive at
    /// this range of the after bytes, but the edit does not show whether
    /// text put at an end belongs to it.
    Bordered(ByteRange),
    /// A replacement crosses one of the range's ends, or one meets an end
    /// while another changes the range inside.
    Touched,
    /// One replacement replaces the whole range.
    Replaced {
        /// The before range that replacement replaces.
        replaced: ByteRange,
        /// Its text, as a range of the after bytes.
        text: ByteRange,
    },
}

/// Carry one range of the before bytes across an edit.
#[must_use]
pub fn fate(edit: &SourceEdit, range: ByteRange) -> RangeFate {
    let (start, end) = (range.start(), range.end());
    let mut shift: i128 = 0;
    let mut inner: i128 = 0;
    let (mut inside, mut bordered) = (false, false);
    for replacement in edit.replacements() {
        let (from, to) = (replacement.range().start(), replacement.range().end());
        let length = replacement.text().len() as i128;
        let delta = length - i128::from(to - from);
        if to < start || (from == to && from == start) || (from < to && to == start) {
            // Before the range. An insertion at its start, or a replacement
            // ending there, meets the range: its text could belong to the
            // range or to its neighbour.
            bordered |= to == start;
            shift += delta;
        } else if from >= end {
            // After it, meeting it when it starts at its end.
            bordered |= from == end;
        } else if start < from && to < end {
            inside = true;
            inner += delta;
        } else if from <= start && end <= to {
            // Replacements before this one keep its text at or after zero.
            let text_start = u64::try_from(i128::from(from) + shift).unwrap_or(0);
            let text_end = text_start + replacement.text().len() as u64;
            return ByteRange::new(text_start, text_end).map_or(RangeFate::Touched, |text| {
                RangeFate::Replaced {
                    replaced: replacement.range(),
                    text,
                }
            });
        } else {
            return RangeFate::Touched;
        }
    }
    if bordered && inside {
        return RangeFate::Touched;
    }
    // Replacements before the range keep its start at or after zero, and the
    // ones inside keep its end at or after its start, so both conversions hold
    // for any edit that validated.
    let moved_start = u64::try_from(i128::from(start) + shift).unwrap_or(0);
    let moved_end = u64::try_from(i128::from(end) + shift + inner).unwrap_or(0);
    ByteRange::new(moved_start, moved_end).map_or(RangeFate::Touched, |moved| {
        if bordered {
            RangeFate::Bordered(moved)
        } else {
            RangeFate::Moved(moved)
        }
    })
}

/// The text, as a range of the after bytes, of each replacement that meets
/// one range of the before bytes: one that shares a byte with it or touches
/// one of its ends.
#[must_use]
pub fn texts_meeting(edit: &SourceEdit, range: ByteRange) -> Vec<ByteRange> {
    let mut offset: i128 = 0;
    let mut texts = Vec::new();
    for replacement in edit.replacements() {
        let (from, to) = (replacement.range().start(), replacement.range().end());
        let length = replacement.text().len() as i128;
        if meets(replacement.range(), range) {
            // Replacements before this one keep its text at or after zero.
            let text_start = u64::try_from(i128::from(from) + offset).unwrap_or(0);
            if let Ok(text) = ByteRange::new(text_start, text_start + length as u64) {
                texts.push(text);
            }
        }
        offset += length - i128::from(to - from);
    }
    texts
}

/// Whether two ranges share a byte or touch at an end.
#[must_use]
pub const fn meets(left: ByteRange, right: ByteRange) -> bool {
    left.start() <= right.end() && right.start() <= left.end()
}

/// Return whether a range of the after bytes lies entirely inside text the
/// edit inserted.
///
/// An absent before is an empty buffer, so all of a new unit's text is
/// inserted.
#[must_use]
pub fn inserted(edit: &SourceEdit, range: ByteRange) -> bool {
    let mut offset: i128 = 0;
    for replacement in edit.replacements() {
        let (from, to) = (replacement.range().start(), replacement.range().end());
        let length = replacement.text().len() as i128;
        let text_start = i128::from(from) + offset;
        let text_end = text_start + length;
        if length > 0
            && text_start <= i128::from(range.start())
            && i128::from(range.end()) <= text_end
        {
            return true;
        }
        offset += length - i128::from(to - from);
    }
    false
}

/// Why replaying an edit did not reproduce its after bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplayGap {
    /// The bytes of a snapshot the edit names were not retained.
    SourceUnavailable,
    /// Replaying the edit gives other bytes than the after snapshot names.
    Mismatch,
}

/// Replay an edit over its retained before bytes and compare the result with
/// its retained after bytes.
pub fn replay(edit: &SourceEdit, sources: &RetainedSources<'_>) -> Result<(), ReplayGap> {
    let side = |snapshot: Option<&intlify_authoring::SourceSnapshot>| match snapshot {
        None => Ok(&[][..]),
        Some(snapshot) => sources.bytes(snapshot).ok_or(ReplayGap::SourceUnavailable),
    };
    let before = side(edit.before())?;
    let after = side(edit.after())?;
    let mut result = Vec::with_capacity(after.len());
    let mut position = 0_usize;
    for replacement in edit.replacements() {
        let (from, to) = (
            usize::try_from(replacement.range().start()).map_err(|_| ReplayGap::Mismatch)?,
            usize::try_from(replacement.range().end()).map_err(|_| ReplayGap::Mismatch)?,
        );
        result.extend_from_slice(before.get(position..from).ok_or(ReplayGap::Mismatch)?);
        result.extend_from_slice(replacement.text().as_bytes());
        position = to;
    }
    result.extend_from_slice(before.get(position..).ok_or(ReplayGap::Mismatch)?);
    if result != after {
        return Err(ReplayGap::Mismatch);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use intlify_authoring::{
        IntegrityDigest, OwnerIdentity, OwnerKind, SourceSnapshot, VersionedIdentity,
    };
    use intlify_shared_json::encoding::digest_bytes;

    use super::*;
    use crate::registry::Replacement;

    fn snapshot(revision: &str, text: &str) -> SourceSnapshot {
        SourceSnapshot::new(
            OwnerIdentity::new(OwnerKind::Application, "storefront").unwrap(),
            "checkout",
            revision,
            VersionedIdentity::literal("intlify-grammar-js-module", "0"),
            text.len() as u64,
            IntegrityDigest::from_hash(digest_bytes(text.as_bytes())).as_str(),
        )
        .unwrap()
    }

    fn range(start: u64, end: u64) -> ByteRange {
        ByteRange::new(start, end).unwrap()
    }

    /// An edit of a 40-byte unit made of these replacements.
    fn edit(replacements: &[(u64, u64, &str)]) -> SourceEdit {
        SourceEdit::new(
            Some(snapshot("1", &"x".repeat(40))),
            None,
            replacements
                .iter()
                .map(|(start, end, text)| Replacement::new(range(*start, *end), text))
                .collect(),
        )
    }

    /// A labelled edit of the 40-byte unit, and what it does to [10, 20).
    type FateCase = (&'static str, &'static [(u64, u64, &'static str)], RangeFate);

    #[test]
    fn a_carried_continuation_records_its_one_edit_under_this_profile() {
        let carried = edit(&[(0, 0, "abc")]);
        let ContinuationBasis::VerifiedEdit(basis) = carried_by(&carried) else {
            panic!("a verified edit");
        };
        assert!(is_edit_replay_profile(basis.profile()));
        assert_eq!(basis.changes(), [carried]);
    }

    #[test]
    fn a_range_is_carried_only_by_replacements_clear_of_its_ends() {
        // The declaration is [10, 20).
        let declaration = range(10, 20);
        let cases: [FateCase; 17] = [
            ("nothing changed", &[], RangeFate::Moved(range(10, 20))),
            (
                "an insertion before it",
                &[(0, 0, "abc")],
                RangeFate::Moved(range(13, 23)),
            ),
            (
                "a deletion before it",
                &[(2, 5, "")],
                RangeFate::Moved(range(7, 17)),
            ),
            (
                "a replacement after it",
                &[(25, 30, "")],
                RangeFate::Moved(range(10, 20)),
            ),
            (
                "an insertion inside it",
                &[(15, 15, "ab")],
                RangeFate::Moved(range(10, 22)),
            ),
            (
                "a replacement inside it",
                &[(12, 18, "z")],
                RangeFate::Moved(range(10, 15)),
            ),
            (
                "one before, one inside, one after",
                &[(0, 2, ""), (12, 13, "yy"), (30, 30, "q")],
                RangeFate::Moved(range(8, 19)),
            ),
            (
                "an insertion at its start",
                &[(10, 10, "a")],
                RangeFate::Bordered(range(11, 21)),
            ),
            (
                "an insertion at its end",
                &[(20, 20, "a")],
                RangeFate::Bordered(range(10, 20)),
            ),
            (
                "a replacement ending at its start",
                &[(5, 10, "a")],
                RangeFate::Bordered(range(6, 16)),
            ),
            (
                "a replacement starting at its end",
                &[(20, 25, "a")],
                RangeFate::Bordered(range(10, 20)),
            ),
            (
                "insertions at both ends",
                &[(10, 10, "("), (20, 20, ")")],
                RangeFate::Bordered(range(11, 21)),
            ),
            (
                "an insertion at its end and one inside it",
                &[(15, 15, "b"), (20, 20, "a")],
                RangeFate::Touched,
            ),
            (
                "a replacement across its start",
                &[(8, 12, "a")],
                RangeFate::Touched,
            ),
            (
                "a replacement from its start to its inside",
                &[(10, 15, "a")],
                RangeFate::Touched,
            ),
            (
                "a replacement of exactly it",
                &[(10, 20, "b")],
                RangeFate::Replaced {
                    replaced: range(10, 20),
                    text: range(10, 11),
                },
            ),
            (
                "a replacement around it, after an insertion before it",
                &[(0, 0, "xy"), (5, 25, "")],
                RangeFate::Replaced {
                    replaced: range(5, 25),
                    text: range(7, 7),
                },
            ),
        ];
        for (label, replacements, expected) in cases {
            assert_eq!(fate(&edit(replacements), declaration), expected, "{label}");
        }
    }

    #[test]
    fn the_texts_meeting_a_range_are_located_in_after_coordinates() {
        // The range is [10, 20). "ab" goes in at 0, 9..10 becomes "c", 14..15
        // becomes "", and 30..31 becomes "d": the second and third meet it.
        let edit = edit(&[(0, 0, "ab"), (9, 10, "c"), (14, 15, ""), (30, 31, "d")]);
        assert_eq!(
            texts_meeting(&edit, range(10, 20)),
            [range(11, 12), range(16, 16)]
        );
        // A replacement that only touches an end meets it too.
        assert_eq!(
            texts_meeting(&self::edit(&[(20, 20, ";")]), range(10, 20)),
            [range(20, 21)]
        );
        assert!(texts_meeting(&self::edit(&[(21, 22, "x")]), range(10, 20)).is_empty());
    }

    #[test]
    fn ranges_meet_when_they_share_a_byte_or_touch() {
        assert!(meets(range(10, 20), range(15, 25)));
        assert!(meets(range(10, 20), range(20, 25)));
        assert!(meets(range(10, 20), range(5, 10)));
        assert!(meets(range(10, 10), range(10, 20)));
        assert!(!meets(range(10, 20), range(21, 25)));
        assert!(!meets(range(10, 20), range(0, 9)));
    }

    #[test]
    fn inserted_text_is_located_in_after_coordinates() {
        // "abc" goes in at 0, then 12..18 becomes "wxyz": in the after bytes
        // the first text is [0, 3) and the second [15, 19).
        let edit = edit(&[(0, 0, "abc"), (12, 18, "wxyz")]);
        assert!(inserted(&edit, range(0, 3)));
        assert!(inserted(&edit, range(16, 18)));
        assert!(
            !inserted(&edit, range(2, 5)),
            "it runs past the inserted text"
        );
        assert!(
            !inserted(&edit, range(5, 9)),
            "those bytes were there before"
        );
        // A deletion inserts nothing.
        assert!(!inserted(&self::edit(&[(4, 8, "")]), range(4, 4)));
        // A new unit is inserted text from end to end.
        let new_unit = SourceEdit::new(
            None,
            Some(snapshot("1", "intent('A')\n")),
            vec![Replacement::new(range(0, 0), "intent('A')\n")],
        );
        assert!(inserted(&new_unit, range(7, 10)));
    }

    #[test]
    fn replay_needs_the_exact_after_bytes_of_the_exact_snapshots() {
        let before = "const a = intent('Pay')\n";
        let after = "// header\nconst a = intent('Pay')\n";
        let (first, second) = (snapshot("1", before), snapshot("2", after));
        let edit = SourceEdit::new(
            Some(first.clone()),
            Some(second.clone()),
            vec![Replacement::new(range(0, 0), "// header\n")],
        );
        let both = RetainedSources::new([
            (first.clone(), before.as_bytes()),
            (second.clone(), after.as_bytes()),
        ])
        .unwrap();
        assert_eq!(replay(&edit, &both), Ok(()));

        let off_by_one = SourceEdit::new(
            Some(first.clone()),
            Some(second.clone()),
            vec![Replacement::new(range(0, 0), "// header \n")],
        );
        assert_eq!(replay(&off_by_one, &both), Err(ReplayGap::Mismatch));

        let only_before = RetainedSources::new([(first, before.as_bytes())]).unwrap();
        assert_eq!(
            replay(&edit, &only_before),
            Err(ReplayGap::SourceUnavailable)
        );

        // A removed unit replays to nothing.
        let gone = SourceEdit::new(
            Some(second.clone()),
            None,
            vec![Replacement::new(range(0, after.len() as u64), "")],
        );
        let retained = RetainedSources::new([(second, after.as_bytes())]).unwrap();
        assert_eq!(replay(&gone, &retained), Ok(()));
    }

    #[test]
    fn only_revision_0_of_the_edit_replay_profile_is_implemented() {
        assert!(is_edit_replay_profile(&VersionedIdentity::literal(
            "intlify-continuity-edit-replay",
            "0"
        )));
        assert!(!is_edit_replay_profile(&VersionedIdentity::literal(
            "intlify-continuity-edit-replay",
            "1"
        )));
        assert!(!is_edit_replay_profile(&VersionedIdentity::literal(
            "some-other-diff",
            "0"
        )));
    }
}
