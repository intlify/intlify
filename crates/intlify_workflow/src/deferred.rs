// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The places whose author put off deciding about the text there, and the
//! record of them.
//!
//! A project that begins to use Intlify has many places to settle, and each
//! stops a command or a build. The record, [`RECORD`], holds those its author
//! puts off: by the file, the code of the diagnostic about each, and the text
//! there. Such a place stops nothing, is shown as it is written, and is
//! counted in what a command says, while one written since is told of as any
//! other.
//!
//! A place is known by its text wherever it moves in its file, whatever a
//! formatter makes of it, and whatever is settled in it. Where a file has more
//! places of a text than the record holds, each of them is told of, as nothing
//! says which of them is new.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::{self, Write as _};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use intlify_authoring::IntegrityDigest;
use intlify_local_host::host::Lock;
use intlify_shared_json::decode;
use intlify_shared_json::encoding::digest_bytes;
use serde_json::{json, Value};

use crate::html::{is_other_page, told_of_others, told_of_page};
use crate::identity::{About, Warning};
use crate::names::composed;
use crate::scaffold::Beside;
use crate::scope::Scope;
use crate::sources::unit_of;

/// Where the record is kept, below the project root.
pub const RECORD: &str = ".intlify/deferred/places.jsonl";

/// What the record is to Git: as each line of it is a place, the lines of both
/// sides of a merge stay. A place that one side settled is in it once more,
/// and the next update removes it. No filter that the repository has for such
/// files, as for large ones, stands between: a merge would be of what that
/// leaves of them.
const ATTRIBUTES: &str = "places.jsonl text eol=lf merge=union -filter\n";

/// The format the first line of the record names, and its revision.
const FORMAT: &str = "intlify-deferred";
const REVISION: &str = "0";

/// The most bytes of a text that is compared as it is. A longer one is
/// compared by its digest, and the record shows its start.
const MOST_COMPARED: usize = 200;

/// How many characters of such a text the record shows.
const SHOWN: usize = 80;

/// What stands in a text for a part of it that is told of, or was decided
/// about, on its own. It is no part of what is compared, so a part may be
/// settled, or taken out, without changing the text that holds it.
const APART: char = '⋯';

/// What else is no part of what is compared: a value that stands apart whole,
/// and what has an element keep its text, as long as it is written as the fix
/// of a diagnostic shows it. Either is how a text in markup is settled, and that
/// text stands apart where nobody settled it.
const NOT_COMPARED: [&str; 2] = ["${}", "translate='no'"];

/// The codes of the diagnostics about a place that its author may put off:
/// those about a text, or a value, that is or may be shown as it is written.
pub(crate) const DEFERRABLE: [&str; 15] = [
    "attribute-value-dynamic",
    "markup-text",
    "markup-text-undecided",
    "markup-value",
    "origin-argument-unsupported",
    "origin-scope-dynamic",
    "page-text",
    "receiver-binding-unsupported",
    "receiver-captured",
    "receiver-evidence-invalidated",
    "receiver-unproven",
    "sink-compound-assignment",
    "sink-value-dynamic",
    "text-undecided",
    "text-unfollowed",
];

/// The codes of the diagnostics that ask about a string nothing decides about,
/// which the configuration may turn off. The last stands for the rest of a file
/// with very many of them, and is of no place to put off.
const ASKED: [&str; 3] = [
    "markup-text-undecided",
    "text-undecided",
    "text-undecided-rest",
];

/// Whether a diagnostic of `code` asks about a string nothing decides about.
pub(crate) fn asks_about_a_string(code: &str) -> bool {
    ASKED.contains(&code)
}

/// Whether the author of a place may put off what the diagnostic of `code`
/// says of it.
pub(crate) fn is_deferrable(code: &str) -> bool {
    DEFERRABLE.contains(&code)
}

/// The text of a place, as the record holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Text {
    /// The text on one line, or the start of a long one.
    shown: String,
    key: Key,
}

/// What a text is told from another by: what [`bare`] leaves of it, or the
/// digest of that where it is long.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Key {
    Bare(String),
    Digest(String),
}

impl Text {
    /// The text that reads `text` in a source, in a page, or in the record.
    pub(crate) fn of(text: &str) -> Self {
        let words = text.split_whitespace().collect::<Vec<_>>().join(" ");
        let bare = bare(text);
        if bare.len() <= MOST_COMPARED {
            return Self {
                shown: words,
                key: Key::Bare(bare),
            };
        }
        let digest = IntegrityDigest::from_hash(digest_bytes(bare.as_bytes()));
        Self {
            shown: words.chars().take(SHOWN).chain(['…']).collect(),
            key: Key::Digest(digest.as_str().to_owned()),
        }
    }
}

/// `text` without what a formatter changes in it: the blanks, the
/// parentheses, the commas and the semicolons, which quotation marks there
/// are, and the backslash before one. And without what settling a part of it
/// leaves there.
fn bare(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let rest = text.chars();
    let rest = rest.filter(|ch| !ch.is_whitespace() && *ch != APART);
    let mut rest = rest.peekable();
    while let Some(ch) = rest.next() {
        match ch {
            '\\' if matches!(rest.peek(), Some('"' | '\'' | '`')) => {}
            '(' | ')' | ',' | ';' => {}
            '"' => out.push('\''),
            ch => out.push(ch),
        }
    }
    for gone in NOT_COMPARED {
        out = out.replace(gone, "");
    }
    out
}

/// Where something is in a source: the bytes it starts and ends at.
pub(crate) type Span = (usize, usize);

/// What a source holds that the text of a place there is read by, each list in
/// any order.
#[derive(Debug, Clone, Default)]
pub(crate) struct Parts {
    /// What the author decided about.
    pub(crate) settled: Vec<Span>,
    /// Each string that nobody decided about, in a place that is told of: the
    /// diagnostic there tells of the place, and of no string in it.
    pub(crate) covered: Vec<Span>,
    /// Each value that is written to a place that shows it.
    pub(crate) shown: Vec<Span>,
    /// The comments.
    pub(crate) comments: Vec<Span>,
}

/// What a part of a text is. Of two with one range, the first stands for both.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Part {
    /// A place that is told of on its own.
    Told,
    Settled,
    Covered,
    Comment,
}

/// A source with its parts, each that holds another before it.
struct Parted<'a> {
    source: &'a str,
    parts: Vec<(Span, Part)>,
}

impl<'a> Parted<'a> {
    /// `source`, where each of `told` is told of on its own, and `parts` are its
    /// others.
    fn new(source: &'a str, told: impl Iterator<Item = Span>, parts: &Parts) -> Self {
        let others = [
            (&parts.settled, Part::Settled),
            (&parts.covered, Part::Covered),
            (&parts.comments, Part::Comment),
        ];
        let mut parts: Vec<(Span, Part)> = told.map(|span| (span, Part::Told)).collect();
        for (spans, part) in others {
            parts.extend(spans.iter().map(|&span| (span, part)));
        }
        parts.sort_unstable_by_key(|&(span, part)| (order(span), part));
        Self { source, parts }
    }

    /// The parts of what is at `range`, in their order.
    fn within(&self, range: Span) -> impl Iterator<Item = (Span, Part)> + '_ {
        let first = self.parts.partition_point(|&((at, _), _)| at < range.0);
        let parts = self.parts[first..].iter().copied();
        let parts = parts.take_while(move |&((start, _), _)| start < range.1);
        parts.filter(move |&(span, _)| span.1 <= range.1 && span != range)
    }

    /// The text at `range`, without its comments, where each part that is told
    /// of, or was decided about, on its own stands apart. What such a part holds
    /// is gone with it, but for the strings nobody decided about.
    fn text(&self, range: Span) -> String {
        let mut out = String::new();
        let mut at = range.0;
        for ((start, end), part) in self.within(range) {
            if start < at || part == Part::Covered {
                continue;
            }
            out.push_str(&self.source[at..start]);
            at = end;
            out.push(if part == Part::Comment { ' ' } else { APART });
            if part == Part::Settled {
                let strings = self.strings((start, end));
                if !strings.is_empty() {
                    let _ = write!(out, "({})", strings.join(", "));
                }
            }
        }
        out.push_str(&self.source[at..range.1]);
        out
    }

    /// The text of each string nobody decided about in the part at `range`,
    /// which was decided about, but for one in a place that is told of on its
    /// own, whose text has it.
    fn strings(&self, range: Span) -> Vec<String> {
        let mut out = Vec::new();
        let mut at = range.0;
        for (span, part) in self.within(range) {
            if span.0 < at {
                continue;
            }
            match part {
                Part::Told => at = span.1,
                Part::Covered => {
                    out.push(self.text(span));
                    at = span.1;
                }
                Part::Settled | Part::Comment => {}
            }
        }
        out
    }
}

/// What the parts of a source are in the order of: one that holds another is
/// before it.
const fn order(span: Span) -> (usize, Reverse<usize>) {
    (span.0, Reverse(span.1))
}

/// A place of a file whose author may put it off.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Deferrable {
    /// The code of the diagnostic about it.
    pub(crate) kind: String,
    pub(crate) text: Text,
    /// Of a string that is asked about, the place that is before it, by where
    /// that is among those of its file: one that is told of whatever the
    /// configuration has asked about. Where that has nothing ask about strings,
    /// nothing tells of this one before that place is settled.
    pub(crate) behind: Option<usize>,
}

impl Deferrable {
    /// A run of `text` in a page.
    pub(crate) fn of_page(text: &str) -> Self {
        Self {
            kind: "page-text".to_owned(),
            text: Text::of(text),
            behind: None,
        }
    }
}

/// The places of each file whose author may put them off, by its path, and
/// `None` of one that is there and was not read.
pub(crate) type Found = BTreeMap<String, Option<Vec<Deferrable>>>;

/// The places of one source whose author may put them off, in their order: of
/// `told`, the code and the range of each diagnostic, those of a code that
/// [`is_deferrable`], each with where it is in `told`. Each has the text at its
/// range, read by `parts` and where the others are.
pub(crate) fn of_source(
    source: &str,
    told: &[(&str, Option<Span>)],
    parts: &Parts,
) -> Vec<(usize, Deferrable)> {
    let told = told.iter().enumerate();
    let places = told.filter(|(_, (code, _))| is_deferrable(code));
    let places = places.filter_map(|(at, &(code, range))| Some((range?, code, at)));
    let mut places: Vec<(Span, &str, usize)> = places.collect();
    places.sort_by_key(|&(range, code, _)| (order(range), code));
    let parted = Parted::new(source, places.iter().map(|place| place.0), parts);
    let mut before = Before::new(&places, parts);
    let deferrable = places.iter().map(|&(range, code, at)| {
        let place = Deferrable {
            kind: code.to_owned(),
            text: Text::of(&parted.text(range)),
            behind: before.of(range).filter(|_| asks_about_a_string(code)),
        };
        (at, place)
    });
    deferrable.collect()
}

/// The place that each string of a source is behind, asked of one after the
/// other in the order of the source.
struct Before {
    /// What a string may be in, the last in the source first.
    left: Vec<(Span, Around)>,
    /// What was found of each that is around the last one asked about, the
    /// innermost last.
    around: Vec<Behind>,
}

/// What a string may be in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Around {
    /// The place, by where it is among those of the file, that is told of
    /// whatever is asked about.
    Told(usize),
    /// A value that is shown, the first such place in which is this one: what
    /// is told of the others may wait for it.
    Shown(usize),
    /// What the author decided about. A string in it is none of those that wait.
    Settled,
}

/// What a string in something is behind.
#[derive(Debug, Clone, Copy)]
struct Behind {
    /// Where that ends.
    end: usize,
    /// The innermost place around it that is told of.
    told: Option<usize>,
    place: Option<usize>,
}

