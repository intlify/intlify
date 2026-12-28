// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Where a source says a text in quotes: in a message, in another string, or
//! in a comment.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use intlify_authoring::ByteRange;
use intlify_authoring_js::{Grammar, List, Outline};

/// What a text in quotes is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum In {
    /// The code, as a string.
    String,
    /// A comment.
    Comment,
}

/// What a text in quotes is given to: the last name before it and its tag, or
/// before the list it is in, and the mark after that name, as `label: `,
/// `label = ` and `label(` give a text to something else each, and the call it
/// is given to, as `add({ label: ` and `track({ label: ` do too. The name is
/// that of the attribute where `setAttribute` sets one. A comment is no part of
/// the code around it, so what it gives a text to is on the line of the text
/// alone, since an editor puts a mark before each line it comments out, and is
/// no call.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Given<'a> {
    pub(crate) name: &'a str,
    pub(crate) mark: Option<char>,
    pub(crate) call: &'a str,
    /// The call right around the text that says what to do with it, such as
    /// `intent`, which is no more than a mark on what is given.
    pub(crate) marked: &'a str,
}

impl Given<'_> {
    /// The same, as a comment tells it.
    pub(crate) const fn on_its_line(self) -> Self {
        Self { call: "", ..self }
    }
}

/// What the code gives a text in quotes to, whatever marks the text. An item of
/// a list is given to what the list is, whatever is before it there: to a call,
/// or to the name before an array. Which one it is tells what for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct To<'a> {
    pub(crate) name: &'a str,
    pub(crate) mark: Option<char>,
    /// How many arrays are around it there.
    arrays: usize,
    call: &'a str,
    index: Option<usize>,
}

impl To<'_> {
    /// How much of it is the same as of `other`: nothing where its name is
    /// another, or where it gives the text in another way, and more where the
    /// text is the same item of its list, and where the call is the same.
    pub(crate) fn as_much_as(&self, other: &Self) -> usize {
        if self.name.is_empty() || self.name != other.name || !self.is_given_as(other) {
            return 0;
        }
        1 + usize::from(self.index == other.index) + usize::from(self.call == other.call)
    }

    /// Whether it gives the text in the way that `other` does, whatever it gives
    /// it to: after the same mark, in as many arrays.
    pub(crate) fn is_given_as(&self, other: &Self) -> bool {
        (self.mark, self.arrays) == (other.mark, other.arrays)
    }
}

/// A place that says a text in quotes.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Saying<'a> {
    pub(crate) range: ByteRange,
    pub(crate) is_in: In,
    pub(crate) is_message: bool,
    pub(crate) given: Given<'a>,
    pub(crate) to: To<'a>,
}

/// Some code that a text is in, by the name of what is declared there or by the
/// names at its head.
#[derive(PartialEq, Eq)]
pub(crate) struct Code<'a> {
    names: Vec<&'a str>,
    /// Whether those tell which one it is. One name alone at its head, as `try`
    /// is before a block and `useEffect` before a function, may be at many.
    pub(crate) is_told: bool,
}

/// A quote in a source.
#[derive(Clone, Copy)]
struct Quote<'a> {
    at: u64,
    mark: &'a str,
    /// What a text that starts with it is given to.
    given: Given<'a>,
    /// The message that starts with it, whose own quotes are none.
    message: Option<ByteRange>,
}

/// A source at one time: before an edit, or after it.
pub(crate) struct Source<'a> {
    pub(crate) text: &'a str,
    outline: Outline,
    /// Its comments, those with only space between them as one.
    pub(crate) comments: Vec<ByteRange>,
    /// The text with only space where a comment is.
    code: String,
    /// The messages it declares.
    messages: Vec<ByteRange>,
    marks: Marks<'a>,
}

impl<'a> Source<'a> {
    /// The source that holds `text`, which declares `messages` and marks texts
    /// by `marks`.
    pub(crate) fn of(
        text: &'a str,
        grammar: Grammar,
        mut messages: Vec<ByteRange>,
        marks: &Marks<'a>,
    ) -> Self {
        let outline = Outline::of(text, grammar);
        let comments = comment_blocks(text, outline.comments());
        messages.sort_unstable_by_key(|range| range.start());
        Self {
            text,
            outline,
            code: code_of(text, &comments),
            comments,
            messages,
            marks: marks.clone(),
        }
    }

