// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Edit evidence the host derives itself, from the bytes it retained for the
//! current registry and the bytes it captured now.
//!
//! The derivation is acquisition, not proof: it records one edit between two
//! exact snapshots of one unit, and the identity crate's verifier alone
//! decides what the edit carries across. So the edit is the plain difference
//! of the two buffers and nothing more. It is a shortest edit script over
//! lines. A changed run with as many lines on each side is narrowed line by
//! line, pairing its lines in order, so two changes on adjacent lines stay
//! two replacements; any other changed run is narrowed as a whole to the
//! bytes that differ. Runs are never widened, merged, or moved, since a wider
//! replacement could make the verifier conclude that an unchanged declaration
//! is gone and a new one appeared.

use intlify_authoring::{ByteRange, SourceSnapshot};
use intlify_authoring_identity::{Replacement, SourceEdit};

/// Why an edit could not be derived.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeriveFailure {
    /// A buffer is not UTF-8 text, so no replacement can carry it.
    NotText,
    /// The two buffers differ in more lines than the bound allows.
    TooManyChanges,
    /// Neither snapshot is given.
    NoSnapshot,
}

/// One unit's side of an edit: its snapshot and the bytes it names.
pub type Side<'a> = Option<(&'a SourceSnapshot, &'a [u8])>;

/// Derive the edit from `before` to `after`.
///
/// An absent `before` is a new unit, whose whole text is inserted; an absent
/// `after` is a unit that is gone, whose whole text is removed. Two equal
/// buffers give an edit without replacements. `max_changes` bounds how many
/// lines may be inserted or removed in all.
pub fn derive_edit(
    before: Side<'_>,
    after: Side<'_>,
    max_changes: usize,
) -> Result<SourceEdit, DeriveFailure> {
    if before.is_none() && after.is_none() {
        return Err(DeriveFailure::NoSnapshot);
    }
    let old = text_of(before)?;
    let new = text_of(after)?;
    let replacements = replacements(old, new, max_changes)?;
    Ok(SourceEdit::new(
        before.map(|(snapshot, _)| snapshot.clone()),
        after.map(|(snapshot, _)| snapshot.clone()),
        replacements,
    ))
}

fn text_of(side: Side<'_>) -> Result<&str, DeriveFailure> {
    side.map_or(Ok(""), |(_, bytes)| {
        std::str::from_utf8(bytes).map_err(|_| DeriveFailure::NotText)
    })
}

/// The narrowed replacements turning `old` into `new`, in `old` order.
fn replacements(
    old: &str,
    new: &str,
    max_changes: usize,
) -> Result<Vec<Replacement>, DeriveFailure> {
    let old_lines = lines(old);
    let new_lines = lines(new);
    let script = shortest_script(&old_lines, &new_lines, max_changes)?;
    let old_offsets = offsets(&old_lines);
    let new_offsets = offsets(&new_lines);
    let mut replacements = Vec::new();
    for run in changed_runs(&script) {
        if run.old.len() == run.new.len() {
            for (old_line, new_line) in run.old.zip(run.new) {
                replacements.extend(narrowed(
                    old,
                    new,
                    old_offsets[old_line]..old_offsets[old_line + 1],
                    new_offsets[new_line]..new_offsets[new_line + 1],
                ));
            }
        } else {
            replacements.extend(narrowed(
                old,
                new,
                old_offsets[run.old.start]..old_offsets[run.old.end],
                new_offsets[run.new.start]..new_offsets[run.new.end],
            ));
        }
    }
    Ok(replacements)
}

/// The replacement turning the bytes `before` of `old` into the bytes
/// `after` of `new`, narrowed to the bytes that differ; none when they are
/// equal.
fn narrowed(
    old: &str,
    new: &str,
    before: std::ops::Range<usize>,
    after: std::ops::Range<usize>,
) -> Option<Replacement> {
    let old_text = &old[before.clone()];
    let new_text = &new[after];
    if old_text == new_text {
        return None;
    }
    let (prefix, suffix) = common_ends(old_text, new_text);
    let start = before.start + prefix;
    let end = before.end - suffix;
    let text = &new_text[prefix..new_text.len() - suffix];
    let range = ByteRange::new(start as u64, end as u64)
        .expect("a narrowed run starts at or before its end");
    Some(Replacement::new(range, text))
}

