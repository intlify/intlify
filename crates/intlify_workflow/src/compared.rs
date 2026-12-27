// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! What two sources have in common, word by word: one before an edit, and one
//! after it.
//!
//! An edit is derived line by line, for what it did to a message. Which string
//! is one that was there before takes more. `add('Save', intent('Save'))` made
//! `add('save', 'Save')` leaves the line of `'Save'` as it was where each is on
//! its own, and what it left there is the message. Where one of two functions
//! that are alike is gone, its lines are there still, in the other one.
//!
//! So this compares the words of the two, wherever their lines end, and tells
//! which places of a text the edit left as they were: those that they have in
//! common where no less could have changed.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use intlify_authoring::ByteRange;

use crate::sayings::{is_of_name, Marks, QUOTES};

/// What a name counts for, where each mark between two of them counts for one:
/// the marks are the same everywhere, and tell less of where a text is.
const NAME: usize = 3;

/// How many words more than the sources differ by are looked for as changed at
/// first, before twice as many are. It is even, as what changes besides is as
/// many words of the one as of the other.
const FEW: usize = 1 << 6;

/// Where each text is said: before an edit, and after it.
pub(crate) type Places = [(Vec<ByteRange>, Vec<ByteRange>)];

/// Which places of a text are the same before an edit and after it: which of
/// those it was at each is, and which of those it is at.
pub(crate) type Untouched = BTreeSet<(usize, usize)>;

/// Two sources, before an edit and after it, by the words they hold.
pub(crate) struct Compared<'a> {
    places: &'a Places,
    old: Words,
    new: Words,
}

impl<'a> Compared<'a> {
    /// `before` and `after`, which say each text at its `places` and mark texts
    /// by `marks`.
    pub(crate) fn of((before, after): (&str, &str), places: &'a Places, marks: &Marks<'_>) -> Self {
        let mut known = HashMap::new();
        let old = Words::of(before, places.iter().map(|(was, _)| was), marks, &mut known);
        let new = Words::of(after, places.iter().map(|(_, is)| is), marks, &mut known);
        Self { places, old, new }
    }

    /// Which places of each text the edit left. Nothing where to tell it takes
    /// more than `most` steps: one for each number of words that changed, times
    /// each number of those beyond the difference of the two sources. It takes
    /// none where each text is in one of the two alone.
    pub(crate) fn untouched(&self, most: usize) -> Option<Vec<Untouched>> {
        let mut untouched = vec![Untouched::new(); self.places.len()];
        let mut places = self.places.iter();
        if places.all(|(was, is)| was.is_empty() || is.is_empty()) {
            return Some(untouched);
        }
        // A word that one of the two has alone is one that changed.
        let old = self.old.shared_with(&self.new);
        let new = self.new.shared_with(&self.old);
        let (least, starts) = least(&old, &new, most)?;
        let (_, ends) = search(&old.backwards(), &new.backwards(), least)?;
        for (pair, before) in starts {
            // As much changed before both and after them as did in all.
            if ends.get(&pair).is_some_and(|after| before + after == least) {
                let (text, was, is) = pair;
                untouched[text].insert((was, is));
            }
        }
        Some(untouched)
    }
}

/// Which text is at a place, and which of its places that is.
type Place = (usize, usize);

/// The words of a source: its names, and the marks between them, but for the
/// quotes, the tag of a text and the calls that only mark one, and what opens
/// and closes a comment, since code is as it was in one. One that counts for
/// more is as many.
#[derive(Default)]
struct Words {
    /// Each of them, by the number it has.
    all: Vec<u32>,
    /// The texts among them, by how many words are before each, in order.
    texts: Vec<(usize, Place)>,
}

