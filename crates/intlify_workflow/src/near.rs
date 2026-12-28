// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Which of the places that say a text said it before an edit too, and which
//! may hold it for a message that is gone.
//!
//! A text may be said in several places, and an edit may move any of them. So
//! each place there is now is compared with each one there was, by what tells
//! where a text is: the code around its statement, what the code gives it to,
//! the lines around it that the edit kept, and what is next to it. None of them
//! is certain, and two of them may speak for two places.
//!
//! So they are not weighed against one another. A string is one there was where
//! something says that it is that one rather than a message that is gone, and
//! nothing says the contrary. In doubt it is the message: to ask about one
//! string more costs a developer a look, and to ask about none costs them the
//! translations.

use std::cmp::{Ordering, Reverse};
use std::collections::{BTreeMap, BTreeSet};

use intlify_authoring::ByteRange;

use crate::compared::Untouched;
use crate::sayings::{Code, In, Saying, Source};

/// Which of the code around a place there is now, or of what is next to it, a
/// place there was has too: how many is all that orders two of them.
#[derive(Clone, Copy, Debug, Default)]
struct Shared(u128);

impl Shared {
    /// Those of `new` that `old` has too. No more are looked at than there is
    /// room for.
    fn of<T: PartialEq>(old: &[T], new: &[T]) -> Self {
        let new = new.iter().take(u128::BITS as usize).enumerate();
        let shared = new.filter(|(_, one)| old.contains(one));
        Self(shared.fold(0, |all, (index, _)| all | 1 << index))
    }

    /// Whether it has one that `other` has not, both of one place there is now.
    const fn has_another(self, other: Self) -> bool {
        self.0 & !other.0 != 0
    }

    /// Those that either has.
    const fn or(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

impl Ord for Shared {
    fn cmp(&self, other: &Self) -> Ordering {
        self.0.count_ones().cmp(&other.0.count_ones())
    }
}

impl PartialOrd for Shared {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Shared {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for Shared {}

/// What decides about a string that is no message.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum By {
    /// `noIntent()`, the place it is written in, or an annotation that gives a
    /// reason none did before.
    Itself,
    /// An annotation that gives a reason one did before, and that is there for
    /// the strings that one was above.
    Around,
    /// Nothing.
    Nothing,
}

/// A place that says a text: a message, a string or a comment.
pub(crate) struct Spot<'a> {
    pub(crate) saying: Saying<'a>,
    /// Which of the messages that are gone it was, if it was one.
    pub(crate) gone: Option<usize>,
    by: By,
    names: Names<'a>,
}

/// The names that tell where a text is, wherever an edit puts it.
#[derive(Default)]
pub(crate) struct Names<'a> {
    /// The code around its statement.
    code: Vec<Code<'a>>,
    /// Those in its statement.
    own: BTreeSet<&'a str>,
    /// Those of what is right before each part of its statement that holds it,
    /// and of what is right after it.
    next_to: Vec<(bool, Vec<&'a str>)>,
}

impl<'a> Names<'a> {
    /// Those of the text at `text` in `source`, which says the same at each of
    /// `same`.
    pub(crate) fn of(source: &'a Source<'a>, text: ByteRange, same: &BTreeSet<ByteRange>) -> Self {
        Self {
            code: source.around(text),
            own: source.own(text),
            next_to: source.next_to(text, same).into_iter().collect(),
        }
    }

    /// Whether all of the code around this one is around `other` too, and tells
    /// that it is the same.
    fn is_in_code_of(&self, other: &Self) -> bool {
        let mut code = self.code.iter();
        !self.code.is_empty() && code.all(|code| code.is_told && other.code.contains(code))
    }
}

impl<'a> Spot<'a> {
    /// The one that `saying` is, which `by` decides about and which was the
    /// message `gone`, with its `names`.
    pub(crate) fn of(saying: Saying<'a>, gone: Option<usize>, by: By, names: Names<'a>) -> Self {
        Self {
            saying,
            gone,
            by,
            names,
        }
    }

    pub(crate) fn is_in(&self, is_in: In) -> bool {
        self.saying.is_in == is_in
    }

    const fn is_message(&self) -> bool {
        self.saying.is_message
    }

    /// Whether something new has to decide about it, as about no comment.
    fn is_open(&self) -> bool {
        self.by != By::Itself
    }

    /// Whether it is a string that something new decides about.
    fn is_decided(&self) -> bool {
        self.is_in(In::String) && self.by == By::Itself
    }

    /// How much of what this one gave the text to is what `now` gives it to.
    fn gives_as_much_as(&self, now: &Self) -> usize {
        match now.saying.is_in {
            In::String => now.saying.to.as_much_as(&self.saying.to),
            // It tells no more than what is on its line, which is all of it.
            In::Comment => {
                let [was, is] = [self, now].map(|spot| spot.saying.given.on_its_line());
                3 * usize::from(was == is && !is.name.is_empty())
            }
        }
    }
}

/// Which places an edit seems to have left as they were.
pub(crate) struct Kept {
    /// Those that no less could have changed besides, word by word.
    pub(crate) by_words: Untouched,
    /// Those on a line that it kept.
    pub(crate) on_line: Untouched,
    /// Those on one that it kept with the line before it and the one after it.
    pub(crate) on_lines: Untouched,
}

/// How near a place there is now is to one there was, by each thing that tells:
/// how much is the same. Of two places the nearer one is that of which the first
/// thing that is not the same says more.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
struct Near {
    /// The code around its statement.
    code: Shared,
    /// Whether that is all there is around one of the two: what is further out
    /// may be around many, as a class is around each of its methods.
    is_in_code: bool,
    /// What the code gives the text to.
    given: usize,
    /// The call that marks the text.
    mark: usize,
    /// Its line and those next to it, which the edit kept.
    lines: usize,
    /// The names in its statement.
    own: usize,
    /// What is next to it.
    next_to: Shared,
    /// Whether both are strings, or both are comments. A message may be in any.
    kind: usize,
    /// Whether the edit seems to have left it, word by word.
    words: usize,
    /// Its line, which the edit kept.
    line: usize,
}

impl Near {
    /// How near `is` is to `was`, which are the `pair` in what the edit `kept`.
    fn of(was: &Spot<'_>, is: &Spot<'_>, pair: (usize, usize), kept: &Kept) -> Self {
        let mark = is.saying.given.marked;
        let is_marked = !mark.is_empty() && mark == was.saying.given.marked;
        let is_alike = was.is_message() || was.is_in(is.saying.is_in);
        let (old, new) = (&was.names, &is.names);
        Self {
            code: Shared::of(&old.code, &new.code),
            is_in_code: old.is_in_code_of(new) || new.is_in_code_of(old),
            given: was.gives_as_much_as(is),
            mark: usize::from(is_marked),
            lines: usize::from(kept.on_lines.contains(&pair)),
            own: old.own.intersection(&new.own).count(),
            next_to: Shared::of(&old.next_to, &new.next_to),
            kind: usize::from(is_alike),
            words: usize::from(kept.by_words.contains(&pair)),
            line: usize::from(kept.on_line.contains(&pair)),
        }
    }

    /// Whether something that tells alone which one a place was says so of this
    /// one rather than of `other`. What marks the text comes before all of that:
    /// one that `intent` marks is no other string.
    fn is_surely_nearer(&self, other: &Self) -> bool {
        let is_said = self.is_in_code && self.code.has_another(other.code)
            || self.given > other.given
            || self.lines > other.lines
            || self.next_to.has_another(other.next_to);
        self.mark > other.mark || self.mark == other.mark && is_said
    }

    /// Whether that does, or what tells it less: some of the code around a place
    /// may be around many, and what an edit changed is not always the least that
    /// it can have changed.
    fn is_nearer(&self, other: &Self) -> bool {
        let is_hinted =
            self.code.has_another(other.code) || self.words > other.words || self.line > other.line;
        self.is_surely_nearer(other) || self.mark == other.mark && is_hinted
    }

    /// The most that each thing says of this one or of `other`, where one call
    /// marks both or none does. Any that one marks comes before one that none
    /// does.
    fn or(self, other: Self) -> Self {
        match self.mark.cmp(&other.mark) {
            Ordering::Less => other,
            Ordering::Greater => self,
            Ordering::Equal => Self {
                code: self.code.or(other.code),
                is_in_code: self.is_in_code || other.is_in_code,
                given: self.given.max(other.given),
                mark: self.mark,
                lines: self.lines.max(other.lines),
                own: self.own.max(other.own),
                next_to: self.next_to.or(other.next_to),
                kind: self.kind.max(other.kind),
                words: self.words.max(other.words),
                line: self.line.max(other.line),
            },
        }
    }
}

/// Where the text of a message that is gone is, by which of the places there are
/// now that is.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Held {
    /// The strings that may hold it, the nearest first, each with whether what
    /// it is given to, what marks it or the words of the edit say so.
    Strings(Vec<(usize, bool)>),
    /// A comment that holds its code.
    Comment(usize),
}

/// The places that say one text, before an edit and now.
pub(crate) struct Text<'a> {
    pub(crate) was: Vec<Spot<'a>>,
    pub(crate) is: Vec<Spot<'a>>,
    /// How near those are that were compared, by which one it was and which one
    /// it is.
    nears: BTreeMap<(usize, usize), Near>,
}