    /// The places that say each of `texts`, as [`said`] gives them: those in the
    /// code in order, and then those in the comments.
    pub(crate) fn sayings<'t>(
        &self,
        texts: impl Iterator<Item = &'t str>,
    ) -> BTreeMap<&'t str, Vec<Saying<'_>>> {
        let mut sayings: BTreeMap<&str, Vec<Saying<'_>>> =
            texts.map(|text| (text, Vec::new())).collect();
        // A text may have more than two quotes. What it says up to the second
        // one tells how many more to read, up to twice as many each time, so
        // that no more is read of a place that goes on in another way.
        let mut more: BTreeMap<&str, BTreeSet<usize>> = BTreeMap::new();
        for text in sayings.keys() {
            let ends: Vec<usize> = text.match_indices('\'').map(|(at, _)| at + 1).collect();
            let mut count = 2;
            while count < ends.len() {
                let next = ends.len().min(2 * count);
                more.entry(&text[..ends[count - 1]])
                    .or_default()
                    .insert(next);
                count = next;
            }
        }
        for (is_in, quotes) in self.quotes() {
            for (index, first) in quotes.iter().enumerate() {
                let says = |range: ByteRange| Some((range, said(held(self.text, range)?)));
                let up_to = |count: usize| {
                    let last = quotes.get(index + count - 1)?;
                    says(ByteRange::new(first.at, last.at + 1).ok()?)
                };
                let mut found: Vec<(ByteRange, String)> = Vec::new();
                if let Some(message) = first.message {
                    found.extend(says(message));
                } else {
                    let mut counts = vec![2];
                    while let Some(count) = counts.pop() {
                        // The part it is of may end before.
                        let Some((range, said)) = up_to(count) else {
                            continue;
                        };
                        counts.extend(more.get(said.as_str()).into_iter().flatten());
                        found.push((range, said));
                    }
                }
                for (range, said) in found {
                    if let Some(sayings) = sayings.get_mut(said.as_str()) {
                        let call = match is_in {
                            In::String => self.call_given(first.at),
                            In::Comment => "",
                        };
                        let given = Given {
                            call,
                            ..first.given
                        };
                        sayings.push(Saying {
                            range,
                            is_in,
                            is_message: first.message.is_some(),
                            given,
                            to: self.to(range, given),
                        });
                    }
                }
            }
        }
        sayings
    }

    /// The quotes in the code, and those in each comment.
    fn quotes(&self) -> Vec<(In, Vec<Quote<'_>>)> {
        let code = ByteRange::new(0, self.text.len() as u64).ok();
        let code = code.map(|all| (In::String, self.quotes_in(all, In::String)));
        let comments = self.comments.iter();
        let comments = comments.map(|one| (In::Comment, self.quotes_in(*one, In::Comment)));
        code.into_iter().chain(comments).collect()
    }

    /// The quotes in the part at `within`, which is all of the code or a
    /// comment, as `is_in` says.
    fn quotes_in(&self, within: ByteRange, is_in: In) -> Vec<Quote<'_>> {
        let (source, messages) = match is_in {
            In::String => (self.code.as_str(), self.messages.as_slice()),
            In::Comment => (self.text, [].as_slice()),
        };
        let mut quotes: Vec<Quote<'_>> = Vec::new();
        let mut from = within.start();
        while let Some(at) = part(source, from, within.end()).find(QUOTES) {
            let at = from + at as u64;
            let mark = part(self.text, at, at + 1);
            let line = part(source, from, at).rfind('\n');
            let line = line.filter(|_| is_in == In::Comment);
            let start = line.map_or(from, |line| from + line as u64 + 1);
            let mut before = part(source, start, at);
            if mark == "`" {
                before = before.trim_end_matches(is_of_name);
            }
            // The text before it, which may have other quotes in it.
            let last = quotes.split_last().and_then(|(end, before)| {
                let start = before.iter().rfind(|quote| quote.mark == end.mark)?;
                let sets = start.given.name == SETS;
                let attribute = sets.then(|| part(self.text, start.at + 1, end.at));
                Some(Given {
                    name: attribute.unwrap_or(start.given.name),
                    ..start.given
                })
            });
            let last = last.filter(|_| line.is_none()).unwrap_or_default();
            let given = given_by(before, last, &self.marks);
            let message = that_holds(messages, at);
            quotes.push(Quote {
                at,
                mark,
                given,
                message,
            });
            from = at + 1;
            if let Some(message) = message {
                quotes.push(Quote {
                    at: message.end() - 1,
                    mark,
                    given,
                    message: None,
                });
                from = message.end();
            }
        }
        quotes
    }

    /// The call that is given the string at `at`, by its name, past those that
    /// only say what to do with it.
    fn call_given(&self, at: u64) -> &str {
        let calls = self.outline.calls_given(at);
        let names =
            calls.map(|name| name.map_or("", |name| part(self.text, name.start(), name.end())));
        let mut names = names.filter(|name| self.marks.get(name).is_none());
        names.next().unwrap_or("")
    }

    /// What the code gives the text at `text` to, which is what it is `given` to
    /// but for an item of a list.
    fn to<'s>(&'s self, text: ByteRange, given: Given<'s>) -> To<'s> {
        let to = To {
            name: given.name,
            mark: given.mark,
            arrays: 0,
            call: given.call,
            index: None,
        };
        let Some(mut list) = self.outline.list_of(self.with_marks(text)) else {
            return to;
        };
        let index = Some(list.index);
        // An array that is an item is given to what the list around it is.
        let mut arrays = usize::from(!list.is_call);
        let around = |list: List| self.outline.list_of(list.range).filter(|_| !list.is_call);
        while let Some(outer) = around(list) {
            list = outer;
            arrays += usize::from(!list.is_call);
        }
        let to = To {
            arrays,
            index,
            ..to
        };
        if !list.is_call {
            let before = part(&self.code, 0, list.range.start());
            let (name, mark) =
                last_name(before).map_or(("", None), |(name, mark)| (&before[name], mark));
            return To { name, mark, ..to };
        }
        match self.called(list) {
            // The attribute that it sets tells more.
            "" | SETS => to,
            name => To {
                name,
                mark: Some('('),
                ..to
            },
        }
    }

    /// The name of what the call `list` is calls, or nothing.
    fn called(&self, list: List) -> &'a str {
        let name = list.name;
        name.map_or("", |name| part(self.text, name.start(), name.end()))
    }

    /// The text at `text` with the calls that only mark it.
    pub(crate) fn with_marks(&self, mut text: ByteRange) -> ByteRange {
        while let Some(list) = self.outline.list_of(text) {
            if self.marks.get(self.called(list)).is_none() {
                break;
            }
            text = list.range;
        }
        text
    }

    /// What marks the text of the message at `message`, such as `mf2`.
    pub(crate) fn tag_of(&self, message: ByteRange) -> &'a str {
        let words = self.part(message);
        &words[..words.find(QUOTES).unwrap_or(0)]
    }

    /// Where `saying` is with the calls that only mark it: from its quote on, as
    /// a string is, while a message is from its tag on.
    pub(crate) fn place_of(&self, saying: &Saying<'_>) -> ByteRange {
        let said = saying.range;
        let start = said.start() + self.tag_of(said).len() as u64;
        self.with_marks(ByteRange::new(start, said.end()).unwrap_or(said))
    }

    /// Where the lines are that have the text at `text`, with as many as `more`
    /// before them and after them.
    pub(crate) fn lines_at(&self, text: ByteRange, more: usize) -> ByteRange {
        let before = part(self.text, 0, text.start());
        let start = before.rmatch_indices('\n').nth(more);
        let start = start.map_or(0, |(at, _)| at as u64 + 1);
        let after = part(self.text, text.end(), self.text.len() as u64);
        let end = after.match_indices('\n').nth(more);
        let end = text.end() + end.map_or(after.len(), |(at, _)| at) as u64;
        ByteRange::new(start, end).unwrap_or(text)
    }

    /// Its part at `range`, and nothing where it has none.
    pub(crate) fn part(&self, range: ByteRange) -> &'a str {
        held(self.text, range).unwrap_or("")
    }

    /// The statement that has the text at `text`, or the line of a comment that
    /// does.
    fn statement_of(&self, text: ByteRange) -> ByteRange {
        if that_holds(&self.comments, text.start()).is_some() {
            return self.lines_at(text, 0);
        }
        self.outline.statement_of(text)
    }

    /// The code that the statement that has the text at `text` is in.
    pub(crate) fn around(&self, text: ByteRange) -> Vec<Code<'_>> {
        let statement = self.statement_of(text);
        let is_in =
            |name: &ByteRange| statement.start() <= name.start() && name.end() <= statement.end();
        let declared = self.outline.names_around(text);
        let declared = declared.filter(|name| !is_in(name));
        // A key may be in any quotes.
        let mut around: Vec<Code<'_>> = declared
            .map(|name| Code {
                names: vec![self.part(name).trim_matches(QUOTES)],
                is_told: true,
            })
            .collect();
        for head in self.outline.heads_around(text) {
            for names in self.heads(head) {
                // The name of a method is one that is declared, and whether a
                // function is exported tells nothing of which one it is.
                let is_said = match names[..] {
                    [name] => name == "export" || around.iter().any(|code| code.names == [name]),
                    _ => names.is_empty(),
                };
                let is_told = names.len() > 1;
                around.extend((!is_said).then_some(Code { names, is_told }));
            }
        }
        around
    }

    /// The names in the statement that has the text at `text`, but for those of
    /// the text and what marks it: those that are the nearest to it.
    pub(crate) fn own(&self, text: ByteRange) -> BTreeSet<&str> {
        let (all, own) = (self.statement_of(text), self.with_marks(text));
        let before = part(self.text, all.start(), own.start());
        let after = part(self.text, own.end(), all.end());
        let before = names(before).rev().take(BESIDE);
        before.chain(names(after).take(BESIDE)).collect()
    }

    /// What is right before each part of its statement that holds the text at
    /// `text`, and what is right after it: whether it is after it, and the names
    /// in it. What says the text at one of `same` is passed: one that did may be
    /// gone.
    pub(crate) fn next_to(
        &self,
        text: ByteRange,
        same: &BTreeSet<ByteRange>,
    ) -> BTreeSet<(bool, Vec<&str>)> {
        let is_passed = |range: ByteRange| {
            let start = ByteRange::new(range.start(), range.start()).unwrap_or(range);
            let first = same.range(start..).next();
            first.is_some_and(|text| text.end() <= range.end())
        };
        let next = self.outline.next_to(self.with_marks(text), is_passed);
        let next = next.into_iter().map(|(range, is_after)| {
            let code = part(&self.code, range.start(), range.end());
            let words: Vec<&str> = names(code).take(2 * BESIDE).collect();
            (is_after, words)
        });
        next.filter(|(_, words)| !words.is_empty()).collect()
    }

    /// The names at the `head` of some code, as `save`, `on` and `click` are in
    /// `save.on('click', () => { … })`, after those before each object it is in,
    /// as `on` and `save` are in `on.save = { run() { … } }`.
    fn heads(&self, head: ByteRange) -> Vec<Vec<&str>> {
        let head = part(&self.code, head.start(), head.end());
        let head = &head[head.ceil_char_boundary(head.len().saturating_sub(HEAD))..];
        // Other code that is before this one in the statement is none of it.
        let head = head.rsplit('}').next().unwrap_or(head);
        head.split('{').map(|part| names(part).collect()).collect()
    }

    /// The names next to the text at `text`: those of the code on its lines, or
    /// on the last line before it that has one where it is on a line of its
    /// own, and those of a comment right before it.
    pub(crate) fn beside(&self, text: ByteRange) -> Vec<&str> {
        let before = part(&self.code, 0, text.start());
        let line = before.lines().rfind(|line| names(line).next().is_some());
        let last = last_name(before).map_or(0, |(name, _)| name.end as u64);
        let comment = part(self.text, last, text.start()).rsplit('\n').next();
        let after = part(&self.code, text.end(), self.code.len() as u64);
        let [line, comment, after] =
            [line, comment, after.lines().next()].map(Option::unwrap_or_default);
        let before = [line, comment].into_iter();
        before
            .flat_map(|code| names(code).rev().take(BESIDE))
            .chain(names(after).take(BESIDE))
            .collect()
    }
}