impl Words {
    /// Those of `source`, which says each of `texts` at its places and marks
    /// texts by `marks`, each word by the number `known` has or gets for it. A
    /// text is one name, whatever it says.
    fn of<'a, 'r>(
        source: &'a str,
        texts: impl Iterator<Item = &'r Vec<ByteRange>>,
        marks: &Marks<'_>,
        known: &mut HashMap<Word<'a>, u32>,
    ) -> Self {
        let mut said = BTreeMap::new();
        for (text, ranges) in texts.enumerate() {
            let ranges = ranges.iter().enumerate();
            said.extend(ranges.map(|(place, range)| (range.start(), (range.end(), (text, place)))));
        }
        let mut words = Self::default();
        // How many calls that mark a text are open at a place.
        let mut open = 0_usize;
        let mut at = 0;
        while let Some(first) = source.get(at..).and_then(|rest| rest.chars().next()) {
            if let Some((end, place)) = said.get(&(at as u64)) {
                words.texts.push((words.all.len(), *place));
                words.put(Word::Said(place.0), known);
                at = usize::try_from(*end).unwrap_or(usize::MAX);
                continue;
            }
            let rest = &source[at..];
            let mut comments = ["//", "/*", "*/"].into_iter();
            if let Some(mark) = comments.find(|mark| rest.starts_with(mark)) {
                at += mark.len();
                continue;
            }
            if is_of_name(first) {
                let end = rest.find(|c| !is_of_name(c)).unwrap_or(rest.len());
                let (name, after) = rest.split_at(end);
                at += end;
                let is_tag = said.contains_key(&(at as u64));
                if marks.get(name).is_some() && after.trim_start().starts_with('(') {
                    open += 1;
                    at += after.len() - after.trim_start().len() + 1;
                } else if !is_tag {
                    words.put(Word::Name(name), known);
                }
                continue;
            }
            at += first.len_utf8();
            if first == ')' && open > 0 {
                // One is as good as any other, as all are the same word.
                open -= 1;
            } else if !first.is_whitespace() && !QUOTES.contains(&first) && first != ';' {
                // A comma before what closes a list is there where the list is
                // written in several lines.
                let comma = known.get(&Word::Mark(','));
                if matches!(first, ')' | ']' | '}') && words.all.last() == comma {
                    words.all.pop();
                }
                words.put(Word::Mark(first), known);
            }
        }
        words
    }

    /// Put `word` after the others.
    fn put<'a>(&mut self, word: Word<'a>, known: &mut HashMap<Word<'a>, u32>) {
        let count = match word {
            Word::Said(_) | Word::Name(_) => NAME,
            Word::Mark(_) => 1,
        };
        let next = u32::try_from(known.len()).unwrap_or(u32::MAX);
        let word = *known.entry(word).or_insert(next);
        self.all.extend(std::iter::repeat_n(word, count));
    }

    /// Those that `other` has too.
    fn shared_with(&self, other: &Self) -> Self {
        let there: HashSet<u32> = other.all.iter().copied().collect();
        let mut shared = Self::default();
        let mut texts = self.texts.iter().peekable();
        for (at, word) in self.all.iter().enumerate() {
            let text = texts.next_if(|(before, _)| *before == at);
            if there.contains(word) {
                let before = shared.all.len();
                shared.texts.extend(text.map(|(_, place)| (before, *place)));
                shared.all.push(*word);
            }
        }
        shared
    }

    /// The same from the last one to the first.
    fn backwards(&self) -> Self {
        let after = |before: usize| self.all.len() - before - NAME;
        let texts = self.texts.iter().rev();
        Self {
            all: self.all.iter().rev().copied().collect(),
            texts: texts.map(|(at, place)| (after(*at), *place)).collect(),
        }
    }
}

/// A word of a source.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Word<'a> {
    /// All of a text that is looked for, by which that is.
    Said(usize),
    Name(&'a str),
    Mark(char),
}

/// How many words changed in all, and before each two places of one text: by
/// the text, and which of its places each of the two is.
type Changed = (usize, HashMap<(usize, usize, usize), usize>);

/// The least that can have changed from `old` to `new`, unless it takes more
/// than `most` to tell.
fn least(old: &Words, new: &Words, most: usize) -> Option<Changed> {
    let (old_count, new_count) = (old.all.len(), new.all.len());
    let apart = old_count.abs_diff(new_count);
    let mut more = FEW;
    while (apart + more) * more <= most {
        // No more can change than all that is there.
        let found = search(old, new, (apart + more).min(old_count + new_count));
        if found.is_some() {
            return found;
        }
        more *= 2;
    }
    None
}

