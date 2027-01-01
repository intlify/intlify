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

use std::collections::{BTreeMap, BTreeSet};

use intlify_authoring::{ByteRange, MessageIntentId, SourceSnapshot};
use intlify_authoring_identity::{
    AdmittedRegistry, Classification, DeclarationClass, RegistryEntry, SourceEdit,
};
use intlify_authoring_js::KeptStrings;
use intlify_local_host::host::StoredState;

use crate::analysis::Strings;
use crate::compared::{Compared, Untouched};
use crate::identity::{kept_bytes, Undeclared};
use crate::near::{By, Held, Kept, Names, Spot, Text};
use crate::place::{excerpt, Place, Places};
use crate::replaced::Replaced;
use crate::sayings::{is_of_name, names, part, said, that_holds, In, Marks, Saying, Source};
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

/// A message that is declared no more.
pub(crate) struct Gone<'a> {
    pub(crate) entry: &'a RegistryEntry,
    /// Whether it is because its ID was given up for another, as the developer
    /// chose. A string that only may be the message is not held to be it then.
    pub(crate) is_given_up: bool,
}

impl Gone<'_> {
    fn source(&self) -> &SourceSnapshot {
        self.entry.declaration().source()
    }
}

impl Sources<'_> {
    /// What is left of the messages of `gone`, which are in the order they
    /// were written, where the update is that `classification` is of. `strings`
    /// are those of the sources that were kept, and those of the units now.
    pub(crate) fn remains_of(
        &self,
        classification: &Classification,
        gone: &[Gone<'_>],
        strings: (&Strings, &Strings),
    ) -> Remains {
        let mut remains = Remains::default();
        let units = gone.chunk_by(|one, next| one.source() == next.source());
        let limits = LIMITS.among(units.clone().count());
        for gone in units {
            let before = gone[0].source();
            let Some(unit) = self.changed(before, classification, strings) else {
                continue;
            };
            let messages: Vec<(ByteRange, &str)> = gone
                .iter()
                .map(|Gone { entry, .. }| {
                    let bytes = kept_bytes(self.kept, entry.declaration());
                    let words = bytes.and_then(|bytes| std::str::from_utf8(bytes).ok());
                    (entry.declaration().range(), words.unwrap_or(""))
                })
                .collect();
            let left = unit.left_of_chosen(&messages, gone, limits);
            for ((gone, (_, words)), left) in gone.iter().zip(messages).zip(left) {
                let id = || gone.entry.intent_id().value().as_str().to_owned();
                let place = |at: u64| Place {
                    text: excerpt(words),
                    ..self
                        .places
                        .at(&unit.unit.snapshot, ByteRange::new(at, at).ok())
                };
                match left {
                    Left::Strings(at) => {
                        let mut places = at.into_iter().map(|(at, _)| place(at));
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
            .map(|entry| (entry.intent_id(), entry.declaration().range()));
        let were: BTreeMap<&MessageIntentId, ByteRange> = were.collect();
        let declarations = classification.declarations().iter();
        let declarations =
            declarations.filter(|(declaration, _)| declaration.source() == &unit.snapshot);
        let are = declarations
            .clone()
            .map(|(declaration, _)| declaration.range());
        // A choice says which one a message is. It is the edit of lines that may
        // take one for another.
        let goes_on = declarations.filter_map(|(declaration, class)| match class {
            DeclarationClass::Continued(id) => Some((declaration.range(), *were.get(id)?)),
            _ => None,
        });
        Some(Changed::of(
            edit,
            Unit::of(&kept.bytes, before, were.values().copied(), there_were)?,
            Unit::of(&unit.bytes, &unit.snapshot, are, there_are)?,
            goes_on.collect(),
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
            let strings = kept.strings().iter().chain(kept.covered());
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
    edit: &'a SourceEdit,
    before: Source<'a>,
    after: Source<'a>,
    marks: Marks<'a>,
    unit: &'a CapturedUnit,
    /// By where a message is declared now, where the one was whose ID the edit of
    /// lines gives it.
    goes_on: BTreeMap<ByteRange, ByteRange>,
    /// What was decided about the strings before, and what is so now.
    decided: (Decided<'a>, Decided<'a>),
}

/// What is left of a message that is gone.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Left {
    /// The strings that may hold its text, the likeliest first, by where each is,
    /// and whether to ask about that though its ID is given up: none where it is
    /// gone for good.
    Strings(Vec<(u64, bool)>),
    /// A comment that holds its code, by where that is.
    Comment(u64),
}

/// How much an update compares at the most, to tell which place is one there
/// was. Where there is more, a place on a line that the edit kept with those
/// next to it is the one that was there, and no more than the rest is compared.
#[derive(Clone, Copy)]
struct Limits {
    /// The steps that tell which places the edit left.
    steps: usize,
    /// The places that say a text, times those before the edit that did.
    pairs: usize,
}

const LIMITS: Limits = Limits {
    steps: 1 << 24,
    pairs: 1 << 18,
};

impl Limits {
    /// How much each of `count` units may take of it.
    fn among(self, count: usize) -> Self {
        let count = count.max(1);
        Self {
            steps: self.steps / count,
            pairs: self.pairs / count,
        }
    }
}

/// The marks between a name and a text that code has and a remark has not, as
/// it has a colon.
const MARKS_OF_CODE: [char; 8] = ['(', '[', '{', '=', '?', '|', '&', '+'];

impl<'a> Changed<'a> {
    /// What `edit` made of `unit`, which was `before` and is `after`, where the
    /// IDs of the messages that go on went as `goes_on` says.
    fn of(
        edit: &'a SourceEdit,
        before: Unit<'a>,
        after: Unit<'a>,
        goes_on: BTreeMap<ByteRange, ByteRange>,
        unit: &'a CapturedUnit,
    ) -> Self {
        let marks = Marks::of([before.text, after.text]);
        let source = |text, messages| Source::of(text, unit.kind.grammar(), messages, &marks);
        Self {
            edit,
            before: source(before.text, before.messages),
            after: source(after.text, after.messages),
            marks: marks.clone(),
            unit,
            goes_on,
            decided: (before.decided, after.decided),
        }
    }

    /// What is left of each of `messages`, the text of each of `gone`, as
    /// [`Self::left_of`] tells. A choice that gives up the ID of one tells
    /// nothing of the others, so what is left of those is what was before it. And
    /// a place is one that was given up only where it may be none of the others,
    /// and a string where something tells that it is. Where another one is gone
    /// instead, the choice says nothing of that either.
    fn left_of_chosen(
        &self,
        messages: &[(ByteRange, &str)],
        gone: &[Gone<'_>],
        limits: Limits,
    ) -> Vec<Left> {
        let mut left = self.left_of(messages, limits);
        let given_up = |index: &usize| gone[*index].is_given_up;
        let (given_up, others): (Vec<usize>, Vec<usize>) = (0..gone.len()).partition(given_up);
        if given_up.is_empty() {
            return left;
        }
        let messages: Vec<_> = others.iter().map(|index| messages[*index]).collect();
        let mut held = BTreeSet::new();
        for (index, of_other) in others.into_iter().zip(self.left_of(&messages, limits)) {
            match &of_other {
                Left::Strings(places) => held.extend(places.iter().map(|(at, _)| *at)),
                Left::Comment(at) => held.extend([*at]),
            }
            left[index] = of_other;
        }
        for index in given_up {
            match &mut left[index] {
                Left::Strings(places) => {
                    places.retain(|(at, is_told)| *is_told && !held.contains(at));
                }
                Left::Comment(at) if held.contains(at) => left[index] = Left::Strings(Vec::new()),
                Left::Comment(_) => {}
            }
        }
        left
    }

    /// What is left of each of `messages`, where no more than `limits` is
    /// compared. Each was declared at its range before the edit, and said what
    /// comes with that.
    fn left_of(&self, messages: &[(ByteRange, &str)], limits: Limits) -> Vec<Left> {
        let mut gone: BTreeMap<String, BTreeMap<ByteRange, usize>> = BTreeMap::new();
        for (index, (range, words)) in messages.iter().enumerate() {
            gone.entry(said(words)).or_default().insert(*range, index);
        }
        let texts = || gone.keys().map(String::as_str);
        let before = self.before.sayings(texts()).into_values();
        let says: Vec<_> = before
            .zip(self.after.sayings(texts()).into_values())
            .collect();
        let places = says.iter().map(|(was, is)| {
            let was = was.iter().map(|saying| self.before.place_of(saying));
            let is = is.iter().map(|saying| self.after.place_of(saying));
            (was.collect(), is.collect())
        });
        let places: Vec<(Vec<ByteRange>, Vec<ByteRange>)> = places.collect();
        let replaced = Replaced::by(self.edit);
        let on_lines = places.iter();
        let on_lines = on_lines.map(|places| self.on_lines_kept(&replaced, places, 1));
        let on_lines: Vec<Untouched> = on_lines.collect();
        // How many two there are to compare, of all places or of those that are
        // not told by their lines.
        let pairs = |is_all: bool| -> usize {
            let pairs = places.iter().zip(&on_lines).map(|((was, is), on_lines)| {
                let alone = if is_all { 0 } else { on_lines.len() };
                (was.len() - alone) * (is.len() - alone)
            });
            pairs.sum()
        };
        let [is_all, is_few] = [true, false].map(|is_all| pairs(is_all) <= limits.pairs);
        let sources = (self.before.text, self.after.text);
        let compared = is_few.then(|| Compared::of(sources, &places, &self.marks));
        let by_words = compared.and_then(|compared| compared.untouched(limits.steps));
        let mut by_words = by_words.into_iter().flatten();
        let mut left = vec![Left::Strings(Vec::new()); messages.len()];
        let texts = says.into_iter().zip(&places).zip(on_lines);
        for ((((was, is), places), on_lines), gone) in texts.zip(gone.values()) {
            let kept = Kept {
                by_words: by_words.next().unwrap_or_else(|| on_lines.clone()),
                on_line: self.on_lines_kept(&replaced, places, 0),
                on_lines,
            };
            let before = (&self.before, &self.decided.0);
            let after = (&self.after, &self.decided.1);
            let none = Untouched::new();
            let alone = if is_all { &none } else { &kept.on_lines };
            let text = Text::of(
                self.spots(before, was, gone, is_few),
                self.spots(after, is, &BTreeMap::new(), is_few),
                &kept,
                (alone, is_few),
            );
            for (message, is_left) in self.left_in(&text) {
                left[message] = is_left;
            }
        }
        left
    }

    /// The places that `says` are in `source`, with what is `decided` in it, and
    /// which of the messages that are `gone` each was, by the names around it
    /// where they are `few`.
    fn spots<'s>(
        &self,
        (source, decided): (&'s Source<'_>, &Decided<'_>),
        says: Vec<Saying<'s>>,
        gone: &BTreeMap<ByteRange, usize>,
        is_few: bool,
    ) -> Vec<Spot<'s>> {
        let same = says.iter().map(|saying| source.place_of(saying));
        let same: BTreeSet<ByteRange> = same.collect();
        let spots = says.into_iter().map(|saying| {
            let by = decided.by(saying.range, &self.decided.0);
            let names = is_few.then(|| Names::of(source, saying.range, &same));
            let gone = gone.get(&saying.range).copied();
            Spot::of(saying, gone, by, names.unwrap_or_default())
        });
        spots.collect()
    }

    /// Which places of a text, where it was and where it is, are the same, told
    /// by less than all that the edit changed: each is on a line that it kept, as
    /// it did as many as `more` before that and after it.
    fn on_lines_kept(
        &self,
        replaced: &Replaced<'_>,
        (was, is): &(Vec<ByteRange>, Vec<ByteRange>),
        more: usize,
    ) -> Untouched {
        let is = is.iter().enumerate();
        let is: BTreeMap<u64, usize> = is.map(|(index, is)| (is.start(), index)).collect();
        let kept = was.iter().enumerate().filter_map(|(index, was)| {
            let lines = self.before.lines_at(*was, more);
            let start = replaced.kept(lines)? + (was.start() - lines.start());
            Some((index, *is.get(&start)?))
        });
        kept.collect()
    }

    /// What is left of each message that is gone and says `text`.
    fn left_in(&self, text: &Text<'_>) -> Vec<(usize, Left)> {
        let gone = text.gone(&self.goes_on);
        let holds = self.put_in(gone.keys().map(|then| text.was[*then].saying), &text.is);
        let held = text.held(&gone.keys().copied().collect(), &holds);
        let left = held.into_iter().map(|(then, held)| {
            let start = |now: usize| text.is[now].saying.range.start();
            // One that is gone instead of the one that the update says is one that
            // a choice says nothing about.
            let is_another = text.was[then].gone.is_none();
            let left = match held {
                Held::Strings(places) => {
                    let places = places.into_iter();
                    let places = places.map(|(now, is_told)| (start(now), is_told || is_another));
                    Left::Strings(places.collect())
                }
                Held::Comment(now) => {
                    // It holds the tag of a text too.
                    let tag = self.before.tag_of(text.was[then].saying.range);
                    let at = self.tag_before(text.is[now].saying.range, tag);
                    Left::Comment(at.unwrap_or_else(|| start(now)))
                }
            };
            (gone[&then], left)
        });
        left.collect()
    }

    /// Where `tag` is, when the unit has it right before the text at `now`.
    fn tag_before(&self, now: ByteRange, tag: &str) -> Option<u64> {
        let from = now.start().checked_sub(tag.len() as u64)?;
        let is_there = !tag.is_empty() && part(self.after.text, from, now.start()) == tag;
        let is_whole = !part(self.after.text, 0, from).ends_with(is_of_name);
        (is_there && is_whole).then_some(from)
    }

    /// Which of `is` are comments that hold the code of one of the messages at
    /// `gone`, and are no remark that speaks of it: a mark of code or the tag of
    /// the text is before it, or the name next to it on its line, the one before
    /// it or else the first one after it, was next to one of those before too.
    fn put_in<'t>(
        &self,
        gone: impl Iterator<Item = Saying<'t>> + Clone,
        is: &[Spot<'_>],
    ) -> BTreeSet<usize> {
        let tags = gone.clone().map(|was| self.before.tag_of(was.range));
        let tags: BTreeSet<&str> = tags.collect();
        let beside: BTreeSet<&str> = gone.flat_map(|was| self.before.beside(was.range)).collect();
        let after = |range: ByteRange| {
            let end = that_holds(&self.after.comments, range.start())?.end();
            let line = part(self.after.text, range.end(), end).lines().next()?;
            // A remark on the code is none of it.
            let code = line.split("//").next()?.split("/*").next()?;
            names(code).next()
        };
        let holds = |is: &Spot<'_>| {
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
        };
        let comments = is.iter().enumerate();
        let comments = comments.filter(|(_, is)| is.is_in(In::Comment) && holds(is));
        comments.map(|(index, _)| index).collect()
    }
}

#[cfg(test)]
mod tests {
    use intlify_authoring::{OwnerIdentity, OwnerKind};
    use intlify_authoring_js::{Grammar, Outline};
    use intlify_local_host::host::derive_edit;

    use super::*;
    use crate::replaced::meets;
    use crate::sayings::{held, QUOTES};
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

    /// What made `new` of `old`.
    fn edit_of(old: &CapturedUnit, new: &CapturedUnit) -> SourceEdit {
        let [old, new] = [old, new].map(|unit| Some((&unit.snapshot, &unit.bytes[..])));
        derive_edit(old, new, 100).unwrap()
    }

    /// What the edit that made `after` of `before` left of each of `messages`
    /// that is gone, as is said next to it, nothing deciding about the
    /// `strings` of `after`: what the text is in, and what `after` holds from
    /// there on, for each place it may be at. `after` declares messages at
    /// `declared`, and no more than `limits` is compared.
    fn left_where<'a>(
        (before, messages): (&str, &[(ByteRange, bool)]),
        (after, declared): (&'a str, &[ByteRange]),
        strings: &[ByteRange],
        limits: Limits,
    ) -> Vec<Vec<(&'static str, &'a str)>> {
        let (old, new) = (unit(before), unit(after));
        let edit = edit_of(&old, &new);
        let were: Vec<ByteRange> = messages.iter().map(|(message, _)| *message).collect();
        let undecided = undecided_in(before, &were);
        // An update gives the ID of one that goes on to the one that the edit
        // carried it to.
        let replaced = Replaced::by(&edit);
        let goes_on = messages.iter().filter(|(_, is_gone)| !is_gone);
        let goes_on = goes_on.filter_map(|(was, _)| {
            let reach = replaced.reach(*was);
            let is = declared.iter().find(|is| meets(**is, &reach))?;
            Some((*is, *was))
        });
        let changed = Changed::of(
            &edit,
            source(before, were, undecided),
            source(after, declared.to_vec(), strings.to_vec()),
            goes_on.collect(),
            &new,
        );
        let gone: Vec<(ByteRange, &str)> = messages
            .iter()
            .filter(|(_, is_gone)| *is_gone)
            .map(|(message, _)| (*message, held(before, *message).unwrap()))
            .collect();
        let from = |at: u64| &after[usize::try_from(at).unwrap()..];
        changed
            .left_of(&gone, limits)
            .into_iter()
            .map(|left| match left {
                Left::Strings(at) => at.iter().map(|(at, _)| ("string", from(*at))).collect(),
                Left::Comment(at) => vec![("comment", from(at))],
            })
            .collect()
    }

    /// The first place of each message in [`left_where`], where each of
    /// `messages` is gone.
    fn left_of_each<'a>(
        (before, messages): (&str, &[ByteRange]),
        (after, declared): (&'a str, &[ByteRange]),
        strings: &[ByteRange],
    ) -> Vec<Option<(&'static str, &'a str)>> {
        let messages: Vec<_> = messages.iter().map(|message| (*message, true)).collect();
        let left = left_where((before, &messages), (after, declared), strings, LIMITS);
        left.iter().map(|places| places.first().copied()).collect()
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
    /// is in a string or in a comment of `after`, and on which line, for the
    /// first place it may be at. A text is a message right after `intent(` and
    /// `title = `, it is decided about right after `noIntent(`, and nothing
    /// decides about any other. `goes_on` says which of the messages are not
    /// gone.
    fn left_on_lines(
        before: &str,
        after: &str,
        goes_on: &[usize],
    ) -> Vec<Option<(&'static str, usize)>> {
        left_within(LIMITS, before, after, goes_on)
    }

    /// [`left_on_lines`], where no more than `limits` is compared.
    fn left_within(
        limits: Limits,
        before: &str,
        after: &str,
        goes_on: &[usize],
    ) -> Vec<Option<(&'static str, usize)>> {
        let left = all_left_within(limits, before, after, goes_on);
        left.iter().map(|places| places.first().copied()).collect()
    }

    /// Every place of each message in [`left_within`].
    fn all_left_within(
        limits: Limits,
        before: &str,
        after: &str,
        goes_on: &[usize],
    ) -> Vec<Vec<(&'static str, usize)>> {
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
        let found = left_where((before, &were), (after, &are), &strings, limits);
        let line = |rest: &str| after[..after.len() - rest.len()].matches('\n').count() + 1;
        let on_lines = |places: &Vec<(&'static str, &str)>| {
            let places = places.iter();
            places.map(|(kind, rest)| (*kind, line(rest))).collect()
        };
        found.iter().map(on_lines).collect()
    }

    #[test]
    fn a_line_and_those_around_it_tell_what_a_large_edit_left() {
        let limits = Limits { steps: 0, ..LIMITS };
        let rows = |name: &str, row: &str| format!("// row('Save')\n{name}(\n  {row},\n)\n");
        let row = "1,\n  'Save',\n  2";
        let before = format!("{}add(intent('Save'))\n", rows("track", row));
        for (after, left) in [
            (rows("log", row), None),
            (rows("new\nlog", row), None),
            // The one before it changed, or the one after it.
            (rows("log", "3,\n  'Save',\n  2"), Some(("string", 4))),
            (rows("log", "1,\n  'Save',\n  3"), Some(("string", 4))),
        ] {
            assert_eq!(left_within(limits, &before, &after, &[]), [left], "{after}");
        }
        // What is on a line that stayed is no message that was on another.
        let messages = "add(1)\nadd(intent('Save'))\nadd(2)\nrow(intent('Save'))\nadd(3)\n";
        let strings = messages.replace("row(intent('Save'))", "row('Save')");
        assert_eq!(
            left_within(limits, messages, &strings, &[0]),
            [Some(("string", 4))]
        );
    }

    #[test]
    fn a_string_that_an_annotation_kept_is_told_by_the_lines_that_a_large_edit_left() {
        let limits = Limits { steps: 0, ..LIMITS };
        let list = |name: &str, first: &str| format!("{name} = [\n  {first},\n  'Save',\n]\n");
        let before = format!("add(intent('Save'))\n{}", list("all", "'Open'"));
        let [message, string] = each(&before, "'Save'")[..] else {
            panic!("{before}");
        };
        // The list has another name, so that nothing it is given to tells of it.
        for (first, left) in [("'Open'", 0), ("'New'", 1)] {
            let after = list("every", first);
            let [old, new] = [&before, &after].map(|text| unit(text));
            let edit = edit_of(&old, &new);
            let decided = |string: ByteRange| Decided {
                reasons: BTreeSet::from(["Values"]),
                under: BTreeMap::from([(string, "Values")]),
                ..Decided::default()
            };
            let was = Unit {
                text: &before,
                messages: vec![message],
                decided: decided(string),
            };
            let is = Unit {
                text: &after,
                messages: Vec::new(),
                decided: decided(at(&after, "'Save'")),
            };
            let changed = Changed::of(&edit, was, is, BTreeMap::new(), &new);
            let found = &changed.left_of(&[(message, "'Save'")], limits)[0];
            let Left::Strings(places) = found else {
                panic!("{after}");
            };
            assert_eq!(places.len(), left, "{after}");
        }
    }

    #[test]
    fn the_lines_tell_what_the_edit_left_where_there_are_too_many_to_compare() {
        let limits = Limits { pairs: 0, ..LIMITS };
        for (before, after, left) in [
            ("add(intent('Save'))\n", "add('Save')\n", Some(1)),
            (
                "a = intent('Save')\nadd(1)\n",
                "b = 'Save'\nadd(1)\n",
                Some(1),
            ),
            // It is the one that was there, unless a line next to it changed.
            (
                "add(intent('Save'))\nadd(1)\nrow('Save')\n",
                "add(1)\nrow('Save')\n",
                None,
            ),
            (
                "add(intent('Save'))\nrow('Save')\n",
                "row('Save')\n",
                Some(1),
            ),
            // It may be any, where the edit did not leave it.
            (
                "add(intent('Save'))\nrow(1)\nrow(2)\n",
                "row(1)\nrow(2)\nadd('Save')\n",
                Some(3),
            ),
        ] {
            let left = left.map(|line| ("string", line));
            assert_eq!(left_within(limits, before, after, &[]), [left], "{after}");
        }
        // Its lines are those there were, whatever they are in now. Where each two
        // are compared, what they are in tells too.
        let before = "function a() {\n  add(intent('Save'))\n}\n\
                      function b() {\n  f(1)\n  row('Save')\n  f(2)\n}\n";
        let after = "function a() {\n  f(1)\n  row('Save')\n  f(2)\n}\n";
        assert_eq!(left_within(limits, before, after, &[]), [None]);
        let left = left_on_lines(before, after, &[]);
        assert_eq!(left, [Some(("string", 3))]);
        // A comment holds a message wherever it is.
        let (before, after) = (
            "add(intent('Save'))\nadd(1)\n",
            "// add(intent('Save'))\nadd(1)\n",
        );
        let left = left_within(limits, before, after, &[]);
        assert_eq!(left, [Some(("comment", 1))]);
        // Another message is no place of this one.
        let before = "add(intent('Save'))\nadd(1)\nrow(intent('Save'))\n";
        let after = "add(intent('Save'))\nadd(1)\nrow('Save')\n";
        let left = left_within(limits, before, after, &[0]);
        assert_eq!(left, [Some(("string", 3))]);
    }

    #[test]
    fn what_the_edit_did_not_leave_is_compared_where_there_are_many() {
        let rows = |from: usize| {
            let rows = (from..from + 5).map(|at| format!("row('Save', {at})\n"));
            rows.collect::<Vec<_>>().concat()
        };
        let with = |message: &str| format!("{}{message}{}", rows(0), rows(5));
        let before = with("add(intent('Save'))\n");
        let left = |pairs: usize, message: &str| {
            let limits = Limits { pairs, ..LIMITS };
            all_left_within(limits, &before, &with(message), &[])
        };
        // The message was between two of them, whose lines are as they were but
        // for one next to each.
        assert_eq!(left(3 * 2, ""), [[]]);
        assert_eq!(left(3 * 2 - 1, ""), [[("string", 5), ("string", 6)]]);
        assert_eq!(left(3 * 3, "add('Save')\n"), [[("string", 6)]]);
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
            (
                "track(intent('Save'))\ntrack('Save')\n",
                "track('Save')\nlog('Save')\n",
                ("string", 1),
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
            // The other string of the call is as it was.
            (
                "row('Save', intent('Save'))\n",
                "if (a) {\n    row('Save', noIntent('Save', 'A name'));\n}\n",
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
                "row(intent('Save'), 'Save')\n",
                "if (a) {\n    row('Save', noIntent('Save', 'A name'));\n}\n",
                2,
            ),
            // Either of two may be the one that was there.
            (
                "track('Save')\nbadge.title = 'Save'\n",
                "if (a) {\n  track(noIntent('Save', 'x'))\n  track('Save')\n}\n",
                3,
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
            // something else than any string was.
            (
                "track('Save')\nadd(intent('Save'))\n",
                "trakc('Save')\n// add(intent('Save'))\n",
                1,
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
                "add({ label: intent('Save') })\nrow({ label: 'Save' })\n",
                "row({ label: 'Save' })\n",
            ),
            (
                "row({ label: 'Save' })\nadd({ label: intent('Save') })\n",
                "this.row({ label: 'Save' })\n",
            ),
            (
                "add({ label: intent('Save') })\ntrack({ label: 'Save' })\n",
                "if (a) {\n  track({ label: 'Save' })\n}\n",
            ),
            // The other string of the call is as it was.
            ("add(intent('Save'), 'Save')\n", "add(label, 'Save')\n"),
            ("add('Save', intent('Save'))\n", "add('Save', label)\n"),
            // It is in the list it was in, which has more in it.
            (
                "const all = [\n  'Save',\n]\nadd(intent('Save'))\n",
                "export const all = [\n  'Open',\n  'Save',\n]\n",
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
            // It is decided about in the comment.
            (
                "const label = intent('Save')\ntrack({ label: 'Save' })\n",
                "// track({ label: noIntent('Save', 'An event') })\n",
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
            // What marks it now did not mark the one that was there.
            (
                "// add('Save')\nrow(intent('Save'))\n",
                "// add(intent('Save'))\n",
                1,
            ),
        ] {
            let left = left_on_lines(before, after, &[]);
            assert_eq!(left, [Some(("comment", line))], "{after}");
        }
    }

    /// A function `name` that gives a menu `text` and something else.
    fn menu(name: &str, text: &str) -> String {
        format!("function {name}(menu) {{\n  menu.add({text}, 1)\n}}\n")
    }

    #[test]
    fn a_string_is_told_by_what_it_is_in_where_another_has_the_same_lines() {
        let files = menu("files", "intent('Save')");
        let broken = menu("files", "'Save'");
        let tabs = menu("tabs", "'Save'");
        for (before, after, line) in [
            // The other function is gone, or is above now.
            (format!("{files}{tabs}"), broken.clone(), 2),
            (format!("{tabs}{files}"), broken.clone(), 2),
            (format!("{files}{tabs}"), format!("{tabs}{broken}"), 5),
            (format!("{tabs}{files}"), format!("{broken}{tabs}"), 2),
            // The other one has another name now, and so has this one.
            (
                format!("{files}{tabs}"),
                format!("{}{broken}", menu("panes", "'Save'")),
                5,
            ),
            (
                format!("{files}{tabs}"),
                format!("{}{tabs}", menu("docs", "'Save'")),
                2,
            ),
            // What is in the function is written otherwise as well.
            (
                format!("{files}{tabs}"),
                broken.replace("menu.add('Save', 1)", "label(menu, 'Save')"),
                2,
            ),
        ] {
            let left = left_on_lines(&before, &after, &[]);
            assert_eq!(left, [Some(("string", line))], "{before}{after}");
        }
        // The members of a class, the keys of an object, and variables are
        // told by their names as functions are.
        for (open, name, close) in [
            ("class Menu {\n", "label() {", "}\n"),
            ("class Menu {\n", "static label = {", "}\n"),
            ("const menu = {\n", "label: {", "},\n"),
            ("{\n", "const label = {", "}\n"),
        ] {
            let of = |other: &str, text: &str| {
                format!(
                    "{}\n  id: menu.add({text}, 1)\n{close}",
                    name.replace("label", other)
                )
            };
            let before = format!(
                "{open}{}{}}}\n",
                of("files", "intent('Save')"),
                of("tabs", "'Save'")
            );
            let after = format!("{open}{}}}\n", of("files", "'Save'"));
            assert_eq!(
                left_on_lines(&before, &after, &[]),
                [Some(("string", 3))],
                "{after}"
            );
        }
    }

    #[test]
    fn a_function_that_is_gone_leaves_nothing_in_another_like_it() {
        let files = menu("files", "intent('Save')");
        let tabs = menu("tabs", "'Save'");
        for (before, after) in [
            (format!("{files}{tabs}"), tabs.clone()),
            (format!("{tabs}{files}"), tabs.clone()),
            // It stays, and says something else.
            (
                format!("{files}{tabs}"),
                format!("{}{tabs}", menu("docs", "name")),
            ),
        ] {
            assert_eq!(
                left_on_lines(&before, &after, &[]),
                [None],
                "{before}{after}"
            );
        }
    }

    #[test]
    fn a_string_that_nothing_tells_from_the_message_is_asked_about() {
        for (before, after, line) in [
            // The two were the same but for the mark, and one of them is left.
            (
                "add({ label: intent('Save') })\nadd({ label: 'Save' })\n",
                "add({ label: 'Save' })\n",
                1,
            ),
            (
                "add('Save')\nadd(intent('Save'), 1)\n",
                "this.add('Save')\n",
                1,
            ),
            (
                "add('Save')\nf(1)\nf(2)\nadd(intent('Save'), 1)\nf(3)\nf(4)\n",
                "f(1)\nf(2)\nf(3)\nf(4)\nadd('Save')\n",
                5,
            ),
            (
                "row([\n  intent('Save'),\n  'Save',\n])\n",
                "rows([\n  'Save',\n])\n",
                2,
            ),
            // What it was given to has another name. That the edit seems to have
            // left it there is not enough.
            (
                "const all = ['Open', 'Save']\nadd(intent('Save'))\n",
                "const kinds = ['Open', 'Save']\n",
                1,
            ),
            // What is given with it tells which of the two is the nearer one,
            // and no more than that.
            (
                "row(intent('Save'), user.name)\nrow('Save', team.name)\n",
                "if (a) {\n  row('Save', team.name)\n}\n",
                2,
            ),
        ] {
            let left = left_on_lines(before, after, &[]);
            assert_eq!(left, [Some(("string", line))], "{after}");
        }
    }

    #[test]
    fn a_string_is_asked_about_where_something_says_that_it_is_the_message() {
        // It is in the function that it was in, and the two are in another order.
        // Less would have changed where the names of the two had.
        let before = format!(
            "{}{}",
            menu("files", "intent('Save')"),
            menu("tabs", "'Save'")
        );
        let after = format!("{}{}", menu("tabs", "'Save'"), menu("files", "name"));
        assert_eq!(left_on_lines(&before, &after, &[]), [Some(("string", 2))]);
        // What is given with it says the one, and the name of its function the
        // other, as that has the name that the other one had.
        let bar = |name: &str, given: &str| format!("function {name}() {{\n  add({given})\n}}\n");
        let before = format!(
            "{}{}",
            bar("bar", "intent('Save'), 1"),
            bar("next", "'Save', 2")
        );
        let after = |given: &str| format!("{}{}", bar("bar", "'Save', 2"), bar("old", given));
        assert_eq!(
            all_left_within(LIMITS, &before, &after("'Save', 1"), &[]),
            [[("string", 2), ("string", 5)]]
        );
        let decided = after("noIntent('Save'), 1");
        assert_eq!(left_on_lines(&before, &decided, &[]), [Some(("string", 2))]);
    }

    #[test]
    fn two_that_say_the_same_are_asked_about_where_they_are_one_now() {
        let of = |first: &str, second: &str| {
            format!("form.on(1, () => {{\n  save()\n  {first}\n}})\ntitle.on(2, () => {{\n  move()\n  {second}\n}})\n")
        };
        let before = of("toast(intent('Save'))", "toast('Save')");
        // One function says it for both.
        let after = format!(
            "const saved = () => toast('Save')\n{}",
            of("saved()", "saved()")
        );
        assert_eq!(left_on_lines(&before, &after, &[]), [Some(("string", 1))]);
        // It is after the branches that said it.
        let before =
            "if (a) {\n  add(1)\n  toast(intent('Save'))\n} else {\n  put(1)\n  toast('Save')\n}\n";
        let after = "if (a) {\n  add(1)\n} else {\n  put(1)\n}\ntoast('Save')\n";
        assert_eq!(left_on_lines(before, after, &[]), [Some(("string", 6))]);
    }

    #[test]
    fn the_string_that_is_the_message_is_named_before_one_that_was_there() {
        // What the message was given with is given with the other one now.
        let of = |save: &str, name: &str| {
            format!("function save() {{\n  put(1)\n  {save}\n}}\nfunction name() {{\n  put(2)\n  {name}\n}}\n")
        };
        let before = of("toast(intent('Save'), 3000)", "toast('Save')");
        let after = of("toast('Save')", "toast('Save', 3000)");
        let left = all_left_within(LIMITS, &before, &after, &[]);
        assert_eq!(left[0][0], ("string", 3), "{left:?}");
        // The other one is decided about, and it is asked about still.
        let after = of("toast('Save')", "toast(noIntent('Save'), 3000)");
        assert_eq!(left_on_lines(&before, &after, &[]), [Some(("string", 3))]);
        // The message is in a function of its own now.
        let of = |first: &str, second: &str| {
            format!("close.on(1, () => {{\n  list()\n  {first}\n}})\nform.on(2, () => {{\n  save()\n  {second}\n}})\n")
        };
        let before = of("toast('Save')", "toast(intent('Save'))");
        let after = |given: &str| {
            format!(
                "const saved = () => toast('Save')\n{}",
                of(&format!("toast({given}, 3000)"), "saved()")
            )
        };
        for given in ["'Save'", "noIntent('Save')"] {
            let left = left_on_lines(&before, &after(given), &[]);
            assert_eq!(left, [Some(("string", 1))], "{given}");
        }
    }

    /// Two calls, each with a function that gives `text` or something else.
    fn listeners(first: &str, second: &str) -> String {
        format!("on(1, () => {{\n  send(1)\n  {first}\n}})\non(2, () => {{\n  {second}\n}})\n")
    }

    /// A call that gives a text with much else.
    const LONG: &str = "toast('Save', { wide: true, kind: 'info', after: 1 })";

    #[test]
    fn a_string_that_reads_as_one_there_was_is_the_message_where_that_was() {
        for (before, after, line) in [
            // What is given with the message is gone, or is what was given with
            // the string, and that says something else now or is gone.
            (
                listeners("toast(intent('Save'), 1)", "toast('Save')"),
                listeners("toast('Save')", "toast(name)"),
                3,
            ),
            (
                listeners("toast(intent('Save'), 1)", "toast('Save', { wide })"),
                listeners("toast('Save', { wide })", "toast(name)"),
                3,
            ),
            (
                "row(intent('Save'), user.name)\nrow('Save', team.name)\n".to_owned(),
                "row('Save', team.name)\nrow(name, user.name)\n".to_owned(),
                1,
            ),
            // It is given to what the string was, or has all that came with that.
            (
                listeners("toast(intent('Save'), 1)", "note('Save')"),
                listeners("note('Save')", "note(name)"),
                3,
            ),
            (
                listeners("toast(intent('Save'), 1)", LONG),
                listeners(LONG, "toast(name)"),
                3,
            ),
            (
                "badge.title = 'Save'\nadd(1)\nadd(2)\ntrack('Save')\n".to_owned(),
                "track('Save')\nadd(1)\nadd(2)\n".to_owned(),
                1,
            ),
            (
                "function a() {\n  add(intent('Save'), 1)\n}\nfunction b() {\n  add('Save')\n}\n"
                    .to_owned(),
                "function a() {\n  add('Save')\n}\n".to_owned(),
                2,
            ),
        ] {
            let left = left_on_lines(&before, &after, &[]);
            assert_eq!(left, [Some(("string", line))], "{after}");
        }
        // The string is there still, and the message was next to it, or it is
        // somewhere else now, where the message was not.
        for (before, after) in [
            ("add(intent('Save'), 1)\nrow('Save')\n", "row('Save')\n"),
            ("row('Save')\nadd(intent('Save'), 1)\n", "row('Save')\n"),
            (
                "row('Save')\nf(1)\nf(2)\nadd(intent('Save'), 1)\nf(3)\nf(4)\n",
                "f(1)\nf(2)\nf(3)\nf(4)\nrow('Save')\n",
            ),
            // It is given to something else there, which the message was not.
            (
                "track({ id: 1, label: 'Save' })\nf(1)\nf(2)\nadd(intent('Save'))\nf(3)\nf(4)\n",
                "f(1)\nf(2)\nf(3)\nf(4)\nlog({ id: 1, label: 'Save' })\n",
            ),
        ] {
            assert_eq!(left_on_lines(before, after, &[]), [None], "{before}");
        }
        // Something decides about it.
        let before = listeners("toast(intent('Save'), 1)", "toast('Save')");
        let after = listeners("toast(noIntent('Save'))", "toast(name)");
        assert_eq!(left_on_lines(&before, &after, &[]), [None]);
    }

    #[test]
    fn a_text_is_left_of_the_message_where_a_string_that_said_it_too_is_gone() {
        let saved = "function saved() {\n  toast(intent('Save'))\n}\n";
        let save = |text: &str| format!("export function save(a) {{\n  put(a)\n  {text}\n}}\n");
        let moved =
            |start: &str, text: &str, end: &str| format!("{start}\n  add(a)\n  {text}\n{end}\n");
        let guarded =
            "  for (const b of a) {\n    if (b.isNew) {\n      toast('Save')\n    }\n  }\n";
        let in_page = |code: [&str; 2]| {
            let code = code.map(|code| code.replace('\n', "\n  "));
            format!(
                "export function page() {{\n  {}\n  {}\n}}\n",
                code[0], code[1]
            )
        };
        let effect = |of: &str, text: &str| {
            format!("useEffect(() => {{\n  put({of})\n  {text}\n}}, [{of}])")
        };
        let key = |of: &str, text: &str| {
            format!("on.{of} = {{\n  run() {{\n    put({of})\n    {text}\n  }},\n}}")
        };
        for (before, after, line) in [
            // One function says it for both, which is a constant as one was.
            (
                save("toast(intent('Save'))")
                    + &moved("export const move = (a) => {", "toast('Save')", "}"),
                "const saved = () => toast('Save')\n".to_owned()
                    + &save("saved()")
                    + &moved("export const move = (a) => {", "saved()", "}"),
                1,
            ),
            // The one that is left has the shape of the other.
            (
                format!("export function save(a) {{\n  toast(intent('Save'))\n}}\nexport function move(a) {{\n{guarded}}}\n"),
                format!("export function save(a) {{\n{guarded}}}\n"),
                4,
            ),
            // A function is written where it was called, in the way the other is.
            (
                format!("{saved}a.addEventListener('save', saved)\nb.addEventListener('move', () => toast('Save'))\n"),
                "a.addEventListener('save', () => toast('Save'))\nb.addEventListener('move', () => toast('Move'))\n".to_owned(),
                1,
            ),
            (
                saved.to_owned() + &save("saved()") + &moved("export function move(a) {", "toast('Save')", "}"),
                save("toast('Save')") + &moved("title.on('move', (a) => {", "toast('Save')", "})"),
                3,
            ),
            // Both are in code that has what tells one from another nowhere at
            // its head.
            (
                saved.to_owned() + &in_page([&effect("a", "saved()"), &effect("b", "toast('Save')")]),
                in_page([&effect("a", "toast('Save')"), &effect("b", "toast('Move')")]),
                4,
            ),
            (
                saved.to_owned() + &in_page([&key("a", "saved()"), &key("b", "toast('Save')")]),
                in_page([&key("a", "toast('Save')"), &key("b", "toast('Move')")]),
                5,
            ),
        ] {
            let left = left_on_lines(&before, &after, &[]);
            assert_eq!(left, [Some(("string", line))], "{before}{after}");
        }
    }

    #[test]
    fn a_string_in_the_method_it_was_in_is_no_message_whatever_it_is_given_to() {
        for (start, end) in [
            ("class Page {\n  save() {", "  }\n}\n"),
            ("export const page = {\n  save() {", "  }\n}\n"),
            ("page.on = {\n  save: () => {", "  }\n}\n"),
            ("function save() {", "}\n"),
        ] {
            let save = |text: &str| format!("{start}\n    {text}\n{end}");
            let message = "function move() {\n  toast(intent('Save'))\n}\n";
            let before = save("toast('Save')") + message;
            let after = save("show('Save')");
            assert_eq!(left_on_lines(&before, &after, &[]), [None], "{after}");
        }
    }

    #[test]
    fn the_head_of_a_code_tells_which_string_is_the_message() {
        let parts = |start: &'static str, end: &'static str| {
            move |name: &str, text: &str| format!("{}\n  {text}\n{end}\n", start.replace('#', name))
        };
        for part in [
            parts("#.addEventListener('click', () => {", "})"),
            parts("test('it will # it', async () => {", "})"),
            parts("if (state === '#') {", "}"),
            parts("rows.push({ id: '#', run: () => {", "} })"),
            parts("switch (state) { case '#':", "}"),
        ] {
            let message = part("save", "toast(intent('Save'), 3000)");
            // The string may have a key, which the message has not.
            for string in ["toast('Save')", "toast({ text: 'Save' })"] {
                let before = format!("{message}{}", part("copy", string));
                let written = string.replacen(')', ", { wide })", 1);
                // The two are in another order now, the string is gone, and so
                // is `intent()`.
                for save in [&*written, string] {
                    let after = format!("{}{}", part("copy", "toast(name)"), part("save", save));
                    let left = left_on_lines(&before, &after, &[]);
                    assert_eq!(left, [Some(("string", 5))], "{after}");
                }
                // The string is as it was, and the message is gone.
                let after = format!(
                    "{}{}",
                    part("save", "toast(name, 3000)"),
                    part("copy", string)
                );
                assert_eq!(left_on_lines(&before, &after, &[]), [None], "{after}");
            }
        }
    }

    #[test]
    fn a_string_that_is_given_to_what_the_message_was_is_the_message() {
        // The key of the row is written in small letters, and that one was the
        // only string of the function. The ID of its message went on above.
        let table = |name: &str, key: &str, text: &str| {
            format!("function {name}(view) {{\n  view.column('{key}', {text}, 240)\n}}\n")
        };
        let of = |name: &str| table(name, "Save", "intent('Save')");
        let before = format!("{}{}", of("files"), of("members"));
        let after = format!("{}{}", of("members"), table("files", "save", "'Save'"));
        assert_eq!(left_on_lines(&before, &after, &[0]), [Some(("string", 5))]);
    }

    #[test]
    fn a_string_that_is_one_message_is_no_other_one() {
        // It has what was given with the first one, and the name of its function
        // tells more, which is that of the second one.
        let of = |name: &str, given: &str| format!("function {name}() {{\n  add({given})\n}}\n");
        let before = format!(
            "{}{}",
            of("a", "intent('Save'), 1"),
            of("b", "intent('Save'), 2")
        );
        assert_eq!(
            left_on_lines(&before, &of("b", "'Save', 1"), &[]),
            [None, Some(("string", 2))]
        );
        // Of the two that were in the function it is in now, it is the one that
        // gave the text to the same.
        let two = "row(intent('Save'), 1)\n  add(intent('Save'), 1)";
        let before = format!("function a() {{\n  {two}\n}}\n{}", of("b", "'Save'"));
        assert_eq!(
            left_on_lines(&before, &of("a", "'Save'"), &[]),
            [None, Some(("string", 2))]
        );
    }

    #[test]
    fn a_text_is_that_of_the_message_of_the_function_it_is_in() {
        // Both gave the text to the same, which neither function does now.
        let of = |name: &str, code: &str| format!("function {name}() {{\n  {code}\n}}\n");
        let row = "row(intent('Save'), 'Save')";
        let before = format!("{}{}", of("a", row), of("b", row));
        let after = |name: &str| of(name, "make()('Save')");
        let left = Some(("string", 2));
        assert_eq!(left_on_lines(&before, &after("a"), &[]), [left, None]);
        assert_eq!(left_on_lines(&before, &after("b"), &[]), [None, left]);
        // It is marked as that of the other function was.
        let title = of("a", "badge.title = 'Save'");
        let before = format!("{title}{}", of("b", "row(intent('Save'))"));
        let after = of("a", "// add(intent('Save'))");
        let left = Some(("comment", 2));
        assert_eq!(left_on_lines(&before, &after, &[]), [left, None]);
    }

    #[test]
    fn what_a_string_is_in_tells_what_it_was_before_what_marks_it_does() {
        // The string of `a` is decided about now, and that of `b` is gone, so
        // the one below is none there was.
        let decided = "track(noIntent('Save'))";
        let before = format!(
            "function a() {{\n  track('Save')\n  f(1)\n}}\n\
             function b() {{\n  {decided}\n  g(2)\n}}\nadd(intent('Save'))\n"
        );
        let after = format!("function a() {{\n  {decided}\n  h(3)\n}}\ntrack('Save')\n");
        assert_eq!(left_on_lines(&before, &after, &[]), [Some(("string", 5))]);
    }

    #[test]
    fn a_string_is_told_by_what_is_around_it_where_the_order_changed() {
        for (before, after, line) in [
            (
                "row(intent('Save'), user.name)\nrow('Save', team.name)\n",
                "row('Save', team.name)\nrow('Save', user.name)\n",
                2,
            ),
            // They are written otherwise too.
            (
                "row(\n  intent('Save'),\n  user.name,\n)\nrow(\n  'Save',\n  team.name,\n);\n",
                "row('Save', team.name);\nrow(\"Save\", user.name)\nrow('Save', user.name)\n",
                3,
            ),
            // The rows of a table are in the other order.
            (
                "rows = [\n  add(intent('Save')),\n  row('Save'),\n  put('Save'),\n]\n",
                "rows = [\n  put('Save'),\n  row('Save'),\n  add('Save'),\n]\n",
                4,
            ),
        ] {
            let left = left_on_lines(before, after, &[]);
            assert_eq!(left, [Some(("string", line))], "{after}");
        }
    }

    #[test]
    fn as_much_is_compared_of_all_units_as_of_one() {
        let limits = Limits {
            steps: 100,
            pairs: 10,
        };
        let among = |count: usize| {
            let limits = limits.among(count);
            (limits.steps, limits.pairs)
        };
        assert_eq!([0, 1, 4].map(among), [(100, 10), (100, 10), (25, 2)]);
    }

    #[test]
    fn as_much_is_compared_of_all_texts_as_of_one() {
        // The string moved, which only comparing the two tells.
        let before = "row('Save', 1)\nadd(intent('Save'))\nadd(intent('Open'))\nf()\ng()\n";
        let after = "f()\ng()\nrow('Save', 1)\nlog('Open')\n";
        let gone = ["'Save'", "'Open'"].map(|text| (at(before, text), true));
        let strings = ["'Save'", "'Open'"].map(|text| at(after, text));
        let is_left = |pairs: usize| {
            let limits = Limits { pairs, ..LIMITS };
            let left = left_where((before, &gone), (after, &[]), &strings, limits);
            !left[0].is_empty()
        };
        assert_eq!([2, 3].map(is_left), [true, false]);
    }

    #[test]
    fn a_string_is_the_message_where_it_may_be_that_or_one_beside_it() {
        for (before, after, line) in [
            // It is given to something else than both were, or to the same.
            (
                "all = ['Open', 'Save']\nlist = ['Open', intent('Save')]\n",
                "kinds = ['Open', 'Save']\n",
                1,
            ),
            (
                "track(\n  'Save',\n)\ntrack(\n  intent('Save'),\n)\nrow(\n  'Save',\n)\n",
                "row(\n  'Save',\n)\ntrack(\n  'Save',\n)\n",
                5,
            ),
            (
                "add(\n  { label: 'Save' },\n)\ntrack({ label: 'Save' })\nadd({ label: intent('Save') })\n",
                "add({ label: 'Save' })\n",
                1,
            ),
            // What is around both has another name.
            (
                "const save = {\n  draw: () => {\n    track('Save')\n    track(intent('Save'))\n  },\n}\n",
                "const show = {\n  draw: () => {\n    track('Save')\n  },\n}\n",
                3,
            ),
            // More of what is around it is as it was around the message.
            (
                "list(\n  row('Save', a),\n  b,\n)\nlist(\n  row(intent('Save'), a),\n  c,\n)\n",
                "list(\n  row('Save', a),\n  c,\n)\n",
                2,
            ),
            // The function of the message is told before what is in it.
            (
                "function save(el) {\n  el.title = 'Save'\n}\nfunction open(el) {\n  label(el, 'Save')\n}\n",
                "function save(el) {\n  label(el, 'Save')\n}\n",
                2,
            ),
            // The other one was in an array, or in none.
            (
                "row([intent('Save'), 1])\nrow('Save', 2)\n",
                "row(['Save', 3])\n",
                1,
            ),
            (
                "badge.label = intent('Save')\nlog('Save')\n",
                "log(['Save', 'Open'])\n",
                1,
            ),
            // The other one is decided about now, and the call is written twice.
            (
                "row('Save', intent('Save'))\n",
                "row('Save')\nrow('Save', noIntent('Save', 'x'))\n",
                1,
            ),
            // The other one is in a list, on another line than it was.
            (
                "const all = ['Open', 'Save']\nadd(intent('Save'))\n",
                "all = ['Save', 'Open']\nadd(b, 'Save')\n",
                2,
            ),
        ] {
            let left = left_on_lines(before, after, &[]);
            assert_eq!(left, [Some(("string", line))], "{after}");
        }
    }

    #[test]
    fn a_string_that_was_there_is_none_wherever_it_is_now() {
        for (before, after) in [
            ("row('Save', intent('Save'))\n", "row('Save', name)\n"),
            // It is somewhere else in the file, or in another function.
            (
                "add(intent('Save'))\nrow('Save', 1)\nf()\ng()\n",
                "f()\ng()\nrow('Save', 2)\n",
            ),
            (
                "function a() {\n  add(intent('Save'))\n  row('Save', 1)\n}\nfunction b() {\n  f()\n  g()\n}\n",
                "function a() {\n}\nfunction b() {\n  f()\n  g()\n  row('Save', 2)\n}\n",
            ),
            // It is somewhere else in its list, or the list is another one.
            (
                "add(1, 'Save', 2)\nrow(intent('Save'))\n",
                "add('Save', 3)\n",
            ),
            (
                "add([intent('Save')])\nrow(1, 'Save', 2)\n",
                "row(\n  'Save',\n)\n",
            ),
            (
                "all = ['Open', 'Save', 'Close']\nadd(intent('Save'))\n",
                "all = ['Save', 'Quit']\n",
            ),
            // It is on its line still, where the message was on the next one.
            (
                "row('Save', 1)\nadd(intent('Save'), 2)\n",
                "row('Save', 3)\n",
            ),
        ] {
            assert_eq!(left_on_lines(before, after, &[]), [None], "{after}");
        }
    }

    #[test]
    fn each_string_that_may_be_the_message_is_named_the_likeliest_first() {
        for (before, after, lines) in [
            (
                "badge.label = intent('Save')\n",
                "add('Save')\nadd('Save')\n",
                &[1, 2][..],
            ),
            (
                "add([intent('Save')])\n",
                "add({ label: 'Save' })\nadd(b, 'Save')\n",
                &[1, 2],
            ),
            // One was beside it, and either may be that one.
            (
                "row('Save', intent('Save'))\n",
                "row(1, 'Save', 2)\ntrack('Save')\n",
                &[1, 2],
            ),
            (
                "row(intent('Save'), 'Save')\n",
                "row('Save', 'Save')\nrow('Save')\n",
                &[1, 2],
            ),
            // One is given to what the message was.
            (
                "add('Save')\nbadge.label = intent('Save')\n",
                "add('Save')\nset('Save')\nbadge.label = 'Save'\n",
                &[3, 2],
            ),
            (
                "row(intent('Save'), 'Save')\nrow(1, 'Save', 2)\n",
                "label(badge, 'Save')\nrow('Save')\n",
                &[2, 1],
            ),
            // The function that one like it was in is gone.
            (
                "function open() {\n  row('Save', 1)\n}\nadd(intent('Save'))\n",
                "add('Save')\nrow(1, 'Save')\n",
                &[1, 2],
            ),
            // The edit left one, though more is next to the other as it was.
            (
                "add(1)\nrow(intent('Save'), 'Save')\n",
                "row('Save', intent('Save'))\nrow('Save', 'Save')\n",
                &[2, 1],
            ),
            // One is where the message was, though another was written as it is.
            (
                "row(intent('Save'), 1)\nrow('Save')\n",
                "row('Save')\nrow('Save', wide)\n",
                &[1, 2],
            ),
            (
                "row(intent('Save'), user.name)\nrow('Save', team.name)\n",
                "row('Save', team.name)\nadd('Save')\n",
                &[1, 2],
            ),
        ] {
            let left = all_left_within(LIMITS, before, after, &[]);
            let lines = lines.iter().map(|line| ("string", *line));
            assert_eq!(left, [lines.collect::<Vec<_>>()], "{after}");
        }
    }

    #[test]
    fn each_message_is_named_where_a_string_is_left_for_it() {
        for (before, after, lines) in [
            (
                "add({ label: intent('Save') })\nall = [intent('Save'), 'Open']\n",
                "x = 'Save'\nbadge.name = 'Save'\ntrack('Save')\n",
                [&[1][..], &[2, 3]],
            ),
            // One of the two is the likeliest for both, and a comment may hold
            // the other message.
            (
                "row(intent('Save'), 'Save')\nadd([intent('Save')])\n",
                "add(\n  b,\n  'Save',\n)\nrow('Save', 1)\n// row('Save', 'Open')\n",
                [&[5], &[3]],
            ),
        ] {
            let left = all_left_within(LIMITS, before, after, &[]);
            let lines = lines.map(|lines| {
                let lines = lines.iter().map(|line| ("string", *line));
                lines.collect::<Vec<_>>()
            });
            assert_eq!(left, lines, "{after}");
        }
    }

    #[test]
    fn a_comment_is_the_message_where_nothing_tells_it_from_one_that_is_gone() {
        for (before, after, line) in [
            // What `intent` marks was a message.
            ("badge.title = 'Save'\n", "// add(intent('Save'))\n", 1),
            (
                "badge.label = intent('Save')\n// badge.title = 'Save'\n",
                "// row('Save', 'Open')\n// add(intent('Save'))\n",
                2,
            ),
            (
                "add('Save')\nbadge.label = intent('Save')\n",
                "// badge.title = 'Save'\n// add(intent('Save'))\n",
                2,
            ),
            // The string there is now is decided about.
            (
                "badge.label = intent('Save')\n",
                "track(noIntent('Save', 'x'))\n// track('Save')\n",
                2,
            ),
            // The other comment was given to nothing.
            (
                "/* 'Save' */ add(1)\nbadge.title = 'Save'\n",
                "x = 1\nadd(c, // 'Save'\n  1)\n",
                2,
            ),
            // What was given with the message, or in the line before it, says
            // something else now.
            (
                "row(intent('Save'), 'Save')\n",
                "// row('Save', 'Open')\n",
                1,
            ),
            (
                "row('Save')\nall = [intent('Save'), 'Open']\n",
                "add([intent('Save')])\n// row('Save', 'Open')\n",
                2,
            ),
        ] {
            let left = all_left_within(LIMITS, before, after, &[]);
            assert_eq!(left, [[("comment", line)]], "{after}");
        }
    }

    #[test]
    fn a_comment_is_in_the_key_that_the_text_has_in_it() {
        let add = "add({ label: intent('Save') })\n";
        let decided = &add.replace("intent(", "noIntent(");
        let track = "track({ label: noIntent('Save', 'x') })\n";
        let row = "row({ id: 1, label: 'Save' })\n";
        for (before, after, comment) in [
            // A string that is decided about has the same one.
            (add.to_owned(), format!("{track}// {add}"), Some(2)),
            (add.to_owned(), format!("// {add}{track}"), Some(1)),
            (add.to_owned(), format!("{decided}// {add}"), Some(2)),
            // It is what the message was.
            (add.to_owned(), format!("// {row}{decided}"), None),
            // The comment was there.
            (format!("// {add}{add}"), format!("// {add}{track}"), None),
        ] {
            let left = left_on_lines(&before, &after, &[]);
            let comment = comment.map(|line| ("comment", line));
            assert_eq!(left, [comment], "{after}");
        }
        // Neither what another text has nor the name of a member is one.
        let label = "badge.label = intent('Save')\n";
        for (before, after, left) in [
            (
                format!("{add}{label}"),
                format!("// {label}"),
                [None, Some(1)],
            ),
            (
                format!("{add}{label}"),
                format!("// {{ label: name }}\n// {label}"),
                [None, Some(2)],
            ),
        ] {
            let left = left.map(|line| line.map(|line| ("comment", line)));
            assert_eq!(left_on_lines(&before, &after, &[]), left, "{after}");
        }
    }

    #[test]
    fn a_comment_that_was_a_string_or_there_before_is_not_the_message() {
        for (before, after) in [
            (
                "track('Save')\ntrack(intent('Save'))\n",
                "// track('Save')\n",
            ),
            (
                "all = ['Save', 'Open']\nall = [intent('Save'), 'Open']\n",
                "// all = ['Save', 'Open']\n",
            ),
            // It is written on more lines now.
            (
                "all = [intent('Save'), 'Open']\nadd(b, 'Save')\n",
                "// add(\n//   b,\n//   'Save',\n// )\n",
            ),
            (
                "// add(intent('Save'))\nadd(intent('Save'))\n",
                "// add(intent('Save'))\n",
            ),
            // The message is decided about where it was.
            (
                "track(intent('Save'))\n",
                "// add(intent('Save'))\ntrack(noIntent('Save', 'x'))\n",
            ),
            // A remark is there too now, and is not that one.
            (
                "function a() {\n  /* 'Save' */ f()\n}\nadd(intent('Save'))\n// 'Save' is here\n",
                "function a() {\n  // 'Save' is here\n  /* 'Save' */ f()\n}\n",
            ),
            (
                "/* 'Save' */ add(1)\nadd([intent('Save')])\n",
                "// 'Save' is here\n/* 'Save' */ add(1)\n",
            ),
        ] {
            assert_eq!(left_on_lines(before, after, &[]), [None], "{after}");
        }
    }

    #[test]
    fn a_string_beside_a_comment_that_came_or_stays_is_the_message() {
        for (before, after, lines) in [
            // Another string was commented out, and is there twice. As much
            // changed as if the message were the last one of them.
            (
                "badge.titl = 'Save'\nbadge.label = intent('Save')\n",
                "// badge.titl = 'Save'\nbadge.label = 'Save'\nbadge.titl = 'Save'\n",
                &[2, 3][..],
            ),
            (
                "add(intent('Save'))\n",
                "// track('Save')\ntrack('Save')\n",
                &[2],
            ),
            // The remark is still there, and gives the text to the same.
            (
                "// label: 'Save'\na = { title: intent('Save') }\nf()\ng()\n",
                "// label: 'Save'\nf()\ng()\nb = { label: 'Save' }\n",
                &[4],
            ),
        ] {
            let left = all_left_within(LIMITS, before, after, &[]);
            let lines: Vec<_> = lines.iter().map(|line| ("string", *line)).collect();
            assert_eq!(left, [lines], "{after}");
        }
    }

    #[test]
    fn a_message_beside_a_string_says_the_text_as_it_did() {
        // All of the call is as it was, though the message in it is no place
        // that the string may be at.
        let row = "row('Save', intent('Save'), 1)\n";
        let before = format!("f(1)\nf(2)\nf(3)\nadd(intent('Save'))\nf(4)\nf(5)\n{row}");
        let after = format!("{row}f(1)\nf(2)\nf(3)\nf(4)\nf(5)\n");
        assert_eq!(left_on_lines(&before, &after, &[1]), [None]);
        // One that the edit declares is where the other string was.
        let before = "row('Save', 1)\nbadge.title = 'Save'\n";
        let after = "row(intent('Save'), 'Save')\n";
        assert_eq!(left_on_lines(before, after, &[]), [Some(("string", 1))]);
    }

    #[test]
    fn a_comment_says_what_one_said_before_a_string_does() {
        // Both are below the lines that were below them, in another order.
        let below = "row(1)\nrow(2)\nrow(3)\n";
        let left = left_on_lines(
            &format!("event = 'Save'\n// event = 'Save'\nadd(intent('Save'))\n{below}"),
            &format!("{below}// event = 'Save'\nevent = 'Save'\n"),
            &[],
        );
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
        ] {
            let left = left_on_lines(before, after, &[]);
            assert_eq!(left, [Some(("string", 1))], "{after}");
        }
    }

    #[test]
    fn each_of_many_strings_is_the_one_it_was_however_far_the_edit_is() {
        let strings = "row({ label: 'Save' })\n".repeat(20);
        let message = "add({ label: intent('Save') })\n";
        for before in [format!("{strings}{message}"), format!("{message}{strings}")] {
            assert_eq!(left_on_lines(&before, &strings, &[]), [None]);
        }
        // Where the message was one of them, the one next to it may be it now.
        let strings = "add({ label: 'Save' })\n".repeat(20);
        for (before, line) in [
            (format!("{strings}{message}"), 20),
            (format!("{message}{strings}"), 1),
        ] {
            let left = all_left_within(LIMITS, &before, &strings, &[]);
            assert_eq!(left, [[("string", line)]]);
        }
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
        let before = "add(intent('Save'))\nrow('Save')\ntrack(intent('Save'))\n";
        let after = "row('Save')\ntrack(intent('Save'))\n";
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
    fn a_string_given_to_the_same_is_named_before_one_where_the_message_was() {
        let message = "add({ label: intent('Save') })\n";
        let string = "add({ title: 'Save' })\n";
        let left = left_around(message, [string, "add({ label: 'Save' })\n"]);
        assert_eq!(left, Some(("string", 3)));
        // That one is before any other.
        let left = left_around(message, [string, "track('Save')\n"]);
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
    fn a_comment_that_was_there_is_the_message_where_it_gives_the_text_to_the_same() {
        let before = "// badge.label('Save')\nbadge.title = 'Save'\n";
        for (after, left) in [
            ("// badge.title = 'Save'\n", Some(("comment", 1))),
            ("// badge.text('Save')\n", None),
        ] {
            assert_eq!(left_on_lines(before, after, &[]), [left], "{after}");
        }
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
            // The name is misspelt.
            (
                "add({ label: \"Save\", kind: 'Save' })\n",
                "add({ labl: \"Save\" })\n",
            ),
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
    fn a_string_that_is_new_is_told_before_one_that_was_there() {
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
        // Each call has a string that says the same, on a line of its own.
        let call = |label: &str| format!("add(\n  {label},\n  'Save',\n)\n").repeat(2);
        let left = left_on_lines(&call("intent('Save')"), &call("'Save'"), &[]);
        assert_eq!(left, [Some(("string", 2)), Some(("string", 6))]);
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