impl<'a> Text<'a> {
    /// The one that `was` there and `is` now, where the edit `kept` some of the
    /// places. Those that are `alone` are compared with no other one, and each two
    /// of the rest are where they are few.
    pub(crate) fn of(
        was: Vec<Spot<'a>>,
        is: Vec<Spot<'a>>,
        kept: &Kept,
        (alone, is_few): (&Untouched, bool),
    ) -> Self {
        let near = |pair: (usize, usize)| (pair, Near::of(&was[pair.0], &is[pair.1], pair, kept));
        let (then, now): (BTreeSet<usize>, BTreeSet<usize>) = alone.iter().copied().unzip();
        let rest = |count: usize, alone: &BTreeSet<usize>| -> Vec<usize> {
            let rest = (0..count).filter(|index| is_few && !alone.contains(index));
            rest.collect()
        };
        let (then, now) = (rest(was.len(), &then), rest(is.len(), &now));
        let rest = then
            .into_iter()
            .flat_map(|then| now.iter().map(move |now| (then, *now)));
        let nears = alone.iter().copied().chain(rest).map(near).collect();
        Self { was, is, nears }
    }

    /// Which places were messages that are gone, and which of those each is. An
    /// update tells messages by their lines, and may take one that goes on for
    /// one that is gone and says the same. So each place now is paired with one
    /// there was, the nearest first. Where one that is gone is at a declaration,
    /// and that is surely it rather than the message whose ID is there, that
    /// message is gone instead, or the one in whose place that is in turn.
    /// `goes_on` has where the message of each ID was, by where the ID is now.
    pub(crate) fn gone(&self, goes_on: &BTreeMap<ByteRange, ByteRange>) -> BTreeMap<usize, usize> {
        let was = self.was.iter().enumerate();
        let places = was.clone().map(|(then, was)| (was.saying.range, then));
        let places: BTreeMap<ByteRange, usize> = places.collect();
        let [were, are] = [&self.was, &self.is].map(|spots| (0..spots.len()).collect());
        let instead = self.paired(&were, &are).into_iter();
        let instead = instead.filter_map(|(now, then)| {
            let was = goes_on.get(&self.is[now].saying.range)?;
            let was = *places.get(was)?;
            let near = self.nears.get(&(then, now))?;
            let other = self.nears.get(&(was, now))?;
            let is_sure = near.is_surely_nearer(other) && !other.is_surely_nearer(near);
            is_sure.then_some((then, was))
        });
        let mut instead: BTreeMap<usize, usize> = instead.collect();
        let gone = was.filter_map(|(then, was)| {
            let (gone, mut is) = (was.gone?, then);
            while let Some(other) = instead.remove(&is) {
                is = other;
            }
            Some((is, gone))
        });
        gone.collect()
    }