/// The least that can have changed from `old` to `new`, where that is `limit` at
/// the most. Of two places that have less in common than that takes, it may
/// tell nothing, or more than what changed before them.
///
/// The changes are a shortest edit script, found by how far each number of them
/// leads where so many more words of `old` than of `new` are taken. Where so
/// many are that what is left of `limit` does not lead to the end of both, it
/// does not look.
fn search(old: &Words, new: &Words, limit: usize) -> Option<Changed> {
    let mut now_at = vec![None; new.all.len()];
    for (at, place) in &new.texts {
        now_at[*at] = Some(place);
    }
    let mut found = HashMap::new();
    let ends = (signed(old.all.len()), signed(new.all.len()));
    let (end, limit) = (ends.0 - ends.1, signed(limit));
    let mut furthest = vec![-1; (2 * limit + 3).unsigned_abs()];
    for changes in 0..=limit {
        let left = limit - changes;
        let from = (-changes).max(end - left);
        for more in (from..=changes.min(end + left)).step_by(2) {
            let index = (more + limit + 1).unsigned_abs();
            // One more word is gone, or came.
            let gone = (furthest[index - 1] + 1).min(ends.0);
            let came = furthest[index + 1].min(ends.1 + more);
            let mut at = gone.max(came);
            while at < ends.0
                && at - more < ends.1
                && old.all[at.unsigned_abs()] == new.all[(at - more).unsigned_abs()]
            {
                at += 1;
            }
            // A place before the furthest one takes no more changes than that,
            // and none is before the start of `new`.
            let last = std::mem::replace(&mut furthest[index], at).max(more - 1);
            let first = old.texts.partition_point(|(at, _)| signed(*at) <= last);
            let reached = old.texts[first..].iter();
            for (was_at, (text, was)) in reached.take_while(|(was_at, _)| signed(*was_at) <= at) {
                let is_at = usize::try_from(signed(*was_at) - more).ok();
                let now = is_at.and_then(|at| *now_at.get(at)?);
                if let Some((_, is)) = now.filter(|(of, _)| of == text) {
                    found.insert((*text, *was, *is), changes.unsigned_abs());
                }
            }
            if at == ends.0 && more == end {
                return Some((changes.unsigned_abs(), found));
            }
        }
    }
    None
}