/// Split text into lines, each keeping its terminator.
fn lines(text: &str) -> Vec<&str> {
    text.split_inclusive('\n').collect()
}

/// The byte offset at which each line starts, and the text's length last.
fn offsets(lines: &[&str]) -> Vec<usize> {
    let mut offsets = Vec::with_capacity(lines.len() + 1);
    let mut offset = 0;
    offsets.push(offset);
    for line in lines {
        offset += line.len();
        offsets.push(offset);
    }
    offsets
}

/// One step of an edit script over lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Keep,
    Remove,
    Insert,
}

/// A run of changed lines: the old lines it removes and the new ones it
/// inserts, as half-open line ranges.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Run {
    old: std::ops::Range<usize>,
    new: std::ops::Range<usize>,
}

/// Group a script's consecutive changes into runs.
fn changed_runs(script: &[Step]) -> Vec<Run> {
    let mut runs = Vec::new();
    let (mut old, mut new) = (0, 0);
    let mut current: Option<Run> = None;
    for step in script {
        match step {
            Step::Keep => {
                runs.extend(current.take());
                old += 1;
                new += 1;
            }
            Step::Remove => {
                let run = current.get_or_insert(Run {
                    old: old..old,
                    new: new..new,
                });
                old += 1;
                run.old.end = old;
            }
            Step::Insert => {
                let run = current.get_or_insert(Run {
                    old: old..old,
                    new: new..new,
                });
                new += 1;
                run.new.end = new;
            }
        }
    }
    runs.extend(current);
    runs
}

/// The longest common prefix and then the longest common suffix of the
/// rest, both ending on character boundaries.
fn common_ends(old: &str, new: &str) -> (usize, usize) {
    let mut prefix = old
        .bytes()
        .zip(new.bytes())
        .take_while(|(a, b)| a == b)
        .count();
    while !(old.is_char_boundary(prefix) && new.is_char_boundary(prefix)) {
        prefix -= 1;
    }
    let room = old.len().min(new.len()) - prefix;
    let mut suffix = old
        .bytes()
        .rev()
        .zip(new.bytes().rev())
        .take(room)
        .take_while(|(a, b)| a == b)
        .count();
    while !(old.is_char_boundary(old.len() - suffix) && new.is_char_boundary(new.len() - suffix)) {
        suffix -= 1;
    }
    (prefix, suffix)
}