impl Before {
    /// For the strings among `places`, those of a file in their order, whose
    /// other parts are `parts`.
    fn new(places: &[(Span, &str, usize)], parts: &Parts) -> Self {
        let told = places.iter().enumerate();
        let told = told.filter(|(_, (_, code, _))| !asks_about_a_string(code));
        let told: Vec<(Span, usize)> = told.map(|(which, place)| (place.0, which)).collect();
        let first_in = |&shown: &Span| {
            let first = told.partition_point(|&(range, _)| range.0 < shown.0);
            let &(range, which) = told.get(first)?;
            (range.1 <= shown.1).then_some((shown, Around::Shown(which)))
        };
        let shown = parts.shown.iter().filter_map(first_in);
        let settled = parts.settled.iter().map(|&range| (range, Around::Settled));
        let told = told
            .iter()
            .map(|&(range, which)| (range, Around::Told(which)));
        let mut left: Vec<(Span, Around)> = told.chain(shown).chain(settled).collect();
        left.sort_unstable_by_key(|&(range, around)| Reverse((order(range), around)));
        Self {
            left,
            around: Vec::new(),
        }
    }

    /// The place that the string at `range` is behind, if it is behind any.
    fn of(&mut self, range: Span) -> Option<usize> {
        while let Some(&(next, around)) = self.left.last() {
            if order(next) > order(range) {
                break;
            }
            self.left.pop();
            let told = self.around(next).and_then(|outer| outer.told);
            let (told, place) = match around {
                Around::Told(which) => (Some(which), Some(which)),
                Around::Shown(which) => (told, Some(which)),
                Around::Settled => (told, told),
            };
            let end = next.1;
            self.around.push(Behind { end, told, place });
        }
        self.around(range)?.place
    }

    /// What was found of the innermost that is around `range`, if any is. What
    /// ends before is around nothing that comes.
    fn around(&mut self, range: Span) -> Option<Behind> {
        while self.around.last().is_some_and(|last| last.end < range.1) {
            self.around.pop();
        }
        self.around.last().copied()
    }
}

/// One text of a file that is put off.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Item {
    /// The code of the diagnostic about it.
    kind: String,
    text: Text,
    /// At how many places.
    count: usize,
}

/// What a place is told from another by, besides its file.
type Of<'a> = (&'a Key, &'a str);

impl Item {
    fn of(&self) -> Of<'_> {
        (&self.text.key, &self.kind)
    }
}

impl Deferrable {
    fn of(&self) -> Of<'_> {
        (&self.text.key, &self.kind)
    }
}

/// How many places there are of each text and code.
type Counts<'a> = BTreeMap<Of<'a>, usize>;

/// How many places of `found` there are of each text and code.
fn counts(found: &[Deferrable]) -> Counts<'_> {
    let mut counts = Counts::new();
    for place in found {
        *counts.entry(place.of()).or_default() += 1;
    }
    counts
}

/// How many of the places of `found` are put off by `held`: as many as it has
/// of the text and the code, and then of those it has more of than there are
/// for another code, as the same place may be told of by another one since.
/// And how many places of each text it has more of than `found` has.
fn put_off<'a>(
    held: impl Iterator<Item = &'a Item>,
    found: &Counts<'a>,
) -> (Counts<'a>, BTreeMap<&'a Key, usize>) {
    let mut given = Counts::new();
    let mut spare: BTreeMap<&Key, usize> = BTreeMap::new();
    for item in held {
        let there = found.get(&item.of()).copied().unwrap_or_default();
        let used = there.min(item.count);
        given.insert(item.of(), used);
        *spare.entry(&item.text.key).or_default() += item.count - used;
    }
    for (&of, there) in found {
        let given = given.entry(of).or_default();
        let spare = spare.entry(of.0).or_default();
        let more = (there - *given).min(*spare);
        *given += more;
        *spare -= more;
    }
    given.retain(|_, given| *given > 0);
    (given, spare)
}

/// How a place that its author may put off is told of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Answer {
    /// It is put off.
    PutOff,
    /// It is told of, as any place that is not.
    Told,
    /// It is told of, as the first of `there` places of one text, more than the
    /// `put_off` that are.
    TooMany { there: usize, put_off: usize },
}

impl Answer {
    /// What a reader is told of the place besides its text.
    pub(crate) const fn about(self) -> Option<About> {
        match self {
            Self::PutOff | Self::Told => None,
            Self::TooMany { there, put_off } => Some(About::Deferred { there, put_off }),
        }
    }
}

/// The places whose author put them off, as their project keeps them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Record {
    /// The texts of each file, by its path. An update leaves them in their
    /// order, so that it changes no line but those of what is settled.
    files: BTreeMap<String, Vec<Item>>,
}

/// Why the record of a project cannot be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordFailure {
    /// It cannot be read.
    Unread(PathBuf, io::ErrorKind),
    /// It cannot be written.
    Unwritten(PathBuf, io::ErrorKind),
    /// Another command goes on writing it.
    InUse(PathBuf),
    /// It is no regular file.
    NotAFile(PathBuf),
    /// It, or a directory it is in, is a link that leads nowhere.
    Nowhere(PathBuf),
    /// It is larger than what is read.
    TooLarge(PathBuf),
    /// The line of this number is not one of the record.
    Line(PathBuf, usize, LineProblem),
}

/// What is wrong with a line of the record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LineProblem {
    /// A merge left its marks.
    Merge,
    /// It is another revision than the one that is read.
    Revision(String),
    /// It holds a place before a line says what the file is.
    Headless,
    /// It holds no place, and nothing before it says that the file is one of
    /// them.
    Foreign,
    /// It holds no place.
    NoPlace,
}

impl fmt::Display for LineProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Merge => f.write_str("is a mark that a merge left"),
            Self::Revision(revision) => write!(
                f,
                "names the revision {revision}, which this version of Intlify does not read"
            ),
            Self::Headless => f.write_str("is before the one that names the format"),
            Self::Foreign => f.write_str("does not name the format"),
            Self::NoPlace => f.write_str("holds no place"),
        }
    }
}

impl RecordFailure {
    /// Where the record is, and the line that is wrong, if one is.
    pub(crate) fn place(&self) -> (&Path, Option<usize>) {
        match self {
            Self::Unread(at, _)
            | Self::Unwritten(at, _)
            | Self::InUse(at)
            | Self::NotAFile(at)
            | Self::Nowhere(at)
            | Self::TooLarge(at) => (at, None),
            Self::Line(at, line, _) => (at, Some(*line)),
        }
    }

    /// What to do about it, as an order in small letters; `None` where the
    /// words that say it are enough.
    pub(crate) fn fix(&self) -> Option<String> {
        let problem = match self {
            Self::Line(_, _, problem) => problem,
            Self::Nowhere(_) => {
                let back = "put back what it leads to";
                return Some(format!("{back}, or remove the link, so that {NONE_LEFT}"));
            }
            _ => return None,
        };
        Some(match problem {
            LineProblem::Merge => {
                "take out each mark the merge left, and keep the lines between them".to_owned()
            }
            LineProblem::Revision(_) => "use the version of Intlify that wrote it".to_owned(),
            LineProblem::Headless => format!("put {} on its first line", heading()),
            LineProblem::Foreign => format!("{AS_IT_WAS}, or remove it, so that {NONE_LEFT}"),
            LineProblem::NoPlace => {
                format!("{AS_IT_WAS}, or take that line out, so that its place is deferred no more")
            }
        })
    }

    /// It in words, with where the record is as `path` writes that.
    pub(crate) fn said(&self, path: impl Fn(&Path) -> String) -> String {
        match self {
            Self::Unread(at, kind) => format!("cannot read {}: {kind}", path(at)),
            Self::Unwritten(at, kind) => format!("cannot write {}: {kind}", path(at)),
            Self::InUse(at) => format!("another command goes on writing {}", path(at)),
            Self::NotAFile(at) => format!("{} is not a regular file", path(at)),
            Self::Nowhere(at) => format!("{} is a link that leads nowhere", path(at)),
            Self::TooLarge(at) => {
                let most = crate::limits::Bytes(MOST_READ);
                format!("{} is larger than {most}", path(at))
            }
            Self::Line(at, line, problem) => format!("line {line} of {} {problem}", path(at)),
        }
    }
}

impl fmt::Display for RecordFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.said(|path| path.display().to_string()))
    }
}

/// What mends a record that something else than Intlify changed, such as a
/// formatter.
const AS_IT_WAS: &str = "put the file back as it was, such as from version control";

/// What removing the record comes to.
const NONE_LEFT: &str = "no place is deferred any more";

/// The first line of a record, which says what it is.
fn heading() -> Value {
    json!({ "format": FORMAT, "revision": REVISION })
}

/// The most bytes of a record that are read.
const MOST_READ: u64 = decode::MAX_BYTES as u64;

/// The marks a merge leaves at the start of a line.
const MARKS: [&str; 4] = ["<<<<<<<", "|||||||", "=======", ">>>>>>>"];

impl Record {
    /// The record of the project at `root`; one of no place where there is
    /// none.
    pub(crate) fn read(root: &Path) -> Result<Self, RecordFailure> {
        let path = root.join(RECORD);
        let failed = |error: &io::Error| RecordFailure::Unread(path.clone(), error.kind());
        let metadata = match fs::metadata(&path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(failed(&error)),
            // The record that a link led to is lost, and a new one is not to take
            // the place of the link.
            Err(_) => {
                let mut below = path.ancestors().take_while(|at| *at != root);
                let lost = below.find(|at| at.is_symlink() && !at.exists());
                return lost.map_or_else(
                    || Ok(Self::default()),
                    |at| Err(RecordFailure::Nowhere(at.to_owned())),
                );
            }
        };
        if !metadata.is_file() {
            return Err(RecordFailure::NotAFile(path));
        }
        if metadata.len() > MOST_READ {
            return Err(RecordFailure::TooLarge(path));
        }
        let bytes = fs::read(&path).map_err(|error| failed(&error))?;
        Self::of(&String::from_utf8_lossy(&bytes))
            .map_err(|(line, problem)| RecordFailure::Line(path, line, problem))
    }

    /// The record that `text` holds, or what is wrong with which line of it.
    /// The lines may be in another order, and there more than once, as a merge
    /// or a formatter leaves them.
    fn of(text: &str) -> Result<Self, (usize, LineProblem)> {
        let mut record = Self::default();
        let mut is_named = false;
        // Where the text of each line is among those of its file.
        let mut seen: HashMap<(String, String, Key), usize> = HashMap::new();
        // An editor may put a mark there that says how the file is encoded.
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        for (at, line) in text.lines().enumerate() {
            let problem = |problem| (at + 1, problem);
            if line.trim().is_empty() {
                continue;
            }
            if MARKS.iter().any(|mark| line.starts_with(mark)) {
                return Err(problem(LineProblem::Merge));
            }
            let no_place = || {
                problem(if is_named {
                    LineProblem::NoPlace
                } else {
                    LineProblem::Foreign
                })
            };
            let value: Value = serde_json::from_str(line).map_err(|_| no_place())?;
            if value["format"] == FORMAT {
                if value["revision"] != REVISION {
                    let revision = value["revision"].to_string();
                    return Err(problem(LineProblem::Revision(revision)));
                }
                is_named = true;
                continue;
            }
            let (path, item) = item_of(&value).ok_or_else(no_place)?;
            if !is_named {
                return Err(problem(LineProblem::Headless));
            }
            let of = (path.clone(), item.kind.clone(), item.text.key.clone());
            let items = record.files.entry(path).or_default();
            let place = *seen.entry(of).or_insert(items.len());
            match items.get_mut(place) {
                Some(same) => same.count = same.count.max(item.count),
                None => items.push(item),
            }
        }
        Ok(record)
    }