/// The call that sets an attribute, which it is given the name of first.
const SETS: &str = "setAttribute";

/// How many names are next to a text, at the most, on a line that has more.
const BESIDE: usize = 32;

/// How much is the head of a code, at the most: the end of what is before it.
const HEAD: usize = 1 << 8;

/// The one of `ranges` that holds what is at `at`: they are in order, and no
/// two hold the same.
pub(crate) fn that_holds(ranges: &[ByteRange], at: u64) -> Option<ByteRange> {
    let index = ranges.partition_point(|range| range.end() <= at);
    let range = ranges.get(index)?;
    (range.start() <= at).then_some(*range)
}

/// The marks a text is in quotes with.
pub(crate) const QUOTES: [char; 3] = ['\'', '"', '`'];

/// Whether `c` may be in a name.
pub(crate) fn is_of_name(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '$')
}

/// The names in `code`, in order.
pub(crate) fn names(code: &str) -> impl DoubleEndedIterator<Item = &str> {
    code.split(|c: char| !is_of_name(c))
        .filter(|name| !name.is_empty())
}

/// Where the last name of `code` is, and the mark after it.
fn last_name(code: &str) -> Option<(Range<usize>, Option<char>)> {
    let end = code.trim_end_matches(|c| !is_of_name(c)).len();
    let start = code[..end].trim_end_matches(is_of_name).len();
    let mark = code[end..].chars().find(|c| !c.is_whitespace());
    (start < end).then_some((start..end, mark))
}

/// The calls that only say what to do with the text they are given.
const MARKS: [&str; 2] = ["intent", "noIntent"];

/// The names of [`MARKS`] in the sources of a unit, which may import them under
/// others.
#[derive(Clone)]
pub(crate) struct Marks<'a>(BTreeMap<&'a str, &'static str>);

impl<'a> Marks<'a> {
    /// Those in `sources`.
    pub(crate) fn of(sources: [&'a str; 2]) -> Self {
        let mut marks = BTreeMap::from(MARKS.map(|mark| (mark, mark)));
        for source in sources {
            for mark in MARKS {
                let found = source.match_indices(mark);
                let found = found.filter(|(at, _)| !source[..*at].ends_with(is_of_name));
                let others = found.filter_map(|(at, _)| other_name(&source[at + mark.len()..]));
                marks.extend(others.map(|other| (other, mark)));
            }
        }
        Self(marks)
    }

    /// Which of them the name `name` is, if it is one.
    pub(crate) fn get(&self, name: &str) -> Option<&'static str> {
        self.0.get(name).copied()
    }
}

/// The name that an import has for the one right before `after`, where it is
/// another: `as` and that name, up to the next one or the end of the list.
fn other_name(after: &str) -> Option<&str> {
    let after = after.trim_start_matches(QUOTES).trim_start();
    let name = after
        .strip_prefix("as")?
        .strip_prefix(char::is_whitespace)?;
    let name = name.trim_start();
    let (name, after) = name.split_at(name.find(|c| !is_of_name(c))?);
    let is_imported = after.trim_start().starts_with([',', '}']);
    (is_imported && !name.is_empty()).then_some(name)
}

/// What the text after `code` is given to, but for the call, where the one
/// before that was given to `last` and `marks` are the names of those calls. No
/// name is between two texts of a list, both given to the same.
fn given_by<'a>(code: &'a str, last: Given<'a>, marks: &Marks<'_>) -> Given<'a> {
    // What ends the call that marks the last text ends none around it.
    let (code, last) = match code.split_once(')') {
        Some((_, code)) if !last.marked.is_empty() => (code, Given { marked: "", ..last }),
        _ => (code, last),
    };
    let call = last_name(code).filter(|(_, mark)| *mark == Some('('));
    let marked = call.and_then(|(name, _)| Some((name.start, marks.get(&code[name])?)));
    let (code, marked) = marked.map_or((code, None), |(start, marked)| {
        (&code[..start], Some(marked))
    });
    let in_list = Given {
        marked: marked.unwrap_or(last.marked),
        ..last
    };
    last_name(code).map_or(in_list, |(name, mark)| Given {
        name: &code[name],
        mark,
        call: "",
        marked: marked.unwrap_or_default(),
    })
}