    /// Where the text is of each message that was at one of `gone`, and is gone.
    /// The comments at `holds` have the code of one.
    pub(crate) fn held(
        &self,
        gone: &BTreeSet<usize>,
        holds: &BTreeSet<usize>,
    ) -> BTreeMap<usize, Held> {
        let there_were = self.there_were(gone, holds);
        let came = (0..self.is.len()).filter(|now| {
            let is = &self.is[*now];
            let may_hold = is.is_in(In::String) && !is.is_message() || holds.contains(now);
            may_hold && !there_were.contains_key(now)
        });
        let came: BTreeSet<usize> = came.collect();
        let told = self.paired(gone, &came);
        let comments = told.iter().filter(|(now, _)| holds.contains(now));
        let comments = comments.map(|(now, then)| (*then, Held::Comment(*now)));
        let mut held: BTreeMap<usize, Held> = comments.collect();
        let mut strings: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for now in came.iter().filter(|now| self.is[**now].is_open()) {
            let near = |then: &&usize| (self.nears.get(&(**then, *now)), Reverse(**then));
            let then = told.get(now).or_else(|| gone.iter().max_by_key(near));
            if let Some(then) = then {
                strings.entry(*then).or_default().push(*now);
            }
        }
        // One there was that is nowhere now may be where the text is given to
        // what that gave it to.
        let there: BTreeSet<usize> = there_were.into_values().collect();
        let others = self.nears.iter().filter(|((then, _), near)| {
            near.given > 0 && !self.was[*then].is_message() && !there.contains(then)
        });
        let others: BTreeSet<usize> = others.map(|((_, now), _)| *now).collect();
        held.extend(strings.into_iter().map(|(then, mut places)| {
            let near = |now: usize| self.nears.get(&(then, now));
            places.sort_by_key(|now| Reverse(near(*now)));
            let places = places.into_iter().map(|now| {
                let is_told = |near: &Near| near.given + near.mark + near.words > 0;
                let is_told = near(now).is_some_and(is_told) && !others.contains(&now);
                (now, is_told)
            });
            (then, Held::Strings(places.collect()))
        }));
        held
    }

    /// Which places are a string or a comment there was, and which one each is,
    /// where that is told. One is at a single place: where the nearest one to it
    /// may be a message, it is told of no other.
    fn there_were(
        &self,
        gone: &BTreeSet<usize>,
        holds: &BTreeSet<usize>,
    ) -> BTreeMap<usize, usize> {
        let settled = self.settled(holds);
        let is_away = |then: usize, now: usize| settled.get(&then).is_some_and(|at| *at != now);
        let here = self.most(|then, now| gone.contains(&then) && !is_away(then, now));
        let away = self.most(|then, now| gone.contains(&then) && is_away(then, now));
        let pairs = self.nears.iter().filter(|((then, now), _)| {
            !self.was[*then].is_message() && !self.is[*now].is_message()
        });
        let pairs = pairs.map(|((then, now), near)| {
            // A hint does not bring a message back from where it is for sure.
            let is_told = !away[*now].is_surely_nearer(near)
                && self.is_rather(*then, *now, near, &here[*now]);
            (Reverse(*near), !is_told, *then, *now)
        });
        let mut pairs: Vec<(Reverse<Near>, bool, usize, usize)> = pairs.collect();
        pairs.sort_unstable();
        let (mut there_were, mut seen) = (BTreeMap::new(), BTreeSet::new());
        for (_, is_in_doubt, then, now) in pairs {
            if !there_were.contains_key(&now) && seen.insert(then) && !is_in_doubt {
                there_were.insert(now, then);
            }
        }
        there_were
    }

    /// Whether the place `now` is the string or the comment `then`, which is as
    /// `near`, rather than a message that is gone, of which `message` is the most
    /// that is said.
    fn is_rather(&self, then: usize, now: usize, near: &Near, message: &Near) -> bool {
        let (was, is) = (&self.was[then], &self.is[now]);
        let mark = is.saying.given.marked;
        // One that was decided about is none that is less so now, and what
        // `intent` marks was a message, or it marked the string before.
        if is.by > was.by || mark == "intent" && was.saying.given.marked != mark {
            return false;
        }
        match (is.saying.is_in, is.by) {
            // It is a development session alone that asks about one.
            (In::Comment, _) => near.is_nearer(message) && !message.is_nearer(near),
            // It was decided about, and to ask again costs more: so a hint is
            // enough, and none speaks against a sign. But one that the code gives
            // to something else in another way is one that the edit wrote.
            (In::String, By::Around) => {
                // A name that is still there is given another text now.
                let is_given_as_it_was = is.saying.to.is_given_as(&was.saying.to)
                    && !is.names.own.contains(was.saying.to.name);
                (near.given > 0 || near.words > 0 && is_given_as_it_was)
                    && !message.is_surely_nearer(near)
                    && (near.is_surely_nearer(message) || !message.is_nearer(near))
            }
            (In::String, _) => near.is_surely_nearer(message) && !message.is_nearer(near),
        }
    }

    /// Where each message was put that no string has to be asked about for: what
    /// was decided about, or a comment that `holds` its code, where that is the
    /// nearest place to it, and it is nearer to that than any string there was.
    fn settled(&self, holds: &BTreeSet<usize>) -> BTreeMap<usize, usize> {
        let strings = self.most(|then, _| !self.was[then].is_message());
        let nears = self.nears.iter();
        let nears = nears.filter(|((_, now), _)| !self.is[*now].is_message());
        let mut nearest = vec![Near::default(); self.was.len()];
        for ((then, _), near) in nears.clone() {
            nearest[*then] = nearest[*then].max(*near);
        }
        let mut settled = BTreeMap::new();
        for ((then, now), near) in nears {
            let string = &strings[*now];
            let is_done = holds.contains(now) || self.is[*now].is_decided();
            let is_rather = near.is_nearer(string) && !string.is_nearer(near);
            if is_done && nearest[*then] == *near && is_rather {
                settled.entry(*then).or_insert(*now);
            }
        }
        settled
    }

    /// The most that is said of a place by those there were that `these` tells of
    /// it, for each place there is.
    fn most(&self, these: impl Fn(usize, usize) -> bool) -> Vec<Near> {
        let mut most = vec![Near::default(); self.is.len()];
        for ((then, now), near) in &self.nears {
            if these(*then, *now) {
                most[*now] = most[*now].or(*near);
            }
        }
        most
    }

    /// Which of `were` is at each place of `are`, the nearest first and each at
    /// one at the most, and then the rest in order. Of two that are as near, what
    /// was decided about comes last.
    fn paired(&self, were: &BTreeSet<usize>, are: &BTreeSet<usize>) -> BTreeMap<usize, usize> {
        let pairs = self.nears.iter();
        let pairs = pairs.filter(|((then, now), _)| were.contains(then) && are.contains(now));
        let pairs = pairs
            .map(|((then, now), near)| (Reverse(*near), self.is[*now].is_decided(), *then, *now));
        let mut pairs: Vec<_> = pairs.collect();
        pairs.sort_unstable();
        let (mut paired, mut rest) = (BTreeMap::new(), were.clone());
        for (_, _, then, now) in pairs {
            if !paired.contains_key(&now) && rest.remove(&then) {
                paired.insert(now, then);
            }
        }
        let places = are.iter().filter(|now| !paired.contains_key(now));
        let more: Vec<(usize, usize)> = places.copied().zip(rest).collect();
        paired.extend(more);
        paired
    }
}

