// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! What an edit leaves in the source of a message that is declared no more.
//!
//! An update retires the ID of a message whose declaration is gone, and its
//! translations go with it. An edit that puts a message out of use for a
//! while, or that breaks it by mistake, leaves its text in the file: in a
//! comment, or in a string that nothing decides about, as every string given
//! to `intent()` is once the module it is imported from is misspelt. So an
//! update looks for the text there before it retires the ID.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::ops::Range;

use intlify_authoring::{ByteRange, SourceSnapshot};
use intlify_authoring_identity::{AdmittedRegistry, Classification, RegistryEntry, SourceEdit};
use intlify_authoring_js::KeptStrings;
use intlify_local_host::host::StoredState;

use crate::analysis::Strings;
use crate::identity::{kept_bytes, Undeclared};
use crate::place::{excerpt, Place, Places};
use crate::replaced::Replaced;
use crate::sayings::{
    is_of_name, names, part, said, that_holds, Given, In, Saying, Source, QUOTES,
};
use crate::sources::CapturedUnit;

/// The messages that are declared no more and whose text is still in their
/// file.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Remains {
    /// Those whose text is a string that was not decided about.
    pub(crate) undecided: Vec<Undeclared>,
    /// Those whose text is in a comment: where it is now, and the ID of each.
    pub(crate) commented: Vec<(Place, String)>,
}

/// The sources of an update, to look for the text of a message in.
pub(crate) struct Sources<'a> {
    /// The registry before the update.
    pub(crate) base: &'a AdmittedRegistry,
    /// The sources kept with it.
    pub(crate) kept: &'a StoredState,
    /// What changed in each unit since then.
    pub(crate) edits: &'a [SourceEdit],
    /// The units as they are now.
    pub(crate) units: &'a [CapturedUnit],
    /// The places in them.
    pub(crate) places: &'a Places<'a>,
}

impl Sources<'_> {
    /// What is left of the messages of `gone`, which are in the order they
    /// were written, where the update is that `classification` is of. `strings`
    /// are those of the sources that were kept, and those of the units now.
    pub(crate) fn remains_of(
        &self,
        classification: &Classification,
        gone: &[&RegistryEntry],
        strings: (&Strings, &Strings),
    ) -> Remains {
        let mut remains = Remains::default();
        let of_one_unit =
            gone.chunk_by(|one, next| one.declaration().source() == next.declaration().source());
        for gone in of_one_unit {
            let before = gone[0].declaration().source();
            let Some(unit) = self.changed(before, classification, strings) else {
                continue;
            };
            let messages: Vec<(ByteRange, &str)> = gone
                .iter()
                .map(|entry| {
                    let bytes = kept_bytes(self.kept, entry.declaration());
                    let words = bytes.and_then(|bytes| std::str::from_utf8(bytes).ok());
                    (entry.declaration().range(), words.unwrap_or(""))
                })
                .collect();
            let left = unit.left_of(&messages);
            for ((entry, (_, words)), left) in gone.iter().zip(messages).zip(left) {
                let id = || entry.intent_id().value().as_str().to_owned();
                let place = |at: u64| Place {
                    text: excerpt(words),
                    ..self
                        .places
                        .at(&unit.unit.snapshot, ByteRange::new(at, at).ok())
                };
                match left {
                    Left::Strings(at) => {
                        let mut places = at.into_iter().map(place);
                        remains
                            .undecided
                            .extend(places.next().map(|place| Undeclared {
                                id: id(),
                                place,
                                others: places.collect(),
                            }));
                    }
                    Left::Comment(at) => remains.commented.push((place(at), id())),
                }
            }
        }
        remains
    }

    /// The unit an edit made of `before`, unless the unit is gone.
    fn changed<'a>(
        &'a self,
        before: &SourceSnapshot,
        classification: &Classification,
        (there_were, there_are): (&'a Strings, &'a Strings),
    ) -> Option<Changed<'a>> {
        let edit = self
            .edits
            .iter()
            .find(|edit| edit.before() == Some(before))?;
        let unit = self
            .units
            .iter()
            .find(|unit| edit.after() == Some(&unit.snapshot))?;
        let kept = self
            .kept
            .sources
            .iter()
            .find(|source| &source.snapshot == before)?;
        let entries = self.base.snapshot().entries().iter();
        let were = entries
            .filter(|entry| entry.declaration().source() == before)
            .map(|entry| entry.declaration().range());
        let declarations = classification.declarations().iter();
        let are = declarations
            .filter(|(declaration, _)| declaration.source() == &unit.snapshot)
            .map(|(declaration, _)| declaration.range());
        Some(Changed::of(
            edit,
            Unit::of(&kept.bytes, before, were, there_were)?,
            Unit::of(&unit.bytes, &unit.snapshot, are, there_are)?,
            unit,
        ))
    }
}

/// A source at one time: before an edit, or after it.
struct Unit<'a> {
    text: &'a str,
    /// Where it declares messages.
    messages: Vec<ByteRange>,
    decided: Decided<'a>,
}

impl<'a> Unit<'a> {
    /// The one at `source`, which holds `bytes` and declares `messages`, with
    /// its strings among `strings`.
    fn of(
        bytes: &'a [u8],
        source: &SourceSnapshot,
        messages: impl Iterator<Item = ByteRange>,
        strings: &'a Strings,
    ) -> Option<Self> {
        let undecided = strings.undecided.iter();
        let undecided = undecided.filter(|(of, _)| of == source);
        let kept = strings.kept.iter().filter(|kept| kept.source() == source);
        Some(Self {
            text: std::str::from_utf8(bytes).ok()?,
            messages: messages.collect(),
            decided: Decided::of(undecided.map(|(_, range)| *range), kept),
        })
    }
}

/// What is decided about the strings of a source, besides those that are
/// decided about by themselves.
#[derive(Default)]
struct Decided<'a> {
    /// Where its strings are that nothing decides about.
    undecided: BTreeSet<ByteRange>,
    /// The reasons its annotations give.
    reasons: BTreeSet<&'a str>,
    /// The reason of the annotation that is above each string it keeps.
    under: BTreeMap<ByteRange, &'a str>,
}

impl<'a> Decided<'a> {
    /// That nothing decides about the strings at `undecided`, and annotations
    /// do about those of `kept`.
    fn of(
        undecided: impl Iterator<Item = ByteRange>,
        kept: impl Iterator<Item = &'a KeptStrings>,
    ) -> Self {
        let mut decided = Self {
            undecided: undecided.collect(),
            ..Self::default()
        };
        for kept in kept {
            decided.reasons.insert(kept.reason());
            let strings = kept.strings().iter();
            decided
                .under
                .extend(strings.map(|range| (*range, kept.reason())));
        }
        decided
    }

    /// What decides about the string at `string`, where `before` is what was
    /// decided before the edit.
    fn by(&self, string: ByteRange, before: &Self) -> By {
        if self.undecided.contains(&string) {
            return By::Nothing;
        }
        match self.under.get(&string) {
            Some(reason) if before.reasons.contains(reason) => By::Around,
            _ => By::Itself,
        }
    }
}

/// A unit an edit changed.
struct Changed<'a> {
    replaced: Replaced<'a>,
    /// The lines the edit changed, before it and after it.
    lines: Vec<(Range<u64>, Range<u64>)>,
    before: Source<'a>,
    after: Source<'a>,
    unit: &'a CapturedUnit,
    /// What was decided about the strings before, and what is so now.
    decided: (Decided<'a>, Decided<'a>),
}

/// What decides about a string that is no message.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum By {
    /// `noIntent()`, the place it is written in, or an annotation that gives a
    /// reason none did before.
    Itself,
    /// An annotation that gives a reason one did before, and that is there for
    /// the strings that one was above.
    Around,
    /// Nothing.
    Nothing,
}

/// What is left of a message that is gone.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Left {
    /// The strings that may hold its text, by where each is, the likeliest
    /// first: none where it is gone for good.
    Strings(Vec<u64>),
    /// A comment that holds its code, by where that is.
    Comment(u64),
}

/// Where a text is, as the edit tells it.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum At {
    /// Where the edit left the text as it was: its bytes now.
    Kept(u64, u64),
    /// On lines the edit changed, or that it wrote for them.
    Written(usize),
}

/// A place that says a text: a string, a comment or, before the edit, a message
/// that is gone.
struct Spot<'a> {
    saying: Saying<'a>,
    at: At,
    /// Which message it was, if it was one.
    message: Option<usize>,
    by: By,
}

impl<'a> Spot<'a> {
    const fn start(&self) -> u64 {
        self.saying.range.start()
    }

    /// What it gives the text to, whatever marks the text.
    const fn to(&self) -> Given<'a> {
        self.saying.given.to()
    }

    /// What tells a text that the edit left as it was. What it is given to is a
    /// part of that, since the edit may have changed that alone.
    fn as_it_was(&self) -> Option<(At, In, Given<'a>)> {
        matches!(self.at, At::Kept(..)).then(|| (self.at, self.saying.is_in, self.to()))
    }
}

/// What the messages that are gone were given to, and where they were.
struct Gone<'a> {
    to: BTreeSet<Given<'a>>,
    in_any_call: BTreeSet<Given<'a>>,
    on_their_line: BTreeSet<Given<'a>>,
    at: BTreeSet<At>,
}