/// The code of `text`: all of it, with only space where one of its `comments`
/// is.
fn code_of(text: &str, comments: &[ByteRange]) -> String {
    let (mut code, mut from) = (String::with_capacity(text.len()), 0);
    for comment in comments {
        code.push_str(part(text, from, comment.start()));
        code.extend((comment.start()..comment.end()).map(|_| ' '));
        from = comment.end();
    }
    code + part(text, from, text.len() as u64)
}

/// The `comments` of `text`, those with only space between them as one: an
/// editor puts a mark before each line it comments out.
fn comment_blocks(text: &str, comments: &[ByteRange]) -> Vec<ByteRange> {
    let mut blocks: Vec<ByteRange> = Vec::new();
    for comment in comments {
        let joined = blocks.last().and_then(|last| {
            let between = held(text, ByteRange::new(last.end(), comment.start()).ok()?)?;
            if !between.trim().is_empty() {
                return None;
            }
            ByteRange::new(last.start(), comment.end()).ok()
        });
        if joined.is_some() {
            blocks.pop();
        }
        blocks.push(joined.unwrap_or(*comment));
    }
    blocks
}

/// What `text` says from its first quote on, however it is written: with one
/// kind of quote and no backslash, and its lines in one, each without the
/// space around it and the marks of a comment before it.
pub(crate) fn said(text: &str) -> String {
    let quoted = text.find(QUOTES).map_or(text, |at| &text[at..]);
    let lines: Vec<&str> = quoted
        .lines()
        .map(|line| {
            line.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, '/' | '*'))
                .trim_end()
        })
        .filter(|line| !line.is_empty())
        .collect();
    lines.join(" ").replace(['"', '`'], "'").replace('\\', "")
}

/// The part of `text` from `from` to `to`, and nothing where it has none.
pub(crate) fn part(text: &str, from: u64, to: u64) -> &str {
    let range = ByteRange::new(from, to).ok();
    range.and_then(|range| held(text, range)).unwrap_or("")
}

