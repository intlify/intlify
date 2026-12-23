// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Where a source says a text in quotes: in a message, in another string, or
//! in a comment.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use intlify_authoring::ByteRange;
use intlify_authoring_js::{Grammar, Outline};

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
    /// The same, whatever marks the text.
    pub(crate) const fn to(self) -> Self {
        Self { marked: "", ..self }
    }

    /// The same, as a comment tells it.
    pub(crate) const fn on_its_line(self) -> Self {
        Self { call: "", ..self }
    }
}

/// A place that says a text in quotes.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Saying<'a> {
    pub(crate) range: ByteRange,
    pub(crate) is_in: In,
    pub(crate) is_message: bool,
    pub(crate) given: Given<'a>,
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
}

impl<'a> Source<'a> {
    /// The source that holds `text`, which declares `messages`.
    pub(crate) fn of(text: &'a str, grammar: Grammar, mut messages: Vec<ByteRange>) -> Self {
        let outline = Outline::of(text, grammar);
        let comments = comment_blocks(text, outline.comments());
        messages.sort_unstable_by_key(|range| range.start());
        Self {
            text,
            outline,
            code: code_of(text, &comments),
            comments,
            messages,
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
        // A text may have more than two quotes. How many each has is known by
        // what it says up to the second one.
        let mut counts: BTreeMap<&str, BTreeSet<usize>> = BTreeMap::new();
        for text in sayings.keys() {
            let ends: Vec<usize> = text.match_indices('\'').map(|(at, _)| at + 1).collect();
            let start = ends.get(1).map_or(*text, |end| &text[..*end]);
            counts.entry(start).or_default().insert(ends.len());
        }
        for (is_in, quotes) in self.quotes() {
            for (index, first) in quotes.iter().enumerate() {
                let says = |range: ByteRange| Some((range, said(held(self.text, range)?)));
                let up_to = |count: usize| {
                    let last = quotes.get(index + count - 1)?;
                    says(ByteRange::new(first.at, last.at + 1).ok()?)
                };
                let found: Vec<(ByteRange, String)> = if let Some(message) = first.message {
                    says(message).into_iter().collect()
                } else {
                    let counts = up_to(2).and_then(|(_, start)| counts.get(start.as_str()));
                    let counts = counts.into_iter().flatten();
                    counts.filter_map(|count| up_to(*count)).collect()
                };
                for (range, said) in found {
                    if let Some(sayings) = sayings.get_mut(said.as_str()) {
                        let call = match is_in {
                            In::String => self.call_given(first.at),
                            In::Comment => "",
                        };
                        sayings.push(Saying {
                            range,
                            is_in,
                            is_message: first.message.is_some(),
                            given: Given {
                                call,
                                ..first.given
                            },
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
                let sets = start.given.name == "setAttribute";
                let attribute = sets.then(|| part(self.text, start.at + 1, end.at));
                Some(Given {
                    name: attribute.unwrap_or(start.given.name),
                    ..start.given
                })
            });
            let last = last.filter(|_| line.is_none()).unwrap_or_default();
            let given = given_by(before, last);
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
        let mut names =
            calls.map(|name| name.map_or("", |name| part(self.text, name.start(), name.end())));
        names.find(|name| !MARKS.contains(name)).unwrap_or("")
    }

    /// Its part at `range`, and nothing where it has none.
    pub(crate) fn part(&self, range: ByteRange) -> &'a str {
        held(self.text, range).unwrap_or("")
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

/// How many names are next to a text, at the most, on a line that has more.
const BESIDE: usize = 32;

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

/// What the text after `code` is given to, but for the call, where the one
/// before that was given to `last`. No name is between two texts of a list,
/// both given to the same.
fn given_by<'a>(code: &'a str, last: Given<'a>) -> Given<'a> {
    // What ends the call that marks the last text ends none around it.
    let (code, last) = match code.split_once(')') {
        Some((_, code)) if !last.marked.is_empty() => (code, Given { marked: "", ..last }),
        _ => (code, last),
    };
    let marked = last_name(code)
        .filter(|(name, mark)| *mark == Some('(') && MARKS.contains(&&code[name.clone()]));
    let (code, marked) = marked.map_or((code, None), |(name, _)| {
        (&code[..name.start], Some(&code[name]))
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

    /// The places of `text` that say `words`, where it declares messages at
    /// `declared`.
    fn sayings<T>(
        text: &str,
        declared: &[(u64, u64)],
        words: &str,
        of: impl Fn(&Saying<'_>) -> T,
    ) -> Vec<T> {
        let declared = declared.iter().map(|(start, end)| range(*start, *end));
        let source = Source::of(text, Grammar::TsModule, declared.collect());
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
        let source = Source::of(text, Grammar::TsModule, Vec::new());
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