impl<'a> Gone<'a> {
    /// Those of `was`.
    fn of(was: &[Spot<'a>]) -> Self {
        let gone = || was.iter().filter(|was| was.message.is_some());
        Self {
            to: gone().map(Spot::to).collect(),
            in_any_call: gone().map(|was| was.to().on_its_line()).collect(),
            on_their_line: gone().map(|was| was.saying.given.on_its_line()).collect(),
            at: gone().map(|was| was.at).collect(),
        }
    }

    /// What the string at `spot` is given to, unless one of the messages was.
    fn other_to(&self, spot: &Spot<'a>) -> Option<Given<'a>> {
        let is_other = spot.saying.is_in == In::String && !self.to.contains(&spot.to());
        is_other.then(|| spot.to())
    }

    /// The same, whatever call that is in, unless one of the messages was given
    /// to the like in any.
    fn other_in_any_call(&self, spot: &Spot<'a>) -> Option<Given<'a>> {
        let to = self.other_to(spot)?.on_its_line();
        (!self.in_any_call.contains(&to)).then_some(to)
    }

    /// What `spot` gives the text to on its line, where it does so in `is_in`,
    /// unless one of the messages did.
    fn other_on_its_line(&self, spot: &Spot<'a>, is_in: In) -> Option<Given<'a>> {
        let given = spot.saying.given.on_its_line();
        let is_other = !given.name.is_empty() && !self.on_their_line.contains(&given);
        (is_other && spot.saying.is_in == is_in).then_some(given)
    }
}

/// The places that say a text, before the edit and now, of which it is not
/// told yet which is which.
struct Rest<'a> {
    was: Vec<&'a Spot<'a>>,
    is: Vec<&'a Spot<'a>>,
}

impl<'a> Rest<'a> {
    /// What is left of `was` and `is` once each place is taken out that says
    /// what one said before that was no message; and of those taken out, the
    /// strings that may be a message all the same, for when no other is left.
    ///
    /// A place says what one said before where the edit left the text as it
    /// was, or where it gives the text to the same, unless a message did, and
    /// where no more was decided about that than is about this; under an
    /// annotation that was there, only the former tells it. Any other may be
    /// what a message became: to ask about one string more costs a developer a
    /// look, and to ask about none costs them the translations. So where every
    /// string was decided about, as in what builds, each that the edit wrote
    /// and that nothing new decides about is asked about.
    fn of(was: &'a [Spot<'a>], is: &'a [Spot<'a>]) -> (Self, Vec<&'a Spot<'a>>) {
        let gone = Gone::of(was);
        let mut rest = Self {
            was: was.iter().filter(|was| was.message.is_none()).collect(),
            is: is.iter().collect(),
        };
        // One that is decided about can be what any was, and so comes last.
        rest.is.sort_by_key(|is| Reverse(is.by));
        let kept = rest.take(Spot::as_it_was, Spot::as_it_was);
        // Any other that an annotation is around which was there is not told
        // from what a message became.
        let is_around = |is: &mut &Spot<'a>| is.by == By::Around;
        let around: Vec<&Spot<'a>> = rest.is.extract_if(.., is_around).collect();
        // What a comment says now, one said before, or a string did.
        for is_in in [In::Comment, In::String] {
            rest.take(
                |was| gone.other_on_its_line(was, is_in),
                |is| gone.other_on_its_line(is, In::Comment),
            );
        }
        // A string is looked for on the lines it was on before any other. Where
        // none is what it was, one there may be in another call now.
        let there = |spot: &Spot<'a>| Some((spot.at, gone.other_to(spot)?));
        rest.take(there, there);
        let moved = rest.take(|was| gone.other_to(was), |is| gone.other_to(is));
        let there = |spot: &Spot<'a>| Some((spot.at, gone.other_in_any_call(spot)?));
        rest.take(there, there);
        rest.is.extend(around);
        let mut maybe = rest.like_what_came(&gone, kept);
        // One may have come to where a message was, too.
        let moved = moved.into_iter().map(|(_, is)| is);
        maybe.extend(moved.filter(|is| gone.at.contains(&is.at)));
        maybe.retain(|is| is.by != By::Itself);
        rest.was
            .extend(was.iter().filter(|was| was.message.is_some()));
        rest.was.sort_by_key(|was| was.start());
        (rest, maybe)
    }

    /// Those of `kept`, which the edit left as they were, that may be a message
    /// that looks the same now, since what was there may be one that came.
    fn like_what_came(
        &self,
        gone: &Gone<'a>,
        kept: Vec<(&'a Spot<'a>, &'a Spot<'a>)>,
    ) -> Vec<&'a Spot<'a>> {
        let came = |is_in: In| {
            // One that is where a message was is what that became.
            let came = self.is.iter().filter(|is| !gone.at.contains(&is.at));
            came.filter(move |is| is.saying.is_in == is_in)
        };
        let strings: BTreeSet<Given<'_>> = came(In::String).map(|is| is.to()).collect();
        let comments: BTreeSet<Given<'_>> = came(In::Comment)
            .map(|is| is.saying.given.on_its_line())
            .collect();
        let kept = kept.into_iter().map(|(_, is)| is);
        kept.filter(|is| {
            strings.contains(&is.to())
                || (!strings.is_empty() && gone.to.contains(&is.to()))
                || comments.contains(&is.saying.given.on_its_line())
        })
        .collect()
    }

    /// Take out those that are the same by what `of_was` and `of_is` say of
    /// them, the first of the one with the first of the other. One that was
    /// decided about is not one that is less so now, and is one of its like
    /// before any other.
    fn take<K: Copy + Ord>(
        &mut self,
        of_was: impl Fn(&Spot<'a>) -> Option<K>,
        of_is: impl Fn(&Spot<'a>) -> Option<K>,
    ) -> Vec<(&'a Spot<'a>, &'a Spot<'a>)> {
        let mut same: BTreeMap<(K, By), VecDeque<&Spot<'_>>> = BTreeMap::new();
        for was in &self.was {
            if let Some(key) = of_was(was) {
                same.entry((key, was.by)).or_default().push_back(was);
            }
        }
        let mut taken = Vec::new();
        self.is.retain(|is| {
            let by = [By::Itself, By::Around, By::Nothing].into_iter();
            let mut by = by.filter(|by| *by >= is.by);
            let was =
                of_is(is).and_then(|key| by.find_map(|by| same.get_mut(&(key, by))?.pop_front()));
            taken.extend(was.map(|was| (was, *is)));
            was.is_none()
        });
        let ranges: BTreeSet<ByteRange> = taken.iter().map(|(was, _)| was.saying.range).collect();
        self.was.retain(|was| !ranges.contains(&was.saying.range));
        taken
    }
}

/// The marks between a name and a text that code has and a remark has not, as
/// it has a colon.
const MARKS_OF_CODE: [char; 8] = ['(', '[', '{', '=', '?', '|', '&', '+'];

impl<'a> Changed<'a> {
    /// What `edit` made of `unit`, which was `before` and is `after`.
    fn of(edit: &'a SourceEdit, before: Unit<'a>, after: Unit<'a>, unit: &'a CapturedUnit) -> Self {
        let source = |text, messages| Source::of(text, unit.kind.grammar(), messages);
        let replaced = Replaced::by(edit);
        Self {
            lines: replaced.lines(before.text),
            replaced,
            before: source(before.text, before.messages),
            after: source(after.text, after.messages),
            unit,
            decided: (before.decided, after.decided),
        }
    }

    /// What is left of each of `messages`. Each was declared at its range before
    /// the edit, and said what comes with that.
    fn left_of(&self, messages: &[(ByteRange, &str)]) -> Vec<Left> {
        let mut gone: BTreeMap<String, BTreeMap<ByteRange, usize>> = BTreeMap::new();
        for (index, (range, words)) in messages.iter().enumerate() {
            gone.entry(said(words)).or_default().insert(*range, index);
        }
        let mut before = self.before.sayings(gone.keys().map(String::as_str));
        let mut after = self.after.sayings(gone.keys().map(String::as_str));
        let mut left = vec![Left::Strings(Vec::new()); messages.len()];
        for (text, gone) in &gone {
            let was = before.remove(text.as_str()).unwrap_or_default().into_iter();
            let was = was.map(|saying| {
                let message = gone.get(&saying.range).copied();
                Spot {
                    saying,
                    at: self.at_before(self.without_tag(saying.range)),
                    message,
                    // Any string may be what a message became.
                    by: message.map_or_else(
                        || self.decided.0.by(saying.range, &self.decided.0),
                        |_| By::Nothing,
                    ),
                }
            });
            // A message there was that is not gone is one still, and a string
            // or a comment is none of those there are.
            let was: Vec<Spot<'_>> = was
                .filter(|was| was.message.is_some() || !was.saying.is_message)
                .collect();
            let kept: BTreeSet<At> = was.iter().map(|was| was.at).collect();
            let mut is = after.remove(text.as_str()).unwrap_or_default();
            is.retain(|saying| !saying.is_message);
            let is = is.into_iter().map(|saying| Spot {
                at: self.at_after(saying.range, &kept),
                by: self.decided.1.by(saying.range, &self.decided.0),
                message: None,
                saying,
            });
            let is: Vec<Spot<'_>> = is.collect();
            for (message, is_left) in self.left_in(&was, &is) {
                left[message] = is_left;
            }
        }
        left
    }

    /// What is left of each message that is gone, where `was` are the places
    /// that said its text before the edit, and `is` those that say it now.
    fn left_in<'t>(&self, was: &'t [Spot<'t>], is: &'t [Spot<'t>]) -> BTreeMap<usize, Left> {
        let (mut rest, maybe) = Rest::of(was, is);
        let mut strings = rest.is.clone();
        strings.retain(|is| is.by != By::Itself);
        if strings.is_empty() {
            strings = maybe;
        }
        let mut left: BTreeMap<usize, Vec<u64>> = BTreeMap::new();
        for (was, is) in left_of_each(&rest.was, strings) {
            if let Some(message) = was.message {
                left.entry(message).or_default().push(is.start());
            }
        }
        // A comment is, where it holds the code of a message.
        rest.was.retain(|was| {
            was.message
                .is_none_or(|message| !left.contains_key(&message))
        });
        let gone = was.iter().filter(|was| was.message.is_some());
        let comments = left_of_each(&rest.was, self.put_in(gone, rest.is));
        let mut left: BTreeMap<usize, Left> = left
            .into_iter()
            .map(|(message, at)| (message, Left::Strings(at)))
            .collect();
        for (was, is) in comments {
            if let Some(message) = was.message {
                // It holds the tag of a text too.
                let at = self.tag_before(is.saying.range, self.tag_of(was.saying.range));
                left.entry(message)
                    .or_insert_with(|| Left::Comment(at.unwrap_or(is.start())));
            }
        }
        left
    }

    /// Where the text is that was at `before`.
    fn at_before(&self, before: ByteRange) -> At {
        let text = self.before.part(before);
        let is = self.replaced.by_ends(before);
        let mut is = is.filter(|is| part(self.after.text, is.start, is.end) == text);
        if let Some(is) = is.next() {
            return At::Kept(is.start, is.end);
        }
        let is = self.replaced.reach(before);
        self.written(before, |(before, _)| before)
            .unwrap_or(At::Kept(is.start, is.end))
    }

    /// Where the text is that is at `after` now, some of which were where
    /// `kept` says.
    fn at_after(&self, after: ByteRange, kept: &BTreeSet<At>) -> At {
        let is = At::Kept(after.start(), after.end());
        if kept.contains(&is) {
            return is;
        }
        self.written(after, |(_, after)| after).unwrap_or(is)
    }

    /// The lines the edit changed that have `text`, if some do, where `of`
    /// says which source it is in.
    fn written(
        &self,
        text: ByteRange,
        of: impl Fn(&(Range<u64>, Range<u64>)) -> &Range<u64>,
    ) -> Option<At> {
        let at = text.start();
        let index = self.lines.partition_point(|lines| of(lines).end <= at);
        let lines = of(self.lines.get(index)?);
        (lines.start <= at).then_some(At::Written(index))
    }

    /// What marked the text of the message that was at `was`, such as `mf2`.
    fn tag_of(&self, was: ByteRange) -> &str {
        let words = self.before.part(was);
        &words[..words.find(QUOTES).unwrap_or(0)]
    }

    /// Where the text at `was` was from its quote on, as a string is now, while a
    /// message was from its tag on.
    fn without_tag(&self, was: ByteRange) -> ByteRange {
        let start = was.start() + self.tag_of(was).len() as u64;
        ByteRange::new(start, was.end()).unwrap_or(was)
    }

    /// Where `tag` is, when the unit has it right before the text at `now`.
    fn tag_before(&self, now: ByteRange, tag: &str) -> Option<u64> {
        let from = now.start().checked_sub(tag.len() as u64)?;
        let is_there = !tag.is_empty() && part(self.after.text, from, now.start()) == tag;
        let is_whole = !part(self.after.text, 0, from).ends_with(is_of_name);
        (is_there && is_whole).then_some(from)
    }

    /// The comments of `is` that hold the code of one of the messages at `gone`,
    /// and are no remark that speaks of it: a mark of code or the tag of the
    /// text is before it, or the name next to it on its line, the one before it
    /// or else the first one after it, was next to one of those before too.
    fn put_in<'t>(
        &self,
        gone: impl Iterator<Item = &'t Spot<'t>> + Clone,
        mut is: Vec<&'t Spot<'t>>,
    ) -> Vec<&'t Spot<'t>> {
        is.retain(|is| is.saying.is_in == In::Comment);
        if is.is_empty() {
            return is;
        }
        let tags = gone.clone().map(|was| self.tag_of(was.saying.range));
        let tags: BTreeSet<&str> = tags.collect();
        let beside = gone.flat_map(|was| self.before.beside(was.saying.range));
        let beside: BTreeSet<&str> = beside.collect();
        let after = |range: ByteRange| {
            let end = that_holds(&self.after.comments, range.start())?.end();
            let line = part(self.after.text, range.end(), end).lines().next()?;
            // A remark on the code is none of it.
            let code = line.split("//").next()?.split("/*").next()?;
            names(code).next()
        };
        is.retain(|is| {
            let (given, range) = (&is.saying.given, is.saying.range);
            let is_code = given.mark.is_some_and(|mark| MARKS_OF_CODE.contains(&mark));
            let has_tag = || tags.iter().any(|tag| self.tag_before(range, tag).is_some());
            if is_code || !given.marked.is_empty() || has_tag() {
                return true;
            }
            let before = Some(given.name).filter(|name| !name.is_empty());
            before
                .or_else(|| after(range))
                .is_none_or(|name| beside.contains(&name))
        });
        is
    }
}

/// Which of `is` may be left of each message of `was`: the one where it was, by
/// the name it is given to or by their order. A message that has none there has
/// one that is given to the same, or the first that is left of none. Where that
/// or where it was does not tell one from others, each of those may be, too.
fn left_of_each<'a>(
    was: &[&'a Spot<'a>],
    is: Vec<&'a Spot<'a>>,
) -> Vec<(&'a Spot<'a>, &'a Spot<'a>)> {
    let mut messages = was.to_vec();
    messages.retain(|was| was.message.is_some());
    let mut rest = Rest {
        was: was.to_vec(),
        is: is.clone(),
    };
    let without = |left: &[(&Spot<'a>, &Spot<'a>)]| {
        let has: BTreeSet<Option<usize>> = left.iter().map(|(was, _)| was.message).collect();
        let mut without = messages.clone();
        without.retain(|was| !has.contains(&was.message));
        without
    };
    let name = |spot: &Spot<'a>| Some((spot.at, spot.saying.given.name));
    let mut left = rest.take(name, name);
    left.extend(rest.take(|was| Some(was.at), |is| Some(is.at)));
    let has_none_there = without(&left);
    left.extend(rest.take(|was| Some(was.to()), |is| Some(is.to())));
    // What another string has is left of a message that has none.
    left.retain(|(was, _)| was.message.is_some());
    let taken: BTreeSet<ByteRange> = left.iter().map(|(_, is)| is.saying.range).collect();
    let mut others = is
        .into_iter()
        .filter(|is| !taken.contains(&is.saying.range));
    left.extend(without(&left).into_iter().zip(others.by_ref()));
    let there: BTreeMap<At, &Spot<'_>> = messages.iter().map(|was| (was.at, *was)).collect();
    left.extend(others.filter_map(|is| {
        let was = there.get(&is.at).or_else(|| has_none_there.first())?;
        Some((*was, is))
    }));
    left
}

#[cfg(test)]
mod tests {
    use intlify_authoring::{OwnerIdentity, OwnerKind};
    use intlify_authoring_js::{Grammar, Outline};
    use intlify_local_host::host::derive_edit;

    use super::*;
    use crate::sayings::held;
    use crate::sources::{snapshot_of, unit_of, UnitKind};

    fn unit(text: &str) -> CapturedUnit {
        let owner = OwnerIdentity::new(OwnerKind::Application, "storefront").unwrap();
        let name = unit_of("src/app.ts").unwrap();
        CapturedUnit {
            path: "src/app.ts".to_owned(),
            kind: UnitKind::Script(Grammar::TsModule),
            bytes: text.as_bytes().to_vec(),
            snapshot: snapshot_of(&owner, &name, Grammar::TsModule, text.as_bytes()),
        }
    }

    /// The range of the last `part` of `text`.
    fn at(text: &str, part: &str) -> ByteRange {
        let start = text
            .rfind(part)
            .unwrap_or_else(|| panic!("{part} in {text}")) as u64;
        ByteRange::new(start, start + part.len() as u64).unwrap()
    }

    /// The range of each `part` of `text`.
    fn each(text: &str, part: &str) -> Vec<ByteRange> {
        let found = text.match_indices(part);
        found
            .map(|(start, _)| ByteRange::new(start as u64, (start + part.len()) as u64).unwrap())
            .collect()
    }

    /// `text`, which declares `messages`, and nothing decides about whose
    /// `undecided`.
    fn source(text: &str, messages: Vec<ByteRange>, undecided: Vec<ByteRange>) -> Unit<'_> {
        Unit {
            text,
            messages,
            decided: Decided::of(undecided.into_iter(), std::iter::empty()),
        }
    }

    /// The strings of the code of `text` that are none of `messages`, and are
    /// not right after `noIntent(`.
    fn undecided_in(text: &str, messages: &[ByteRange]) -> Vec<ByteRange> {
        let outline = Outline::of(text, Grammar::TsModule);
        let is_in = |ranges: &[ByteRange], range: &ByteRange| {
            let holds =
                |part: &ByteRange| part.start() <= range.start() && range.end() <= part.end();
            ranges.iter().any(holds)
        };
        let mut strings: Vec<ByteRange> = Vec::new();
        for mark in QUOTES {
            let quotes: Vec<u64> = text.match_indices(mark).map(|(at, _)| at as u64).collect();
            let ends = quotes.windows(2);
            strings.extend(ends.map(|ends| ByteRange::new(ends[0], ends[1] + 1).unwrap()));
        }
        strings.retain(|range| {
            let is_kept = part(text, 0, range.start()).ends_with("noIntent(");
            !is_kept && !is_in(messages, range) && !is_in(outline.comments(), range)
        });
        strings
    }

    /// What the edit that made `after` of `before` left of each of `messages`
    /// that is gone, as is said next to it, nothing deciding about the
    /// `strings` of `after`: what the text is in, and what `after` holds from
    /// there on. `after` declares messages at `declared`.
    fn left_where<'a>(
        (before, messages): (&str, &[(ByteRange, bool)]),
        (after, declared): (&'a str, &[ByteRange]),
        strings: &[ByteRange],
    ) -> Vec<Option<(&'static str, &'a str)>> {
        let (old, new) = (unit(before), unit(after));
        let edit = derive_edit(
            Some((&old.snapshot, &old.bytes)),
            Some((&new.snapshot, &new.bytes)),
            100,
        )
        .unwrap();
        let were: Vec<ByteRange> = messages.iter().map(|(message, _)| *message).collect();
        let undecided = undecided_in(before, &were);
        let changed = Changed::of(
            &edit,
            source(before, were, undecided),
            source(after, declared.to_vec(), strings.to_vec()),
            &new,
        );
        let gone: Vec<(ByteRange, &str)> = messages
            .iter()
            .filter(|(_, is_gone)| *is_gone)
            .map(|(message, _)| (*message, held(before, *message).unwrap()))
            .collect();
        changed
            .left_of(&gone)
            .into_iter()
            .map(|left| {
                let (kind, at) = match left {
                    Left::Strings(at) => ("string", *at.first()?),
                    Left::Comment(at) => ("comment", at),
                };
                Some((kind, &after[usize::try_from(at).unwrap()..]))
            })
            .collect()
    }

    /// [`left_where`], where each of `messages` is gone.
    fn left_of_each<'a>(
        (before, messages): (&str, &[ByteRange]),
        (after, declared): (&'a str, &[ByteRange]),
        strings: &[ByteRange],
    ) -> Vec<Option<(&'static str, &'a str)>> {
        let messages: Vec<_> = messages.iter().map(|message| (*message, true)).collect();
        left_where((before, &messages), (after, declared), strings)
    }

    /// What the edit that made `after` of `before` left of the message whose
    /// text was the last `words` of `before`, nothing deciding about the last
    /// of each of `strings` in `after`.
    fn left<'a>(
        before: &str,
        after: &'a str,
        words: &str,
        strings: &[&str],
    ) -> Option<(&'static str, &'a str)> {
        left_beside(before, after, words, strings, &[])
    }