/// The part of `text` in `range`, when it has one.
pub(crate) fn held(text: &str, range: ByteRange) -> Option<&str> {
    text.get(usize::try_from(range.start()).ok()?..usize::try_from(range.end()).ok()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn range(start: u64, end: u64) -> ByteRange {
        ByteRange::new(start, end).unwrap()
    }

    /// The source that holds `text`, which declares no message.
    fn source_of(text: &str) -> Source<'_> {
        Source::of(text, Grammar::TsModule, Vec::new(), &Marks::of([text, ""]))
    }

    /// The places of `text` that say `words`, where it declares messages at
    /// `declared`.
    fn sayings<T>(
        text: &str,
        declared: &[(u64, u64)],
        words: &str,
        of: impl Fn(&Saying<'_>) -> T,
    ) -> Vec<T> {
        let declared = declared.iter().map(|(start, end)| range(*start, *end));
        let marks = Marks::of([text, ""]);
        let source = Source::of(text, Grammar::TsModule, declared.collect(), &marks);
        let mut sayings = source.sayings(std::iter::once(words));
        sayings.remove(words).unwrap().iter().map(of).collect()
    }

    /// The names that are given `words` in the strings of `text`, besides
    /// what it says at `declared`.
    fn names_of(text: &str, declared: &[(u64, u64)], words: &str) -> Vec<String> {
        let names = sayings(text, declared, words, |saying| {
            let is_string = saying.is_in == In::String && !saying.is_message;
            is_string.then(|| saying.given.name.to_owned())
        });
        names.into_iter().flatten().collect()
    }

    /// The names that are given `words` in the comments of `text`.
    fn names_in_comments(text: &str, words: &str) -> Vec<String> {
        let names = sayings(text, &[], words, |saying| {
            (saying.is_in == In::Comment).then(|| saying.given.name.to_owned())
        });
        names.into_iter().flatten().collect()
    }

    #[test]
    fn a_call_marks_a_text_by_the_name_an_import_has_for_it() {
        let marks = |source: &'static str| Marks::of([source, ""]);
        for source in [
            "import { intent as t } from 'intlify'",
            "import {\n  mf2,\n  intent\n    as  t,\n} from 'intlify'",
            "import { 'intent' as t} from 'intlify'",
            "import { noIntent, intent as t, intent as other } from 'intlify'",
        ] {
            assert_eq!(marks(source).get("t"), Some("intent"), "{source}");
        }
        // Either of the two sources may have it.
        let marks_of = |sources| Marks::of(sources).get("t");
        let import = "import { noIntent as t } from 'intlify'";
        assert_eq!(marks_of([import, ""]), Some("noIntent"));
        assert_eq!(marks_of(["", import]), Some("noIntent"));
        for source in [
            "import { intents as t } from 'intlify'",
            "import { myintent as t } from 'intlify'",
            "import { mf2 as t } from 'intlify'",
            "import { intent, t } from 'intlify'",
            // It is said, and not imported.
            "// The intent as t is said, the intent ast, and intent as",
        ] {
            assert_eq!(marks(source).get("t"), None, "{source}");
            assert_eq!(marks(source).get("intent"), Some("intent"), "{source}");
        }
        // What a call calls may have no name, which marks nothing.
        assert_eq!(marks("// The words intent as , and more").get(""), None);
    }

    #[test]
    fn a_text_that_another_name_marks_is_given_to_what_is_around_it() {
        let text = "import { intent as t } from 'intlify'\nadd(t('Save'))\n// add(t('Save'))\n";
        let given = sayings(text, &[], "'Save'", |saying| {
            (saying.given.name.to_owned(), saying.given.marked.to_owned())
        });
        let one = ("add".to_owned(), "intent".to_owned());
        assert_eq!(given, [one.clone(), one]);
        // It is an item of what that is around, too.
        let to = sayings(text, &[], "'Save'", |saying| saying.to.name.to_owned());
        assert_eq!(to[0], "add");
    }

    #[test]
    fn a_place_is_from_the_quote_of_its_text_on_with_what_marks_that() {
        for (text, message, place) in [
            ("add('Save', 1)", None, "'Save'"),
            (
                "add(noIntent('Save', 'x'), 1)",
                None,
                "noIntent('Save', 'x')",
            ),
            ("add(intent('Save'), 1)", Some("'Save'"), "intent('Save')"),
            // A message is told with its tag, which a string has not.
            ("add(mf2`Save`, 1)", Some("mf2`Save`"), "`Save`"),
            (
                "add(intent(mf2`Save`), 1)",
                Some("mf2`Save`"),
                "intent(mf2`Save`)",
            ),
        ] {
            let declared = message.map(|message| {
                let start = text.find(message).unwrap();
                (start as u64, (start + message.len()) as u64)
            });
            let declared: Vec<(u64, u64)> = declared.into_iter().collect();
            let source = source_of(text);
            let places = sayings(text, &declared, "'Save'", |saying| {
                source.part(source.place_of(saying)).to_owned()
            });
            assert_eq!(places, [place], "{text}");
        }
    }

    /// The names that `of` tells of the last `'Save'` of `text`.
    fn names_at<'a>(
        text: &'a str,
        of: impl for<'s> Fn(&'s Source<'a>, ByteRange) -> BTreeSet<&'s str>,
    ) -> Vec<String> {
        let start = text.rfind("'Save'").unwrap() as u64;
        let source = source_of(text);
        let names = of(&source, range(start, start + 6)).into_iter();
        names.map(str::to_owned).collect()
    }

    /// The code that the last `'Save'` of `text` is in, each by its names, with a
    /// mark after those that do not tell which one it is.
    fn code_around(text: &str) -> Vec<String> {
        let source = source_of(text);
        let at = text.rfind("'Save'").unwrap() as u64;
        let code = source.around(range(at, at + 6));
        let code = code.iter().map(|code| {
            let mark = if code.is_told { "" } else { "?" };
            code.names.join(" ") + mark
        });
        code.collect()
    }

    #[test]
    fn the_code_around_a_text_is_what_its_statement_is_in() {
        for (text, code) in [
            ("function a() { b = { c: 'Save' } }", &["a"][..]),
            ("const a = { b: 'Save' }", &[]),
            ("class A { b = 'Save' }", &["A"]),
            ("function a() { /* b */ add('Save') }", &["a"]),
            // A comment is no part of the statement that it is in.
            ("function a() {\n  // b('Save')\n}", &["a"]),
            ("const a = {\n  // b: 'Save'\n}", &["a"]),
            // A key is the same in any quotes.
            ("a.b = { \"c\": () => { add('Save') } }", &["c", "a b"]),
            // So is a method that is no part of an object.
            ("class A { b() { add('Save') } }", &["b", "A"]),
            ("add('Save')", &[]),
        ] {
            assert_eq!(code_around(text), code, "{text}");
        }
    }

    #[test]
    fn the_names_at_the_head_of_a_code_tell_which_one_it_is() {
        for (text, code) in [
            (
                "a(1)\nsave.on('click it', () => { add('Save') })",
                &["save on click it"][..],
            ),
            ("switch (a) { case 'save': add('Save') }", &["case save"]),
            ("if (a) { add('Save') }", &["if a"]),
            ("if (a) { b() } else if (c) { add('Save') }", &["else if c"]),
            // One alone may be at the head of many.
            ("if (a) { b() } else { add('Save') }", &["else?"]),
            ("a(() => { add('Save') }, [b])", &["a?"]),
            ("(() => { add('Save') })()", &[]),
            ("a(() => { b.a(() => { add('Save') }) })", &["b a", "a?"]),
            // What an object is given to is around what is in that.
            (
                "a.b({ id: 'c', d: { e() { add('Save') } } })",
                &["e", "d", "a b", "id c d"],
            ),
            ("a({ b() { add('Save') } })", &["b", "a?"]),
            // Whether it is exported is no part of what it is.
            ("export function a() { add('Save') }", &["a"]),
            (
                "export const a = () => { add('Save') }",
                &["a", "export const a"],
            ),
            // A comment is none of it, and nor is other code before this one.
            ("a(/* b */ c, () => 'Save')", &["a c"]),
            ("a(() => { b() }, c, d, () => 'Save')", &["c d"]),
            ("all = { a: 1, b: { c: 1 }, d: () => 'Save' }", &["d"]),
        ] {
            assert_eq!(code_around(text), code, "{text}");
        }
    }

    #[test]
    fn only_the_end_of_a_long_head_is_read() {
        let of = |text: &str| {
            let code = code_around(text);
            assert_eq!(code.len(), 1, "{code:?}");
            code[0]
                .split(' ')
                .map(str::to_owned)
                .collect::<Vec<String>>()
        };
        let names = of(&format!("a([{}], b, () => 'Save')", "1, ".repeat(HEAD)));
        assert!(names.len() < HEAD / 3 && !names.contains(&"a".to_owned()));
        assert_eq!(names[names.len() - 2..], ["1", "b"]);
        // Where it is cut is in no character.
        for more in ["", "a", "ab"] {
            let text = format!("a(c, '{}{more}', () => 'Save')", "保".repeat(HEAD));
            assert_eq!(of(&text).len(), 1, "{more}");
        }
    }

    #[test]
    fn the_names_of_a_statement_are_those_beside_the_text_and_its_marks() {
        for (text, names) in [
            (
                "a(1)\nadd(b, intent('Save'), c.d)\ne()",
                &["add", "b", "c", "d"][..],
            ),
            ("add({ b: 'Save' }, () => { c() })", &["add", "b", "c"]),
            ("function a() { 'Save' }", &[]),
            // The line of a comment is all that says what it does with the text.
            ("a(1)\n// add(b, 'Save')\n// c()\n", &["add", "b"]),
        ] {
            let own = names_at(text, Source::own);
            assert_eq!(own, names, "{text}");
        }
    }

    #[test]
    fn a_long_statement_has_no_more_than_the_names_that_are_the_nearest() {
        let many = |name: &str| {
            let names: Vec<String> = (0..=BESIDE).map(|at| format!("{name}{at}")).collect();
            names.join(", ")
        };
        let text = format!("all = [{}, 'Save', {}]", many("a"), many("b"));
        let own = names_at(&text, Source::own);
        assert_eq!(own.len(), 2 * BESIDE);
        let is_there = |name: String| own.contains(&name);
        assert!(!is_there("a0".to_owned()) && is_there("a1".to_owned()));
        assert!(is_there(format!("b{}", BESIDE - 1)) && !is_there(format!("b{BESIDE}")));
    }

    #[test]
    fn what_a_text_is_given_to_is_the_last_name_before_it() {
        for (text, name) in [
            ("track('Save')", "track"),
            ("this.log$.a_b( 'Save' )", "a_b"),
            ("a.textContent =\n  'Save'", "textContent"),
            ("const all = { save: 'Save' }", "save"),
            ("a('Open', b(), 'Save')", "b"),
            ("保存('Save')", "保存"),
            // One that `setAttribute` sets is, in any quotes.
            ("a.setAttribute('title', 'Save')", "title"),
            ("a.setAttribute(`aria-label`, b ? 'Open' : 'Save')", "b"),
            (
                "a.setAttribute(\"aria-label\", /* b */ 'Save')",
                "aria-label",
            ),
            ("a.setAttribute('Save', 'title')", "setAttribute"),
            ("a.set('title', 'Save')", "set"),
            // A tag is none, and only a template has one.
            ("a = mf2`Save`", "a"),
            ("a: case'Save':", "case"),
            ("'Save'", ""),
        ] {
            assert_eq!(names_of(text, &[], "'Save'"), [name], "{text}");
        }
    }

    #[test]
    fn the_mark_after_the_name_tells_what_it_is_given_to() {
        for (text, mark) in [
            ("d({ label: 'Save' })", Some(':')),
            ("label = 'Save'", Some('=')),
            ("label ( 'Save' )", Some('(')),
            ("label /* a */ ? 'Save' : 1", Some('?')),
            ("d({ label: ['Save'] })", Some(':')),
            ("mf2`Save`", None),
        ] {
            let marks = sayings(text, &[], "'Save'", |saying| saying.given.mark);
            assert_eq!(marks, [mark], "{text}");
        }
    }

    #[test]
    fn the_call_a_text_is_given_to_is_the_one_right_around_it() {
        for (text, call) in [
            ("d({ label: 'Save' })", "d"),
            ("d({\n  label: 'Save',\n})", "d"),
            ("d('Save')", "d"),
            ("a.d ( 'Save' )", "d"),
            ("e(f(1), 'Save')", "e"),
            ("e(f(), { g: [(1 + 2), 'Save'] })", "e"),
            ("e(() => d('Save'))", "d"),
            // One that calls what has no name is one, and has none.
            ("e(d[0]('Save'))", ""),
            // A comment is no part of the code around it.
            ("d(/* e('Save') */)", ""),
            // One that is given the function the text is in is not given that.
            ("e(() => { label = 'Save' })", ""),
            ("e(() => { d('Open'); label = 'Save' })", ""),
            ("e(function () { return 'Save' })", ""),
            // One that ended before the text, and a condition before a block.
            ("e(1); label = 'Save'", ""),
            ("if (e) {\n  label = 'Save'\n}", ""),
            ("label = 'Save'", ""),
            // One that was started before another text is the one still, until
            // it ends.
            ("e('Open', 1, 'Save')", "e"),
            ("e('Open', { label: 'Save' })", "e"),
            ("e(mf2`Open`, \"It's\", { label: 'Save' })", "e"),
            ("e('Open'); label = 'Save'", ""),
            ("e(1, f('Open'), { label: 'Save' })", "e"),
            // One that marks a text is none.
            ("e({ name: intent('Open'), label: 'Save' })", "e"),
            (
                "e({ name: noIntent('Open', 'It is open'), label: 'Save' })",
                "e",
            ),
            ("e({ name: intent( mf2`Open` ), label: 'Save' })", "e"),
            ("e(intent('Open')); label = 'Save'", ""),
        ] {
            let calls = sayings(text, &[], "'Save'", |saying| saying.given.call.to_owned());
            assert_eq!(calls, [call], "{text}");
        }
    }

    /// What the code of `text` gives its `'Save'` to: the name and the mark after
    /// it, the call, and which of its values that is.
    fn to_of(text: &str) -> (String, Option<char>, String, Option<usize>) {
        let to = sayings(text, &[], "'Save'", |saying| {
            let to = saying.to;
            (to.name.to_owned(), to.mark, to.call.to_owned(), to.index)
        });
        to.into_iter().next().unwrap()
    }

    /// How much of what the code of `one` gives its `'Save'` to is what that of
    /// `other` does, and whether it does so in the same way.
    fn as_much(one: &str, other: &str) -> (usize, bool) {
        let [one, other] = [one, other].map(source_of);
        let [one, other] = [&one, &other].map(|source| {
            let mut sayings = source.sayings(std::iter::once("'Save'"));
            sayings.remove("'Save'").unwrap()[0].to
        });
        (one.as_much_as(&other), one.is_given_as(&other))
    }

    #[test]
    fn what_a_text_is_given_to_is_the_same_by_its_name_and_its_place_there() {
        for (one, other, much) in [
            ("row(1, 'Save')", "a.row(2, 'Save')", (3, true)),
            // It is another item of its list, or the call is another one.
            ("row(1, 'Save')", "row('Save')", (2, true)),
            (
                "add({ label: 'Save' })",
                "row({ label: 'Save' })",
                (2, true),
            ),
            ("all = ['Save']", "all = [1, 'Save']", (2, true)),
            ("row(1, 'Save')", "add(1, 'Save')", (0, true)),
            ("label = 'Save'", "a = { label: 'Save' }", (0, false)),
            ("row('Save')", "row(['Save'])", (0, false)),
            // No name tells nothing.
            ("'Save'", "'Save'", (0, true)),
        ] {
            assert_eq!(as_much(one, other), much, "{one} {other}");
            assert_eq!(as_much(other, one), much, "{other} {one}");
        }
    }

    #[test]
    fn a_call_gives_a_text_to_the_same_whatever_is_before_it() {
        for (text, call, index) in [
            ("d('Save')", "d", 0),
            ("a.d ( 1, 'Save' )", "d", 1),
            ("d(label, 'Save')", "d", 1),
            ("d({ label: e(1) }, 'Save')", "d", 1),
            ("d(intent('Open'), 'Save')", "d", 1),
            // It is the one past the call that marks the text.
            ("d(e, intent('Save'))", "d", 1),
            ("d(e, noIntent(mf2`Save`, 'A name'))", "d", 1),
        ] {
            let to = (call.to_owned(), Some('('), call.to_owned(), Some(index));
            assert_eq!(to_of(text), to, "{text}");
        }
    }

    #[test]
    fn a_call_that_sets_an_attribute_gives_the_text_to_that() {
        let to = |name: &str, call: &str, index| {
            (name.to_owned(), Some('('), call.to_owned(), Some(index))
        };
        let set = "a.setAttribute('title', intent('Save'))";
        assert_eq!(to_of(set), to("title", "setAttribute", 1));
        // One that has no name gives it to the last one there is.
        let to = ("e".to_owned(), Some(')'), String::new(), Some(0));
        assert_eq!(to_of("d(e)('Save')"), to);
    }

    #[test]
    fn an_array_gives_all_its_texts_to_the_name_before_it() {
        for (text, name, mark, call, index) in [
            ("all = /* a */ ['Save']", "all", '=', "", 0),
            ("d({ all: [e, 'Save'] })", "all", ':', "d", 1),
            ("all = [[f, 1], [1, g, intent('Save')]]", "all", '=', "", 2),
            // Or to the call that is given the array.
            ("d(e, [[f, 1], ['Save', g]])", "d", '(', "d", 0),
        ] {
            let to = (name.to_owned(), Some(mark), call.to_owned(), Some(index));
            assert_eq!(to_of(text), to, "{text}");
        }
    }

    #[test]
    fn each_array_around_a_text_counts_up_to_what_all_of_it_is_given_to() {
        for (text, arrays) in [
            ("all = 'Save'", 0),
            ("d('Save')", 0),
            ("all = ['Save']", 1),
            ("all = [e, [f, 'Save']]", 2),
            ("d([['Save']])", 2),
            // The call is given to what is around it, and not the text.
            ("all = [d(['Save'])]", 1),
            ("all = [d('Save')]", 0),
        ] {
            let counts = sayings(text, &[], "'Save'", |saying| saying.to.arrays);
            assert_eq!(counts, [arrays], "{text}");
        }
    }

    #[test]
    fn a_text_that_is_no_item_of_a_list_is_given_to_the_name_before_it() {
        for (text, name, mark, call) in [
            ("label = 'Save'", "label", '=', ""),
            ("label = intent('Save')", "label", '=', ""),
            ("d(e, { label: 'Save' })", "label", ':', "d"),
            ("d(e, { label: intent('Save') })", "label", ':', "d"),
            ("d(label + 'Save')", "label", '+', "d"),
            // What a comment says is given to what is before it there.
            ("// d(e, 'Save')", "e", ',', ""),
        ] {
            let to = (name.to_owned(), Some(mark), call.to_owned(), None);
            assert_eq!(to_of(text), to, "{text}");
        }
    }

    /// What is next to the last `'Save'` of `text` and what holds it, as names:
    /// what is before one, and what is after it.
    fn next_to(text: &str) -> [Vec<String>; 2] {
        let source = source_of(text);
        let all = text.match_indices("'Save'");
        let all: Vec<ByteRange> = all.map(|(at, _)| range(at as u64, at as u64 + 6)).collect();
        let next = source.next_to(all[all.len() - 1], &all.iter().copied().collect());
        [false, true].map(|side| {
            let next = next.iter().filter(|(is_after, _)| *is_after == side);
            next.map(|(_, names)| names.join(" ")).collect()
        })
    }

    #[test]
    fn what_is_next_to_a_text_is_told_by_the_names_in_it() {
        for (text, before, after) in [
            (
                "a(1)\nadd(b, intent('Save'))\nc.d({ e: 2 })\n",
                &["a 1"][..],
                &["c d e 2"][..],
            ),
            // Those that say the text are passed: any of them may be gone.
            ("a(1)\nrow('Save')\nadd('Save')\nd()\n", &["a 1"], &["d"]),
            ("a(1)\nb = 'Save'\nadd('Save')\n", &["a 1"], &[]),
            ("a(1) // b\nadd('Save')\n", &["a 1"], &[]),
            ("a(1)\n'Save';\nadd('Save')\n", &["a 1"], &[]),
            // What has no name tells nothing.
            ("[]\nadd('Save')\n''\n", &[], &[]),
            ("add('Save')", &[], &[]),
        ] {
            assert_eq!(next_to(text), [before, after], "{text}");
        }
        let many = "a, ".repeat(3 * BESIDE);
        let [before, _] = next_to(&format!("b([{many}])\nadd('Save')\n"));
        assert_eq!(names(&before[0]).count(), 2 * BESIDE);
    }

    #[test]
    fn the_lines_of_a_text_are_told_with_as_many_around_them() {
        let text = "a()\nb()\nc(`Hi\nyou`)\nd()\ne()\n";
        let source = source_of(text);
        for (more, lines) in [
            (0, "c(`Hi\nyou`)"),
            (1, "b()\nc(`Hi\nyou`)\nd()"),
            (2, "a()\nb()\nc(`Hi\nyou`)\nd()\ne()"),
            (3, text),
        ] {
            assert_eq!(
                source.part(source.lines_at(range(10, 18), more)),
                lines,
                "{more}"
            );
        }
    }

    #[test]
    fn what_a_marked_text_is_given_to_is_past_the_call_that_marks_it() {
        for (text, name, mark, call, marked) in [
            ("d({ label: intent('Save') })", "label", ':', "d", "intent"),
            (
                "d({ label: noIntent( 'Save', 'A name') })",
                "label",
                ':',
                "d",
                "noIntent",
            ),
            (
                "d({ label: intent(/* a */ mf2`Save`) })",
                "label",
                ':',
                "d",
                "intent",
            ),
            ("d({ label: 'Save' })", "label", ':', "d", ""),
            ("d(intent('Save'))", "d", '(', "d", "intent"),
            // It is in the list the one before it is in, which is not marked
            // for it.
            ("d('Open', intent('Save'))", "d", '(', "d", "intent"),
            ("d(intent('Open'), 'Save')", "d", '(', "d", ""),
            ("d(noIntent('Open', 'Save'))", "d", '(', "d", "noIntent"),
            ("d(noIntent('Open', e('Save')))", "e", '(', "e", ""),
            // Any other call is what the text is given to, and so is a name.
            ("d(intents('Save'))", "intents", '(', "intents", ""),
            ("intent = 'Save'", "intent", '=', "", ""),
        ] {
            let given = sayings(text, &[], "'Save'", |saying| {
                let given = saying.given;
                let [name, call, marked] =
                    [given.name, given.call, given.marked].map(str::to_owned);
                (name, given.mark, call, marked)
            });
            let expected = (
                name.to_owned(),
                Some(mark),
                call.to_owned(),
                marked.to_owned(),
            );
            assert_eq!(given, [expected], "{text}");
        }
    }

    #[test]
    fn the_texts_of_a_list_are_given_to_the_same() {
        let text = "a(b)\nconst all = [\"Open\", `Save`, 'Close']\n";
        for words in ["'Open'", "'Save'", "'Close'"] {
            assert_eq!(names_of(text, &[], words), ["all"], "{words}");
        }
        // One with a quote in it is told from one that starts so.
        let text = "const all = [\"It's open\", \"It's shut\", \"Save\"]\n";
        for words in ["'It's open'", "'It's shut'", "'Save'"] {
            assert_eq!(names_of(text, &[], words), ["all"], "{words}");
        }
    }

    #[test]
    fn a_text_is_found_beside_one_that_starts_as_it_does_and_goes_on() {
        let text = "a(\"It's\")";
        let texts = ["'It's'", "'It's 'a' or 'b''"];
        let source = source_of(text);
        let found = source.sayings(texts.into_iter());
        assert_eq!(texts.map(|words| found[words].len()), [1, 0]);
    }

    #[test]
    fn a_text_of_many_quotes_is_not_read_to_its_end_at_each_place_that_starts_like_it() {
        // Read so, it would take minutes.
        let words = format!("a'{}", "b'".repeat(20_000));
        let text = format!("{}b(\"{words}\")", "'a', ".repeat(80_000));
        let started = std::time::Instant::now();
        assert_eq!(names_of(&text, &[], &format!("'{words}'")), ["b"]);
        assert!(started.elapsed() < std::time::Duration::from_secs(20));
    }

    #[test]
    fn what_a_comment_says_is_apart_from_the_code() {
        let text = "a('Open') // 'Save' for (b, 'Close')\nc(/* d */ 'Save', // Don't\n 'Close')\n";
        for (words, names) in [("'Open'", ["a"]), ("'Save'", ["c"]), ("'Close'", ["c"])] {
            assert_eq!(names_of(text, &[], words), names, "{words}");
        }
        // The code before it gives it nothing.
        assert_eq!(names_in_comments(text, "'Save'"), [""]);
        assert_eq!(names_in_comments(text, "'Close'"), ["b"]);
    }

    #[test]
    fn a_text_of_a_comment_is_given_to_a_name_of_its_line() {
        let text = "// Shows a\n// 'Save', 'Open'\n// b('Close',\n//   'Copy')\n";
        for (words, name) in [
            ("'Save'", ""),
            ("'Open'", ""),
            ("'Close'", "b"),
            ("'Copy'", ""),
        ] {
            assert_eq!(names_in_comments(text, words), [name], "{words}");
        }
    }

    #[test]
    fn a_text_is_not_among_those_in_quotes_where_it_is_declared() {
        let text = "a('Save', 'Close', 'Save'); b('Save')";
        assert_eq!(names_of(text, &[], "'Save'"), ["a", "a", "b"]);
        // In any order.
        let declared = [(19, 25), (2, 8)];
        assert_eq!(names_of(text, &declared, "'Save'"), ["b"]);
        assert_eq!(names_of(text, &declared, "'Close'"), ["a"]);
        assert_eq!(names_of(text, &[(10, 17)], "'Save'"), ["a", "a", "b"]);
    }

    #[test]
    fn what_a_message_says_is_no_name_and_no_text() {
        let text = "a(\"It's 'Close'\", 'Save')";
        assert_eq!(names_of(text, &[(2, 16)], "'Save'"), ["a"]);
        assert_eq!(names_of(text, &[(2, 16)], "'Close'"), Vec::<&str>::new());
        // It is where the message is, with the tag of that.
        let text = "a(mf2`Save`); b('Save')";
        let found = sayings(text, &[(2, 11)], "'Save'", |saying| {
            (saying.range, saying.is_message)
        });
        assert_eq!(found, [(range(2, 11), true), (range(16, 22), false)]);
    }

    /// The names next to the first `'Save'` of `text`.
    fn beside(text: &str) -> Vec<String> {
        let source = source_of(text);
        let start = text.find("'Save'").unwrap() as u64;
        let names = source.beside(range(start, start + 6)).into_iter();
        names.map(str::to_owned).collect()
    }

    #[test]
    fn the_names_next_to_a_text_are_those_of_the_code_on_its_lines() {
        for (text, names) in [
            ("a.b = 'Save'", vec!["b", "a"]),
            ("e()\na.b = 'Save'; c(d)\nf()", vec!["b", "a", "c", "d"]),
            // It is on a line of its own.
            ("e()\na.b =\n  'Save'\nf()", vec!["b", "a"]),
            ("e({\n  // f\n\n  'Save'})", vec!["e"]),
            ("'Save'\nf()", vec![]),
        ] {
            assert_eq!(beside(text), names, "{text}");
        }
    }

    #[test]
    fn the_names_of_a_comment_are_next_to_a_text_right_after_it() {
        for (text, names) in [
            (
                "a.b = /* the title */ 'Save'",
                vec!["b", "a", "title", "the"],
            ),
            ("a.b = // the title\n  'Save'", vec!["b", "a"]),
            ("a.b = 'Save' // the title", vec!["b", "a"]),
        ] {
            assert_eq!(beside(text), names, "{text}");
        }
    }

    #[test]
    fn a_long_line_has_no_more_than_the_nearest_names_next_to_a_text() {
        let names = |range: Range<usize>| -> Vec<String> {
            range.map(|index| format!("n{index}")).collect()
        };
        let text = format!(
            "[{}, 'Save', {}]",
            names(0..40).join(", "),
            names(40..80).join(", ")
        );
        let mut nearest = names(8..40);
        nearest.reverse();
        nearest.extend(names(40..72));
        assert_eq!(beside(&text), nearest);
    }

    #[test]
    fn what_is_right_after_a_part_is_not_in_it() {
        let parts = [range(0, 2), range(3, 5)];
        let holding = [1, 2, 3].map(|at| that_holds(&parts, at));
        assert_eq!(holding, [Some(parts[0]), None, Some(parts[1])]);
    }

    #[test]
    fn the_code_of_a_text_has_only_space_where_a_comment_is() {
        let text = "a('b') // é 'c'\nd /* e */ + 'f'\n";
        let outline = Outline::of(text, Grammar::TsModule);
        let comments = comment_blocks(text, outline.comments());
        assert_eq!(
            code_of(text, &comments),
            "a('b')          \nd         + 'f'\n"
        );
        assert_eq!(code_of(text, &[]), text);
    }

    fn blocks(text: &str) -> Vec<&str> {
        let outline = Outline::of(text, Grammar::TsModule);
        comment_blocks(text, outline.comments())
            .iter()
            .map(|range| held(text, *range).unwrap())
            .collect()
    }

    #[test]
    fn comments_with_only_space_between_them_are_one() {
        assert_eq!(
            blocks("// a\n  // b\n\n/* c */ // d\ne() // f\n// g\n"),
            ["// a\n  // b\n\n/* c */ // d", "// f\n// g"]
        );
    }

    #[test]
    fn a_text_says_the_same_in_any_quotes_and_escapes() {
        for text in [
            "'It\\'s'",
            "\"It's\"",
            "`It's`",
            "mf2`It's`",
            "say \"It's\"",
        ] {
            assert_eq!(said(text), "'It's'", "{text}");
        }
    }

    #[test]
    fn a_text_says_the_same_on_lines_a_comment_marks() {
        let text = "mf2`.match $n\n  one {{a}}\n  * {{b}}`";
        for comment in [
            "// mf2`.match $n\n//   one {{a}}\n//   * {{b}}`",
            "/* mf2`.match $n\n *   one {{a}}  \n *   * {{b}}`",
            "// mf2`.match $n\n//\n// one {{a}}\n// * {{b}}`",
        ] {
            assert_eq!(said(comment), said(text), "{comment}");
        }
        assert_eq!(said(text), "'.match $n one {{a}} {{b}}'");
    }

    #[test]
    fn a_text_without_a_quote_says_all_of_it() {
        assert_eq!(said("  a\n  b"), "a b");
    }
}