/// A shortest edit script turning `old` into `new`, by Myers' algorithm.
///
/// Lines both buffers begin or end with are kept without searching. The
/// search stops once more than `max_changes` lines would change.
fn shortest_script(
    old: &[&str],
    new: &[&str],
    max_changes: usize,
) -> Result<Vec<Step>, DeriveFailure> {
    let head = old
        .iter()
        .zip(new.iter())
        .take_while(|(a, b)| a == b)
        .count();
    let tail = old[head..]
        .iter()
        .rev()
        .zip(new[head..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let middle = search(
        &old[head..old.len() - tail],
        &new[head..new.len() - tail],
        max_changes,
    )?;
    let mut script = vec![Step::Keep; head];
    script.extend(middle);
    script.extend(std::iter::repeat_n(Step::Keep, tail));
    Ok(script)
}

/// Myers' greedy search, keeping each round's furthest reaching points to
/// walk the script back from the end.
fn search(old: &[&str], new: &[&str], max_changes: usize) -> Result<Vec<Step>, DeriveFailure> {
    let (n, m) = (old.len() as isize, new.len() as isize);
    if n == 0 || m == 0 {
        let mut script = vec![Step::Remove; old.len()];
        script.extend(std::iter::repeat_n(Step::Insert, new.len()));
        return if old.len() + new.len() > max_changes {
            Err(DeriveFailure::TooManyChanges)
        } else {
            Ok(script)
        };
    }
    let limit = ((n + m) as usize).min(max_changes) as isize;
    // `reach[k + offset]` is the furthest old index reached on diagonal k.
    let offset = limit + 1;
    let mut reach = vec![0_isize; (2 * offset + 1) as usize];
    let mut rounds: Vec<Vec<isize>> = Vec::new();
    for changes in 0..=limit {
        rounds.push(reach.clone());
        for diagonal in (-changes..=changes).step_by(2) {
            let index = (diagonal + offset) as usize;
            let mut x = if diagonal == -changes
                || (diagonal != changes && reach[index - 1] < reach[index + 1])
            {
                reach[index + 1]
            } else {
                reach[index - 1] + 1
            };
            let mut y = x - diagonal;
            while x < n && y < m && old[x as usize] == new[y as usize] {
                x += 1;
                y += 1;
            }
            reach[index] = x;
            if x >= n && y >= m {
                return Ok(walk_back(&rounds, offset, n, m));
            }
        }
    }
    Err(DeriveFailure::TooManyChanges)
}

/// Walk from the end back through the rounds, turning each move into steps.
fn walk_back(rounds: &[Vec<isize>], offset: isize, n: isize, m: isize) -> Vec<Step> {
    let mut steps = Vec::new();
    let (mut x, mut y) = (n, m);
    for (changes, reach) in rounds.iter().enumerate().rev() {
        let changes = changes as isize;
        let diagonal = x - y;
        let index = (diagonal + offset) as usize;
        let previous = if diagonal == -changes
            || (diagonal != changes && reach[index - 1] < reach[index + 1])
        {
            diagonal + 1
        } else {
            diagonal - 1
        };
        let previous_x = reach[(previous + offset) as usize];
        let previous_y = previous_x - previous;
        while x > previous_x && y > previous_y {
            steps.push(Step::Keep);
            x -= 1;
            y -= 1;
        }
        if changes > 0 {
            steps.push(if x == previous_x {
                Step::Insert
            } else {
                Step::Remove
            });
        }
        x = previous_x;
        y = previous_y;
    }
    steps.reverse();
    steps
}

#[cfg(test)]
mod tests {
    use intlify_authoring::{IntegrityDigest, OwnerIdentity, OwnerKind};
    use intlify_authoring_identity::{fate, inserted, replay_edit, RangeFate, RetainedSources};
    use intlify_shared_json::encoding::digest_bytes;

    use super::*;

    const BOUND: usize = 1024;

    fn snapshot(revision: &str, bytes: &[u8]) -> SourceSnapshot {
        SourceSnapshot::new(
            OwnerIdentity::new(OwnerKind::Application, "storefront").unwrap(),
            "src.app.ts",
            revision,
            intlify_authoring::VersionedIdentity::literal("grammar", "1"),
            bytes.len() as u64,
            IntegrityDigest::from_hash(digest_bytes(bytes)).as_str(),
        )
        .unwrap()
    }

    /// Derive the edit between two texts and check that replaying it over
    /// the old bytes gives the new ones.
    fn derive(old: &str, new: &str) -> SourceEdit {
        let (before, after) = (snapshot("1", old.as_bytes()), snapshot("2", new.as_bytes()));
        let edit = derive_edit(
            Some((&before, old.as_bytes())),
            Some((&after, new.as_bytes())),
            BOUND,
        )
        .unwrap();
        let retained =
            RetainedSources::new([(before, old.as_bytes()), (after, new.as_bytes())]).unwrap();
        replay_edit(&edit, &retained).expect("the edit replays");
        edit
    }

    fn pairs(edit: &SourceEdit) -> Vec<(u64, u64, &str)> {
        edit.replacements()
            .iter()
            .map(|replacement| {
                (
                    replacement.range().start(),
                    replacement.range().end(),
                    replacement.text(),
                )
            })
            .collect()
    }

    fn range_of(text: &str, needle: &str) -> ByteRange {
        let start = text.find(needle).unwrap() as u64;
        ByteRange::new(start, start + needle.len() as u64).unwrap()
    }

    #[test]
    fn equal_buffers_need_no_replacement() {
        let text = "a = 'Save'\nb = 'Load'\n";
        assert!(derive(text, text).replacements().is_empty());
    }

    #[test]
    fn a_changed_word_inside_a_literal_is_one_insertion_inside_it() {
        let old = "save.textContent = 'Save'\nheading.textContent = 'Welcome'\n";
        let new = "save.textContent = 'Save changes'\nheading.textContent = 'Welcome'\n";
        let edit = derive(old, new);
        assert_eq!(pairs(&edit), [(24, 24, " changes")]);
        assert!(matches!(
            fate(&edit, range_of(old, "'Save'")),
            RangeFate::Moved(_)
        ));
        assert_eq!(
            fate(&edit, range_of(old, "'Welcome'")),
            RangeFate::Moved(range_of(new, "'Welcome'"))
        );
    }

    #[test]
    fn an_added_line_is_inserted_whole_between_its_neighbours() {
        let old = "a = 'Save'\nb = 'Load'\n";
        let new = "a = 'Save'\nc = 'Open'\nb = 'Load'\n";
        let edit = derive(old, new);
        assert_eq!(pairs(&edit), [(11, 11, "c = 'Open'\n")]);
        assert_eq!(
            fate(&edit, range_of(old, "'Save'")),
            RangeFate::Moved(range_of(new, "'Save'"))
        );
        assert_eq!(
            fate(&edit, range_of(old, "'Load'")),
            RangeFate::Moved(range_of(new, "'Load'"))
        );
        assert!(inserted(&edit, range_of(new, "'Open'")));
        assert!(!inserted(&edit, range_of(new, "'Save'")));
    }

    #[test]
    fn a_removed_line_is_removed_whole() {
        let old = "a = 'Save'\nc = 'Open'\nb = 'Load'\n";
        let new = "a = 'Save'\nb = 'Load'\n";
        let edit = derive(old, new);
        assert_eq!(pairs(&edit), [(11, 22, "")]);
        assert_eq!(
            fate(&edit, range_of(old, "'Open'")),
            RangeFate::Replaced {
                replaced: ByteRange::new(11, 22).unwrap(),
                text: ByteRange::new(11, 11).unwrap(),
            }
        );
        assert!(matches!(
            fate(&edit, range_of(old, "'Load'")),
            RangeFate::Moved(_)
        ));
    }

    #[test]
    fn changes_inside_literals_on_adjacent_lines_stay_two_insertions() {
        let old = "a = 'Save'\nb = 'Load'\n";
        let new = "a = 'Save now'\nb = 'Load all'\n";
        let edit = derive(old, new);
        assert_eq!(pairs(&edit), [(9, 9, " now"), (20, 20, " all")]);
        for literal in ["'Save'", "'Load'"] {
            assert!(
                matches!(fate(&edit, range_of(old, literal)), RangeFate::Moved(_)),
                "{literal}"
            );
        }
    }

    #[test]
    fn changes_of_quotes_on_adjacent_lines_replace_each_literal_alone() {
        let old = "a = 'Save'\nb = 'Load'\n";
        let new = "a = \"Save\"\nb = \"Load\"\n";
        let edit = derive(old, new);
        assert_eq!(pairs(&edit), [(4, 10, "\"Save\""), (15, 21, "\"Load\"")]);
        for (literal, now) in [("'Save'", "\"Save\""), ("'Load'", "\"Load\"")] {
            assert_eq!(
                fate(&edit, range_of(old, literal)),
                RangeFate::Replaced {
                    replaced: range_of(old, literal),
                    text: range_of(new, now),
                },
                "{literal}"
            );
        }
    }

    #[test]
    fn a_run_with_more_lines_on_one_side_is_narrowed_as_a_whole() {
        // Two lines become three: the lines do not pair, so the run is one
        // replacement from the first byte that differs to the last.
        let old = "a = 'Save'\nb = 'Load'\n";
        let new = "a = 'Save';\n// load\nb = \"Load\"\n";
        assert_eq!(
            pairs(&derive(old, new)),
            [(10, 21, ";\n// load\nb = \"Load\"")]
        );
    }

    #[test]
    fn an_unchanged_line_paired_in_a_run_needs_no_replacement() {
        assert_eq!(
            narrowed("a\nb\n", "a\nc\n", 0..2, 0..2),
            None,
            "equal lines"
        );
        assert_eq!(
            narrowed("a\nb\n", "a\nc\n", 2..4, 2..4).map(|replacement| (
                replacement.range().start(),
                replacement.range().end(),
                replacement.text().to_owned()
            )),
            Some((2, 3, "c".to_owned()))
        );
    }

    #[test]
    fn separate_changes_stay_separate_replacements() {
        let old = "a = 'One'\nkeep\nb = 'Two'\n";
        let new = "a = 'One!'\nkeep\nb = 'Two!'\n";
        assert_eq!(pairs(&derive(old, new)), [(8, 8, "!"), (23, 23, "!")]);
    }

    #[test]
    fn an_edit_that_changes_a_literal_s_end_touches_it() {
        // A parameter object right after an inline literal rewrites its
        // closing quote.
        let (old, new) = ("x = intent('Hi')\n", "x = intent('Hi {$name}', { name })\n");
        assert_eq!(
            fate(&derive(old, new), range_of(old, "'Hi'")),
            RangeFate::Touched
        );
    }

    #[test]
    fn an_insertion_right_after_a_literal_only_meets_it() {
        // A semicolon right after a literal leaves its bytes as they were.
        let (old, new) = ("x = 'Hi'\n", "x = 'Hi';\n");
        assert_eq!(
            fate(&derive(old, new), range_of(old, "'Hi'")),
            RangeFate::Bordered(range_of(new, "'Hi'"))
        );
    }

    #[test]
    fn an_edit_whose_differing_bytes_span_a_literal_replaces_it() {
        for (old, new, literal, text) in [
            // Another quote style: the bytes that differ are both quotes.
            ("x = 'Hi'\n", "x = \"Hi\"\n", "\"Hi\"", "\"Hi\""),
            // A literal wrapped in a call.
            ("x = 'Hi'\n", "x = intent('Hi')\n", "'Hi'", "intent('Hi')"),
        ] {
            let edit = derive(old, new);
            assert_eq!(
                fate(&edit, range_of(old, "'Hi'")),
                RangeFate::Replaced {
                    replaced: range_of(old, "'Hi'"),
                    text: range_of(new, text),
                },
                "{new}"
            );
            assert!(inserted(&edit, range_of(new, literal)), "{new}");
        }
    }

    #[test]
    fn a_new_unit_is_inserted_whole_and_a_gone_unit_removed_whole() {
        let text = "a = 'Save'\n";
        let current = snapshot("1", text.as_bytes());
        let added = derive_edit(None, Some((&current, text.as_bytes())), BOUND).unwrap();
        assert_eq!(pairs(&added), [(0, 0, text)]);
        assert!(added.before().is_none());
        let gone = derive_edit(Some((&current, text.as_bytes())), None, BOUND).unwrap();
        assert_eq!(pairs(&gone), [(0, text.len() as u64, "")]);
        assert!(gone.after().is_none());
        assert_eq!(
            derive_edit(None, None, BOUND),
            Err(DeriveFailure::NoSnapshot)
        );
    }

    #[test]
    fn narrowing_keeps_multibyte_characters_whole() {
        let old = "x = '保存'\n";
        let new = "x = '保管'\n";
        let edit = derive(old, new);
        // '存' and '管' share their first byte; the replacement still takes
        // the whole character.
        assert_eq!(pairs(&edit), [(8, 11, "管")]);
    }

    #[test]
    fn a_line_without_a_terminator_is_compared_as_it_is() {
        // The last line has no terminator before the edit and one after it,
        // so the lines differ, and narrowing leaves only the added bytes.
        assert_eq!(pairs(&derive("a\nb", "a\nb\nc")), [(3, 3, "\nc")]);
    }

    #[test]
    fn the_script_is_shortest() {
        let old = ["a\n", "b\n", "c\n", "a\n", "b\n", "b\n", "a\n"];
        let new = ["c\n", "b\n", "a\n", "b\n", "a\n", "c\n"];
        let script = shortest_script(&old, &new, BOUND).unwrap();
        let changes = script.iter().filter(|step| **step != Step::Keep).count();
        // Myers' own example: five changes.
        assert_eq!(changes, 5);
        let (removed, inserted) = script.iter().fold((0, 0), |(r, i), step| match step {
            Step::Remove => (r + 1, i),
            Step::Insert => (r, i + 1),
            Step::Keep => (r, i),
        });
        assert_eq!(old.len() - removed, new.len() - inserted);
    }

    #[test]
    fn more_changed_lines_than_the_bound_are_refused() {
        let old = "a\nb\nc\n";
        let new = "x\ny\nz\n";
        let (before, after) = (snapshot("1", old.as_bytes()), snapshot("2", new.as_bytes()));
        assert_eq!(
            derive_edit(
                Some((&before, old.as_bytes())),
                Some((&after, new.as_bytes())),
                5
            ),
            Err(DeriveFailure::TooManyChanges)
        );
        assert!(derive_edit(
            Some((&before, old.as_bytes())),
            Some((&after, new.as_bytes())),
            6
        )
        .is_ok());
    }

    #[test]
    fn bytes_that_are_not_text_are_refused() {
        let bytes = [0xff, 0xfe];
        let current = snapshot("1", &bytes);
        assert_eq!(
            derive_edit(None, Some((&current, &bytes)), BOUND),
            Err(DeriveFailure::NotText)
        );
    }
}