    /// [`left`], where the last of each of `declared` in `after` is a message.
    fn left_beside<'a>(
        before: &str,
        after: &'a str,
        words: &str,
        strings: &[&str],
        declared: &[&str],
    ) -> Option<(&'static str, &'a str)> {
        let last = |parts: &[&str]| parts.iter().map(|part| at(after, part)).collect::<Vec<_>>();
        left_of_each(
            (before, &[at(before, words)]),
            (after, &last(declared)),
            &last(strings),
        )[0]
    }

    /// What is left of each message of `before` that is gone: whether its text
    /// is in a string or in a comment of `after`, and on which line. A text is
    /// a message right after `intent(` and `title = `, it is decided about
    /// right after `noIntent(`, and nothing decides about any other. `goes_on`
    /// says which of the messages are not gone.
    fn left_on_lines(
        before: &str,
        after: &str,
        goes_on: &[usize],
    ) -> Vec<Option<(&'static str, usize)>> {
        let line = |text: &str, range: ByteRange| {
            let before = part(text, 0, range.start());
            before.rsplit('\n').next().unwrap().to_owned()
        };
        let is_commented = |text: &str, range: ByteRange| {
            let line = line(text, range);
            line.contains("//") || line.rfind("/*") > line.rfind("*/")
        };
        let is_after = |text: &str, range: ByteRange, marks: &[&str]| {
            let line = line(text, range);
            marks.iter().any(|mark| line.ends_with(mark))
        };
        let messages = |text: &str| {
            let mut texts = each(text, "'Save'");
            texts.retain(|range| {
                !is_commented(text, *range) && is_after(text, *range, &["intent(", "title = "])
            });
            texts
        };
        let (were, are) = (messages(before), messages(after));
        let mut strings = each(after, "'Save'");
        strings.retain(|range| {
            let is_decided = are.contains(range) || is_after(after, *range, &["noIntent("]);
            !is_decided && !is_commented(after, *range)
        });
        let were = were.into_iter().enumerate();
        let were: Vec<(ByteRange, bool)> = were
            .map(|(index, range)| (range, !goes_on.contains(&index)))
            .collect();
        let found = left_where((before, &were), (after, &are), &strings);
        let line = |rest: &str| after[..after.len() - rest.len()].matches('\n').count() + 1;
        found
            .into_iter()
            .map(|found| found.map(|(kind, rest)| (kind, line(rest))))
            .collect()
    }

    #[test]
    fn a_string_where_the_message_was_holds_the_text_whatever_became_of_one_beside_it() {
        for (before, after, line) in [
            // The one beside it is decided about, is gone, or is given to
            // something else.
            (
                "add({ label: intent('Save') })\ntrack('Save')\n",
                "add({ label: 'Save' })\ntrack(noIntent('Save', 'An event'))\n",
                1,
            ),
            (
                "add({ label: intent('Save') })\ntrack({ label: 'Save' })\n",
                "add({ label: 'Save' })\n",
                1,
            ),
            (
                "track({ label: 'Save' })\nadd({ label: intent('Save') })\n",
                "add({ label: 'Save' })\n",
                1,
            ),
            (
                "track({ label: 'Save' })\nadd({ label: intent('Save') })\n",
                "track({ label: noIntent('Save', 'An event') })\nadd({ label: 'Save' })\n",
                2,
            ),
            (
                "add({ label: intent('Save') })\nrow(1)\nrow(2)\ntrack({ label: 'Save' })\n",
                "add({ label: 'Save' })\nrow(1)\nrow(2)\ntrack({ label: noIntent('Save', 'An event') })\n",
                1,
            ),
            (
                "add({ label: intent('Save') })\ntrack({ label: 'Save' })\n",
                "add({ label: 'Save' })\ntrack({ event: 'Save' })\n",
                1,
            ),
            // The property is misspelt, or another is written for it.
            (
                "set(box, 'Save')\nbadge.title = 'Save'\n",
                "badge.titl = 'Save'\n",
                1,
            ),
            (
                "set(box, 'Save')\nbadge.title = 'Save'\n",
                "set(box, noIntent('Save', 'A name'))\nset(badge, 'Save')\n",
                2,
            ),
            // The same line has one, and is written otherwise in two places.
            (
                "button(intent('Save'), () => track('Save'))\n",
                "button(intnt('Save'), () => track('Save'));\n",
                1,
            ),
        ] {
            let left = left_on_lines(before, after, &[]);
            assert_eq!(left, [Some(("string", line))], "{after}");
        }
    }

    #[test]
    fn the_string_of_the_message_is_named_and_not_one_beside_it() {
        // Each is on a line of its own, so the line tells which it is.
        for (before, after, left) in [
            (
                "button(\n  intent('Save'),\n  () => track('Save'),\n)\n",
                "button(\n  intnt('Save'),\n  () => track('Save'), 1,\n)\n",
                ("string", 2),
            ),
            (
                "track('Save')\nadd({ label: intent('Save') })\n",
                "log('Save')\nadd({ label: intnt('Save') })\n",
                ("string", 2),
            ),
            // The two are written otherwise, in the order they were in.
            (
                "track(intent('Save'))\ntrack('Save')\n",
                "a.b = 'Save'\nadd({\n  label: 'Save',\n})\n",
                ("string", 1),
            ),
            (
                "track('Save')\nadd({\n  label: intent('Save'),\n})\n",
                "// a.b = 'Save'\n// add('Save')\n",
                ("comment", 2),
            ),
            // One of the two is given to the same.
            (
                "track(intent('Save'))\n",
                "log('Save')\ntrack('Save')\n",
                ("string", 2),
            ),
        ] {
            assert_eq!(left_on_lines(before, after, &[]), [Some(left)], "{after}");
        }
    }

    #[test]
    fn a_text_that_is_decided_about_where_it_was_is_left_nowhere() {
        for (before, after) in [
            (
                "add({ label: intent('Save') })\nadd({ label: 'Save' })\n",
                "add({ label: noIntent('Save', 'A name') })\nadd({ label: 'Save' })\n",
            ),
            (
                "add({ label: 'Save' })\nadd({ label: intent('Save') })\n",
                "add({ label: 'Save' })\nadd({ label: noIntent('Save', 'A name') })\n",
            ),
            (
                "track(intent('Save'))\ntrack('Save')\n",
                "track(noIntent('Save', 'An event'))\ntrack('Save')\n",
            ),
            // The string or the comment that stays was there, and is given to
            // something else than the message was.
            (
                "track(intent('Save'))\nadd({ label: 'Save' })\n",
                "add({ label: 'Save' })\ntrack(noIntent('Save', 'An event'))\n",
            ),
            (
                "track(intent('Save'))\n// track('Save')\n",
                "// track('Save')\ntrack(noIntent('Save', 'An event'))\n",
            ),
            (
                "track('Save')\nbadge.title = 'Save'\n",
                "c()\ntrack(noIntent('Save', 'An event'))\n",
            ),
            // One more is given to the same, and that is decided about.
            (
                "track('Save')\nbadge.title = 'Save'\n",
                "if (a) {\n  track('Save')\n  track(noIntent('Save', 'x'))\n}\n",
            ),
            (
                "track('Save')\nbadge.title = 'Save'\n",
                "if (a) {\n  track(noIntent('Save', 'x'))\n  track('Save')\n}\n",
            ),
        ] {
            assert_eq!(left_on_lines(before, after, &[]), [None], "{after}");
        }
    }

    #[test]
    fn a_string_that_may_be_the_message_holds_its_text() {
        for (before, after, line) in [
            // It gives the text to what the message did, on a line the edit
            // wrote, whatever else there is that something decides about.
            (
                "row('Save', intent('Save'))\n",
                "if (a) {\n    row('Save', noIntent('Save', 'A name'));\n}\n",
                2,
            ),
            (
                "add({ label: 'Save' })\nadd({ label: intent('Save') })\n",
                "add({ label: noIntent('Save', 'A name') })\nadd({ label: 'Save' })\n",
                2,
            ),
            (
                "add({ label: intent('Save') })\n",
                "add({ label: intnt('Save') })\ntrack({ label: noIntent('Save', 'x') })\n",
                1,
            ),
            // The order changed past one that is decided about.
            (
                "add({ label: intent('Save'), event: noIntent('Save', 'x') })\n",
                "add({ event: noIntent('Save', 'x'), label: 'Save' })\n",
                1,
            ),
            // The other is on the line of the message, and is given to
            // something else than any string was, or to what one was.
            (
                "track('Save')\nadd(intent('Save'))\n",
                "trakc('Save')\n// add(intent('Save'))\n",
                1,
            ),
            (
                "badge.title = 'Save'\nadd(1)\nadd(2)\ntrack('Save')\n",
                "track('Save')\nadd(1)\nadd(2)\n",
                1,
            ),
            (
                "track('Save')\nadd(1)\nadd(2)\nbadge.title = 'Save'\n",
                "add(1)\nadd(2)\ntrack('Save')\n",
                3,
            ),
            // One that was decided about is none that is not now, though the
            // edit put it where both were.
            (
                "add(intent('Save'), noIntent('Save', 'A value'))\n",
                "add('Save')\n",
                1,
            ),
            (
                "add(noIntent('Save', 'A value'), intent('Save'))\n",
                "add('Save')\n",
                1,
            ),
            (
                "add(intent('Save'))\ntrack(noIntent('Save', 'x'))\n",
                "track('Save')\n",
                1,
            ),
        ] {
            let left = left_on_lines(before, after, &[]);
            assert_eq!(left, [Some(("string", line))], "{after}");
        }
    }

    #[test]
    fn one_of_two_strings_that_look_the_same_may_be_the_message() {
        // The other is decided about, or commented out, and the edit left the
        // text as it was in this one.
        for (before, after, line) in [
            (
                "add({ label: intent('Save') })\ntrack({ label: 'Save' })\n",
                "track({ label: noIntent('Save', 'x') })\nadd({ label: 'Save' })\n",
                2,
            ),
            (
                "track('Save')\nbadge.title = 'Save'\n",
                "track(noIntent('Save', 'x'))\ntrack('Save')\n",
                2,
            ),
            (
                "add({ label: 'Save' })\nadd({ label: intent('Save') })\n",
                "track(noIntent('Save', 'x'))\nadd({ label: 'Save' })\n",
                2,
            ),
            (
                "add({ label: intent('Save') })\n// add({ label: 'Save' })\n",
                "// add({ label: intent('Save') })\nadd({ label: 'Save' })\n",
                2,
            ),
            (
                "track('Save')\ntrack(intent('Save'))\n",
                "// track('Save')\ntrack('Save')\n",
                2,
            ),
        ] {
            let left = left_on_lines(before, after, &[]);
            assert_eq!(left, [Some(("string", line))], "{after}");
        }
    }

    #[test]
    fn a_message_that_is_gone_is_left_nowhere_whatever_became_of_a_string_beside_it() {
        for (before, after) in [
            // What says the same is where it was, or is in a block.
            (
                "add({ label: intent('Save') })\nadd({ label: 'Save' })\n",
                "add({ label: 'Save' })\n",
            ),
            (
                "add({ label: intent('Save') })\ntrack({ label: 'Save' })\n",
                "if (a) {\n  track({ label: 'Save' })\n}\n",
            ),
            // It gives the text to a member of the same name, in an object.
            (
                "const save = { title: 'Save' }\nbadge.title = 'Save'\n",
                "if (a) {\n  save = { title: 'Save' }\n}\n",
            ),
            // The call around it is gone, and what was in it stays.
            (
                "button(intent('Save'), () => track('Save'))\n",
                "track('Save')\n",
            ),
            (
                "button(intent('Save'), () => track('Save'))\n",
                "if (a) track('Save')\n",
            ),
            // It is commented out, on its line or with the call around it, and
            // what marked the message was not on it.
            ("log('Save')\nadd(intent('Save'))\n", "// log('Save')\n"),
            (
                "row(() => {\n  a.b = 'Save'\n})\nadd(intent('Save'))\n",
                "// row(() => {\n//   a.b = 'Save'\n// })\n",
            ),
            (
                "track({ label: 'Save' })\nadd({ label: intent('Save') })\n",
                "// track({ label: 'Save' })\n",
            ),
            // It is beside a comment that says the same, and both are written
            // again.
            (
                "// track('Save')\ntrack('Save')\nadd(intent('Save'))\n",
                "if (a) {\n  // track('Save')\n  track('Save')\n}\n",
            ),
        ] {
            assert_eq!(left_on_lines(before, after, &[]), [None], "{after}");
        }
    }

    #[test]
    fn a_comment_holds_the_text_of_the_message_though_a_string_beside_it_is_undecided() {
        for (before, after, line) in [
            (
                "track('Save')\nadd(intent('Save'))\n",
                "track('Save')\n// add(intent('Save'))\n",
                2,
            ),
            (
                "button(intent('Save'), () => track('Save'))\n",
                "button(/* intent('Save') */ '', () => track('Save'))\n",
                1,
            ),
            // It is on another line than the message was.
            (
                "track(intent('Save'))\ntrack('Save')\n",
                "track('Save')\n// track(intent('Save'))\n",
                2,
            ),
            (
                "track(intent('Save'))\nadd({ label: 'Save' })\n",
                "add({ label: 'Save' })\n// track(intent('Save'))\n",
                2,
            ),
            // One that was there is gone.
            (
                "// track(intent('Save'))\ntrack('Save')\ntrack(intent('Save'))\n",
                "track('Save')\n// track(intent('Save'))\n",
                2,
            ),
            // The string moved, and what is on its line now is in a call.
            (
                "row(1)\nrow(2)\nconst was = { label: 'Save' }\nrow(3)\nadd(intent('Save'))\n",
                "const was = { label: 'Save' }\nrow(1)\nrow(2)\n\
                 track({ label: noIntent('Save') })\nrow(3)\n// add(intent('Save'))\n",
                6,
            ),
            // It is marked, as the string was not.
            (
                "const label = intent('Save')\ntrack({ label: 'Save' })\n",
                "// track({ label: noIntent('Save', 'An event') })\n",
                1,
            ),
        ] {
            let left = left_on_lines(before, after, &[]);
            assert_eq!(left, [Some(("comment", line))], "{after}");
        }
    }

    #[test]
    fn a_comment_says_what_one_said_before_a_string_does() {
        // The edit left the line of the string as it was, in a comment now, and
        // wrote the string anew. One comment and one string say the text, as
        // before.
        let before = "// event = 'Save'\nevent = 'Save'\nrow(1)\nadd(intent('Save'))\n";
        let after = "if (row) {\n  event = 'Save'\n}\n/*\nevent = 'Save'\n*/\nrow(1)\n";
        let messages = [at(before, "'Save'")];
        let strings = &each(after, "'Save'")[..1];
        let left = left_of_each((before, &messages), (after, &[]), strings);
        assert_eq!(left, [None]);
    }

    #[test]
    fn a_comment_is_left_of_the_message_that_no_string_is() {
        // It is where the first message was, which a string says there.
        let before = "add(intent('Save'))\nrow(1)\ntrack(intent('Save'))\n";
        let after = "// track(intent('Save'))\nadd('Save')\nrow(1)\n";
        assert_eq!(
            left_on_lines(before, after, &[]),
            [Some(("string", 2)), Some(("comment", 1))]
        );
    }

    #[test]
    fn a_string_that_is_decided_about_is_one_that_was_before_any_other() {
        // The other one is written below now.
        let before = "track(noIntent('Save', 'An event'))\ntrack('Save')\nrow(1)\n\
                      add(intent('Save'))\nrow(2)\n";
        let after = "if (row) track(noIntent('Save', 'An event'))\nrow(1)\nrow(2)\n\
                     track('Save')\n";
        assert_eq!(left_on_lines(before, after, &[]), [None]);
    }

    #[test]
    fn a_string_beside_the_message_is_the_one_it_was_though_its_line_is_written_otherwise() {
        for (before, after) in [
            // Its line has more, and the text starts it.
            (
                "row([\nintent('Save'),\n'Save',\n])\n",
                "row([\n'Open',\n'Save', 1,\n])\n",
            ),
            // The call it is in has the message no more.
            (
                "add({ label: intent('Save'), event: 'Save' })\n",
                "add({ event: 'Save' })\n",
            ),
            (
                "add({ event: 'Save', label: intent('Save') })\n",
                "add({ event: 'Save' })\n",
            ),
        ] {
            assert_eq!(left_on_lines(before, after, &[]), [None], "{after}");
        }
    }

    #[test]
    fn a_text_is_that_of_the_message_and_not_of_a_comment_that_is_gone() {
        for (before, after, left) in [
            // The comment has the text alone, which tells nothing of a string.
            (
                "/* 'Save' */\nadd(intent('Save'))\n",
                "adds(intnt('Save'))\n",
                ("string", 1),
            ),
            // The comment there is now has the call of a message.
            (
                "// badge.label = 'Save'\nadd([of(1), intent('Save')])\n",
                "add([of(1), /* intent('Save') */ name])\n",
                ("comment", 1),
            ),
        ] {
            assert_eq!(left_on_lines(before, after, &[]), [Some(left)], "{after}");
        }
    }

    #[test]
    fn a_text_is_given_to_the_attribute_that_a_call_sets() {
        // The other text is given to another one, and is decided about.
        let below = "badge.setAttribute('data-tip', noIntent('Save', 'A name'))\n";
        for (now, left) in [
            ("setLabel(badge, 'Save')\n", ("string", 1)),
            (
                "// badge.setAttribute('title', intent('Save'))\n",
                ("comment", 1),
            ),
        ] {
            let after = format!("{now}{below}");
            let before = "badge.setAttribute('title', intent('Save'))\n";
            assert_eq!(left_on_lines(before, &after, &[]), [Some(left)], "{now}");
        }
    }

    #[test]
    fn a_string_given_to_no_like_name_is_that_of_the_message() {
        for (before, after) in [
            // One letter is no other one misspelt.
            ("b('Save')\nadd(intent('Save'))\n", "c('Save')\n"),
            // The line of the message has the name, and the other one has not.
            (
                "set(box, 'Save')\nbadge.title = 'Save'\n",
                "set(badge, 'Save')\n",
            ),
            // Both were given to the same, and it may be either.
            (
                "add({ label: 'Save' })\nadd({ label: intent('Save') })\n",
                "this.add({ label: 'Save' })\n",
            ),
        ] {
            let left = left_on_lines(before, after, &[]);
            assert_eq!(left, [Some(("string", 1))], "{after}");
        }
    }

    #[test]
    fn each_of_many_strings_is_the_one_it_was_however_far_the_edit_is() {
        let strings = "add({ label: 'Save' })\n".repeat(20);
        let before = format!("{strings}add({{ label: intent('Save') }})\n");
        assert_eq!(left_on_lines(&before, &strings, &[]), [None]);
        let before = format!("add({{ label: intent('Save') }})\n{strings}");
        assert_eq!(left_on_lines(&before, &strings, &[]), [None]);
    }

    #[test]
    fn a_message_an_update_leaves_open_is_where_one_is_declared_still() {
        // The first one is moved below the second, whose `intent` is misspelt,
        // so the update does not tell which of the two is the one declared.
        let before = "add({ event: 'Save', label: intent('Save') })\n\
                      row(name + intent('Save'))\ndone()\n";
        let after = "row(name + intnt('Save'))\ndone()\n\
                     add({ event: 'Save', label: intent('Save') })\n";
        let left = left_on_lines(before, after, &[]);
        assert_eq!(left, [None, Some(("string", 1))]);
    }

    #[test]
    fn a_message_that_goes_on_is_none_that_is_gone() {
        // The first of two equal lines is changed, which reads as a line
        // before both and the second one gone. So the second message is gone,
        // while the text of the first one is where that was.
        let line = "add(intent('Save'))\n";
        for (now, left) in [
            ("// add(intent('Save'))\n", Some(("comment", 1))),
            ("add('Save')\n", Some(("string", 1))),
            ("add(noIntent('Save', 'A name'))\n", None),
        ] {
            let (before, after) = (line.repeat(2), format!("{now}{line}"));
            assert_eq!(left_on_lines(&before, &after, &[0]), [left], "{now}");
        }
        // Each of two goes on where the other was.
        let before = "add(intent('Save'))\nbadge.title = 'Save'\nlog(intent('Save'))\n";
        let after = "badge.title = 'Save'\nadd(intent('Save'))\nlog('Save')\n";
        assert_eq!(left_on_lines(before, after, &[0, 1]), [Some(("string", 3))]);
    }

    #[test]
    fn a_comment_is_not_what_a_message_that_goes_on_was() {
        let before = "add(intent('Save'))\ntrack(intent('Save'))\n";
        let after = "// track(intent('Save'))\ntrack(intent('Save'))\n";
        assert_eq!(left_on_lines(before, after, &[1]), [Some(("comment", 1))]);
    }

    #[test]
    fn a_message_that_goes_on_is_no_string_that_came() {
        // The string was there, and none came that it may have been.
        let before = "add(intent('Save'))\nadd('Save')\ntrack(intent('Save'))\n";
        let after = "add('Save')\ntrack(intent('Save'))\n";
        assert_eq!(left_on_lines(before, after, &[1]), [None]);
    }

    /// [`left_on_lines`] of the one message of `before` that is gone, where
    /// another right after it goes on, with the first of `after` before it and
    /// the second after it. So what is after it comes from nothing before it
    /// that is in the same place.
    fn left_around(before: &str, after: [&str; 2]) -> Option<(&'static str, usize)> {
        let stays = "box.append(intent('Save'))\n";
        let before = format!("{before}{stays}");
        let after = format!("{}{stays}{}", after[0], after[1]);
        let left = left_on_lines(&before, &after, &[1]);
        assert_eq!(left.len(), 1, "{before}");
        left[0]
    }

    #[test]
    fn a_new_string_holds_the_text_of_the_message_wherever_it_is() {
        let message = "add({ label: intent('Save') })\n";
        for (string, after, line) in [
            // The one beside it is gone or stays, and may be what is new.
            (
                "add({ label: 'Save' })\n",
                ["", "add({ label: 'Save' })\n"],
                2,
            ),
            ("track('Save')\n", ["", "row('Save')\n"], 2),
            ("track('Save')\n", ["track('Save')\n", "track('Save')\n"], 3),
            // The message is commented out where it was.
            (
                "",
                [
                    "// add({ label: intent('Save') })\n",
                    "add({ label: 'Save' })\n",
                ],
                3,
            ),
        ] {
            let left = left_around(&format!("{string}{message}"), after);
            assert_eq!(left, Some(("string", line)), "{string} {after:?}");
        }
    }

    #[test]
    fn of_two_new_strings_the_one_given_to_the_same_holds_the_text() {
        for other in ["track({ label: 'Save' })\n", "add({ title: 'Save' })\n"] {
            let after = format!("{other}add({{ label: 'Save' }})\n");
            let left = left_around("add({ label: intent('Save') })\n", ["", &after]);
            assert_eq!(left, Some(("string", 3)), "{other}");
        }
    }

    #[test]
    fn a_new_string_holds_the_text_of_one_message() {
        let before = "add(intent('Save'))\nrow(intent('Save'))\nbox.append(intent('Save'))\n";
        let after = "box.append(intent('Save'))\nrow('Save')\n";
        let left = left_on_lines(before, after, &[2]);
        assert_eq!(left, [None, Some(("string", 2))]);
    }

    #[test]
    fn a_string_where_the_message_was_is_named_before_a_new_one() {
        let message = "add({ label: intent('Save') })\n";
        let string = "add({ title: 'Save' })\n";
        let left = left_around(message, [string, "add({ label: 'Save' })\n"]);
        assert_eq!(left, Some(("string", 1)));
        // Nothing tells that what is decided about there is the message.
        let decided = "add({ label: noIntent('Save', 'A name') })\n";
        let left = left_around(message, [decided, "track('Save')\n"]);
        assert_eq!(left, Some(("string", 3)));
    }

    #[test]
    fn a_string_that_moved_is_not_a_new_one() {
        let before = "track('Save')\nadd({ label: intent('Save') })\n";
        assert_eq!(left_around(before, ["", "track('Save')\n"]), None);
    }

    #[test]
    fn a_new_comment_holds_the_text_of_the_message_wherever_it_is() {
        let message = "add({ label: intent('Save') })\n";
        let left = left_around(message, ["", "// add({ label: intent('Save') })\n"]);
        assert_eq!(left, Some(("comment", 2)));
    }

    #[test]
    fn a_string_the_edit_carried_the_text_to_holds_it() {
        assert_eq!(
            left(
                "import 'intlify'\nintent('Save')\n",
                "import 'intlif'\nintent('Save')\n",
                "'Save'",
                &["'Save'"]
            ),
            Some(("string", "'Save')\n"))
        );
    }

    #[test]
    fn a_string_the_edit_wrote_the_text_in_holds_it() {
        // The edit replaced both lines by three.
        assert_eq!(
            left(
                "a.b = 'Save'\nc()\n",
                "d()\na.c = \"Save\"\ne()\n",
                "'Save'",
                &["\"Save\""]
            ),
            Some(("string", "\"Save\"\ne()\n"))
        );
    }

    #[test]
    fn a_string_holds_the_text_whatever_it_is_given_to() {
        for after in [
            "c()\nd({ e: \"Save\" })\n",
            "c()\nexport default \"Save\"\n",
        ] {
            assert_eq!(
                left("a.b = 'Save'\nc()\n", after, "'Save'", &["\"Save\""]),
                Some(("string", &after[after.find("\"Save\"").unwrap()..])),
                "{after}"
            );
        }
    }

    #[test]
    fn a_string_that_was_there_with_the_same_text_does_not_hold_it() {
        assert_eq!(
            left(
                "a.b = 'Save'\nc()\ntoast('Save' )\n",
                "c()\ntoast('Save' )\n",
                "'Save'\n",
                &["'Save'"]
            ),
            None
        );
    }

    #[test]
    fn a_string_written_in_place_of_the_message_in_its_line_holds_the_text() {
        // The same edit marks another that was given to the same.
        assert_eq!(
            left(
                "d({ e: 'Save' })\nf({ e: intent('Save') })\n",
                "d({ e: noIntent('Save', 'A name') })\nf({ e: 'Save' })\n",
                "'Save'",
                &["'Save'"]
            ),
            Some(("string", "'Save' })\n"))
        );
    }

    #[test]
    fn a_string_of_a_line_that_is_written_in_several_does_not_hold_the_text_of_the_message_there() {
        assert_eq!(
            left(
                "track('Save'); a.b = 'Save'\n",
                "if (d) {\n  track('Save')\n}\n",
                "'Save'",
                &["'Save'"]
            ),
            None
        );
    }

    #[test]
    fn a_string_that_was_there_does_not_hold_the_text_once_it_is_written_again() {
        // The edit put one line in place of the message, and two around the
        // call after it.
        assert_eq!(
            left(
                "track('Save')\na.b = 'Save'\nc()\n",
                "if (d) {\n  track('Save')\n}\nc()\n",
                "'Save'",
                &["'Save'"]
            ),
            None
        );
        // One more was put into the list it is in.
        assert_eq!(
            left(
                "const all = ['Save']\na.b = 'Save'\n",
                "const all = ['Open', 'Save']\n",
                "'Save'",
                &["'Save'"]
            ),
            None
        );
    }

    #[test]
    fn a_string_where_the_message_was_does_not_hold_the_text_it_had_before() {
        assert_eq!(
            left(
                "const all = [\n  'Save',\n  intent('Save') ]\n",
                "const all = [\n  'Save' ]\n",
                "'Save'",
                &["'Save'"]
            ),
            None
        );
    }

    #[test]
    fn a_string_the_edit_carried_the_text_to_holds_it_though_another_is_gone() {
        assert_eq!(
            left(
                "track('Save')\nc()\na.b = 'Save'\n",
                "c()\na.c = 'Save'\n",
                "'Save'",
                &["'Save'"]
            ),
            Some(("string", "'Save'\n"))
        );
        // Something was put right before the text.
        assert_eq!(
            left(
                "track('Save')\nc()\nd('Save')\n",
                "c()\nd(e + 'Save')\n",
                "'Save'",
                &["'Save'"]
            ),
            Some(("string", "'Save')\n"))
        );
    }

    #[test]
    fn a_string_that_was_there_does_not_hold_a_text_that_is_decided_about() {
        for (before, after) in [
            (
                "a.b = 'Save'\ntrack(\"Save\")\n",
                "a.b = noIntent('Save', 'A name')\ntrack(\"Save\")\n",
            ),
            (
                "a.b = 'Save'\ntrack(\"Save\")\n",
                "a.b = /* A name */ 'Save'\ntrack(\"Save\")\n",
            ),
            (
                "track(\"Save\")\na.b = 'Save'\n",
                "track(\"Save\")\na.b = /* A name */ 'Save'\n",
            ),
        ] {
            assert_eq!(
                left(before, after, "'Save'", &["\"Save\""]),
                None,
                "{after}"
            );
        }
    }

    #[test]
    fn a_string_that_is_new_holds_the_text_though_one_below_is_decided_about() {
        for (before, after) in [
            // The property is misspelt, and a class of the same name follows,
            // to which the edit reads as one that carried the text.
            ("a.b = 'Save'\n", "a.c = 'Save'\na.d = 'Save'\n"),
            ("e(a.b = 'Save')\n", "e(a.c = 'Save')\nf('Save')\n"),
        ] {
            let strings = each(after, "'Save'");
            assert_eq!(
                left_of_each(
                    (before, &each(before, "'Save'")),
                    (after, &[]),
                    &strings[..1]
                ),
                [Some(("string", &after[after.find("'Save'").unwrap()..]))],
                "{after}"
            );
        }
    }

    #[test]
    fn a_comment_that_is_new_holds_the_text_though_a_string_below_is_decided_about() {
        assert_eq!(
            left(
                "a.b = 'Save'\n",
                "// a.b = 'Save'\na.d = 'Save'\n",
                "'Save'",
                &[]
            ),
            Some(("comment", "'Save'\na.d = 'Save'\n"))
        );
    }

    #[test]
    fn a_comment_after_a_text_that_is_decided_about_does_not_hold_it() {
        assert_eq!(
            left(
                "a.b = 'Save'\n",
                "a.b = noIntent('Save', 'A name')\n// A remark\n",
                "'Save'",
                &[]
            ),
            None
        );
    }

    #[test]
    fn a_comment_beside_a_text_that_is_decided_about_does_not_hold_it() {
        assert_eq!(
            left(
                "a.b = 'Save'\n",
                "a.b = /* 'Save' is a name */ 'Save'\n",
                "'Save'",
                &[]
            ),
            None
        );
    }

    #[test]
    fn a_string_where_the_message_was_holds_the_text_though_another_is_gone() {
        for (before, after, left_there) in [
            // The property is misspelt, and the line before it is gone.
            (
                "track('Save')\na.b = 'Save'\nc(1)\n",
                "a.c = 'Save'\nc(2)\n",
                "'Save'\nc(2)\n",
            ),
            // One string is said for both.
            (
                "track('Save')\nd('Save')\n",
                "const label = 'Save'\ntrack(label)\nd(label)\n",
                "'Save'\ntrack(label)\nd(label)\n",
            ),
            // The other was somewhere else.
            (
                "track('Save')\nc()\nd()\na.b = 'Save'\n",
                "c()\nd()\ne(\n  'Save'\n)\n",
                "'Save'\n)\n",
            ),
        ] {
            assert_eq!(
                left(before, after, "'Save'", &["'Save'"]),
                Some(("string", left_there)),
                "{after}"
            );
        }
    }

    #[test]
    fn a_string_that_is_new_holds_the_text_though_another_is_gone() {
        // One string is said for both, on a line of its own.
        for (before, after) in [
            (
                "c()\ntrack('Save')\na.b = 'Save'\n",
                "const save = 'Save'\nc()\ntrack(save)\na.b = save\n",
            ),
            // The other only starts the same, up to the quote in it.
            (
                "c()\nask(\"Don't ask\")\na.b = \"Don't save\"\n",
                "const save = \"Don't save\"\nc()\nask(1)\na.b = save\n",
            ),
        ] {
            let words = &after["const save = ".len()..after.find("\nc()").unwrap()];
            assert_eq!(
                left(before, after, words, &[words]),
                Some(("string", &after["const save = ".len()..])),
                "{after}"
            );
        }
    }

    #[test]
    fn a_comment_where_the_message_was_holds_the_text_though_another_is_gone() {
        assert_eq!(
            left(
                "track('Save')\na.b = 'Save'\n",
                "// a.b = 'Save'\n",
                "'Save'",
                &[]
            ),
            Some(("comment", "'Save'\n"))
        );
    }

    #[test]
    fn a_comment_the_edit_carried_the_text_to_holds_it_though_one_of_the_same_is_gone() {
        assert_eq!(
            left(
                "// a.b = 'Save'\nc()\na.b = 'Save'\nd()\n",
                "c()\n// a.b = 'Save'\nd()\n",
                "'Save'",
                &[]
            ),
            Some(("comment", "'Save'\nd()\n"))
        );
    }

    #[test]
    fn a_comment_the_edit_put_right_before_the_text_holds_it_though_one_of_the_same_is_gone() {
        let (before, after) = (
            "f(\n  'Save'\n)\n// 'Save'\ng()\n",
            "f(\n  // 'Save'\n)\ng()\n",
        );
        assert_eq!(
            left_of_each((before, &each(before, "'Save'")[..1]), (after, &[]), &[]),
            [Some(("comment", "'Save'\n)\ng()\n"))]
        );
    }

    #[test]
    fn a_comment_written_where_the_message_was_holds_the_text_though_another_is_gone() {
        for (message, after, rest) in [
            ("'Save'", "// a.b = \"Save\"\n", "\"Save\"\n"),
            ("'Save'", "// a.b = 'Save', later\n", "'Save', later\n"),
            (
                "mf2`Save`",
                "// a.b = mf2`Save`, later\n",
                "mf2`Save`, later\n",
            ),
        ] {
            let before = format!("track('Save')\na.b = {message}\n");
            assert_eq!(
                left(&before, after, message, &[]),
                Some(("comment", rest)),
                "{after}"
            );
        }
    }

    #[test]
    fn a_comment_that_speaks_of_the_message_does_not_hold_its_text() {
        for (before, after) in [
            // Where the message was, and another comment said the same.
            (
                "// Label: 'Save'\na.b = 'Save'\nc(1)\n",
                "// Was 'Save', and is in the menu\nc(1)\n",
            ),
            // Somewhere else, and a string that said the same is gone.
            (
                "track('Save')\nc()\nd()\na.b = 'Save'\n",
                "c()\n// The menu has 'Save'\nd()\n",
            ),
            // It starts with the text.
            (
                "track('Save')\na.b = 'Save'\n",
                "track('Save')\n// 'Save' is in the menu\n",
            ),
            ("a.b = 'Save'\n", "// 'Save'はメニューに移した\n"),
            // What it says is not on the line of the message.
            ("menu()\na.b = 'Save'\nmenu()\n", "// menu 'Save'\nmenu()\n"),
        ] {
            assert_eq!(left(before, after, "'Save'", &[]), None, "{after}");
        }
    }

    #[test]
    fn a_comment_that_has_what_was_around_the_message_holds_its_text() {
        // The edit writes the text in other quotes, so that none is carried.
        for (before, after) in [
            // The name before it, on its line or on the one before.
            ("d(a.b, 'Save')\n", "// d(\"Save\")\n"),
            ("d(\n  'Save'\n)\n", "// d(\"Save\")\n"),
            ("d(\n  'Save'\n)\n", "// d(\n//   \"Save\"\n// )\n"),
            (
                "d({\n  e:\n    'Save',\n})\n",
                "d({\n  // e: \"Save\",\n})\n",
            ),
            // The one after it, where the comment has none before it.
            ("d('Save', { e: 1 })\n", "d(/* \"Save\", { e: 1 } */)\n"),
            // Neither, but for a line of the comment that has no code.
            ("a.b = 'Save'\n", "a.b = '' /* \"Save\" */ + c\n"),
            (
                "d(\n  // The label\n  'Save',\n)\n",
                "d(\n  // The label\n  // \"Save\",\n  // Bold\n)\n",
            ),
        ] {
            assert_eq!(
                left(before, after, "'Save'", &[]),
                Some(("comment", &after[after.find("\"Save\"").unwrap()..])),
                "{after}"
            );
        }
    }

    #[test]
    fn a_comment_that_gives_the_text_as_code_does_holds_it() {
        // Each names what was not around the message.
        for code in [
            "e(\"Save\")",
            "e[\"Save\"]",
            "e = \"Save\"",
            "return { \"Save\": 1 }",
            "e ? \"Save\" : f",
            "e || \"Save\"",
            "e && \"Save\"",
            "e + \"Save\"",
            "e(mf2`Save`)",
        ] {
            let after = format!("a.b = c // {code}\n");
            let rest = &after[after.find(['"', '`']).unwrap()..];
            let left = left("a.b = 'Save'\n", &after, "'Save'", &[]);
            assert_eq!(left.map(|(kind, _)| kind), Some("comment"), "{after}");
            assert!(left.unwrap().1.ends_with(rest), "{after}");
        }
    }

    #[test]
    fn a_comment_that_gives_the_text_to_something_else_than_before_holds_it() {
        let before = "// badge.label('Save')\nbadge.title = 'Save'\n";
        let after = "// badge.text('Save')\n";
        assert_eq!(left_on_lines(before, after, &[]), [Some(("comment", 1))]);
    }

    #[test]
    fn a_comment_that_has_the_call_of_a_message_holds_its_text() {
        let before = "badge.title = intent('Save')\n";
        let after = "// was intent('Save')\n";
        assert_eq!(left_on_lines(before, after, &[]), [Some(("comment", 1))]);
    }

    #[test]
    fn a_comment_that_gives_the_text_as_a_remark_does_does_not_hold_it() {
        for remark in [
            "Label: \"Save\"",
            "Was \"Save\"",
            "Cancel, \"Save\"",
            "Moved. \"Save\"",
            "Moved - \"Save\"",
            "the text `Save`",
        ] {
            let after = format!("a.b = c // {remark}\n");
            assert_eq!(
                left("a.b = 'Save'\n", &after, "'Save'", &[]),
                None,
                "{after}"
            );
        }
    }

    #[test]
    fn a_comment_holds_the_text_of_a_message_that_had_a_comment_beside_it() {
        for (before, after) in [
            // After it, there before or not.
            (
                "a.b =\n  'Save' // for now\nd()\n",
                "// a.b =\n//   'Save' // for now\nd()\n",
            ),
            (
                "d(\n  'Save', /* bold */\n)\n",
                "d(\n  // 'Save', /* bold */\n)\n",
            ),
            ("d(\n  'Save',\n)\n", "d(\n  // 'Save', // not now\n)\n"),
            ("d(\n  'Save',\n)\n", "d(\n  // 'Save' /* not */ now\n)\n"),
            // On a line of its own, in one comment.
            ("d(\n  'Save',\n)\ne()\n", "/*\nd(\n  'Save',\n)\ne()\n*/\n"),
            // Before it, on its line.
            ("a.b = /* See */ 'Save'\n", "// a.b = /* See */ 'Save'\n"),
            (
                "d(\n  /* See */ 'Save',\n)\n",
                "d(\n  // /* See */ 'Save',\n)\n",
            ),
            (
                "d(\n  /* See\n   it */ 'Save',\n)\n",
                "d(\n  /* See\n   it */ // 'Save',\n)\n",
            ),
        ] {
            assert_eq!(
                left(before, after, "'Save'", &[]),
                Some(("comment", &after[after.find("'Save'").unwrap()..])),
                "{after}"
            );
        }
    }

    #[test]
    fn a_comment_beside_the_message_is_not_what_was_around_it() {
        for (before, after) in [
            ("a.b = 'Save' // See it\n", "a.b = '' // See \"Save\"\n"),
            ("/* See */ a.b = 'Save'\n", "/* See \"Save\" */ a.b = ''\n"),
            // One above it.
            (
                "a(\n  // See it\n  'Save',\n)\n",
                "a(\n  // See \"Save\"\n)\n",
            ),
        ] {
            assert_eq!(left(before, after, "'Save'", &[]), None, "{after}");
        }
    }

    #[test]
    fn a_comment_holds_the_text_of_the_last_of_two_messages_though_another_is_gone() {
        let (before, after) = (
            "a.b = c ? 'Saving' : 'Save'\ntrack(\"Save\")\n",
            "a.b = c ? 'Saving' : '' // 'Save'\n",
        );
        let messages = [at(before, "'Saving'"), at(before, "'Save'")];
        assert_eq!(
            left_of_each((before, &messages), (after, &[at(after, "'Saving'")]), &[]),
            [None, Some(("comment", "'Save'\n"))]
        );
    }

    #[test]
    fn a_comment_holds_the_text_of_a_message_that_was_in_a_list() {
        // The list was given both, and no name is right before the second.
        assert_eq!(
            left(
                "track('Close')\nadd('Save', 'Close')\n",
                "// add('Save', 'Close')\n",
                "'Close'",
                &[]
            ),
            Some(("comment", "'Close')\n"))
        );
    }

    #[test]
    fn a_string_given_to_something_else_than_before_holds_the_text() {
        // Nothing decides about it, whichever text it was.
        for (before, after) in [
            // One string is said for both, where the other was.
            (
                "track(\"Save\")\nc()\na.b = 'Save'\n",
                "const save = \"Save\"\ntrack(save)\nc()\na.b = save\n",
            ),
            // The other was given to the same name, as a property.
            (
                "d('Save', () => track({ label: \"Save\" }))\n",
                "const label = \"Save\"\nd(label, () => track({ label }))\n",
            ),
            // The name is misspelt, or that of the call around it.
            (
                "add({ label: \"Save\", kind: 'Save' })\n",
                "add({ labl: \"Save\" })\n",
            ),
            ("row([\n'Save',\n\"Save\",\n])\n", "rows([\n\"Save\",\n])\n"),
            // It was in a comment.
            (
                "// track(\"Save\")\nc()\na.b = 'Save'\n",
                "track(\"Save\")\nc()\n",
            ),
        ] {
            assert_eq!(
                left(before, after, "'Save'", &["\"Save\""]),
                Some(("string", &after[after.find("\"Save\"").unwrap()..])),
                "{after}"
            );
        }
    }

    #[test]
    fn a_string_the_edit_left_alone_holds_the_text_where_more_is_given_it() {
        // Of the two, the edit left the one that is in place of the message.
        let (before, after) = ("a({ b: c('Save'), d: 'Save' })\n", "a({ b: 'Save' })\n");
        assert_eq!(
            left_of_each(
                (before, &[each(before, "'Save'")[0]]),
                (after, &[]),
                &[at(after, "'Save'")]
            ),
            [Some(("string", "'Save' })\n"))]
        );
    }

    #[test]
    fn a_text_with_a_quote_in_it_is_told_from_one_that_starts_so() {
        let of = |text: &str| format!("a({{ b: {text} }})\n");
        for (one, other) in [
            ("\"It's shut\"", "\"It's open\""),
            ("'It\\'s shut'", "'It\\'s open'"),
            ("'The \"Save\" key'", "'The \"Copy\" key'"),
            ("\"It's shut\"", "'It'"),
        ] {
            let before = format!("{}{}", of(other), of(one));
            // The other is gone, or the message is.
            for (rest, gone) in [(one, false), (other, true)] {
                let after = of(rest);
                let found = left(&before, &after, one, &[rest]);
                assert_eq!(found.is_none(), gone, "{one}, {other}: {found:?}");
            }
            // Both are messages, and the edit writes them as strings.
            let calls = |tag: &str| format!("a({tag}{one})\nb({tag}{other})\n");
            let (tagged, plain) = (calls("mf2 "), calls(""));
            let messages = [at(&tagged, one), at(&tagged, other)];
            let strings = [at(&plain, one), at(&plain, other)];
            let found = left_of_each((&tagged, &messages), (&plain, &[]), &strings);
            assert_eq!(found.iter().flatten().count(), 2, "{one}, {other}");
            // The edit writes the message in a comment.
            let after = format!("{}// {}", of(other), of(one));
            let found = left(&before, &after, one, &[other]);
            assert_eq!(found.map(|(kind, _)| kind), Some("comment"), "{one}");
        }
    }

    #[test]
    fn a_string_after_a_message_is_given_to_the_same_wherever_its_line_is() {
        // Another message is in the list, and other texts are before it now.
        let (before, after) = (
            "d('Open', \"Save\")\na.b = 'Save'\nlog('Hi')\n",
            "log('Hi')\nd('Open', \"Save\")\n",
        );
        let messages = [at(before, "'Open'"), at(before, "'Save'")];
        assert_eq!(
            left_of_each(
                (before, &messages),
                (after, &[at(after, "'Open'")]),
                &[at(after, "\"Save\"")]
            ),
            [None, None]
        );
    }

    #[test]
    fn a_string_holds_the_text_though_a_comment_that_gave_it_to_the_same_is_gone() {
        assert_eq!(
            left(
                "// c = 'Save'\nd()\na.b = 'Save'\n",
                "d()\na.c = \"Save\"\n",
                "'Save'",
                &["\"Save\""]
            ),
            Some(("string", "\"Save\"\n"))
        );
    }

    #[test]
    fn a_text_is_on_the_lines_the_edit_changed_from_their_start_to_their_end() {
        let (before, after) = ("a()\nb()\nc()\nd()\n", "a()\ne()\nf()\nd()\n");
        let (old, new) = (unit(before), unit(after));
        let (is, was) = (
            Some((&new.snapshot, &new.bytes[..])),
            Some((&old.snapshot, &old.bytes[..])),
        );
        let edit = derive_edit(was, is, 100).unwrap();
        let [before, unit] = [before, after].map(|text| source(text, Vec::new(), Vec::new()));
        let changed = Changed::of(&edit, before, unit, &new);
        let is_on = |text| {
            let text = at(after, text);
            changed.written(text, |(_, after)| after).is_some()
        };
        assert_eq!(["a", "e", "f", "d"].map(is_on), [false, true, true, false]);
    }

    #[test]
    fn a_string_that_is_new_is_told_before_one_that_was_there() {
        // One that is given to what the message was may be it.
        let left_now = left_on_lines(
            "track(intent('Save'))\ntrack('Save')\n",
            "track('Save')\nlog('Save')\n",
            &[],
        );
        assert_eq!(left_now, [Some(("string", 2))]);
        let before = "track('Save')\nc()\na.b = 'Save'\nd()\n";
        // The one that was there is as it was, or is written in other quotes.
        for (was_there, after) in [
            ("'Save'", "track('Save')\nc()\nd()\nf()\ntrack(\"Save\")\n"),
            ("`Save`", "track(`Save`)\nlog(\"Save\")\nc()\nd()\n"),
        ] {
            assert_eq!(
                left(before, after, "'Save'", &[was_there, "\"Save\""]),
                Some(("string", &after[after.find("\"Save\"").unwrap()..])),
                "{after}"
            );
        }
    }

    #[test]
    fn a_string_the_edit_left_alone_holds_the_text_though_another_is_gone() {
        // As where what the message was written to is known no more.
        assert_eq!(
            left(
                "label('Save')\nc()\nlabel('Save')\n",
                "c()\nlabel('Save')\n",
                "'Save'",
                &["'Save'"]
            ),
            Some(("string", "'Save')\n"))
        );
    }

    #[test]
    fn a_string_that_was_written_again_is_not_taken_for_one_that_is_new() {
        assert_eq!(
            left(
                "track('Save')\nc()\nd()\na.b = 'Save'\n",
                "if (e) {\n  track('Save')\n}\nc()\nd()\nf()\ng()\nh(\"Save\")\n",
                "'Save'",
                &["'Save'", "\"Save\""]
            ),
            Some(("string", "\"Save\")\n"))
        );
    }

    /// What an edit left of each message whose text is `'Save'`, nothing
    /// deciding about any such string.
    fn left_of_all<'a>(before: &str, after: &'a str) -> Vec<Option<(&'static str, &'a str)>> {
        let save = "'Save'";
        left_of_each(
            (before, &each(before, save)),
            (after, &[]),
            &each(after, save),
        )
    }

    #[test]
    fn a_string_holds_the_text_of_the_message_that_was_there_before_any_other() {
        assert_eq!(
            left_of_all(
                "a.b = 'Save'\nc()\nd()\na.e = 'Save'\n",
                "c()\nd()\nf(\n  'Save'\n)\n"
            ),
            [None, Some(("string", "'Save'\n)\n"))]
        );
    }

    #[test]
    fn a_comment_holds_the_text_of_the_message_that_was_there_before_any_other() {
        let before = "a.b = 'Save'\nc()\nd()\na.e = 'Save'\n";
        assert_eq!(
            left_of_each(
                (before, &each(before, "'Save'")),
                ("c()\nd()\n// a.e = 'Save'\n", &[]),
                &[]
            ),
            [None, Some(("comment", "'Save'\n"))]
        );
    }

    #[test]
    fn a_comment_where_a_message_was_is_its_own_before_one_written_elsewhere() {
        let before = "a.b = 'Save'\nc()\na.d = 'Save'\ne()\n";
        let after = "// a.b = 'Save'\nc()\ne()\n// f(a.d, 'Save')\n";
        assert_eq!(
            left_of_each((before, &each(before, "'Save'")), (after, &[]), &[]),
            [
                Some(("comment", &after[after.find("'Save'").unwrap()..])),
                Some(("comment", "'Save')\n"))
            ]
        );
    }

    #[test]
    fn a_comment_where_the_message_was_is_named_before_one_written_elsewhere() {
        let after = "// a.b = \"Save\"\nc()\n// a.b = `Save`\nd()\n";
        assert_eq!(
            left("c()\na.b = 'Save'\nd()\n", after, "'Save'", &[]),
            Some(("comment", "`Save`\nd()\n"))
        );
    }

    #[test]
    fn one_string_more_is_left_of_one_message_alone() {
        // The edit writes the one that was there again, and one more.
        let before = "d('Save')\nc()\na.b = 'Save'\na.e = 'Save'\n";
        let after = "if (f) {\n  d('Save')\n  d('Save')\n}\nc()\n";
        let messages = &each(before, "'Save'")[1..];
        assert_eq!(
            left_of_each((before, messages), (after, &[]), &each(after, "'Save'")),
            [Some(("string", "'Save')\n}\nc()\n")), None]
        );
    }

    #[test]
    fn a_text_rewritten_where_it_was_is_looked_for_where_the_edit_wrote_it() {
        // The first message is rewritten, and its text is written where the
        // second one was.
        let message = |text: &str| {
            format!("intent(mf2`.input {{$n :number}}\n.match $n\none {{{{{text} one}}}}\n*   {{{{{text} many}}}}`, {{ n }}),\n")
        };
        let before = format!("[\n{}{}]\n", message("Decline"), message("Mute"));
        let after = format!("[\n{}{}]\n", message("Resume"), message("Decline"));
        // A message is the template with its tag, and a string the template.
        let templates = |text: &str, tag: usize| {
            let found = text.match_indices("mf2`").map(|(start, _)| {
                let end = start + text[start..].find("`,").unwrap() + 1;
                ByteRange::new((start + tag) as u64, end as u64).unwrap()
            });
            found.collect::<Vec<_>>()
        };
        let decline = after.rfind("mf2`").unwrap() + 3;
        assert_eq!(
            left_of_each(
                (&before, &templates(&before, 0)),
                (&after, &[]),
                &templates(&after, 3)
            ),
            [Some(("string", &after[decline..])), None]
        );
    }

    #[test]
    fn each_of_two_messages_with_one_text_has_a_string_of_its_own() {
        assert_eq!(
            left_of_all(
                "a.b = 'Save'\nc()\na.d = 'Save'\ne()\nf()\n",
                "c()\ne()\nf()\nconst all = [ 'Save', 'Save' ]\n"
            ),
            [
                Some(("string", "'Save', 'Save' ]\n")),
                Some(("string", "'Save' ]\n"))
            ]
        );
    }

    #[test]
    fn a_text_is_left_of_the_message_next_to_the_name_it_is_given_to() {
        let (before, after) = ("d(intent('Save'))\ne(intent('Save'))\n", "e('Save')\n");
        assert_eq!(
            left_of_each(
                (before, &each(before, "'Save'")),
                (after, &[]),
                &each(after, "'Save'")
            ),
            [None, Some(("string", "'Save')\n"))]
        );
    }

    #[test]
    fn a_string_that_was_there_is_not_left_of_a_second_message() {
        // One string more than before is there, and it is left of the first.
        let (before, after) = (
            "track(\"Save\")\nc()\na.b = 'Save'\nd()\na.e = 'Save'\n",
            "track(`Save`)\nc()\na.f = 'Save'\nd()\n",
        );
        let strings = [at(after, "`Save`"), at(after, "'Save'")];
        assert_eq!(
            left_of_each((before, &each(before, "'Save'")), (after, &[]), &strings),
            [Some(("string", "'Save'\nd()\n")), None]
        );
    }

    #[test]
    fn a_string_is_named_before_a_comment_where_the_message_was() {
        // The message is on a line of its own that is put in the comment, or
        // written again there.
        for after in [
            "/*\na.b = 'Save'\n*/\nconst label = \"Save\"\n",
            "// a.b = 'Save'\nconst label = \"Save\"\n",
        ] {
            assert_eq!(
                left("a.b = 'Save'\n", after, "'Save'", &["\"Save\""]),
                Some(("string", "\"Save\"\n")),
                "{after}"
            );
        }
    }

    #[test]
    fn a_string_beside_one_that_was_there_holds_the_text() {
        // The edit wrote both, and the message's is now in other quotes.
        assert_eq!(
            left(
                "track('Save')\na.b = 'Save'\n",
                "a.c = \"Save\"\nif (d) {\n  track('Save')\n}\n",
                "'Save'",
                &["\"Save\"", "'Save'"]
            ),
            Some(("string", "\"Save\"\nif (d) {\n  track('Save')\n}\n"))
        );
    }

    #[test]
    fn a_message_that_says_the_same_does_not_count_for_what_was_there() {
        assert_eq!(
            left_beside(
                "track('Save')\na.b = 'Save'\n",
                "if (d) {\n  track('Save')\n}\nintent(\"Save\")\n",
                "'Save'",
                &["'Save'"],
                &["\"Save\""]
            ),
            None
        );
    }

    #[test]
    fn a_string_that_says_something_else_does_not_hold_it() {
        for (after, string) in [
            ("a.c = 'Save it'\n", "'Save it'"),
            ("a.c = \"Save's\"\n", "\"Save's\""),
        ] {
            assert_eq!(
                left("a.b = 'Save'\n", after, "'Save'", &[string]),
                None,
                "{after}"
            );
        }
    }

    #[test]
    fn a_template_holds_the_text_its_tag_marked() {
        // The edit replaced the tag with what comes before it.
        assert_eq!(
            left(
                "intent(mf2`Hi {$n}`)\n",
                "print(mf`Hi {$n}`)\n",
                "mf2`Hi {$n}`",
                &["`Hi {$n}`"]
            ),
            Some(("string", "`Hi {$n}`)\n"))
        );
        // The string starts at its quote, whatever is before it.
        assert_eq!(
            left(
                "intent(mf2`Hi {$n}`)\n",
                "print(mf2`Hi {$n}`)\n",
                "mf2`Hi {$n}`",
                &["`Hi {$n}`"]
            ),
            Some(("string", "`Hi {$n}`)\n"))
        );
    }

    #[test]
    fn a_text_after_a_tag_is_that_of_the_message_that_was_there() {
        // The import of the tag is misspelt, so the edit left its line alone.
        let before = "add(intent('Save'))\nrow(1)\nadd(mf2`Save`)\n";
        let after = "row(1)\nadd(mf2`Save`)\n";
        let messages = [at(before, "'Save'"), at(before, "mf2`Save`")];
        assert_eq!(
            left_of_each((before, &messages), (after, &[]), &[at(after, "`Save`")]),
            [None, Some(("string", "`Save`)\n"))]
        );
    }

    #[test]
    fn a_text_whose_lines_the_edit_wrote_in_another_place_is_found_there() {
        // Each text has the first line of the other, so the edit reads as one
        // that changed the second line of both.
        let (open, close) = ("mf2`.a\nOpen`", "mf2`.a\nClose`");
        let before = format!("{open}\n{close}\n");
        let after = "mf`.a\nAgain`\nmf`.a\nOpen`\n";
        assert_eq!(
            left(&before, after, open, &["`.a\nAgain`", "`.a\nOpen`"]),
            Some(("string", "`.a\nOpen`\n"))
        );
    }

    #[test]
    fn a_word_that_is_as_long_as_the_tag_or_ends_as_it_does_is_not_the_tag() {
        // `t` is another name of `mf2`.
        let left = |after| left("intent(t `Save`)\n", after, "t `Save`", &[]);
        assert_eq!(left("// It is a `Save`\n"), None);
        assert_eq!(left("// It has set `Save`\n"), None);
        assert_eq!(
            left("// intent(t `Save`)\n"),
            Some(("comment", "t `Save`)\n"))
        );
    }

    #[test]
    fn a_comment_holds_a_text_from_its_tag_on() {
        for (after, left_there) in [
            ("// intent(mf2`Hi {$n}`)\n", "mf2`Hi {$n}`)\n"),
            ("// intent(`Hi {$n}`)\n", "`Hi {$n}`)\n"),
        ] {
            assert_eq!(
                left("intent(mf2`Hi {$n}`)\n", after, "mf2`Hi {$n}`", &[]),
                Some(("comment", left_there))
            );
        }
    }

    #[test]
    fn a_comment_that_has_the_tag_of_the_message_holds_its_text() {
        // The name before the text is the tag, or in a comment after the tag,
        // which is none around the message.
        for (message, open, close) in [
            ("mf2 `Save`", "// ", ""),
            ("mf2 /* a verb */ `Save`", "// ", ""),
            ("mf2\n  `Save`", "/* ", " */"),
        ] {
            let before = format!("intent({message})\n");
            let after = format!("{open}intent({message}){close}\n");
            assert_eq!(
                left(&before, &after, message, &[]),
                Some(("comment", &after["// intent(".len()..])),
                "{after}"
            );
        }
    }

    #[test]
    fn a_comment_that_has_the_tag_of_one_of_two_messages_holds_its_text() {
        let message = "mf2 /* a verb */ `Save`";
        let before = format!("add(intent('Save'))\nrow(1)\nintent({message})\n");
        let after = format!("row(1)\n// intent({message})\n");
        let messages = [at(&before, "'Save'"), at(&before, message)];
        assert_eq!(
            left_of_each((&before, &messages), (&after, &[]), &[]),
            [
                None,
                Some(("comment", &after["row(1)\n// intent(".len()..]))
            ]
        );
    }

    #[test]
    fn a_comment_the_edit_put_around_the_text_holds_it() {
        assert_eq!(
            left("a.b = 'Save'\n", "/*\na.b = 'Save'\n*/\n", "'Save'", &[]),
            Some(("comment", "'Save'\n*/\n"))
        );
    }

    #[test]
    fn a_comment_beside_what_is_written_for_the_text_holds_it() {
        assert_eq!(
            left("a.b = 'Save'\n", "a.b = '' // 'Save'\n", "'Save'", &[]),
            Some(("comment", "'Save'\n"))
        );
    }

    #[test]
    fn a_comment_the_edit_wrote_somewhere_else_holds_the_text() {
        assert_eq!(
            left(
                "c()\nd()\na.b = 'Save'\ne()\n",
                "// 'Save'\nc()\nd()\ne()\n",
                "'Save'",
                &[]
            ),
            Some(("comment", "'Save'\nc()\nd()\ne()\n"))
        );
    }

    #[test]
    fn the_comments_of_several_lines_hold_a_text_of_several_lines() {
        // The edit replaced all of it, as there is a line more.
        assert_eq!(
            left(
                "f(\n  mf2`One\n  two`\n)\n",
                "// f(\n//   mf2`One\n//   two`\n// )\ng()\n",
                "mf2`One\n  two`",
                &[]
            ),
            Some(("comment", "mf2`One\n//   two`\n// )\ng()\n"))
        );
    }

    #[test]
    fn a_text_is_found_in_a_comment_where_the_message_was() {
        // The comment above it, now of one block with it, says it as well.
        assert_eq!(
            left(
                "// Shows 'Save'.\na.b = 'Save'\n",
                "// Shows 'Save'.\n// a.b = 'Save'\n",
                "'Save'",
                &[]
            ),
            Some(("comment", "'Save'\n"))
        );
    }

    #[test]
    fn a_comment_that_writes_the_text_in_another_way_holds_it() {
        assert_eq!(
            left("a.b = 'It\\'s'\n", "// a.b = \"It's\"\n", "'It\\'s'", &[]),
            Some(("comment", "\"It's\"\n"))
        );
    }

    #[test]
    fn a_comment_that_was_there_with_the_same_text_does_not_hold_it() {
        assert_eq!(
            left(
                "// 'Save'\nc()\na.b = 'Save' \n",
                "// 'Save'\nc()\n",
                "'Save' ",
                &[]
            ),
            None
        );
    }

    #[test]
    fn a_comment_that_was_there_does_not_hold_the_text_once_it_is_written_again() {
        assert_eq!(
            left(
                "// 'Save' stores the file.\na.b = 'Save'\n",
                "// 'Save' stored the file.\n",
                "'Save'",
                &[]
            ),
            None
        );
    }

    #[test]
    fn a_comment_the_edit_did_not_write_does_not_hold_the_text() {
        // The unit says the text more often, in a string that is kept as
        // written.
        assert_eq!(
            left(
                "// 'Save'\nc()\na.b = 'Save'\n",
                "// 'Save'\nc()\nnoIntent('Save')\n",
                "'Save'",
                &[]
            ),
            None
        );
    }

    #[test]
    fn a_text_that_is_gone_is_nowhere() {
        assert_eq!(left("a.b = 'Save'\nc()\n", "c()\n", "'Save'", &[]), None);
    }

    #[test]
    fn a_string_is_named_before_a_comment() {
        assert_eq!(
            left(
                "a.b = 'Save'\n",
                "a.c = \"Save\" // not 'Save'.\n",
                "'Save'",
                &["\"Save\""]
            ),
            Some(("string", "\"Save\" // not 'Save'.\n"))
        );
    }
}