    /// Make `next` the record of the project at `root`, with what tells Git how
    /// to merge it, where that still is this one, and say whether it was: another
    /// command may have written it since this one was read.
    pub(crate) fn replaced_by(&self, next: &Self, root: &Path) -> Result<bool, RecordFailure> {
        let path = root.join(RECORD);
        let failed = |error: io::Error| RecordFailure::Unwritten(path.clone(), error.kind());
        let directory = path.parent().expect("the record is in a directory");
        fs::create_dir_all(directory).map_err(failed)?;
        let Some(_lock) = Lock::take(directory).map_err(failed)? else {
            return Err(RecordFailure::InUse(path));
        };
        if *self != Self::read(root)? {
            return Ok(false);
        }
        let attributes = directory.join(".gitattributes");
        // One that is there is its author's, be it a link that leads nowhere.
        if fs::symlink_metadata(&attributes).is_err() {
            fs::write(&attributes, ATTRIBUTES)
                .map_err(|error| RecordFailure::Unwritten(attributes, error.kind()))?;
        }
        next.write(&path).map_err(failed)?;
        Ok(true)
    }

    /// Write the record at `path`.
    fn write(&self, path: &Path) -> io::Result<()> {
        // A link stays one.
        let place = fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
        let permissions = fs::metadata(&place).ok().map(|kept| kept.permissions());
        let beside = Beside::write(&place, &self.to_string(), permissions)?;
        beside.place()
    }

    /// The text of each of its places in a page of the project at `root`, as the
    /// pages are now.
    pub(crate) fn page_texts(&self, root: &Path) -> Vec<String> {
        let others = told_of_others(root, self).into_iter();
        let pages = told_of_page(root, self).into_iter();
        let pages = pages.chain(others.map(|(_, page)| page));
        pages.flat_map(|page| page.texts).collect()
    }

    /// Whether it has a place of the file at `path`.
    pub(crate) fn holds(&self, path: &str) -> bool {
        self.files.contains_key(composed(path).as_ref())
    }

    /// The paths of the files it has places of.
    pub(crate) fn paths(&self) -> impl Iterator<Item = &str> {
        self.files.keys().map(String::as_str)
    }

    /// The texts of the file at `path`.
    fn at(&self, path: &str) -> &[Item] {
        self.files.get(path).map_or(&[], Vec::as_slice)
    }

    /// How each of `found`, the places of the file at `path`, is told of.
    pub(crate) fn answers(&self, path: &str, found: &[Deferrable]) -> Vec<Answer> {
        let there = counts(found);
        let (given, _) = put_off(self.at(&composed(path)).iter(), &there);
        let mut said = BTreeSet::new();
        let answers = found.iter().map(|place| {
            let of = place.of();
            let (there, put_off) = (there[&of], given.get(&of).copied().unwrap_or_default());
            if there == put_off {
                Answer::PutOff
            } else if put_off > 0 && said.insert(of) {
                Answer::TooMany { there, put_off }
            } else {
                Answer::Told
            }
        });
        answers.collect()
    }

    /// Put off each place of `found`, those of the file at `path` in their
    /// order, that `is_named` holds for, with each other of its text and its
    /// code there, as nothing in the record tells them apart, and say how many
    /// were not of each code. No line of the record moves, and a new one is below
    /// that of the place before it.
    pub(crate) fn add(
        &mut self,
        path: &str,
        found: &[Deferrable],
        is_named: impl Fn(&Deferrable) -> bool,
    ) -> BTreeMap<String, usize> {
        let path = composed(path);
        let held = self.files.remove(path.as_ref()).unwrap_or_default();
        let there = counts(found);
        let (given, _) = put_off(held.iter(), &there);
        let mut added = BTreeMap::new();
        let mut more: Counts<'_> = Counts::new();
        for place in found.iter().filter(|place| is_named(place)) {
            let of = place.of();
            let missing = there[&of] - given.get(&of).copied().unwrap_or_default();
            if missing > 0 && more.insert(of, missing).is_none() {
                *added.entry(place.kind.clone()).or_default() += missing;
            }
        }
        let lines: BTreeMap<Of<'_>, usize> = held
            .iter()
            .enumerate()
            .map(|(at, item)| (item.of(), at))
            .collect();
        let mut items: Vec<Item> = Vec::with_capacity(held.len() + more.len());
        // How many of those held are among `items`.
        let mut kept = 0;
        for place in found {
            let of = place.of();
            if let Some(&at) = lines.get(&of) {
                let through = kept.max(at + 1);
                items.extend(held[kept..through].iter().cloned());
                kept = through;
            } else if let Some(count) = more.remove(&of) {
                items.push(Item {
                    kind: place.kind.clone(),
                    text: place.text.clone(),
                    count,
                });
            }
        }
        items.extend(held[kept..].iter().cloned());
        for item in &mut items {
            let missing = more.get(&item.of()).copied().unwrap_or_default();
            item.count += missing;
        }
        if !items.is_empty() {
            self.files.insert(path.into_owned(), items);
        }
        added
    }

    /// What the record comes to where `found` has the places of each file as
    /// they are now.
    fn renewed(&self, found: &Found) -> Renewed {
        let mut out = Renewed::default();
        for (path, held) in &self.files {
            let of = |items: Vec<Item>| {
                let of = move |item: Item| Unfound {
                    path: path.clone(),
                    kind: item.kind,
                    text: item.text.shown,
                    count: item.count,
                };
                items.into_iter().map(of)
            };
            let items = match found.get(path) {
                Some(None) => {
                    out.unread.extend(of(held.clone()));
                    held.clone()
                }
                there => {
                    let there = there.and_then(Option::as_deref).unwrap_or_default();
                    let (items, gone) = renewed(held, &counts(there));
                    out.gone.extend(of(gone));
                    items
                }
            };
            if !items.is_empty() {
                out.record.files.insert(path.clone(), items);
            }
        }
        out
    }
}

/// What a record comes to once the files it names are read again.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Renewed {
    /// Without the places that are gone, each named by the code that tells of it
    /// now.
    record: Record,
    /// The places in a file that was not read, which stay.
    unread: Vec<Unfound>,
    /// Those that their files hold no more.
    gone: Vec<Unfound>,
}

/// So many places of one text that a record has and that no diagnostic of the
/// project tells of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unfound {
    /// The path of their file.
    pub path: String,
    /// The code of the diagnostic that told of them.
    pub kind: String,
    /// The text, as the record shows it.
    pub text: String,
    /// How many there are.
    pub count: usize,
}

/// What `held`, the texts of a file, comes to where it has as many places of
/// each as `there` says, and what of it is gone.
fn renewed(held: &[Item], there: &Counts<'_>) -> (Vec<Item>, Vec<Item>) {
    // Those the file has none for are gone.
    let (mut given, mut spare) = put_off(held.iter(), there);
    // The last line of each text, below which one of another code goes.
    let lines = held.iter().enumerate();
    let last: BTreeMap<&Key, usize> = lines.map(|(at, item)| (&item.text.key, at)).collect();
    let (mut out, mut gone) = (Vec::with_capacity(held.len()), Vec::new());
    for (at, item) in held.iter().enumerate() {
        let key = &item.text.key;
        let of = |kind: &str, count: usize| Item {
            kind: kind.to_owned(),
            text: item.text.clone(),
            count,
        };
        let missing = item
            .count
            .saturating_sub(there.get(&item.of()).copied().unwrap_or_default());
        let spare = spare.entry(key).or_default();
        let missing = missing.min(*spare);
        *spare -= missing;
        if missing > 0 {
            gone.push(of(&item.kind, missing));
        }
        if let Some(count) = given.remove(&item.of()) {
            out.push(of(&item.kind, count));
        }
        if last[key] == at {
            let others = given.range((key, "")..);
            let others = others.take_while(|((of, _), _)| *of == key);
            out.extend(others.map(|((_, kind), count)| of(kind, *count)));
        }
    }
    (out, gone)
}

/// How many places are put off, and in how many files.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Deferred {
    pub places: usize,
    pub files: usize,
}

/// What the author of a project put off, as one reading of the project finds
/// it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Deferral {
    /// Each place that is put off, as a warning tells of it.
    pub places: Vec<Warning>,
    /// Those in a file that is there and was not read, as one that cannot be or
    /// that only another profile reads, so that none tells of them. They are
    /// put off still.
    pub(crate) unread: Vec<Unfound>,
    /// Those that the sources hold no more, which the next update takes out of
    /// the record.
    pub(crate) gone: Vec<Unfound>,
    /// The record the project was read by.
    record: Record,
    /// What the next update makes of it.
    renewed: Record,
    /// The places of each file the record names, those that are put off among
    /// them.
    found: Found,
}

impl Deferral {
    /// What a reading of the project finds of `record`, where each of `places`
    /// is put off, and `found` has the places of each file.
    pub(crate) fn new(record: Record, places: Vec<Warning>, found: Found) -> Self {
        let Renewed {
            record: renewed,
            unread,
            gone,
        } = record.renewed(&found);
        Self {
            places,
            unread,
            gone,
            record,
            renewed,
            found,
        }
    }

    /// The same, with what is put off in the pages of the project at `root`
    /// besides its own, as they are now.
    #[must_use]
    pub(crate) fn with_pages(self, root: &Path) -> Self {
        let Self {
            mut places,
            record,
            mut found,
            ..
        } = self;
        places.retain(|warning| !is_other_page(&warning.place.path));
        found.retain(|path, _| !is_other_page(path));
        for (path, page) in told_of_others(root, &record) {
            places.extend(page.put_off);
            found.insert(path, page.found);
        }
        Self::new(record, places, found)
    }

    /// What the author put off, as the project was read by it.
    #[must_use]
    pub const fn record(&self) -> &Record {
        &self.record
    }

    /// The same, as the next update leaves it: without what is gone.
    pub(crate) const fn renewed(&self) -> &Record {
        &self.renewed
    }

    /// How many places are put off, and in how many files.
    #[must_use]
    pub fn count(&self) -> Deferred {
        let found = self.places.iter().map(|warning| &warning.place.path);
        let unread = self.unread.iter().map(|left| &left.path);
        Deferred {
            places: self.places.len() + places_of(&self.unread),
            files: found.chain(unread).collect::<BTreeSet<_>>().len(),
        }
    }

    /// What of it is in the part `scope` of the project, without the record,
    /// which is of the whole.
    pub(crate) fn within(&self, scope: &Scope) -> Self {
        let places = self
            .places
            .iter()
            .filter(|warning| scope.holds(&warning.place.path) && scope.has_kind(&warning.reason));
        let part = |left: &[Unfound]| -> Vec<Unfound> {
            let left = left.iter();
            left.filter(|left| scope.holds(&left.path) && scope.has_kind(&left.kind))
                .cloned()
                .collect()
        };
        Self {
            places: places.cloned().collect(),
            unread: part(&self.unread),
            gone: part(&self.gone),
            ..Self::default()
        }
    }
}

/// How many places `left` are.
pub(crate) fn places_of(left: &[Unfound]) -> usize {
    left.iter().map(|left| left.count).sum()
}

/// The path and the text that a line of the record holds, if it does.
fn item_of(value: &Value) -> Option<(String, Item)> {
    let part = |name: &str| value[name].as_str();
    let text = match value.get("digest") {
        Some(digest) => Text {
            shown: part("text")?.to_owned(),
            key: Key::Digest(digest.as_str()?.to_owned()),
        },
        None => Text::of(part("text")?),
    };
    let count = match value.get("count") {
        // No file has room for more.
        Some(count) => u32::try_from(count.as_u64()?).ok()?.try_into().ok()?,
        None => 1,
    };
    let kind = part("kind")?.to_owned();
    // A page is named as a source is, so no path needs more than one line.
    let path = unit_of(part("path")?)?.as_str().to_owned();
    (count > 0).then_some((path, Item { kind, text, count }))
}