/// A number of words, to count from.
fn signed(count: usize) -> isize {
    isize::try_from(count).unwrap_or(isize::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As many steps as any two sources here take.
    const STEPS: usize = usize::MAX;

    /// Where `source` has each `'Save'`, in any quotes.
    fn each(source: &str) -> Vec<ByteRange> {
        each_of(source, "Save")
    }

    /// Where `source` has each `text` in any quotes.
    fn each_of(source: &str, text: &str) -> Vec<ByteRange> {
        let found = source.match_indices(text);
        found
            .map(|(at, text)| ByteRange::new(at as u64 - 1, (at + text.len()) as u64 + 1).unwrap())
            .collect()
    }

    /// `sources`, which say each text at its `places`.
    fn compared<'a>(sources: (&str, &str), places: &'a Places) -> Compared<'a> {
        Compared::of(sources, places, &Marks::of([sources.0, sources.1]))
    }

    /// The places of `'Save'` that the edit that made `after` of `before` left.
    fn left(before: &str, after: &str) -> Vec<(usize, usize)> {
        let places = [(each(before), each(after))];
        let untouched = compared((before, after), &places).untouched(STEPS);
        untouched.unwrap()[0].iter().copied().collect()
    }

    /// The words of two sources, each of which says `'Save'`.
    fn words_of(before: &str, after: &str) -> [Words; 2] {
        let mut known = HashMap::new();
        let marks = Marks::of([before, after]);
        [before, after].map(|source| {
            let texts = each(source);
            Words::of(source, std::iter::once(&texts), &marks, &mut known)
        })
    }

    /// How many words have to change for `old` to be `new`, told by comparing
    /// each of the one with each of the other.
    fn distance(old: &[u32], new: &[u32]) -> usize {
        let mut row: Vec<usize> = (0..=new.len()).collect();
        for (index, word) in old.iter().enumerate() {
            let mut corner = std::mem::replace(&mut row[0], index + 1);
            for (index, other) in new.iter().enumerate() {
                let (left, up) = (row[index], row[index + 1]);
                let is_same = word == other;
                row[index + 1] = if is_same { corner } else { up.min(left) + 1 };
                corner = up;
            }
        }
        row[new.len()]
    }

    /// Which places of each text the edit left, told by comparing all that is
    /// before each two and after them.
    fn left_slowly(Compared { places, old, new }: &Compared<'_>) -> Vec<Untouched> {
        let least = distance(&old.all, &new.all);
        let mut left = vec![Untouched::new(); places.len()];
        for (was_at, (text, was)) in &old.texts {
            for (is_at, (_, is)) in new.texts.iter().filter(|(_, (of, _))| of == text) {
                let before = distance(&old.all[..*was_at], &new.all[..*is_at]);
                let after = distance(&old.all[*was_at..], &new.all[*is_at..]);
                if before + after == least {
                    left[*text].insert((*was, *is));
                }
            }
        }
        left
    }

    #[test]
    fn a_place_is_one_there_was_where_no_less_could_have_changed() {
        // What the first one said is said in other words, not the second one.
        assert_eq!(
            left("add('Save', intent('Save'))\n", "add('save', 'Save')\n"),
            [(1, 0)]
        );
        assert_eq!(
            left("add(1)\nadd('Save')\n", "add('Save')\nrow()\n"),
            [(0, 0)]
        );
        // It is another one, which more changed for than the lines before both.
        let lines = "a.b(c, d)\ne.f(g, h)\n";
        let before = format!("add('Save')\n{lines}");
        assert_eq!(left(&before, &format!("{lines}row('Save')\n")), []);
    }

    #[test]
    fn lines_and_quotes_and_the_marks_of_a_comment_change_nothing() {
        for (before, after) in [
            (
                "add('save', 'Save',)\n",
                "add(\n  \"save\",\n  `Save`,\n)\n",
            ),
            ("add('save', 'Save',)\n", "// add('save', 'Save',)\n"),
            ("add('save', 'Save',)\n", "/* add('save',\n 'Save',) */\n"),
            (
                "add(['Save'], { a: 1 })\n",
                "add(\n  ['Save',],\n  { a: 1, },\n)\n",
            ),
            // One that closes a comment is no mark either, nor is what ends a
            // statement.
            ("/* 'Save' */ * a\n", "'Save' * a\n"),
            ("add('Save')\n", "add('Save');\n"),
        ] {
            let [old, new] = words_of(before, after);
            assert_eq!(old.all, new.all, "{after}");
            assert_eq!(left(before, after), [(0, 0)], "{after}");
        }
        // A comma before what goes on is one.
        let [old, new] = words_of("row('Save', (1))\n", "row('Save'(1))\n");
        assert_ne!(old.all, new.all);
    }

    #[test]
    fn a_call_that_marks_a_text_is_no_change() {
        let before = "add((1), intent('Save'))\n";
        for after in [
            "add((1), 'Save')\n",
            "add((1), noIntent('Save'))\n",
            "add((1), intent (\n  'Save'))\n",
            "// add((1), intent('Save'))\n",
        ] {
            let [old, new] = words_of(before, after);
            assert_eq!(old.all, new.all, "{after}");
        }
        // Any other is.
        let [old, new] = words_of(before, "add((1), intents('Save'))\n");
        assert_ne!(old.all, new.all);
        // What is open in a mark, and after it, is as anywhere, though that is
        // a mark too.
        for marked in ["a(intent(b('Save')))\n", "a(noIntent(b(intent('Save'))))\n"] {
            let [old, new] = words_of(marked, "a(b('Save'))\n");
            assert_eq!(old.all, new.all, "{marked}");
        }
        // One that is no call marks nothing.
        let [old, new] = words_of("[intent, 'Save']\n", "['Save']\n");
        assert_ne!(old.all, new.all);
    }

    #[test]
    fn the_tag_of_a_text_is_no_change() {
        let [old, new] = words_of("add(intent(mf2`Save`), 1)\n", "add('Save', 1)\n");
        assert_eq!(old.all, new.all);
        // It is a name where it marks no text that is looked for.
        let [old, new] = words_of("add(mf2`Open`, 'Save')\n", "add(`Open`, 'Save')\n");
        assert_ne!(old.all, new.all);
        let [old, new] = words_of("mf2('Save')\n", "('Save')\n");
        assert_ne!(old.all, new.all);
    }

    #[test]
    fn a_text_is_one_name_whatever_it_says() {
        let long = "'Save each of the changes that were made'";
        let range = |start: u64| vec![ByteRange::new(start, start + 41).unwrap()];
        let before = format!("a({long}, b, c)\n");
        let after = format!("a(b, c, {long})\n");
        // The two names were left as they were, and not the text.
        let places = [(range(2), range(8))];
        let compared = compared((&before, &after), &places);
        assert_eq!(compared.untouched(STEPS), Some(vec![Untouched::new()]));
    }

    #[test]
    fn two_texts_are_two_names() {
        // As much changed as if the other call had stayed, and gave this text.
        let (before, after) = ("row('Open') add('Save')\n", "add('Open')\n");
        let open = ByteRange::new(4, 10).unwrap();
        let places = [(each(before), Vec::new()), (vec![open], vec![open])];
        assert_eq!(
            compared((before, after), &places).untouched(STEPS),
            Some(vec![Untouched::new(), Untouched::from([(0, 0)])])
        );
    }

    #[test]
    fn a_place_may_be_any_of_those_there_were() {
        assert_eq!(
            left("['Save', intent('Save')]\n", "['Save']\n"),
            [(0, 0), (1, 0)]
        );
        assert_eq!(left("'Save'\n", "'Save'\n'Save'\n"), [(0, 0), (0, 1)]);
    }

    #[test]
    fn a_name_in_other_letters_is_one() {
        let [old, new] = words_of("保存('Save')\n", "保存する('Save')\n");
        assert_eq!(distance(&old.all, &new.all), 2 * NAME);
        assert_eq!(left("保存('Save')\n", "保存する('Save', 'é')\n"), [(0, 0)]);
    }

    #[test]
    fn a_name_in_other_words_is_no_change_to_look_for() {
        // Each of many lines changed, and none of them moved.
        let many = |name: &str| format!("{name}(1)\n").repeat(20_000);
        let source = |name: &str| format!("{}add('Save')\n{}", many(name), many(name));
        assert_eq!(left(&source("row"), &source("field")), [(0, 0)]);
    }

    #[test]
    fn a_large_part_that_came_is_told_from_what_was_there() {
        let part = "a b c d e f g\n".repeat(20_000);
        let rest = "one('Save')\ntwo('Save')\n";
        assert_eq!(left(rest, &format!("{part}{rest}")), [(0, 0), (1, 1)]);
        assert_eq!(left(&format!("{part}{rest}"), rest), [(0, 0), (1, 1)]);
    }

    #[test]
    fn no_more_than_it_may_take_is_looked_for() {
        // The names that were the last ones are the first ones.
        let [some, others] = ["a\n", "b\n"].map(|name| name.repeat(50));
        let [old, new] = words_of(&format!("{some}{others}"), &format!("{others}{some}"));
        let changed = |most: usize| least(&old, &new, most).map(|(changed, _)| changed);
        // It is more than four times as many as are looked for at first.
        let steps = (8 * FEW).pow(2);
        assert_eq!(changed(steps), Some(2 * 50 * NAME));
        assert_eq!(changed(steps - 1), None);
        // Those the one has more of than the other take no more of them.
        let [old, new] = words_of(&some, &some.repeat(9));
        assert_eq!(
            least(&old, &new, (8 * 50 * NAME + FEW) * FEW).unwrap().0,
            8 * 50 * NAME
        );
    }

    #[test]
    fn an_edit_that_changed_too_much_does_not_tell() {
        let (before, after) = ("add('Save')\nrow()\n", "row()\nadd('Save')\n");
        let places = [(each(before), each(after))];
        let told = |most: usize| compared((before, after), &places).untouched(most);
        assert_eq!(told(FEW * FEW), Some(vec![Untouched::from([(0, 0)])]));
        assert_eq!(told(FEW * FEW - 1), None);
        // There is nothing to tell of texts that are in one of the two alone.
        let places = [(each(before), Vec::new()), (Vec::new(), each(after))];
        assert_eq!(
            compared((before, after), &places).untouched(0),
            Some(vec![Untouched::new(); 2])
        );
    }

    /// As many numbers as are asked for, each less than what is asked for.
    fn numbers(mut seed: u32) -> impl FnMut(usize) -> usize {
        move |most| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (seed >> 16) as usize % most
        }
    }

    /// A source of less than `most` words.
    fn some_source(next: &mut impl FnMut(usize) -> usize, most: usize) -> String {
        let parts = [
            "'Save'", "'Open'", "a", "b", "(", ")", ",", "intent(", "x y", "// a",
        ];
        let count = next(most);
        let words = (0..count).map(|_| parts[next(parts.len())]);
        words.collect::<Vec<&str>>().join("\n")
    }

    #[test]
    fn what_an_edit_left_is_what_comparing_everything_tells() {
        let mut next = numbers(7);
        for _ in 0..500 {
            let (before, after) = (some_source(&mut next, 60), some_source(&mut next, 60));
            let places =
                ["Save", "Open"].map(|text| (each_of(&before, text), each_of(&after, text)));
            let compared = compared((&before, &after), &places);
            assert_eq!(
                compared.untouched(STEPS),
                Some(left_slowly(&compared)),
                "{before:?} {after:?}"
            );
        }
    }
}