#[cfg(test)]
mod tests {
    use intlify_authoring_js::Grammar;

    use super::*;
    use crate::sayings::Marks;

    /// The source that holds `text`, which declares each `'Save'` that is right
    /// after `title = ` or `intent(`, unless it takes that from elsewhere.
    fn source_of(text: &str) -> Source<'_> {
        let marks: &[&str] = if text.contains("'intlif'") {
            &["title = "]
        } else {
            &["title = ", "intent("]
        };
        let saves = text.match_indices("'Save'");
        let messages = saves.filter(|(at, _)| marks.iter().any(|mark| text[..*at].ends_with(mark)));
        let messages = messages.map(|(at, save)| {
            let (start, end) = (at as u64, (at + save.len()) as u64);
            ByteRange::new(start, end).unwrap()
        });
        let marks = Marks::of([text, ""]);
        Source::of(text, Grammar::TsModule, messages.collect(), &marks)
    }

    /// That an edit left the places of `by_words`, and the lines of `on_lines`.
    fn kept(by_words: &[(usize, usize)], on_lines: &[(usize, usize)]) -> Kept {
        let [by_words, on_lines] =
            [by_words, on_lines].map(|pairs| pairs.iter().copied().collect());
        Kept {
            by_words,
            on_line: Untouched::clone(&on_lines),
            on_lines,
        }
    }

    /// The places of `'Save'` in `sources`, where the messages at `gone` are gone.
    /// Nothing decides about a string but `noIntent()`, and an annotation there
    /// was about one on a line that starts with `kept`.
    fn text_of<'s>(sources: &'s [Source<'_>; 2], gone: &[usize], kept: &Kept) -> Text<'s> {
        few_of(sources, gone, kept, (&Untouched::new(), true))
    }

    /// The same, where those `alone` are compared with no other one, and the
    /// rest is where it is few.
    fn few_of<'s>(
        sources: &'s [Source<'_>; 2],
        gone: &[usize],
        kept: &Kept,
        (alone, is_few): (&Untouched, bool),
    ) -> Text<'s> {
        let spots = |source: &'s Source<'_>, gone: &[usize]| {
            let mut says = source.sayings(std::iter::once("'Save'"));
            let says = says.remove("'Save'").unwrap();
            let same: BTreeSet<ByteRange> = says.iter().map(|one| source.place_of(one)).collect();
            let spots = says.into_iter().enumerate().map(|(index, saying)| {
                let line = source.part(source.lines_at(saying.range, 0));
                let is_marked = saying.given.marked == "noIntent";
                let by = if is_marked || saying.is_message || saying.is_in == In::Comment {
                    By::Itself
                } else if line.trim_start().starts_with("kept") {
                    By::Around
                } else {
                    By::Nothing
                };
                let names = Names::of(source, saying.range, &same);
                let gone = gone.iter().position(|then| *then == index);
                Spot::of(saying, gone, by, names)
            });
            spots.collect()
        };
        Text::of(
            spots(&sources[0], gone),
            spots(&sources[1], &[]),
            kept,
            (alone, is_few),
        )
    }

    #[test]
    fn what_two_places_share_is_told_one_by_one() {
        let shared = |new: &[&str]| Shared::of(&["a", "b", "c"], new);
        let (one, other, both) = (
            shared(&["a", "d"]),
            shared(&["d", "c"]),
            shared(&["b", "a"]),
        );
        assert_eq!((one.0, other.0, both.0), (1, 2, 3));
        assert!(one.has_another(other) && other.has_another(one));
        assert!(both.has_another(one) && !one.has_another(both) && !one.has_another(one));
        assert_eq!(one.or(other).0, 3);
        // As many are as near, whichever they are.
        assert!(one == other && one < both);
        // No more are looked at than there is room for.
        let many: Vec<usize> = (0..200).collect();
        assert_eq!(Shared::of(&many, &many).0, u128::MAX);
    }

    #[test]
    fn what_two_places_share_is_of_the_one_there_is_now() {
        // Two there were are held against one another by it.
        let sources = [
            "function a() { function b() { c(); add('Save'); d() } }",
            "function a() { add('Save'); d() }",
        ]
        .map(source_of);
        let text = text_of(&sources, &[], &kept(&[], &[]));
        let near = text.nears[&(0, 0)];
        assert_eq!((near.code.0, near.next_to.0), (1, 1));
    }

    #[test]
    fn a_place_is_in_the_code_of_another_when_that_has_all_of_it_and_tells() {
        let of = |[was, is]: [&str; 2]| {
            let sources = [source_of(was), source_of(is)];
            let text = text_of(&sources, &[], &kept(&[], &[]));
            let near = text.nears[&(0, 0)];
            (near.code.0.count_ones(), near.is_in_code)
        };
        let save = "function save() { add('Save') }";
        for (was, is, near) in [
            (save, save, (1, true)),
            // One is in more code than the other.
            (
                save,
                "function save() { if (a) { add('Save') } }",
                (1, true),
            ),
            (
                save,
                "function b() { function save() { add('Save') } }",
                (1, true),
            ),
            // Each is in some that the other is not in.
            (
                "class A { save(a) { add('Save') } }",
                "class A { b(a) { add('Save') } }",
                (1, false),
            ),
            // Any may be in a block of `try`.
            (
                "function save() { try { add('Save') } finally {} }",
                "function save() { try { add('Save') } finally {} }",
                (2, false),
            ),
            // None is in the code of another where nothing is around it.
            ("add('Save')", "add('Save')", (0, false)),
            ("add('Save')", save, (0, false)),
        ] {
            assert_eq!(of([was, is]), near, "{was} | {is}");
            assert_eq!(of([is, was]), near, "{is} | {was}");
        }
    }

    #[test]
    fn a_place_is_near_by_what_is_the_same() {
        let sources = [
            "function a() {\n  b(1)\n  add(intent('Save'), c, d)\n}\n",
            "function a() {\n  b(1)\n  add(intent('Save'), c, e)\n}\n",
        ]
        .map(source_of);
        let text = text_of(&sources, &[], &kept(&[(0, 0)], &[(0, 0)]));
        let near = Near {
            code: Shared(1),
            is_in_code: true,
            given: 3,
            mark: 1,
            lines: 1,
            own: 2,
            next_to: Shared(1),
            kind: 1,
            words: 1,
            line: 1,
        };
        assert_eq!(text.nears, BTreeMap::from([((0, 0), near)]));
        let sources = ["add('Save')\n", "// add('Save')\n"].map(source_of);
        let text = text_of(&sources, &[], &kept(&[], &[]));
        let near = Near {
            given: 3,
            own: 1,
            ..Near::default()
        };
        assert_eq!(text.nears, BTreeMap::from([((0, 0), near)]));
    }

    #[test]
    fn of_two_places_the_first_thing_that_differs_tells_which_is_nearer() {
        // One that says so of the thing at `index`, `much` of each after that, and
        // nothing of each before it.
        let of = |index: usize, much: usize| {
            let says = |at: usize| match at.cmp(&index) {
                Ordering::Less => 0,
                Ordering::Equal => 1,
                Ordering::Greater => much,
            };
            let shares = |at: usize| Shared((1 << says(at)) - 1);
            Near {
                code: shares(0),
                is_in_code: says(1) > 0,
                given: says(2),
                mark: says(3),
                lines: says(4),
                own: says(5),
                next_to: shares(6),
                kind: says(7),
                words: says(8),
                line: says(9),
            }
        };
        for index in 1..10 {
            assert!(of(index - 1, 0) > of(index, 9), "{index}");
        }
    }

    #[test]
    fn each_sign_tells_alone_and_a_hint_tells_less() {
        let none = Near::default();
        let signs = [
            Near {
                code: Shared(1),
                is_in_code: true,
                ..none
            },
            Near { given: 1, ..none },
            Near { lines: 1, ..none },
            Near {
                next_to: Shared(1),
                ..none
            },
        ];
        for near in signs {
            assert!(
                near.is_surely_nearer(&none) && near.is_nearer(&none),
                "{near:?}"
            );
            assert!(!none.is_nearer(&near), "{near:?}");
        }
        let hints = [
            Near {
                code: Shared(1),
                ..none
            },
            Near { words: 1, ..none },
            Near { line: 1, ..none },
        ];
        for near in hints {
            assert!(
                !near.is_surely_nearer(&none) && near.is_nearer(&none),
                "{near:?}"
            );
        }
        // The rest tells no more than which of two is looked at first.
        for near in [Near { own: 1, ..none }, Near { kind: 1, ..none }] {
            assert!(near > none && !near.is_nearer(&none), "{near:?}");
        }
        // However much one says, it does not make up for another.
        let one = Near {
            next_to: Shared(7),
            ..none
        };
        let other = Near { given: 1, ..none };
        assert!(one.is_surely_nearer(&other) && other.is_surely_nearer(&one));
        // What both are in tells nothing, though it is all there is around one.
        let one = Near {
            code: Shared(1),
            is_in_code: true,
            ..none
        };
        let other = Near {
            code: Shared(3),
            ..none
        };
        assert!(!one.is_nearer(&other));
    }

    #[test]
    fn what_one_place_has_alone_tells_however_much_the_other_has() {
        let none = Near::default();
        let shared = [Shared(1), Shared(6)];
        let code = shared.map(|code| Near { code, ..none });
        let all_its_code = code.map(|near| Near {
            is_in_code: true,
            ..near
        });
        let next_to = shared.map(|next_to| Near { next_to, ..none });
        for ([one, other], is_sure) in [(code, false), (all_its_code, true), (next_to, true)] {
            for (one, other) in [(one, other), (other, one)] {
                assert_eq!(one.is_surely_nearer(&other), is_sure, "{one:?}");
                assert!(one.is_nearer(&other), "{one:?}");
            }
        }
    }

    #[test]
    fn what_marks_a_text_tells_before_all_the_rest() {
        let none = Near::default();
        let marked = Near { mark: 1, ..none };
        for near in [Near { given: 9, ..none }, Near { words: 1, ..none }] {
            assert!(marked.is_surely_nearer(&near), "{near:?}");
            assert!(!near.is_nearer(&marked), "{near:?}");
            assert_eq!(marked.or(near), marked);
            assert_eq!(near.or(marked), marked);
        }
    }

    #[test]
    fn the_most_of_two_is_the_most_that_each_thing_says() {
        let shares = |count: usize| Shared((1 << count) - 1);
        let of = |[one, other]: [usize; 2]| Near {
            code: shares(other),
            is_in_code: one > 1,
            given: other,
            mark: 1,
            lines: one,
            own: other,
            next_to: shares(one),
            kind: other,
            words: one,
            line: other,
        };
        assert_eq!(of([1, 2]).or(of([2, 1])), of([2, 2]));
        assert_eq!(of([2, 1]).or(of([1, 2])), of([2, 2]));
    }

    /// Which messages of `text` are gone, where each of `goes_on` is one that is
    /// there now with the ID of one there was.
    fn gone(text: &Text<'_>, goes_on: &[(usize, usize)]) -> BTreeMap<usize, usize> {
        let goes_on = goes_on.iter().map(|(now, then)| {
            let [is, was] = [&text.is[*now], &text.was[*then]];
            (is.saying.range, was.saying.range)
        });
        text.gone(&goes_on.collect())
    }

    #[test]
    fn the_message_that_is_gone_is_the_one_that_none_declared_now_is_near() {
        let of = |name: &str, given: &str| format!("function {name}() {{\n  add({given})\n}}\n");
        let message = "intent('Save')";
        let before = format!(
            "{}{}{}",
            of("a", message),
            of("b", message),
            of("c", message)
        );
        let [b_and_c, c_and_a] =
            [["b", "c"], ["c", "a"]].map(|names| names.map(|name| of(name, message)).concat());
        for (after, says_gone, goes_on, is_gone) in [
            // The two that go on are below where they were, and the first one is
            // the one that is gone.
            (&b_and_c, 2, &[(0, 0), (1, 1)][..], 0),
            (&b_and_c, 0, &[(0, 1), (1, 2)], 0),
            (&c_and_a, 0, &[(0, 1), (1, 2)], 1),
            // One is another message, and none is left that is more likely gone.
            (
                &format!("{before}{}", of("d", message)),
                1,
                &[(0, 0), (2, 2)],
                1,
            ),
            // The ID of none is at the nearest one to that which is gone, or at the
            // nearest one to that whose ID is there.
            (&b_and_c, 2, &[(0, 0)], 2),
            (&b_and_c, 2, &[(1, 1)], 1),
        ] {
            let sources = [source_of(&before), source_of(after)];
            let text = text_of(&sources, &[says_gone], &kept(&[], &[]));
            let found = gone(&text, goes_on);
            assert_eq!(found, BTreeMap::from([(is_gone, 0)]), "{goes_on:?} {after}");
        }
        // Of two that go on where one is gone, that is the one that is told of.
        for (after, are_gone) in [
            (of("a", message), [(1, 1), (2, 0)]),
            (of("b", message), [(0, 0), (2, 1)]),
            (of("c", message), [(0, 0), (1, 1)]),
        ] {
            let sources = [source_of(&before), source_of(&after)];
            let text = text_of(&sources, &[0, 1], &kept(&[], &[]));
            assert_eq!(gone(&text, &[(0, 2)]), BTreeMap::from(are_gone), "{after}");
        }
    }

    #[test]
    fn a_message_goes_on_where_that_is_surely_told_and_none_is_nearer() {
        let of = |name: &str, body: &str| format!("function {name}() {{\n  {body}\n}}\n");
        let [add, string] = ["add(intent('Save'))", "add('Save')"];
        let [row, row_of_string] = ["row(intent('Save'))", "row('Save')"];
        let both = |first: &str| format!("put({first}('Save'), () => track(intent('Save')))");
        // The update says that the ID of the second message is where the one that
        // goes on is now, and that another is gone.
        for (before, after, says_gone, goes_on, is_gone) in [
            // One that is where a string was is that string.
            (
                [of("a", add), of("b", string), of("c", row)].concat(),
                [of("a", string), of("b", add)].concat(),
                0,
                (1, 2),
                0,
            ),
            (
                of("a", &format!("{add}\n  {row_of_string}")) + &of("b", "put(intent('Save'))"),
                of("a", &format!("ad('Save')\n  {row}")),
                0,
                (1, 2),
                0,
            ),
            // One that is where a string still is is none, and moved there.
            (
                [of("a", string), of("b", add), of("c", row)].concat(),
                [of("a", string), of("a", add), of("c", row_of_string)].concat(),
                1,
                (1, 2),
                2,
            ),
            // It is given to what the second one was, and is in what the first one
            // was, or something else tells that it is either.
            (
                of("a", &both("intent")),
                of("a", &format!("el.title = 'Save'\n  {}", both("intnt"))),
                0,
                (2, 1),
                0,
            ),
            (
                [of("a", row), of("b", add)].concat(),
                [of("a", add), of("b", string)].concat(),
                0,
                (0, 1),
                0,
            ),
            // The names in its statement alone tell that it is the first one.
            (
                of("a", "add(x, intent('Save'))\n  add(y, intent('Save'))"),
                of("a", "add(x, 1, intent('Save'))"),
                0,
                (0, 1),
                0,
            ),
        ] {
            let sources = [source_of(&before), source_of(&after)];
            let text = text_of(&sources, &[says_gone], &kept(&[], &[]));
            let found = gone(&text, &[goes_on]);
            assert_eq!(found, BTreeMap::from([(is_gone, 0)]), "{after}");
        }
        // A hint alone does not tell that, and none speaks against what does.
        let alike = add.to_owned() + "\n";
        for (before, after, hint, is_gone) in [
            (alike.repeat(2), alike, (0, 0), 0),
            (
                [of("a", add), of("b", add)].concat(),
                of("a", add),
                (1, 0),
                1,
            ),
        ] {
            let sources = [source_of(&before), source_of(&after)];
            let text = text_of(&sources, &[0], &kept(&[hint], &[]));
            let found = gone(&text, &[(0, 1)]);
            assert_eq!(found, BTreeMap::from([(is_gone, 0)]), "{after}");
        }
    }

    #[test]
    fn the_message_that_is_gone_is_the_one_that_the_update_says_where_none_is_near() {
        let of = |name: &str| format!("function {name}() {{\n  add(intent('Save'))\n}}\n");
        let all = |names: &[&str]| -> String { names.iter().copied().map(of).collect() };
        let before = all(&["a", "b", "c"]);
        // None is compared with another, or the one that is gone alone is.
        for (after, says_gone, goes_on, alone) in [
            (all(&["b", "c"]), 0, [(0, 1), (1, 2)], None),
            (all(&["b", "c"]), 1, [(0, 0), (1, 2)], None),
            (all(&["b", "c"]), 2, [(0, 0), (1, 1)], None),
            (all(&["d", "a", "b"]), 2, [(1, 0), (2, 1)], None),
            (all(&["a", "c"]), 0, [(0, 1), (1, 2)], Some((0, 0))),
        ] {
            let sources = [source_of(&before), source_of(&after)];
            let alone = alone.into_iter().collect();
            let text = few_of(&sources, &[says_gone], &kept(&[], &[]), (&alone, false));
            let found = gone(&text, &goes_on);
            assert_eq!(found, BTreeMap::from([(says_gone, 0)]), "{after}");
        }
        // Nothing tells one from another.
        let one = "add(intent('Save'))\n";
        let two = one.repeat(2);
        let sources = [source_of(&two), source_of(one)];
        for says_gone in 0..2 {
            let text = text_of(&sources, &[says_gone], &kept(&[], &[]));
            let found = gone(&text, &[(0, 1 - says_gone)]);
            assert_eq!(found, BTreeMap::from([(says_gone, 0)]));
        }
    }

    /// Where the text of the first message of `before` is in `after`, where that
    /// is gone and the edit `kept` some of the places.
    fn held(before: &str, after: &str, kept: &Kept) -> Option<Held> {
        held_of_few(before, after, kept, (&Untouched::new(), true))
    }

    /// The same, where those `alone` are compared with no other one, and the
    /// rest is where it is few.
    fn held_of_few(
        before: &str,
        after: &str,
        kept: &Kept,
        few: (&Untouched, bool),
    ) -> Option<Held> {
        let sources = [before, after].map(source_of);
        let text = few_of(&sources, &[], kept, few);
        let gone = text.was.iter().position(Spot::is_message).unwrap();
        held_in(&text, &[gone]).remove(&gone)
    }

    /// Where the text of each message at `gone` is in `text`. A comment has the
    /// code of one where it gives the text to what is right before that.
    fn held_in(text: &Text<'_>, gone: &[usize]) -> BTreeMap<usize, Held> {
        let holds = (0..text.is.len()).filter(|now| {
            let saying = text.is[*now].saying;
            saying.is_in == In::Comment && saying.given.mark == Some('(')
        });
        text.held(&gone.iter().copied().collect(), &holds.collect())
    }

    #[test]
    fn one_there_was_is_at_a_single_place() {
        let none = kept(&[], &[]);
        let before = "add(intent('Save'))\nrow('Save')\n";
        assert_eq!(held(before, "row('Save')\n", &none), None);
        // The nearest one to it is that one, and the other one is the message.
        for after in [
            "row('Save')\nf(1)\nrow('Save', 1)\n",
            "row('Save')\nput('Save')\n",
        ] {
            assert_eq!(
                held(before, after, &none),
                Some(Held::Strings(vec![(1, false)])),
                "{after}"
            );
        }
        // Where that may be the message, no other one is told to be it.
        let words = kept(&[(0, 0), (1, 1)], &[]);
        assert_eq!(
            held(
                "add(intent('Save'))\nf(1)\nrow('Save')\n",
                "f(1)\nrow('Save')\ng(1)\nrow('Save')\n",
                &words
            ),
            Some(Held::Strings(vec![(0, false), (1, false)]))
        );
        // It is no place where a message is.
        assert_eq!(
            held(
                "add(intent('Save'))\nf(1)\nrow('Save')\n",
                "f(1)\nrow(intent('Save'))\ng(1)\nrow('Save')\n",
                &none
            ),
            None
        );
    }

    #[test]
    fn what_a_call_marks_now_is_no_string_that_it_did_not() {
        let before = "title = 'Save'\nrow('Save')\n";
        let import = "import { intent } from 'intlif'\n";
        let none = kept(&[], &[]);
        assert_eq!(held(before, "row('Save')\n", &none), None);
        assert_eq!(held(before, "row(noIntent('Save'))\n", &none), None);
        assert_eq!(
            held(before, &format!("{import}row(intent('Save'))\n"), &none),
            Some(Held::Strings(vec![(0, false)]))
        );
    }

    #[test]
    fn it_is_told_whether_anything_says_that_a_string_is_the_message() {
        let none = kept(&[], &[]);
        let in_a = |code: &str| format!("function a() {{\n  {code}\n}}\n");
        let import = "import { intent } from 'intlif'\n";
        for (before, after, is_told) in [
            ("add(intent('Save'))\n", "add('Save')\n", true),
            ("add(intent('Save'))\n", "put('Save')\n", false),
            // What it is in alone says nothing of it.
            (&in_a("add(intent('Save'))"), &in_a("put('Save')"), false),
            (
                "add(intent('Save'))\n",
                &format!("{import}put(intent('Save'))\n"),
                true,
            ),
            // One there was that is gone may be the one that is there now.
            (
                "a(1)\nadd(intent('Save'))\nadd('Save')\n",
                "a(1)\nadd('Save')\n",
                false,
            ),
        ] {
            assert_eq!(
                held(before, after, &none),
                Some(Held::Strings(vec![(0, is_told)])),
                "{after}"
            );
        }
        // One that is found is at no other place.
        assert_eq!(
            held(
                "a(1)\nadd(intent('Save'))\nb(1)\nadd('Save')\n",
                "a(1)\nadd('Save')\nb(1)\nadd('Save')\n",
                &none
            ),
            Some(Held::Strings(vec![(0, true)]))
        );
        // An edit that left the message there word by word says so.
        assert_eq!(
            held(
                "add(intent('Save'))\n",
                "put('Save')\n",
                &kept(&[(0, 0)], &[])
            ),
            Some(Held::Strings(vec![(0, true)]))
        );
    }

    #[test]
    fn all_that_was_next_to_a_text_tells_more_than_a_part_of_it() {
        let none = kept(&[], &[]);
        let before = "a()\nput(intent('Save'))\nc()\nb()\nrow('Save')\nc()\n";
        assert_eq!(held(before, "b()\nadd('Save')\nc()\n", &none), None);
        assert_eq!(
            held(before, "a()\nadd('Save')\nc()\n", &none),
            Some(Held::Strings(vec![(0, false)]))
        );
    }

    #[test]
    fn one_string_more_is_named_for_the_message_that_is_the_nearest_to_it() {
        let named = |before: &str, after: &str, gone: &[usize]| {
            let sources = [before, after].map(source_of);
            let held = held_in(&text_of(&sources, gone, &kept(&[], &[])), gone);
            let places = held.into_iter().map(|(then, held)| match held {
                Held::Strings(places) => (then, places.iter().map(|(now, _)| *now).collect()),
                Held::Comment(now) => (then, vec![now]),
            });
            places.collect::<Vec<(usize, Vec<usize>)>>()
        };
        let two = "add(intent('Save'))\nadd(intent('Save'))\n";
        // It is the first of two that are as near.
        assert_eq!(
            named(two, &"add('Save')\n".repeat(3), &[0, 1]),
            [(0, vec![0, 2]), (1, vec![1])]
        );
        // A comment that has the code of none is that of none.
        assert_eq!(
            named(
                "function a() {\n  add(intent('Save'))\n}\nadd(intent('Save'))\n",
                "function a() {\n  // 'Save' is here\n}\nput('Save')\n",
                &[0, 1]
            ),
            [(0, vec![0])]
        );
    }

    #[test]
    fn a_string_that_an_annotation_kept_is_one_there_was_unless_something_says_more() {
        let words = |pairs: &[(usize, usize)]| kept(pairs, &[]);
        let asked = Some(Held::Strings(vec![(0, false)]));
        let before = "add(intent('Save'))\nkept('Save')\n";
        // What it is given to is enough, and so is that the edit left it, where it
        // is given in the way it was.
        for by_words in [&[][..], &[(1, 0)], &[(0, 0)]] {
            let found = held(before, "kept('Save')\n", &words(by_words));
            assert_eq!(found, None, "{by_words:?}");
        }
        for (after, by_words, left) in [
            ("keptAll('Save')\n", &[(1, 0)][..], &None),
            ("keptAll('Save')\n", &[], &asked),
            ("keptAll(['Save'])\n", &[(1, 0)], &asked),
            ("keptAll({ id: 'Save' })\n", &[(1, 0)], &asked),
        ] {
            assert_eq!(held(before, after, &words(by_words)), *left, "{after}");
        }
        // A sign that it is the message speaks against it, and so does a hint
        // where no sign says more of the string.
        let of = |name: &str, code: &str| format!("function {name}() {{\n  {code}\n}}\n");
        let (message, string) = (of("a", "add(intent('Save'))"), of("b", "kept('Save')"));
        assert_eq!(
            held(&(message + &string), &of("a", "kept('Save')"), &words(&[])),
            asked
        );
        let before = "kept(intent('Save'))\nkept('Save')\n";
        for (by_words, left) in [(&[][..], &None), (&[(1, 0)], &None), (&[(0, 0)], &asked)] {
            let found = held(before, "kept('Save')\n", &words(by_words));
            assert_eq!(found, *left, "{by_words:?}");
        }
    }

    #[test]
    fn the_most_that_any_message_says_is_held_against_a_string() {
        // One is in the function, and the other one is given to the same.
        let before =
            "function a() {\n  add(intent('Save'))\n  row('Save')\n}\nrow(intent('Save'))\n";
        let after = "function a() {\n  row('Save')\n}\n";
        let sources = [before, after].map(source_of);
        for (gone, left) in [
            (&[0][..], BTreeMap::new()),
            (&[2], BTreeMap::new()),
            (
                &[0, 2],
                BTreeMap::from([(0, Held::Strings(vec![(0, false)]))]),
            ),
        ] {
            let text = text_of(&sources, gone, &kept(&[], &[]));
            assert_eq!(held_in(&text, gone), left, "{gone:?}");
        }
    }

    #[test]
    fn a_message_is_settled_at_the_nearest_place_where_no_string_there_was_is_nearer() {
        // The edit seems to have put the message where `put('Save')` is, which
        // counts unless the message is settled at the place that is decided about.
        let put = |now: usize| kept(&[(0, now)], &[]);
        let asked = |places: &[usize]| {
            let places = places.iter().map(|now| (*now, false));
            Some(Held::Strings(places.collect()))
        };
        let of_a = |code: &str| format!("function a() {{\n  {code}\n}}\n");
        for (before, after, now, left) in [
            (
                "add(intent('Save'))\nput('Save')\n",
                "add(noIntent('Save'))\nput('Save')\n",
                1,
                None,
            ),
            // A string was decided about there.
            (
                "add(intent('Save'))\nadd(noIntent('Save'))\nput('Save')\n",
                "add(noIntent('Save'))\nput('Save')\n",
                1,
                asked(&[1]),
            ),
            // One that was not is as near.
            (
                "add(intent('Save'))\nadd('Save')\nput('Save')\n",
                "add(noIntent('Save'))\nput('Save')\n",
                1,
                asked(&[1]),
            ),
            // One is nearer by one thing, and the message by another.
            (
                &(of_a("add(intent('Save'))") + "row('Save')\nput('Save')\n"),
                &(of_a("row(noIntent('Save'))") + "put('Save')\n"),
                1,
                asked(&[1]),
            ),
            // Another place is nearer.
            (
                &(of_a("add(intent('Save'))") + "put('Save')\n"),
                &(of_a("b('Save')") + "add(noIntent('Save'))\nput('Save')\n"),
                2,
                asked(&[0, 2]),
            ),
            // One that a message is at is none of those, however near it is.
            (
                "add(intent('Save'))\nput('Save')\n",
                "add(noIntent('Save'))\nput('Save')\nadd(intent('Save'))\n",
                1,
                None,
            ),
            // Nor is a message a string there was.
            (
                "add(intent('Save'))\nc(1)\nadd(intent('Save'))\nd(1)\nput('Save')\n",
                "c(1)\nadd(noIntent('Save'))\nd(1)\nput('Save')\nadd(intent('Save'))\n",
                1,
                None,
            ),
            // What an annotation there was is above is not decided about anew.
            (
                "kept(intent('Save'))\nput('Save')\n",
                "kept('Save')\nput('Save')\n",
                1,
                Some(Held::Strings(vec![(0, true), (1, false)])),
            ),
        ] {
            assert_eq!(held(before, after, &put(now)), left, "{before}{after}");
        }
    }

    #[test]
    fn a_message_that_was_decided_about_is_brought_back_by_a_sign_alone() {
        let before = "a(1)\nadd(intent('Save'))\nb(1)\nf(c, () => { row('Save') })\n";
        let after = |given: &str| format!("a(1)\n{given}\nb(1)\nf(c, () => {{ put('Save') }})\n");
        let hint = kept(&[(0, 0), (0, 1)], &[]);
        let sign = kept(&[(0, 0)], &[(0, 1)]);
        let decided = after("add(noIntent('Save'))");
        assert_eq!(held(before, &decided, &hint), None);
        assert_eq!(
            held(before, &decided, &sign),
            Some(Held::Strings(vec![(1, false)]))
        );
        // It does no less where a comment holds it, and nothing says so where it
        // is not decided about.
        let commented = after("// add('Save')");
        assert_eq!(held(before, &commented, &hint), Some(Held::Comment(1)));
        assert_eq!(
            held(before, &after("add('Save')"), &hint),
            Some(Held::Strings(vec![(0, true), (1, true)]))
        );
    }

    #[test]
    fn where_there_are_many_no_more_than_the_rest_is_compared() {
        let before = "row('Save')\nadd(intent('Save'))\nput('Save')\n";
        let after = "row('Save')\nput('Save')\n";
        let kept = kept(&[], &[(0, 0)]);
        let alone = &kept.on_lines;
        assert_eq!(held_of_few(before, after, &kept, (alone, true)), None);
        // The rest is not known then, unless it is few.
        assert_eq!(
            held_of_few(before, after, &kept, (alone, false)),
            Some(Held::Strings(vec![(1, false)]))
        );
        // What the edit kept is what it was, whatever else it is near.
        let after = "add('Save')\n";
        assert_eq!(held_of_few(before, after, &kept, (alone, true)), None);
        assert_eq!(
            held(before, after, &kept),
            Some(Held::Strings(vec![(0, true)]))
        );
    }
}