impl fmt::Display for Record {
    /// Each text on a line of its own, below the one that names the format.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "{}", heading())?;
        for (path, items) in &self.files {
            for Item { kind, text, count } in items {
                let mut line = json!({ "path": path, "kind": kind, "text": text.shown });
                if *count > 1 {
                    line["count"] = json!(count);
                }
                if let Key::Digest(digest) = &text.key {
                    line["digest"] = json!(digest);
                }
                writeln!(f, "{line}")?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The range of `part` in `source`, where it is there once.
    fn at(source: &str, part: &str) -> Span {
        assert_eq!(source.matches(part).count(), 1, "{part} in {source}");
        let start = source.find(part).unwrap();
        (start, start + part.len())
    }

    /// The range in `source` of each of `parts`, each of which is there once.
    fn all(source: &str, parts: &[&str]) -> Vec<Span> {
        parts.iter().map(|part| at(source, part)).collect()
    }

    /// The text of each place of `source` its author may put off, where a
    /// diagnostic of each code of `told` is about the part beside it, read by
    /// its other `parts`.
    fn texts(source: &str, told: &[(&str, &str)], parts: &Parts) -> Vec<Text> {
        let told: Vec<(&str, Option<Span>)> = told
            .iter()
            .map(|(code, part)| (*code, Some(at(source, part))))
            .collect();
        of_source(source, &told, parts)
            .into_iter()
            .map(|(at, place)| {
                assert_eq!(place.kind, told[at].0);
                place.text
            })
            .collect()
    }

    /// What the record shows of each of them, where each part of `settled` was
    /// decided about.
    fn shown(source: &str, told: &[(&str, &str)], settled: &[&str]) -> Vec<String> {
        let settled = all(source, settled);
        let parts = Parts {
            settled,
            ..Parts::default()
        };
        let texts = texts(source, told, &parts).into_iter();
        texts.map(|text| text.shown).collect()
    }

    /// The places of a file: the code and the text of each.
    fn places(of: &[(&str, &str)]) -> Vec<Deferrable> {
        let place = |(kind, text): &(&str, &str)| Deferrable {
            kind: (*kind).to_owned(),
            text: Text::of(text),
            behind: None,
        };
        of.iter().map(place).collect()
    }

    /// The lines of a record below its first.
    fn lines(record: &Record) -> Vec<String> {
        let text = record.to_string();
        text.lines().skip(1).map(str::to_owned).collect()
    }

    /// How many places `record` has.
    fn held(record: &Record) -> usize {
        record.files.values().flatten().map(|item| item.count).sum()
    }

    /// The record that holds each of `of`, places of `src/a.ts`.
    fn holding(of: &[(&str, &str)]) -> Record {
        let mut record = Record::default();
        record.add("src/a.ts", &places(of), |_| true);
        record
    }

    /// How each of `of`, the places of `src/a.ts` now, is told of by `record`.
    fn answers(record: &Record, of: &[(&str, &str)]) -> Vec<Answer> {
        record.answers("src/a.ts", &places(of))
    }

    /// The lines of the record after an update that found `of` in `src/a.ts`,
    /// and what that took out.
    fn renewed_to(record: &Record, of: &[(&str, &str)]) -> (Vec<String>, Vec<Unfound>) {
        let found = Found::from([("src/a.ts".to_owned(), Some(places(of)))]);
        let renewed = record.renewed(&found);
        assert!(renewed.unread.is_empty());
        (lines(&renewed.record), renewed.gone)
    }

    /// So many places of `src/a.ts` that are gone.
    fn gone(of: &[(&str, &str, usize)]) -> Vec<Unfound> {
        let of = of.iter().map(|&(kind, text, count)| Unfound {
            path: "src/a.ts".to_owned(),
            kind: kind.to_owned(),
            text: text.to_owned(),
            count,
        });
        of.collect()
    }

    const DYNAMIC: &str = "sink-value-dynamic";
    const UNDECIDED: &str = "text-undecided";
    const UNFOLLOWED: &str = "text-unfollowed";

    #[test]
    fn a_text_is_the_same_however_it_is_formatted() {
        for (one, other) in [
            // The blanks and the lines.
            ("label( 'Save' )", "label(\n  'Save'\n)"),
            // The comma a formatter adds after the last argument.
            ("label('Save', 1)", "label(\n  'Save',\n  1,\n)"),
            // The quotation marks, and what is escaped in them.
            (r#""Save it""#, "'Save it'"),
            (r#""it's""#, r"'it\'s'"),
            (r#"'say "hi"'"#, r#""say \"hi\"""#),
            (r"`a \`b\``", "`a `b``"),
            // The parentheses around a part, and the semicolon of a statement.
            ("(a ?? b) || c", "a ?? b || c"),
            ("return x;", "return x"),
            // What a formatter makes of them in a string is no other text, as
            // nothing says which of them are in one.
            ("'Save; or not'", "'Save or not'"),
        ] {
            assert_eq!(Text::of(one).key, Text::of(other).key, "{one} and {other}");
        }
    }

    #[test]
    fn a_text_is_another_where_its_letters_are_not_the_same() {
        for (one, other) in [
            ("'Save'", "'save'"),
            ("'Save'", "'Saved'"),
            ("a.b", "a.c"),
            ("a + b", "a - b"),
            // A template is no string, as it may hold a value.
            ("'Save'", "`Save`"),
            // An escape that is not of a quotation mark is a part of it.
            (r"'a\nb'", "'anb'"),
            // So are the three dots of a text that goes on, and what an author
            // writes of an element that is not about its text.
            ("'Save'", "'Save…'"),
            ("'<b>Save</b>'", "'<b class=\"x\">Save</b>'"),
            ("'<b>Save</b>'", "'<b translate=\"yes\">Save</b>'"),
            ("`${a}`", "`${b}`"),
        ] {
            assert_ne!(Text::of(one).key, Text::of(other).key, "{one} and {other}");
        }
    }

    #[test]
    fn a_text_is_shown_on_one_line() {
        assert_eq!(
            Text::of(" compute(\n\t a,\n  b )\u{2028}").shown,
            "compute( a, b )"
        );
    }

    #[test]
    fn what_is_told_of_on_its_own_stands_apart_in_the_text_that_holds_it() {
        let source = "play(`Sound ${muted ? 'Off' : 'On'}`)";
        let told = [
            (UNFOLLOWED, "`Sound ${muted ? 'Off' : 'On'}`"),
            (UNDECIDED, "'Off'"),
            (UNDECIDED, "'On'"),
        ];
        assert_eq!(
            shown(source, &told, &[]),
            ["`Sound ${muted ? ⋯ : ⋯}`", "'Off'", "'On'"]
        );
    }

    #[test]
    fn what_was_decided_about_stands_apart_as_what_is_told_of_does() {
        let source = "play(muted ? 'Off' : 'On')";
        let whole = (UNFOLLOWED, "muted ? 'Off' : 'On'");
        let told = shown(
            source,
            &[whole, (UNDECIDED, "'Off'"), (UNDECIDED, "'On'")],
            &[],
        );
        let decided = "play(muted ? intent('Off') : noIntent('On', 'x'))";
        let whole = (UNFOLLOWED, "muted ? intent('Off') : noIntent('On', 'x')");
        let parts = ["intent('Off')", "noIntent('On', 'x')"];
        assert_eq!(told[0], "muted ? ⋯ : ⋯");
        assert_eq!(shown(decided, &[whole], &parts), [told[0].clone()]);
    }

    #[test]
    fn a_part_in_a_part_is_gone_with_it() {
        let source = "show(label(name('A')), 'B')";
        let told = [
            (DYNAMIC, "label(name('A')), 'B'"),
            (UNFOLLOWED, "label(name('A'))"),
            (UNDECIDED, "'A'"),
            (UNDECIDED, "'B'"),
        ];
        assert_eq!(
            shown(source, &told, &[]),
            ["⋯, ⋯", "label(name(⋯))", "'A'", "'B'"]
        );
    }

    /// What the record shows of each of `told`, in their order in `source`, and
    /// of the place that it is behind, if it is behind any.
    fn behind(source: &str, told: &[(&str, &str)], parts: &Parts) -> Vec<(String, Option<String>)> {
        let told: Vec<(&str, Option<Span>)> = told
            .iter()
            .map(|(code, part)| (*code, Some(at(source, part))))
            .collect();
        let places = of_source(source, &told, parts);
        let shown = |which: usize| places[which].1.text.shown.clone();
        let each = places.iter().enumerate();
        let each = each.map(|(which, (_, place))| (shown(which), place.behind.map(shown)));
        each.collect()
    }

    /// `each` as [`behind`] gives it.
    fn owned(each: &[(&str, Option<&str>)]) -> Vec<(String, Option<String>)> {
        let owned = |(text, place): &(&str, Option<&str>)| {
            ((*text).to_owned(), (*place).map(str::to_owned))
        };
        each.iter().map(owned).collect()
    }

    #[test]
    fn a_string_is_behind_the_innermost_place_that_is_told_of_whatever_is_asked_about() {
        let source = "show(label(name('A')), 'B', `<b>C ${'D'}</b>`, 'E') + 'F'";
        let told = [
            (UNDECIDED, "'F'"),
            (UNDECIDED, "'E'"),
            (UNDECIDED, "'D'"),
            // One that is asked about has one in it, and says nothing of it, as
            // it does where nothing is asked about.
            ("markup-text-undecided", "C ${'D'}"),
            (UNDECIDED, "'B'"),
            (UNDECIDED, "'A'"),
            (UNFOLLOWED, "label(name('A'))"),
            (DYNAMIC, "label(name('A')), 'B', `<b>C ${'D'}</b>`, 'E'"),
        ];
        let whole = "⋯, ⋯, `<b>⋯</b>`, ⋯";
        assert_eq!(
            behind(source, &told, &Parts::default()),
            owned(&[
                (whole, None),
                // It is no string, and is told of whatever is asked about.
                ("label(name(⋯))", None),
                ("'A'", Some("label(name(⋯))")),
                ("'B'", Some(whole)),
                ("C ${⋯}", Some(whole)),
                ("'D'", Some(whole)),
                ("'E'", Some(whole)),
                ("'F'", None),
            ])
        );
    }

    #[test]
    fn a_string_is_behind_the_first_place_of_the_value_it_is_shown_in() {
        let of_shown = |source: &str, told: &[(&str, &str)], shown: &[&str]| {
            let parts = Parts {
                shown: all(source, shown),
                ..Parts::default()
            };
            behind(source, told, &parts)
        };
        // Before it or after it there, and not out of the value.
        let source = "p.title = ok ? 'Saved' : name ?? (other || 'Nobody'), log('Done')";
        let value = "ok ? 'Saved' : name ?? (other || 'Nobody')";
        let told = [
            (UNDECIDED, "'Saved'"),
            (DYNAMIC, "name"),
            (DYNAMIC, "other"),
            (UNDECIDED, "'Nobody'"),
            (UNDECIDED, "'Done'"),
        ];
        let expected = owned(&[
            ("'Saved'", Some("name")),
            ("name", None),
            ("other", None),
            ("'Nobody'", Some("name")),
            ("'Done'", None),
        ]);
        assert_eq!(of_shown(source, &told, &[value]), expected);
        // Nothing is, where no such place is in the value, or it is not shown.
        for (told, shown) in [(&told[..1], &[value][..]), (&told[..], &[])] {
            let each = of_shown(source, told, shown);
            assert!(each.iter().all(|(_, place)| place.is_none()), "{each:?}");
        }
        // Of two values of which one is in the other, the inner one counts, if it
        // has such a place.
        let source =
            "`${first}${rows.map((row) => { p.title = row.b || 'In'; q.title = 'By'; 'Out' })}`";
        let told = [
            (DYNAMIC, "first"),
            (DYNAMIC, "row.b"),
            (UNDECIDED, "'In'"),
            (UNDECIDED, "'By'"),
            (UNDECIDED, "'Out'"),
        ];
        assert_eq!(
            of_shown(source, &told, &["'By'", "row.b || 'In'", source]),
            owned(&[
                ("first", None),
                ("row.b", None),
                ("'In'", Some("row.b")),
                ("'By'", Some("first")),
                ("'Out'", Some("first")),
            ])
        );
    }

    #[test]
    fn a_string_in_what_was_decided_about_waits_for_no_place_beside_it() {
        let source =
            "[intent('By {$a}', { a: name ?? 'Nobody' }), label(intent('{$b}', { b: 'Bob' }))]";
        let parts = Parts {
            shown: all(source, &[source]),
            settled: all(
                source,
                &[
                    "intent('By {$a}', { a: name ?? 'Nobody' })",
                    "intent('{$b}', { b: 'Bob' })",
                ],
            ),
            ..Parts::default()
        };
        let label = "label(intent('{$b}', { b: 'Bob' }))";
        let told = [
            (UNDECIDED, "'Nobody'"),
            (UNFOLLOWED, label),
            (UNDECIDED, "'Bob'"),
        ];
        // The one of the place that it is in does, as that is told of as a whole.
        assert_eq!(
            behind(source, &told, &parts),
            owned(&[
                ("'Nobody'", None),
                ("label(⋯)", None),
                ("'Bob'", Some("label(⋯)")),
            ])
        );
    }

    #[test]
    fn a_text_in_markup_is_settled_without_a_change_of_the_one_that_holds_it() {
        let whole = |source: &str, told: &[&str], settled: &[&str]| {
            let told = told.iter().map(|part| ("markup-text", *part));
            let told: Vec<(&str, &str)> =
                [("markup-value", source)].into_iter().chain(told).collect();
            let settled = all(source, settled);
            let parts = Parts {
                settled,
                ..Parts::default()
            };
            texts(source, &told, &parts).swap_remove(0).key
        };
        let before = whole(
            "`<p title='Who'>By <b>Ann</b></p><i>${n} files</i>`",
            &["Who", "By <b>Ann</b>", "${n} files"],
            &[],
        );
        for (source, told, settled) in [
            // Each of them, in each way there is.
            (
                "`<p title='${intent('Who')}'>By <b>Ann</b></p><i>${n} files</i>`",
                &["By <b>Ann</b>", "${n} files"][..],
                &["intent('Who')"][..],
            ),
            (
                "`<p title='Who'>${noIntent('By <b>Ann</b>', 'A name')}</p><i>${n} files</i>`",
                &["Who", "${n} files"],
                &["noIntent('By <b>Ann</b>', 'A name')"],
            ),
            (
                "`<p title='Who' translate=\"no\">By <b>Ann</b></p><i>${n} files</i>`",
                &["Who", "${n} files"],
                &["By <b>Ann</b>"],
            ),
            (
                "`<p title='Who'>By <b>Ann</b></p><i>${intent('{$n} files', { n })}</i>`",
                &["Who", "By <b>Ann</b>"],
                &["intent('{$n} files', { n })"],
            ),
            // All of them, and one that is there no more.
            (
                "`<p title='${intent('Who')}'>${intent('By Ann')}</p><i></i>`",
                &[],
                &["intent('Who')", "intent('By Ann')"],
            ),
        ] {
            assert_eq!(whole(source, told, settled), before, "{source}");
        }
        // An element, or a value, of its own is a change.
        for (source, told) in [
            (
                "`<p title='Who'>By <b>Ann</b></p><em>${n} files</em>`",
                &["Who", "By <b>Ann</b>", "${n} files"],
            ),
            (
                "`<p alt='Who'>By <b>Ann</b></p><i>${n} files</i>`",
                &["Who", "By <b>Ann</b>", "${n} files"],
            ),
        ] {
            assert_ne!(whole(source, told, &[]), before, "{source}");
        }
        assert_ne!(
            whole(
                "`<p title='Who'>By <b>Ann</b></p>${more}<i>${n} files</i>`",
                &["Who", "By <b>Ann</b>", "${n} files"],
                &[]
            ),
            before
        );
    }

    #[test]
    fn a_string_nobody_decided_about_is_told_of_by_what_was_decided_about_it() {
        let text = |source: &str, settled: &[&str], covered: &[&str]| {
            let parts = Parts {
                settled: all(source, settled),
                covered: all(source, covered),
                ..Parts::default()
            };
            texts(source, &[(DYNAMIC, source)], &parts).swap_remove(0)
        };
        let decided = "[intent('{$n}, {$by}', { n, by })]";
        let call = "intent('{$n}, {$by}', { n, by })";
        assert_eq!(text(decided, &[call], &[]).shown, "[⋯]");
        // Each string that is in a value of it since is a change, and another
        // one is another change.
        let one = "[intent('{$n}, {$by}', { n, by: by ?? 'Nobody' })]";
        let call = "intent('{$n}, {$by}', { n, by: by ?? 'Nobody' })";
        let one = text(one, &[call], &["'Nobody'"]);
        assert_eq!(one.shown, "[⋯('Nobody')]");
        let two = "[intent('{$n}, {$by}', { n: `No ${'files'}`, by: by ?? 'Nobody' })]";
        let call = "intent('{$n}, {$by}', { n: `No ${'files'}`, by: by ?? 'Nobody' })";
        let two = text(two, &[call], &["`No ${'files'}`", "'files'", "'Nobody'"]);
        assert_eq!(two.shown, "[⋯(`No ${'files'}`, 'Nobody')]");
        let keys = [
            &text(decided, &["intent('{$n}, {$by}', { n, by })"], &[]),
            &one,
            &two,
        ];
        let keys: BTreeSet<&Key> = keys.into_iter().map(|text| &text.key).collect();
        assert_eq!(keys.len(), 3);
        // A string that stands in no such part is a part of the text as it is.
        assert_eq!(text("[a, 'Name']", &[], &["'Name'"]).shown, "[a, 'Name']");
    }

    #[test]
    fn a_string_in_a_part_that_is_told_of_is_of_that_part() {
        let source = "[intent('{$a}', { a: show('Name'), b: 'Other' }), noIntent('Acme', 'x')]";
        let parts = Parts {
            settled: all(
                source,
                &[
                    "intent('{$a}', { a: show('Name'), b: 'Other' })",
                    "noIntent('Acme', 'x')",
                ],
            ),
            covered: all(source, &["'Name'", "'Other'"]),
            ..Parts::default()
        };
        let told = [(DYNAMIC, source), (UNFOLLOWED, "show('Name')")];
        let texts = texts(source, &told, &parts);
        let shown: Vec<&str> = texts.iter().map(|text| text.shown.as_str()).collect();
        assert_eq!(shown, ["[⋯('Other'), ⋯]", "show('Name')"]);
        // Nor is it of the text that part stands in itself.
        let source = "[show('Name'), a]";
        let parts = Parts {
            covered: all(source, &["'Name'"]),
            ..Parts::default()
        };
        let told = [(DYNAMIC, source), (UNFOLLOWED, "show('Name')")];
        let texts = self::texts(source, &told, &parts);
        let shown: Vec<&str> = texts.iter().map(|text| text.shown.as_str()).collect();
        assert_eq!(shown, ["[⋯, a]", "show('Name')"]);
    }

    #[test]
    fn a_comment_is_no_part_of_a_text() {
        let text = |source: &str, settled: &[&str], comments: &[&str]| {
            let parts = Parts {
                settled: all(source, settled),
                comments: all(source, comments),
                ..Parts::default()
            };
            texts(source, &[(DYNAMIC, source)], &parts).swap_remove(0)
        };
        let before = text("[a, 'Acme', 'Copied']", &[], &[]);
        let note = "/* @intlify {\"noIntent\": \"A name\"} */";
        for (source, settled, comments) in [
            (
                "[a, // Who made it.\n  'Acme', /* More */ 'Copied']".to_owned(),
                &[][..],
                &["// Who made it.", "/* More */"][..],
            ),
            (format!("[a, {note} 'Acme', 'Copied']"), &[], &[note]),
        ] {
            assert_eq!(text(&source, settled, comments).key, before.key, "{source}");
        }
        // One between two words keeps them apart, as the record shows them.
        assert_eq!(
            text("new/* a */Text(a)", &[], &["/* a */"]).shown,
            "new Text(a)"
        );
        // And what is in a comment is nothing that was decided about.
        let source = "[a, /* intent('B') */ c]";
        let text = text(source, &["intent('B')"], &["/* intent('B') */"]);
        assert_eq!(text.shown, "[a, c]");
    }

    #[test]
    fn two_diagnostics_about_one_text_each_have_it_whole() {
        let told = [(UNFOLLOWED, "'Save'"), (UNDECIDED, "'Save'")];
        assert_eq!(
            shown("alert('Save')", &told, &["'Save'"]),
            ["'Save'", "'Save'"]
        );
    }

    #[test]
    fn what_a_place_is_in_does_not_change_its_text() {
        // The first ends where the second does, and the third starts there.
        let source = "a(b('One'), 'Two')";
        let told = [(UNDECIDED, "'One'"), (UNDECIDED, "'Two'")];
        assert_eq!(shown(source, &told, &["b('One')"]), ["'One'", "'Two'"]);
    }

    #[test]
    fn a_diagnostic_no_author_may_put_off_is_no_place_and_no_part_of_one() {
        let source = "show(label('A'))";
        let told = [("metadata-misplaced", "'A'"), (DYNAMIC, "label('A')")];
        assert_eq!(shown(source, &told, &[]), ["label('A')"]);
    }

    #[test]
    fn the_places_of_a_source_are_in_its_order_with_what_holds_another_first() {
        let source = "one('A'); two('B')";
        let told: Vec<(&str, Option<Span>)> = vec![
            (UNDECIDED, Some(at(source, "'B'"))),
            (UNDECIDED, Some(at(source, "'A'"))),
            (DYNAMIC, Some(at(source, "two('B')"))),
        ];
        let order: Vec<usize> = of_source(source, &told, &Parts::default())
            .into_iter()
            .map(|(at, _)| at)
            .collect();
        assert_eq!(order, [1, 2, 0]);
    }

    #[test]
    fn a_diagnostic_about_no_part_of_a_source_is_no_place_to_put_off() {
        let told = [(DYNAMIC, None), (UNDECIDED, Some((4, 7)))];
        let places = of_source("one('A')", &told, &Parts::default());
        assert_eq!(places, [(1, self::places(&[(UNDECIDED, "'A'")]).remove(0))]);
    }

    #[test]
    fn a_long_text_is_told_from_another_that_starts_as_it_does() {
        let long = |last: &str| format!("'{}{last}'", "a ".repeat(200));
        let (one, other) = (Text::of(&long("b")), Text::of(&long("c")));
        assert_eq!(one.shown, other.shown);
        assert_eq!(one.shown.chars().count(), SHOWN + 1);
        assert!(one.shown.ends_with(" a…"), "{}", one.shown);
        assert_ne!(one.key, other.key);
        assert!(matches!(&one.key, Key::Digest(digest) if digest.starts_with("sha256:")));
        // And as it is however it is formatted.
        assert_eq!(Text::of(&long("b").replace(' ', "\n")).key, one.key);
    }

    #[test]
    fn a_text_is_compared_as_it_is_up_to_a_number_of_bytes() {
        let text = |bytes: usize| Text::of(&"a".repeat(bytes)).key;
        assert!(matches!(text(200), Key::Bare(_)));
        assert!(matches!(text(201), Key::Digest(_)));
        // Those of what is compared, and not of the blanks in it.
        let apart = Text::of(&"a ".repeat(200));
        assert!(matches!(apart.key, Key::Bare(_)));
        assert_eq!(apart.shown.len(), 399);
    }

    #[test]
    fn a_place_the_record_has_is_put_off_and_another_is_told_of() {
        let record = holding(&[(UNDECIDED, "'A'"), (UNDECIDED, "'A'"), (DYNAMIC, "b()")]);
        assert_eq!(
            answers(
                &record,
                &[(DYNAMIC, "b()"), (UNDECIDED, "'A'"), (UNDECIDED, "'C'")]
            ),
            [Answer::PutOff, Answer::PutOff, Answer::Told]
        );
    }

    #[test]
    fn each_place_is_told_of_where_there_are_more_than_the_record_has() {
        let record = holding(&[(UNDECIDED, "'A'"), (UNDECIDED, "'A'"), (UNDECIDED, "'B'")]);
        let a = (UNDECIDED, "'A'");
        let first = Answer::TooMany {
            there: 3,
            put_off: 2,
        };
        assert_eq!(
            answers(&record, &[a, (UNDECIDED, "'B'"), a, a]),
            [first, Answer::PutOff, Answer::Told, Answer::Told]
        );
    }

    #[test]
    fn a_place_of_another_file_is_told_of() {
        let record = holding(&[(UNDECIDED, "'A'")]);
        assert_eq!(
            record.answers("src/b.ts", &places(&[(UNDECIDED, "'A'")])),
            [Answer::Told]
        );
    }

    #[test]
    fn a_file_is_the_same_in_either_spelling_of_its_name() {
        let (composed, apart) = ("src/caf\u{e9}.ts", "src/cafe\u{301}.ts");
        let found = places(&[(UNDECIDED, "'A'")]);
        for (one, other) in [(composed, apart), (apart, composed)] {
            let mut record = Record::default();
            record.add(one, &found, |_| true);
            assert_eq!(record.answers(other, &found), [Answer::PutOff]);
            assert_eq!(record.paths().collect::<Vec<_>>(), [composed]);
        }
    }

    #[test]
    fn a_place_told_of_by_another_code_since_is_put_off() {
        let record = holding(&[(UNDECIDED, "'A'"), (UNDECIDED, "'A'")]);
        // One of the two, and both.
        for now in [
            [(UNDECIDED, "'A'"), (UNFOLLOWED, "'A'")],
            [(UNFOLLOWED, "'A'"), (DYNAMIC, "'A'")],
        ] {
            assert_eq!(answers(&record, &now), [Answer::PutOff; 2]);
        }
    }

    #[test]
    fn a_place_that_is_put_off_answers_for_one_other_alone() {
        let record = holding(&[(UNDECIDED, "'A'")]);
        // Each would be it, and the first by its code is.
        let now = [(UNFOLLOWED, "'A'"), (DYNAMIC, "'A'")];
        assert_eq!(answers(&record, &now), [Answer::Told, Answer::PutOff]);
    }

    #[test]
    fn a_code_with_more_places_than_are_left_for_it_has_each_told_of() {
        let record = holding(&[(UNDECIDED, "'A'"), (UNDECIDED, "'A'")]);
        let now = [(UNDECIDED, "'A'"), (UNFOLLOWED, "'A'"), (UNFOLLOWED, "'A'")];
        let first = Answer::TooMany {
            there: 2,
            put_off: 1,
        };
        assert_eq!(
            answers(&record, &now),
            [Answer::PutOff, first, Answer::Told]
        );
    }

    #[test]
    fn the_places_of_a_file_are_added_in_their_order() {
        let record = holding(&[(UNDECIDED, "'B'"), (DYNAMIC, "a()"), (UNDECIDED, "'B'")]);
        assert_eq!(
            lines(&record),
            [
                r#"{"path":"src/a.ts","kind":"text-undecided","text":"'B'","count":2}"#,
                r#"{"path":"src/a.ts","kind":"sink-value-dynamic","text":"a()"}"#,
            ]
        );
        assert_eq!(held(&record), 3);
    }

    #[test]
    fn what_is_added_is_counted_by_its_code() {
        let mut record = holding(&[(UNDECIDED, "'A'")]);
        let found = [
            (UNDECIDED, "'A'"),
            (UNDECIDED, "'A'"),
            (UNDECIDED, "'B'"),
            (DYNAMIC, "a()"),
        ];
        let added = record.add("src/a.ts", &places(&found), |_| true);
        assert_eq!(
            added,
            BTreeMap::from([(UNDECIDED.to_owned(), 2), (DYNAMIC.to_owned(), 1)])
        );
        assert_eq!(answers(&record, &found), [Answer::PutOff; 4]);
    }

    #[test]
    fn adding_the_same_places_again_changes_nothing() {
        let found = [(UNDECIDED, "'A'"), (DYNAMIC, "a()"), (UNDECIDED, "'A'")];
        let mut record = holding(&found);
        let before = record.clone();
        assert!(record.add("src/a.ts", &places(&found), |_| true).is_empty());
        // Nor does it take out what is gone.
        assert!(record
            .add("src/a.ts", &places(&found[..1]), |_| true)
            .is_empty());
        assert!(record.add("src/b.ts", &[], |_| true).is_empty());
        assert_eq!(record, before);
    }

    #[test]
    fn a_new_place_is_added_below_the_one_before_it_and_no_line_moves() {
        let mut record = holding(&[(UNDECIDED, "'C'"), (UNDECIDED, "'A'"), (UNDECIDED, "'E'")]);
        // The places are in another order now, and one of them is gone.
        let now = ["'A'", "'B'", "'C'", "'D'"].map(|text| (UNDECIDED, text));
        record.add("src/a.ts", &places(&now), |_| true);
        let texts: Vec<&str> = record.files["src/a.ts"]
            .iter()
            .map(|item| item.text.shown.as_str())
            .collect();
        assert_eq!(texts, ["'C'", "'A'", "'B'", "'D'", "'E'"]);
    }

    #[test]
    fn a_place_takes_each_other_of_its_text_and_code_with_it() {
        // Of two that read the same, the configuration may have one alone told
        // of. Counted by itself, one written later would be taken for it.
        let found = [(UNDECIDED, "'A'"), (DYNAMIC, "'A'"), (UNDECIDED, "\"A\"")];
        let mut there = places(&found);
        there[2].behind = Some(1);
        let mut record = Record::default();
        let added = record.add("src/a.ts", &there, |place| place.behind.is_some());
        assert_eq!(added, BTreeMap::from([(UNDECIDED.to_owned(), 2)]));
        assert_eq!(
            answers(&record, &found),
            [Answer::PutOff, Answer::Told, Answer::PutOff]
        );
    }

    #[test]
    fn only_the_places_that_are_named_are_added() {
        let mut record = Record::default();
        let found = [(UNDECIDED, "'A'"), (DYNAMIC, "a()"), (UNDECIDED, "'B'")];
        let added = record.add("src/a.ts", &places(&found), |place| place.kind == DYNAMIC);
        assert_eq!(added, BTreeMap::from([(DYNAMIC.to_owned(), 1)]));
        assert_eq!(
            answers(&record, &found),
            [Answer::Told, Answer::PutOff, Answer::Told]
        );
        // A place of the code that is named is not taken for one that is not.
        let both = [(UNDECIDED, "'A'"), (UNFOLLOWED, "'A'")];
        let mut record = holding(&both[..1]);
        record.add("src/a.ts", &places(&both), |place| place.kind == UNFOLLOWED);
        assert_eq!(answers(&record, &both), [Answer::PutOff; 2]);
        // And nothing is left of a file with none.
        assert!(record
            .add("src/b.ts", &places(&found), |_| false)
            .is_empty());
        assert_eq!(record.paths().collect::<Vec<_>>(), ["src/a.ts"]);
    }

    #[test]
    fn a_place_told_of_by_another_code_since_is_not_added_again() {
        let mut record = holding(&[(UNDECIDED, "'A'"), (UNDECIDED, "'A'")]);
        let now = [(UNFOLLOWED, "'A'"); 3];
        let added = record.add("src/a.ts", &places(&now), |_| true);
        assert_eq!(added, BTreeMap::from([(UNFOLLOWED.to_owned(), 1)]));
        assert_eq!(answers(&record, &now), [Answer::PutOff; 3]);
    }

    #[test]
    fn an_update_takes_out_what_is_gone_and_no_other_line_moves() {
        let record = holding(&[
            (UNDECIDED, "'C'"),
            (UNDECIDED, "'A'"),
            (UNDECIDED, "'A'"),
            (UNDECIDED, "'A'"),
            (DYNAMIC, "b()"),
        ]);
        let now = [(DYNAMIC, "b()"), (UNDECIDED, "'A'"), (UNDECIDED, "'A'")];
        assert_eq!(
            renewed_to(&record, &now),
            (
                vec![
                    r#"{"path":"src/a.ts","kind":"text-undecided","text":"'A'","count":2}"#
                        .to_owned(),
                    r#"{"path":"src/a.ts","kind":"sink-value-dynamic","text":"b()"}"#.to_owned(),
                ],
                gone(&[(UNDECIDED, "'C'", 1), (UNDECIDED, "'A'", 1)])
            )
        );
    }

    #[test]
    fn an_update_adds_nothing_that_is_new() {
        let record = holding(&[(UNDECIDED, "'A'")]);
        let now = [(UNDECIDED, "'A'"), (UNDECIDED, "'A'"), (DYNAMIC, "b()")];
        assert_eq!(renewed_to(&record, &now), (lines(&record), Vec::new()));
    }

    #[test]
    fn an_update_takes_out_a_file_that_is_gone() {
        let mut record = holding(&[(UNDECIDED, "'A'"), (UNDECIDED, "'A'")]);
        record.add("src/b.ts", &places(&[(UNDECIDED, "'A'")]), |_| true);
        let there = Some(places(&[(UNDECIDED, "'A'")]));
        let found = Found::from([("src/b.ts".to_owned(), there)]);
        let renewed = record.renewed(&found);
        assert_eq!(renewed.gone, gone(&[(UNDECIDED, "'A'", 2)]));
        assert_eq!(renewed.record.paths().collect::<Vec<_>>(), ["src/b.ts"]);
        let renewed = record.renewed(&Found::new());
        assert_eq!(places_of(&renewed.gone), 3);
        assert_eq!(renewed.record, Record::default());
    }

    #[test]
    fn an_update_keeps_the_places_of_a_file_that_cannot_be_read() {
        let mut record = holding(&[(UNDECIDED, "'A'"), (UNDECIDED, "'A'"), (DYNAMIC, "a()")]);
        record.add("src/b.ts", &places(&[(UNDECIDED, "'B'")]), |_| true);
        let found = Found::from([
            ("src/a.ts".to_owned(), None),
            ("src/b.ts".to_owned(), Some(Vec::new())),
        ]);
        let Renewed {
            record: renewed,
            unread,
            gone: lost,
        } = record.renewed(&found);
        assert_eq!(unread, gone(&[(UNDECIDED, "'A'", 2), (DYNAMIC, "a()", 1)]));
        assert_eq!(renewed.paths().collect::<Vec<_>>(), ["src/a.ts"]);
        assert_eq!(renewed.at("src/a.ts"), record.at("src/a.ts"));
        // One that can be read and has none of them is another thing.
        assert_eq!(places_of(&lost), 1);
        assert_eq!(lost[0].path, "src/b.ts");
    }

    #[test]
    fn an_update_names_a_place_by_the_code_that_tells_of_it_now() {
        let record = holding(&[
            (UNDECIDED, "'A'"),
            (UNDECIDED, "'A'"),
            (UNDECIDED, "'A'"),
            (DYNAMIC, "b()"),
        ]);
        let now = [(UNFOLLOWED, "'A'"), (UNDECIDED, "'A'"), (DYNAMIC, "b()")];
        let (lines, lost) = renewed_to(&record, &now);
        assert_eq!(
            lines,
            [
                r#"{"path":"src/a.ts","kind":"text-undecided","text":"'A'"}"#,
                r#"{"path":"src/a.ts","kind":"text-unfollowed","text":"'A'"}"#,
                r#"{"path":"src/a.ts","kind":"sink-value-dynamic","text":"b()"}"#,
            ]
        );
        assert_eq!(lost, gone(&[(UNDECIDED, "'A'", 1)]));
        // Where each is told of by another code, none is gone.
        let record = holding(&[(UNDECIDED, "'A'"), (DYNAMIC, "b()")]);
        let (lines, lost) = renewed_to(&record, &[(UNFOLLOWED, "'A'"), (DYNAMIC, "b()")]);
        assert_eq!(
            lines[0],
            r#"{"path":"src/a.ts","kind":"text-unfollowed","text":"'A'"}"#
        );
        assert!(lost.is_empty());
    }

    #[test]
    fn a_text_that_two_codes_tell_of_has_one_line_of_each_after_an_update() {
        let record = holding(&[(UNDECIDED, "'A'"), (DYNAMIC, "b()"), (UNFOLLOWED, "'A'")]);
        let now = [(UNDECIDED, "'A'"), (DYNAMIC, "b()"), (UNFOLLOWED, "'A'")];
        assert_eq!(renewed_to(&record, &now), (lines(&record), Vec::new()));
        // One that a third code tells of by now is below the last of them.
        let now = [(DYNAMIC, "'A'"), (DYNAMIC, "b()"), (UNFOLLOWED, "'A'")];
        let (lines, lost) = renewed_to(&record, &now);
        assert_eq!(
            lines,
            [
                r#"{"path":"src/a.ts","kind":"sink-value-dynamic","text":"b()"}"#,
                r#"{"path":"src/a.ts","kind":"text-unfollowed","text":"'A'"}"#,
                r#"{"path":"src/a.ts","kind":"sink-value-dynamic","text":"'A'"}"#,
            ]
        );
        assert!(lost.is_empty());
    }

    #[test]
    fn what_is_gone_of_a_text_is_of_the_codes_there_are_fewer_places_of() {
        let record = holding(&[
            (UNDECIDED, "'A'"),
            (UNFOLLOWED, "'A'"),
            (UNFOLLOWED, "'A'"),
            (DYNAMIC, "'A'"),
        ]);
        for (now, lost) in [
            (
                &[(UNDECIDED, "'A'"), (DYNAMIC, "'A'")][..],
                &[(UNFOLLOWED, "'A'", 2)][..],
            ),
            (
                &[(UNFOLLOWED, "'A'"); 2],
                &[(UNDECIDED, "'A'", 1), (DYNAMIC, "'A'", 1)],
            ),
            // As many as before of another one leave fewer of the rest.
            (&[(DYNAMIC, "'A'"); 3], &[(UNDECIDED, "'A'", 1)]),
            (
                &[],
                &[
                    (UNDECIDED, "'A'", 1),
                    (UNFOLLOWED, "'A'", 2),
                    (DYNAMIC, "'A'", 1),
                ],
            ),
        ] {
            assert_eq!(renewed_to(&record, now).1, gone(lost), "{now:?}");
        }
    }

    #[test]
    fn a_record_is_read_as_it_was_written() {
        let long = format!("'{}'", "long ".repeat(100));
        let mut record = holding(&[
            (UNDECIDED, "'A'"),
            (UNDECIDED, "'A'"),
            (DYNAMIC, "say(\"it's\", `${a}…\\n`)"),
            (UNDECIDED, &long),
        ]);
        record.add(
            "src/保存 [id].ts",
            &places(&[(UNDECIDED, "'保存'")]),
            |_| true,
        );
        let text = record.to_string();
        assert_eq!(Record::of(&text), Ok(record));
        assert_eq!(
            text.lines().next(),
            Some(r#"{"format":"intlify-deferred","revision":"0"}"#)
        );
        assert!(text.ends_with("}\n"));
        assert!(text.contains("'保存'"), "{text}");
    }

    #[test]
    fn a_record_that_a_merge_or_a_formatter_left_is_read() {
        let head = r#"{"format":"intlify-deferred","revision":"0"}"#;
        let one = r#"{"path":"src/a.ts","kind":"text-undecided","text":"'A'"}"#;
        let two = r#"{"path":"src/a.ts","kind":"text-undecided","text":"'A'","count":2}"#;
        let other = r#"{"path":"src/b.ts","kind":"text-undecided","text":"'B'"}"#;
        let expected = {
            let mut record = holding(&[(UNDECIDED, "'A'"), (UNDECIDED, "'A'")]);
            record.add("src/b.ts", &places(&[(UNDECIDED, "'B'")]), |_| true);
            record
        };
        let spaced =
            r#"{ "kind": "text-undecided", "count": 2, "path": "src/a.ts", "text": "\"A\"" }"#;
        for text in [
            // The lines of both sides, which each had the first one.
            format!("{head}\n{head}\n{one}\n{two}\n{other}\n"),
            format!("{head}\n{two}\n{other}\n{one}\n"),
            // In another order.
            format!("{head}\n{other}\n{two}\n"),
            // Other line ends, and none at the end.
            format!("{head}\r\n{two}\r\n{other}\r\n"),
            format!("{head}\n{two}\n{other}"),
            // Blank lines and blanks.
            format!("\n{head}\n\n{spaced}\n  \n{other}\n\n"),
            // The mark an editor puts first.
            format!("\u{feff}{head}\n{two}\n{other}\n"),
        ] {
            let read = Record::of(&text).unwrap();
            assert_eq!(held(&read), held(&expected), "{text}");
            assert!(read.paths().eq(expected.paths()), "{text}");
            let now = [(UNDECIDED, "'A'"), (UNDECIDED, "'A'")];
            assert_eq!(answers(&read, &now), [Answer::PutOff; 2], "{text}");
        }
    }

    #[test]
    fn a_line_that_is_none_of_a_record_is_refused_with_its_number() {
        let head = r#"{"format":"intlify-deferred","revision":"0"}"#;
        let item = r#"{"path":"src/a.ts","kind":"text-undecided","text":"'A'"}"#;
        let refused = |lines: &[&str]| Record::of(&lines.join("\n")).unwrap_err();
        for mark in ["<<<<<<< HEAD", "||||||| base", "=======", ">>>>>>> other"] {
            assert_eq!(refused(&[head, item, mark]), (3, LineProblem::Merge));
        }
        assert_eq!(
            refused(&["", r#"{"format":"intlify-deferred","revision":"1"}"#, item]),
            (2, LineProblem::Revision("\"1\"".to_owned()))
        );
        assert_eq!(refused(&[item, head]), (1, LineProblem::Headless));
        // A file that something else than Intlify made over, or made.
        for lines in [
            &["{", "  \"format\": \"intlify-deferred\","][..],
            &["[", head],
            &["", "version https://git-lfs.github.com/spec/v1"],
            &["{}", head, item],
        ] {
            let at = 1 + usize::from(lines[0].is_empty());
            assert_eq!(refused(lines), (at, LineProblem::Foreign), "{lines:?}");
        }
        for line in [
            "not JSON",
            "[]",
            "1",
            "{}",
            r#"{"format":"another","revision":"0"}"#,
            r#"{"path":"src/a.ts","kind":"text-undecided"}"#,
            r#"{"path":"src/a.ts","text":"'A'"}"#,
            r#"{"kind":"text-undecided","text":"'A'"}"#,
            r#"{"path":1,"kind":"text-undecided","text":"'A'"}"#,
            r#"{"path":"","kind":"text-undecided","text":"'A'"}"#,
            r#"{"path":"src/\u001b[31ma.ts","kind":"text-undecided","text":"'A'"}"#,
            r#"{"path":"src/a.ts\nb.ts","kind":"text-undecided","text":"'A'"}"#,
            r#"{"path":"src/a.ts","kind":"text-undecided","text":"'A'","count":0}"#,
            r#"{"path":"src/a.ts","kind":"text-undecided","text":"'A'","count":-1}"#,
            r#"{"path":"src/a.ts","kind":"text-undecided","text":"'A'","count":4294967296}"#,
            r#"{"path":"src/a.ts","kind":"text-undecided","text":"'A'","digest":1}"#,
        ] {
            assert_eq!(
                refused(&[head, item, line]),
                (3, LineProblem::NoPlace),
                "{line}"
            );
        }
    }

    #[test]
    fn a_text_of_a_code_that_is_not_known_stays_until_it_is_gone() {
        let head = r#"{"format":"intlify-deferred","revision":"0"}"#;
        let line = r#"{"path":"src/a.ts","kind":"a-code-of-later","text":"'A'"}"#;
        let record = Record::of(&format!("{head}\n{line}\n")).unwrap();
        assert_eq!(lines(&record), [line]);
        assert_eq!(answers(&record, &[(UNDECIDED, "'A'")]), [Answer::PutOff]);
        assert_eq!(
            renewed_to(&record, &[]),
            (Vec::new(), gone(&[("a-code-of-later", "'A'", 1)]))
        );
    }

    #[test]
    fn a_project_without_a_record_puts_nothing_off() {
        let root = tempfile::tempdir().unwrap();
        assert_eq!(Record::read(root.path()), Ok(Record::default()));
    }

    #[test]
    fn a_record_is_written_with_what_tells_git_how_to_merge_it() {
        let root = tempfile::tempdir().unwrap();
        let record = holding(&[(UNDECIDED, "'A'")]);
        let (none, root) = (Record::default(), root.path());
        assert_eq!(none.replaced_by(&record, root), Ok(true));
        assert_eq!(Record::read(root), Ok(record.clone()));
        let directory = root.join(".intlify/deferred");
        let names = || {
            let entries = fs::read_dir(&directory).unwrap();
            let mut names: Vec<_> = entries.map(|entry| entry.unwrap().file_name()).collect();
            names.sort();
            names
        };
        assert_eq!(names(), [".gitattributes", "places.jsonl"]);
        let attributes = directory.join(".gitattributes");
        assert_eq!(
            fs::read_to_string(&attributes).unwrap(),
            "places.jsonl text eol=lf merge=union -filter\n"
        );
        // One that the author changed stays as it is.
        fs::write(&attributes, "places.jsonl text eol=lf\n").unwrap();
        assert_eq!(record.replaced_by(&none, root), Ok(true));
        assert_eq!(
            fs::read_to_string(&attributes).unwrap(),
            "places.jsonl text eol=lf\n"
        );
        // One that is left with no place says so.
        assert_eq!(Record::read(root), Ok(none));
        let text = fs::read_to_string(root.join(RECORD)).unwrap();
        assert_eq!(
            text,
            "{\"format\":\"intlify-deferred\",\"revision\":\"0\"}\n"
        );
        assert_eq!(names(), [".gitattributes", "places.jsonl"]);
    }

    #[test]
    fn a_record_that_another_command_wrote_since_stays_as_that_left_it() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let none = Record::default();
        let (ours, theirs) = (
            holding(&[(UNDECIDED, "'A'")]),
            holding(&[(UNDECIDED, "'B'")]),
        );
        assert_eq!(none.replaced_by(&theirs, root), Ok(true));
        assert_eq!(none.replaced_by(&ours, root), Ok(false));
        assert_eq!(Record::read(root), Ok(theirs.clone()));
        assert_eq!(theirs.replaced_by(&ours, root), Ok(true));
        assert_eq!(Record::read(root), Ok(ours.clone()));
        // Nor is one written over that cannot be read.
        fs::write(root.join(RECORD), "=======\n").unwrap();
        assert_eq!(
            ours.replaced_by(&theirs, root),
            Err(RecordFailure::Line(
                root.join(RECORD),
                1,
                LineProblem::Merge
            ))
        );
        let text = fs::read_to_string(root.join(RECORD)).unwrap();
        assert_eq!(text, "=======\n");
    }

    #[test]
    fn a_record_that_another_command_goes_on_writing_is_not_written() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let directory = root.join(".intlify/deferred");
        fs::create_dir_all(&directory).unwrap();
        let (none, record) = (Record::default(), holding(&[(UNDECIDED, "'A'")]));
        let other = Lock::take(&directory).unwrap().unwrap();
        assert_eq!(
            none.replaced_by(&record, root),
            Err(RecordFailure::InUse(root.join(RECORD)))
        );
        assert_eq!(Record::read(root), Ok(none.clone()));
        drop(other);
        assert_eq!(none.replaced_by(&record, root), Ok(true));
    }

    #[test]
    fn a_record_that_cannot_be_written_says_why() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        // A file is where its directory would be.
        fs::create_dir(root.join(".intlify")).unwrap();
        fs::write(root.join(".intlify/deferred"), "").unwrap();
        let failure = Record::default().replaced_by(&holding(&[(UNDECIDED, "'A'")]), root);
        assert!(
            matches!(&failure, Err(RecordFailure::Unwritten(path, _)) if *path == root.join(RECORD)),
            "{failure:?}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn what_tells_git_how_to_merge_the_record_is_left_as_its_author_has_it() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let attributes = root.join(".intlify/deferred/.gitattributes");
        fs::create_dir_all(attributes.parent().unwrap()).unwrap();
        // Writing to the first would fail, and to the second make a file.
        for to in ["gone/attributes", "attributes"] {
            std::os::unix::fs::symlink(to, &attributes).unwrap();
            let (read, record) = (Record::read(root).unwrap(), holding(&[(UNDECIDED, to)]));
            assert_eq!(read.replaced_by(&record, root), Ok(true), "{to}");
            assert!(!attributes.exists());
            fs::remove_file(&attributes).unwrap();
        }
        fs::write(&attributes, "* text\n").unwrap();
        let read = Record::read(root).unwrap();
        assert_eq!(read.replaced_by(&Record::default(), root), Ok(true));
        assert_eq!(fs::read_to_string(&attributes).unwrap(), "* text\n");
    }

    #[cfg(unix)]
    #[test]
    fn a_record_that_is_a_link_is_written_where_it_leads() {
        let root = tempfile::tempdir().unwrap();
        let elsewhere = root.path().join("elsewhere.jsonl");
        let place = root.path().join(RECORD);
        fs::create_dir_all(place.parent().unwrap()).unwrap();
        fs::write(&elsewhere, "").unwrap();
        std::os::unix::fs::symlink(&elsewhere, &place).unwrap();
        let record = holding(&[(UNDECIDED, "'A'")]);
        let is_written = Record::default().replaced_by(&record, root.path());
        assert_eq!(is_written, Ok(true));
        assert!(fs::symlink_metadata(&place).unwrap().is_symlink());
        assert_eq!(fs::read_to_string(&elsewhere).unwrap(), record.to_string());
    }

    #[cfg(unix)]
    #[test]
    fn a_record_that_is_a_link_to_nothing_is_not_written_over() {
        let root = tempfile::tempdir().unwrap();
        let place = root.path().join(RECORD);
        fs::create_dir_all(place.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink("gone.jsonl", &place).unwrap();
        let nowhere = RecordFailure::Nowhere(place.clone());
        assert_eq!(Record::read(root.path()), Err(nowhere.clone()));
        let record = holding(&[(UNDECIDED, "'A'")]);
        let is_written = Record::default().replaced_by(&record, root.path());
        assert_eq!(is_written, Err(nowhere));
        assert!(fs::symlink_metadata(&place).unwrap().is_symlink());
        assert!(!place.exists());
        // So may each directory be that it is in.
        for directory in place.ancestors().skip(1).take(2) {
            fs::remove_dir_all(directory).unwrap();
            std::os::unix::fs::symlink("gone", directory).unwrap();
            let nowhere = RecordFailure::Nowhere(directory.to_owned());
            assert_eq!(Record::read(root.path()), Err(nowhere));
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_record_may_be_in_a_directory_that_a_link_leads_to() {
        let project = tempfile::tempdir().unwrap();
        let (root, elsewhere) = (project.path().join("app"), project.path().join("shared"));
        fs::create_dir_all(root.join(".intlify")).unwrap();
        fs::create_dir(&elsewhere).unwrap();
        let directory = root.join(".intlify/deferred");
        std::os::unix::fs::symlink(&elsewhere, &directory).unwrap();
        // None is there yet.
        assert_eq!(Record::read(&root), Ok(Record::default()));
        let record = holding(&[(UNDECIDED, "'A'")]);
        assert_eq!(Record::default().replaced_by(&record, &root), Ok(true));
        assert!(directory.is_symlink());
        let written = fs::read_to_string(elsewhere.join("places.jsonl")).unwrap();
        assert_eq!(written, record.to_string());
        // So may the project be that it is of.
        let link = project.path().join("link");
        std::os::unix::fs::symlink(&root, &link).unwrap();
        assert_eq!(Record::read(&link), Ok(record));
        fs::remove_file(elsewhere.join("places.jsonl")).unwrap();
        assert_eq!(Record::read(&link), Ok(Record::default()));
    }

    #[test]
    fn a_record_that_cannot_be_read_says_why() {
        let root = tempfile::tempdir().unwrap();
        let place = root.path().join(RECORD);
        fs::create_dir_all(&place).unwrap();
        assert_eq!(
            Record::read(root.path()),
            Err(RecordFailure::NotAFile(place.clone()))
        );
        fs::remove_dir(&place).unwrap();
        fs::write(&place, "{}\n").unwrap();
        let failure = Record::read(root.path()).unwrap_err();
        let foreign = RecordFailure::Line(place.clone(), 1, LineProblem::Foreign);
        assert_eq!(failure, foreign);
        // One that is larger than any is not read at all.
        let file = fs::File::create(&place).unwrap();
        file.set_len(MOST_READ + 1).unwrap();
        let failure = Record::read(root.path()).unwrap_err();
        assert_eq!(failure, RecordFailure::TooLarge(place));
    }

    #[cfg(unix)]
    #[test]
    fn a_record_that_is_there_where_nobody_can_look_is_not_one_of_no_place() {
        let root = tempfile::tempdir().unwrap();
        // A file is where its directory would be.
        fs::create_dir(root.path().join(".intlify")).unwrap();
        fs::write(root.path().join(".intlify/deferred"), "").unwrap();
        let failure = Record::read(root.path()).unwrap_err();
        assert_eq!(
            failure,
            RecordFailure::Unread(root.path().join(RECORD), io::ErrorKind::NotADirectory)
        );
    }

    /// The codes that say of a place that it is a mistake, or that it cannot be
    /// read or made, so that it is to be fixed.
    const TO_FIX: &str = "\
        alias-chain annotation-bytes ast-nodes authoring-form-unsupported \
        authoring-identity-conflict authoring-identity-update-required \
        authoring-input-invalid authoring-metadata-invalid authoring-parameter-mismatch \
        authoring-resource-limit authoring-source-dynamic authoring-source-locale-invalid \
        authoring-source-locale-missing authoring-surface-class-invalid \
        conditional-selection declaration-alias declaration-read element-accessor \
        element-key element-prototype element-spread elements-opaque elements-written \
        exclusion-arguments exclusion-reason-dynamic exclusion-reason-empty \
        exclusion-reason-missing exclusions explicit-forms-nested host-syntax-invalid \
        import-attributes import-form-unsupported input-segments intent-arguments \
        intent-nodes-arguments intrinsic-use-unsupported legacy-escape \
        markup-element-missing markup-not-assembled markup-unnested message-dynamic \
        message-repeated metadata-comment-form metadata-json-malformed \
        metadata-keeps-message metadata-keeps-nothing metadata-member-duplicate \
        metadata-member-unknown metadata-misplaced metadata-not-object metadata-repeated \
        metadata-target-absent metadata-target-ambiguous metadata-target-reference \
        metadata-value-empty metadata-value-invalid metadata-value-not-string \
        module-reference module-unread namespace-read occurrence-owner-foreign \
        occurrence-role-invalid page-unread parameter-accessor parameter-bindings \
        parameter-duplicate parameter-extra parameter-key parameter-missing \
        parameter-prototype parameter-spread parameters-opaque proof-steps references \
        sink-descriptor source-locale-absent source-locale-rejected surface-class-absent \
        surface-class-unknown surrogate-escape table-stored table-written \
        template-escape-invalid template-substitution text-kept-elsewhere \
        text-undecided-rest top-level-declaration top-level-statement total-bytes tracked-origins unit-bytes \
        unit-not-text units unrepresentable-scalar usage-profile-unregistered \
        value-preformatted";

    #[test]
    fn each_code_is_one_to_fix_or_one_that_can_be_put_off() {
        let known = crate::diagnostics::explanations().into_iter();
        let known: BTreeSet<&str> = known.map(|explained| explained.code).collect();
        let to_fix: BTreeSet<&str> = TO_FIX.split_whitespace().collect();
        let off: BTreeSet<&str> = DEFERRABLE.into_iter().collect();
        assert!(to_fix.is_disjoint(&off));
        assert_eq!(
            known,
            &to_fix | &off,
            "say of a new code whether its author may put it off, in one of the two"
        );
    }

    #[test]
    fn the_document_names_each_code_that_can_be_put_off() {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packages/intlify/docs/commands.md");
        let document = fs::read_to_string(path).unwrap();
        let (_, part) = document
            .split_once("\n## Places that are put off\n")
            .unwrap();
        let (_, table) = part.split_once("| What they are about | Codes |").unwrap();
        let rows = table
            .lines()
            .skip(2)
            .take_while(|line| line.starts_with('|'));
        let codes = rows.flat_map(|row| row.split('`').skip(1).step_by(2));
        assert_eq!(
            codes.collect::<BTreeSet<_>>(),
            DEFERRABLE.into_iter().collect()
        );
    }

    #[test]
    fn a_failure_says_which_file_and_what_of_it() {
        let path = || PathBuf::from("a/places.jsonl");
        for (failure, said) in [
            (
                RecordFailure::Unread(path(), io::ErrorKind::PermissionDenied),
                "cannot read a/places.jsonl: permission denied",
            ),
            (
                RecordFailure::Unwritten(path(), io::ErrorKind::PermissionDenied),
                "cannot write a/places.jsonl: permission denied",
            ),
            (
                RecordFailure::InUse(path()),
                "another command goes on writing a/places.jsonl",
            ),
            (
                RecordFailure::NotAFile(path()),
                "a/places.jsonl is not a regular file",
            ),
            (
                RecordFailure::Nowhere(path()),
                "a/places.jsonl is a link that leads nowhere",
            ),
            (
                RecordFailure::TooLarge(path()),
                "a/places.jsonl is larger than 256 MiB",
            ),
            (
                RecordFailure::Line(path(), 3, LineProblem::Merge),
                "line 3 of a/places.jsonl is a mark that a merge left",
            ),
            (
                RecordFailure::Line(path(), 1, LineProblem::Revision("\"1\"".to_owned())),
                "line 1 of a/places.jsonl names the revision \"1\", which this version of \
                 Intlify does not read",
            ),
            (
                RecordFailure::Line(path(), 2, LineProblem::Headless),
                "line 2 of a/places.jsonl is before the one that names the format",
            ),
            (
                RecordFailure::Line(path(), 1, LineProblem::Foreign),
                "line 1 of a/places.jsonl does not name the format",
            ),
            (
                RecordFailure::Line(path(), 9, LineProblem::NoPlace),
                "line 9 of a/places.jsonl holds no place",
            ),
        ] {
            assert_eq!(failure.to_string(), said);
        }
    }

    #[test]
    fn a_line_that_is_none_of_a_record_is_mended_by_what_made_it_so() {
        let back = "put the file back as it was, such as from version control";
        for (problem, fix) in [
            (
                LineProblem::Merge,
                "take out each mark the merge left, and keep the lines between them".to_owned(),
            ),
            (
                LineProblem::Revision("\"1\"".to_owned()),
                "use the version of Intlify that wrote it".to_owned(),
            ),
            (
                LineProblem::Headless,
                r#"put {"format":"intlify-deferred","revision":"0"} on its first line"#.to_owned(),
            ),
            (
                LineProblem::Foreign,
                format!("{back}, or remove it, so that no place is deferred any more"),
            ),
            (
                LineProblem::NoPlace,
                format!("{back}, or take that line out, so that its place is deferred no more"),
            ),
        ] {
            let failure = RecordFailure::Line(PathBuf::from("a"), 1, problem);
            assert_eq!(failure.fix(), Some(fix));
        }
        // The words of each other failure say what to do about it.
        let failure = RecordFailure::NotAFile(PathBuf::from("a"));
        assert_eq!(failure.fix(), None);
    }

    #[test]
    fn a_link_to_nothing_is_mended_by_what_it_led_to() {
        let fix = "put back what it leads to, or remove the link, so that no place is deferred \
                   any more";
        let failure = RecordFailure::Nowhere(PathBuf::from("a"));
        assert_eq!(failure.fix().as_deref(), Some(fix));
    }
}
