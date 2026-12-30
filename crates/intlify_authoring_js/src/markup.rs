// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! What a reader sees of markup, as HTML reads it: of a page, which a build
//! serves as it is, or of what the code writes into one.
//!
//! What a reader sees is the text of each element, a title among them, and
//! the value of each attribute a reader is told: the attributes HTML lists
//! as translatable, such as `alt`, `placeholder` and `title`, and the `aria-`
//! attributes that hold text, such as `aria-label`. What `<script>` and
//! `<style>` hold is not text a reader sees, nor are comments, nor is a run
//! without a letter, such as `×` or `&copy; 2024`, its character references
//! read as what they write. An element marked `translate="no"`, its own
//! attributes, and what it holds unless an element in it says
//! `translate="yes"`, keep their text as written on purpose. Markup is read
//! as HTML reads it where that decides which element holds a run: what
//! `<title>` and `<textarea>` hold is text, a `/>` ends no element that has
//! content, but for one of a picture or a formula, and an element whose end
//! tag is left out ends where HTML ends it, such as a `p` before a `div` or an
//! `li` before the next.
//!
//! Markup the code writes may have values in it, each of which stands in the
//! markup read as one character that is no letter: in a text, in an
//! attribute, or as the name of an element.

use std::collections::HashMap;
use std::ops::Range;

mod references;
pub(crate) mod written;

use references::{LEGACY, NAMED};

/// The character that stands for a value in markup the code writes.
pub(crate) const VALUE: char = '\u{fffc}';

/// The elements without content, which have no end tag.
const VOID: [&str; 14] = [
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

/// The elements whose content is not text a reader sees.
const RAW: [&str; 2] = ["script", "style"];

/// The elements whose content is text, which holds no element.
const RCDATA: [&str; 2] = ["textarea", "title"];

/// The elements of a picture or a formula, SVG or `MathML`, that hold HTML.
const HOLDS_HTML: [&str; 8] = [
    "annotation-xml",
    "desc",
    "foreignobject",
    "mi",
    "mn",
    "mo",
    "ms",
    "mtext",
];

/// The elements whose start tag ends an open `p`, as HTML reads it.
const CLOSES_P: [&str; 41] = [
    "address",
    "article",
    "aside",
    "blockquote",
    "center",
    "dd",
    "details",
    "dialog",
    "dir",
    "div",
    "dl",
    "dt",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hgroup",
    "hr",
    "li",
    "listing",
    "main",
    "menu",
    "nav",
    "ol",
    "p",
    "plaintext",
    "pre",
    "search",
    "section",
    "summary",
    "table",
    "ul",
    "xmp",
];

/// The elements past which a block's start tag does not end an open `p`:
/// those that bound the scope of a button in HTML.
const BUTTON_SCOPE: [&str; 10] = [
    "applet", "button", "caption", "html", "marquee", "object", "table", "td", "template", "th",
];

/// The elements past which a new `li`, `dd`, or `dt` does not end an open
/// one: HTML's special elements that can hold others, but `address`, `div`,
/// and `p`.
const ITEM_SCOPE: [&str; 59] = [
    "applet",
    "article",
    "aside",
    "blockquote",
    "body",
    "button",
    "caption",
    "center",
    "colgroup",
    "dd",
    "details",
    "dir",
    "dl",
    "dt",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "frameset",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "head",
    "header",
    "hgroup",
    "html",
    "iframe",
    "li",
    "listing",
    "main",
    "marquee",
    "menu",
    "nav",
    "noembed",
    "noframes",
    "noscript",
    "object",
    "ol",
    "plaintext",
    "pre",
    "search",
    "section",
    "select",
    "summary",
    "table",
    "tbody",
    "td",
    "template",
    "tfoot",
    "th",
    "thead",
    "tr",
    "ul",
    "xmp",
    "ruby",
];

/// The elements that are a part of the text they are in, as a link in a
/// sentence is. What is on both sides of any other element is two texts.
const INLINE: [&str; 33] = [
    "a", "abbr", "b", "bdi", "bdo", "cite", "code", "data", "del", "dfn", "em", "font", "i", "ins",
    "kbd", "mark", "q", "s", "samp", "small", "span", "strong", "sub", "sup", "time", "u", "var",
    "wbr", "acronym", "big", "nobr", "strike", "tt",
];

/// What a page holds that a build shows or runs as it is written.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Held {
    /// Each run of text a reader sees that holds a letter, and each such
    /// value of an attribute a reader is told, in the order they are written.
    pub runs: Vec<Run>,
    /// Each module written in the page: where its `<script>` starts, and
    /// where what it holds does.
    pub modules: Vec<(usize, usize)>,
}

/// A run of text a reader sees, or the value of an attribute a reader is
/// told.
#[derive(Debug, PartialEq, Eq)]
pub struct Run {
    /// The byte offset of its first character other than white space.
    pub at: usize,
    /// The text as a place shows it, its white space collapsed: as the page
    /// writes it, or the value of an attribute as a reader is told it.
    pub text: String,
    /// The text as the page holds it, each character reference read as what
    /// it writes.
    pub read: String,
    /// Whether its element, or one it is in, is marked `translate="no"`.
    pub kept: bool,
    /// Whether it is all the text that its element holds, a title aside, or
    /// the value of an attribute, rather than a part of a text.
    pub whole: bool,
}

/// What the page `source` holds that is shown or run as it is written.
#[must_use]
pub fn held_in(source: &str) -> Held {
    let Markup {
        pieces,
        modules,
        around,
        ..
    } = read(source, &[]);
    let mut runs = Vec::new();
    // Which runs are the text of an element, each with the element.
    let mut texts = Vec::new();
    for Piece { range, kept, place } in pieces {
        let written = &source[range.clone()];
        let is_value = place == At::Attribute;
        let read = decoded(written, is_value);
        if !read.chars().any(char::is_alphabetic) {
            continue;
        }
        texts.extend(place.element().map(|element| (runs.len(), element)));
        runs.push(Run {
            at: range.start + space_before(written),
            text: collapsed(if is_value { &read } else { written }),
            read,
            kept,
            whole: true,
        });
    }
    for run in parts(&around, &texts) {
        runs[run].whole = false;
    }
    Held { runs, modules }
}

/// What markup holds, in the order it is written.
#[derive(Debug, Default)]
pub(crate) struct Markup {
    /// Each run of text between two tags, and each value of an attribute a
    /// reader is told, unless it is nothing but white space.
    pub(crate) pieces: Vec<Piece>,
    /// Each module written in it: where its `<script>` starts, and where what
    /// it holds does.
    modules: Vec<(usize, usize)>,
    /// The place of the element that each element is in, from the second on:
    /// the first is what holds all of the markup, which is in none.
    around: Vec<usize>,
    /// Where each element is, its tags with it, from the second on.
    elements: Vec<Range<usize>>,
    /// Each attribute a reader is not told, in order.
    untold: Vec<Attribute>,
}

/// A run of text, or the value of an attribute a reader is told.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Piece {
    /// Where it is, the white space around its text with it.
    pub(crate) range: Range<usize>,
    /// Whether its element, or one it is in, is marked `translate="no"`.
    pub(crate) kept: bool,
    pub(crate) place: At,
}

/// What a [`Piece`] is of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum At {
    /// The text of an element, which may hold others.
    Text {
        /// Which line of the markup it is in: two with no tag between them
        /// but those of inline elements are in one.
        line: usize,
        /// Its element, by its place among those of the markup.
        element: usize,
    },
    /// All of what an element holds that holds no other, a title or a
    /// `<textarea>`, with its place, but for a title, of the page or of a
    /// picture, which is told as an `alt` is, and not read with the text it is
    /// in.
    Alone(Option<usize>),
    /// The value of an attribute.
    Attribute,
}

impl At {
    /// The place of the element whose text it is.
    fn element(self) -> Option<usize> {
        match self {
            Self::Text { element, .. } => Some(element),
            Self::Alone(element) => element,
            Self::Attribute => None,
        }
    }
}

impl Markup {
    /// What an attribute holds that a reader is told, when all of it is the
    /// `length` bytes of its value.
    pub(crate) fn told(length: usize) -> Self {
        Self {
            pieces: vec![Piece {
                range: 0..length,
                kept: false,
                place: At::Attribute,
            }],
            ..Self::default()
        }
    }
}

/// Read the markup `source`, which has [`VALUE`] at each offset of `values`,
/// in order, in the place of a value.
pub(crate) fn read(source: &str, values: &[usize]) -> Markup {
    let mut pieces = Vec::new();
    let mut modules = Vec::new();
    let mut untold = Vec::new();
    let mut open = Open::default();
    let tag_name = |at: usize| tag_name(source.get(at..)?, values.binary_search(&at).is_ok());
    let mut start = 0;
    let mut at = 0;
    while let Some(offset) = source[at..].find('<') {
        let tag = at + offset;
        let rest = &source[tag..];
        let before = (start..tag, open.translating(), open.at());
        // Where the text after the markup starts, the text the markup holds
        // as text, with whether it is translated, and the values of its
        // attributes a reader is told, with whether they are.
        let markup = if rest.starts_with("<!--") {
            Some((after(source, tag + 4, "-->"), None, Vec::new()))
        } else if rest.starts_with("<!") || rest.starts_with("<?") {
            Some((after(source, tag + 2, ">"), None, Vec::new()))
        } else if let Some(name) = tag_name(tag + 2).filter(|_| rest.starts_with("</")) {
            let name = name.to_ascii_lowercase();
            open.pass(&name);
            let next = after(source, tag + 2, ">");
            if let Some(index) = open.innermost(&[&name]) {
                open.truncate(index + 1, tag);
                open.truncate(index, next);
            }
            Some((next, None, Vec::new()))
        } else if let Some(name) = tag_name(tag + 1) {
            let name = name.to_ascii_lowercase();
            open.pass(&name);
            let StartTag {
                end,
                translate,
                attributes,
                is_closed,
            } = start_tag(source, tag + 1 + name.len());
            end_implied(&mut open, &name, tag);
            let own = translate.unwrap_or_else(|| open.translating());
            let is_a_module = holds_a_module(source, &name, &attributes);
            let is_shown = shows_its_value(source, &name, &attributes);
            let (told, rest): (Vec<_>, Vec<_>) = attributes
                .into_iter()
                .partition(|attribute| is_told(&name, &attribute.name, is_shown));
            untold.extend(rest);
            // An element's own `translate` says whether its attributes are.
            let told: Vec<(Range<usize>, bool)> = told
                .into_iter()
                .map(|attribute| (attribute.value, own))
                .collect();
            if is_closed && open.is_foreign(&name) {
                Some((end, None, told))
            } else if RAW.contains(&name.as_str()) {
                // What it holds runs to its end tag, after a `/>` too.
                let (close, next) = end_tag(source, end, &name);
                if is_a_module && !source[end..close].trim().is_empty() {
                    modules.push((tag, end));
                }
                Some((next, None, told))
            } else if RCDATA.contains(&name.as_str()) {
                // What it holds is text, whatever it looks like.
                let (close, next) = end_tag(source, end, &name);
                // A title, of the page or of a picture, is told as an `alt`
                // is, and not read with the text it is in.
                let element = (name != "title").then(|| open.add(tag..next));
                Some((next, Some((end, close, own, element)), told))
            } else {
                // A `/>` ends no element that has content.
                if !VOID.contains(&name.as_str()) {
                    open.push(name, own, tag);
                }
                Some((end, None, told))
            }
        } else {
            None
        };
        match markup {
            Some((next, held, told)) => {
                let told = told
                    .into_iter()
                    .map(|(value, translated)| (value, translated, At::Attribute));
                let held = held.map(|(from, to, translated, element)| {
                    (from..to, translated, At::Alone(element))
                });
                pieces.extend(std::iter::once(before).chain(told).chain(held));
                start = next;
                at = next;
            }
            // A `<` that opens no tag is text.
            None => at = tag + 1,
        }
    }
    pieces.push((start..source.len(), open.translating(), open.at()));
    open.truncate(0, source.len());
    let pieces = pieces
        .into_iter()
        .filter(|(range, _, _)| !source[range.clone()].trim_ascii().is_empty())
        .map(|(range, translated, place)| Piece {
            range,
            kept: !translated,
            place,
        });
    Markup {
        pieces: pieces.collect(),
        modules,
        around: open.around,
        elements: open.ranges,
        untold,
    }
}

/// Those of `texts`, each with the place of the element whose text it is, that
/// are not the only one there: the element, or one in it, holds more. Each
/// element is in the one `around` gives.
fn parts(around: &[usize], texts: &[(usize, usize)]) -> Vec<usize> {
    let mut held = vec![0; around.len() + 1];
    for (_, element) in texts {
        held[*element] += 1;
    }
    // An element comes after the one it is in.
    for (index, around) in around.iter().enumerate().rev() {
        held[*around] += held[index + 1];
    }
    let parts = texts.iter().filter(|(_, element)| held[*element] > 1);
    parts.map(|(text, _)| *text).collect()
}

/// Whether the element `name`, which has `attributes`, is a `script` whose
/// content is a module: one of that type that names no file, as what a
/// `script` with a `src` holds is not run.
fn holds_a_module(source: &str, name: &str, attributes: &[Attribute]) -> bool {
    let value_of = |name: &str| {
        attributes
            .iter()
            .find(|attribute| attribute.name == name)
            .map_or("", |attribute| &source[attribute.value.clone()])
    };
    name == "script"
        && value_of("type").eq_ignore_ascii_case("module")
        && value_of("src").is_empty()
}

/// An element that is open.
struct Element {
    name: String,
    /// Whether its text is translated.
    translated: bool,
    /// Its place among the elements of the page, the first of which is the
    /// page itself.
    place: usize,
}

/// The elements open at a point of the page, innermost last, with where
/// each name is open, so that what a tag ends is found without walking
/// them.
#[derive(Default)]
struct Open {
    elements: Vec<Element>,
    /// The index in `elements` of each open element of each name, in order.
    at: HashMap<String, Vec<usize>>,
    /// The place of the element that each one is in, from the second on: the
    /// page is in none.
    around: Vec<usize>,
    /// Where each one is, from the second on; one that is open is where its
    /// start tag starts.
    ranges: Vec<Range<usize>>,
    /// How many times a text ended: at a tag, or an end HTML implies, of an
    /// element that is no inline one.
    line: usize,
}

impl Open {
    /// Open an element, whose start tag starts at `from`.
    fn push(&mut self, name: String, translated: bool, from: usize) {
        self.at
            .entry(name.clone())
            .or_default()
            .push(self.elements.len());
        let place = self.add(from..from);
        self.elements.push(Element {
            name,
            translated,
            place,
        });
    }

    /// Go past a tag of `name`, which ends a text unless it is of an inline
    /// element.
    fn pass(&mut self, name: &str) {
        self.line += usize::from(!INLINE.contains(&name));
    }

    /// What a run of text is of here.
    fn at(&self) -> At {
        At::Text {
            line: self.line,
            element: self.place(),
        }
    }

    /// The place of one more element, which is at `range`, in the innermost
    /// open one.
    fn add(&mut self, range: Range<usize>) -> usize {
        self.around.push(self.place());
        self.ranges.push(range);
        self.around.len()
    }

    /// End the element at `index`, and each element open in it, at the offset
    /// `to`.
    fn truncate(&mut self, index: usize, to: usize) {
        while self.elements.len() > index {
            if let Some(element) = self.elements.pop() {
                self.pass(&element.name);
                self.ranges[element.place - 1].end = to;
                if let Some(indexes) = self.at.get_mut(&element.name) {
                    indexes.pop();
                }
            }
        }
    }

    /// The index of the innermost open element named one of `names`.
    fn innermost(&self, names: &[&str]) -> Option<usize> {
        let open = |name: &&str| self.at.get(*name)?.last().copied();
        names.iter().filter_map(open).max()
    }

    /// Whether an element `name` that starts here is one of a picture or a
    /// formula, which a `/>` ends.
    fn is_foreign(&self, name: &str) -> bool {
        const FOREIGN: [&str; 2] = ["svg", "math"];
        FOREIGN.contains(&name) || self.innermost(&FOREIGN) > self.innermost(&HOLDS_HTML)
    }

    /// The name of the innermost open element.
    fn top(&self) -> Option<&str> {
        self.elements.last().map(|element| element.name.as_str())
    }

    /// The place of the innermost open element, or of the page.
    fn place(&self) -> usize {
        self.elements.last().map_or(0, |element| element.place)
    }

    /// Whether the text in the innermost open element is translated.
    fn translating(&self) -> bool {
        self.elements
            .last()
            .is_none_or(|element| element.translated)
    }
}

/// End what the start tag of `name` ends, as HTML reads it: an open `li`
/// before a new one, a `dd` or `dt` before either, an `option` before an
/// `option` or an `optgroup`, an `optgroup` before another, a row or cell
/// before the next, a ruby annotation before the next, and an open `p`
/// before a block. The tag starts at `tag`.
fn end_implied(open: &mut Open, name: &str, tag: usize) {
    let mut end = |names: &[&str], bounds: &[&str]| end_within(open, names, bounds, tag);
    match name {
        "li" => end(&["li"], &ITEM_SCOPE),
        "dd" | "dt" => end(&["dd", "dt"], &ITEM_SCOPE),
        "option" | "optgroup" => {
            if open.top() == Some("option") {
                open.truncate(open.elements.len() - 1, tag);
            }
            if name == "optgroup" && open.top() == Some("optgroup") {
                open.truncate(open.elements.len() - 1, tag);
            }
        }
        "tr" => end(&["tr"], &["table"]),
        "td" | "th" => end(&["td", "th"], &["tr", "table"]),
        "rb" | "rp" | "rt" | "rtc" => end(&["rb", "rp", "rt", "rtc"], &["ruby"]),
        _ => {}
    }
    if CLOSES_P.contains(&name) {
        end_within(open, &["p"], &BUTTON_SCOPE, tag);
    }
}

/// End the innermost open element named one of `names`, with the elements
/// open in it, at the offset `to`, unless one of `bounds` is open inside it,
/// or a picture or a formula that holds this. An element named in both is the
/// one to end.
fn end_within(open: &mut Open, names: &[&str], bounds: &[&str], to: usize) {
    let Some(target) = open.innermost(names) else {
        return;
    };
    let bound = open.innermost(bounds).max(open.innermost(&HOLDS_HTML));
    if bound.is_none_or(|bound| bound <= target) {
        open.truncate(target, to);
    }
}

/// The offset after the first `end` at or after `from`, or the end of
/// `source`.
fn after(source: &str, from: usize, end: &str) -> usize {
    source
        .get(from..)
        .and_then(|rest| rest.find(end))
        .map_or(source.len(), |index| from + index + end.len())
}

/// Where the end tag of the element `name`, whose content starts at `from`,
/// starts, and the offset after it, its name written in any case and ended
/// as HTML ends a tag's name; the end of `source` for both without one.
fn end_tag(source: &str, from: usize, name: &str) -> (usize, usize) {
    let mut at = from;
    while let Some(offset) = source.get(at..).and_then(|rest| rest.find("</")) {
        let tag = at + offset;
        let word = tag + 2;
        let named = source
            .get(word..word + name.len())
            .is_some_and(|word| word.eq_ignore_ascii_case(name));
        let ended = source.get(word + name.len()..).is_some_and(|rest| {
            rest.is_empty() || rest.starts_with(['\t', '\n', '\u{c}', '\r', ' ', '/', '>'])
        });
        if named && ended {
            return (tag, after(source, word + name.len(), ">"));
        }
        at = word;
    }
    (source.len(), source.len())
}

/// The name a tag starts with, when `rest`, what follows its `<` or `</`,
/// starts with a letter, or with a value: that may be any name, and is one to
/// the end of the tag's.
fn tag_name(rest: &str, starts_with_value: bool) -> Option<&str> {
    if starts_with_value {
        let end = rest.find(|ch: char| ch.is_ascii_whitespace() || matches!(ch, '/' | '>'));
        return Some(&rest[..end.unwrap_or(rest.len())]);
    }
    if !rest.starts_with(|first: char| first.is_ascii_alphabetic()) {
        return None;
    }
    let end = rest
        .find(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '-'))
        .unwrap_or(rest.len());
    Some(&rest[..end])
}

/// What a start tag says after its name.
struct StartTag {
    /// The offset after its `>`.
    end: usize,
    /// What its `translate` attribute says, if anything.
    translate: Option<bool>,
    /// Its attributes, in order.
    attributes: Vec<Attribute>,
    /// Whether it ends with `/>`.
    is_closed: bool,
}

/// One attribute of a start tag.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Attribute {
    /// Its name, in lower case.
    name: String,
    /// Where its name is.
    at: Range<usize>,
    /// Where its value is, inside its quotes; without one, nothing at its
    /// name.
    value: Range<usize>,
}

/// The attributes of a start tag from `from`, after its name.
fn start_tag(source: &str, from: usize) -> StartTag {
    let bytes = source.as_bytes();
    let mut index = from;
    let mut translate = None;
    let mut attributes = Vec::new();
    // Whether what comes before `index` is a `/` that is no part of a value.
    let mut is_closed = false;
    while index < bytes.len() {
        match bytes[index] {
            b'>' => {
                return StartTag {
                    end: index + 1,
                    translate,
                    attributes,
                    is_closed,
                }
            }
            byte if byte == b'/' || byte.is_ascii_whitespace() => {
                is_closed = byte == b'/';
                index += 1;
            }
            // Whatever else is there is in a name, a `=` that starts one too:
            // `:title` is another attribute than `title`.
            _ => {
                let name_end = bytes[index + 1..]
                    .iter()
                    .position(|byte| byte.is_ascii_whitespace() || b"=>/".contains(byte))
                    .map_or(bytes.len(), |end| index + 1 + end);
                let at = index..name_end;
                let name = source[at.clone()].to_ascii_lowercase();
                let mut value = index..index;
                index = name_end;
                while index < bytes.len() && bytes[index].is_ascii_whitespace() {
                    index += 1;
                }
                if index < bytes.len() && bytes[index] == b'=' {
                    (value, index) = attribute_value(source, index + 1);
                }
                if name == "translate" {
                    translate = translation(&source[value.clone()]);
                }
                attributes.push(Attribute { name, at, value });
                is_closed = false;
            }
        }
    }
    StartTag {
        end: bytes.len(),
        translate,
        attributes,
        is_closed: false,
    }
}

/// The `aria-` attributes whose value is text a reader is told.
const TOLD_ARIA: [&str; 5] = [
    "aria-description",
    "aria-label",
    "aria-placeholder",
    "aria-roledescription",
    "aria-valuetext",
];

/// The values of `name` on a `meta` element whose `content` is shown, as a
/// page's description or name, by a search engine or a shared link.
const SHOWN_META: [(&str, &str); 11] = [
    ("name", "application-name"),
    ("name", "apple-mobile-web-app-title"),
    ("name", "description"),
    ("name", "keywords"),
    ("name", "twitter:description"),
    ("name", "twitter:title"),
    ("property", "og:description"),
    ("property", "og:site_name"),
    ("property", "og:title"),
    ("property", "twitter:description"),
    ("property", "twitter:title"),
];

/// Whether the `value` of an `input`, or the `content` of a `meta`, that has
/// `attributes` is told to a reader: that of a button is its name, and that of
/// a `meta` is shown where its name or property says so.
fn shows_its_value(source: &str, element: &str, attributes: &[Attribute]) -> bool {
    let value_of = |name: &str| {
        attributes
            .iter()
            .find(|attribute| attribute.name == name)
            .map(|attribute| source[attribute.value.clone()].to_ascii_lowercase())
    };
    match element {
        "input" => value_of("type")
            .is_some_and(|kind| matches!(kind.as_str(), "button" | "reset" | "submit")),
        "meta" => ["name", "property"].iter().any(|key| {
            value_of(key).is_some_and(|value| SHOWN_META.contains(&(*key, value.as_str())))
        }),
        _ => false,
    }
}

/// Whether the attribute `name` of the element `element` is one a reader is
/// told: one HTML lists as translatable, or an `aria-` attribute that holds
/// text. `is_shown` says whether the `value` of an `input`, or the `content`
/// of a `meta`, is.
fn is_told(element: &str, name: &str, is_shown: bool) -> bool {
    match name {
        "title" => true,
        name if TOLD_ARIA.contains(&name) => true,
        "abbr" => element == "th",
        "alt" => matches!(element, "area" | "img" | "input"),
        "download" => matches!(element, "a" | "area"),
        "label" => matches!(element, "optgroup" | "option" | "track"),
        "placeholder" => matches!(element, "input" | "textarea"),
        "value" => element == "input" && is_shown,
        "content" => element == "meta" && is_shown,
        _ => false,
    }
}

/// What a `translate` attribute says, as HTML reads it: its value empty or
/// `yes` translates, `no` does not, and any other value leaves it to the
/// element the element is in.
fn translation(value: &str) -> Option<bool> {
    if value.is_empty() || value.eq_ignore_ascii_case("yes") {
        Some(true)
    } else if value.eq_ignore_ascii_case("no") {
        Some(false)
    } else {
        None
    }
}

/// Where an attribute's value from `from`, after its `=`, is, inside its
/// quotes when it is quoted, and the offset after it.
fn attribute_value(source: &str, from: usize) -> (Range<usize>, usize) {
    let start = from + space_before(&source[from..]);
    let rest = &source[start..];
    for quote in ['"', '\''] {
        if let Some(inner) = rest.strip_prefix(quote) {
            let end = inner.find(quote).unwrap_or(inner.len());
            return (start + 1..start + 1 + end, start + 1 + end + 1);
        }
    }
    let end = rest
        .find(|ch: char| ch.is_ascii_whitespace() || ch == '>')
        .map_or(source.len(), |end| start + end);
    (start..end, end)
}

/// The words of `text`, with one space between them, whatever white space the
/// text has there.
#[must_use]
pub fn words(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `text` with each run of white space as one space, and none around it, as a
/// page shows it. What a page takes for white space is ASCII: a wide space, or
/// one that does not break, is a character of the text.
#[must_use]
pub fn collapsed(text: &str) -> String {
    text.split_ascii_whitespace().collect::<Vec<_>>().join(" ")
}

/// How many bytes of white space `text` starts with.
fn space_before(text: &str) -> usize {
    text.len() - text.trim_ascii_start().len()
}

/// `text` with each character reference, such as `&nbsp;`, `&#169;`, or
/// `&#xA9;`, as the text it writes; one HTML does not name is shown as it
/// is written. An `attribute` has its own rule of where one ends.
pub(crate) fn decoded(text: &str, attribute: bool) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(index) = rest.find('&') {
        out.push_str(&rest[..index]);
        let after = &rest[index + 1..];
        if let Some((written, length)) = reference(after, attribute) {
            out.push_str(&written);
            rest = &after[length..];
        } else {
            out.push('&');
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

/// What the character reference `text` starts with, after its `&`, writes,
/// and how long it is; `None` when `text` starts none, as HTML reads text.
/// A number is read with or without its `;`, and one of a control character
/// as [`WRITTEN_FOR`] says. A name is one HTML names with its `;`, or else
/// the longest name a page may write without its `;` that starts it, as
/// `&copy` in `&copy2024`. In an `attribute`, such as an address with
/// `&copy=1` in it, that is none before a letter, a digit, or `=`.
fn reference(text: &str, attribute: bool) -> Option<(String, usize)> {
    if let Some(number) = text.strip_prefix('#') {
        let (digits, radix, mark) = match number.strip_prefix(['x', 'X']) {
            Some(hex) => (hex, 16, 2),
            None => (number, 10, 1),
        };
        let length = digits
            .find(|ch: char| !ch.is_digit(radix))
            .unwrap_or(digits.len());
        if length == 0 {
            return None;
        }
        let written = u32::from_str_radix(&digits[..length], radix)
            .ok()
            .and_then(numbered)
            .unwrap_or('\u{fffd}');
        let semicolon = usize::from(digits[length..].starts_with(';'));
        return Some((written.to_string(), mark + length + semicolon));
    }
    let length = text
        .find(|ch: char| !ch.is_ascii_alphanumeric())
        .unwrap_or(text.len());
    let name = &text[..length];
    if text[length..].starts_with(';') {
        if let Some(written) = named(name) {
            return Some((written.to_owned(), length + 1));
        }
    }
    let (written, end) = (1..=length).rev().find_map(|end| {
        let prefix = &name[..end];
        LEGACY
            .binary_search(&prefix)
            .ok()
            .and_then(|_| named(prefix))
            .map(|written| (written.to_owned(), end))
    })?;
    let goes_on = |next: char| next == '=' || next.is_ascii_alphanumeric();
    if attribute && text[end..].starts_with(goes_on) {
        return None;
    }
    Some((written, end))
}

/// The character the reference of `number` writes, if it writes one.
fn numbered(number: u32) -> Option<char> {
    let special = WRITTEN_FOR
        .binary_search_by_key(&number, |(written, _)| *written)
        .ok()
        .map(|index| WRITTEN_FOR[index].1);
    special.or_else(|| char::from_u32(number).filter(|written| *written != '\0'))
}

/// The numbers of control characters that a page writes another character
/// with, and that character: what each stands for in Windows-1252, as HTML
/// reads them.
const WRITTEN_FOR: [(u32, char); 27] = [
    (0x80, '\u{20ac}'),
    (0x82, '\u{201a}'),
    (0x83, '\u{0192}'),
    (0x84, '\u{201e}'),
    (0x85, '\u{2026}'),
    (0x86, '\u{2020}'),
    (0x87, '\u{2021}'),
    (0x88, '\u{02c6}'),
    (0x89, '\u{2030}'),
    (0x8a, '\u{0160}'),
    (0x8b, '\u{2039}'),
    (0x8c, '\u{0152}'),
    (0x8e, '\u{017d}'),
    (0x91, '\u{2018}'),
    (0x92, '\u{2019}'),
    (0x93, '\u{201c}'),
    (0x94, '\u{201d}'),
    (0x95, '\u{2022}'),
    (0x96, '\u{2013}'),
    (0x97, '\u{2014}'),
    (0x98, '\u{02dc}'),
    (0x99, '\u{2122}'),
    (0x9a, '\u{0161}'),
    (0x9b, '\u{203a}'),
    (0x9c, '\u{0153}'),
    (0x9e, '\u{017e}'),
    (0x9f, '\u{0178}'),
];

/// The text the reference named `name`, with its `;`, writes.
fn named(name: &str) -> Option<&'static str> {
    NAMED
        .binary_search_by(|(entry, _)| (*entry).cmp(name))
        .ok()
        .map(|index| NAMED[index].1)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each text of `source` that is not kept as written, with where it is.
    fn texts(source: &str) -> Vec<(usize, String)> {
        held_in(source)
            .runs
            .into_iter()
            .filter(|run| !run.kept)
            .map(|run| (run.at, run.text))
            .collect()
    }

    fn shown(source: &str) -> Vec<String> {
        texts(source).into_iter().map(|(_, text)| text).collect()
    }

    #[test]
    fn the_title_and_the_text_of_the_body_are_text() {
        let page = concat!(
            "<!doctype html>\n",
            "<html lang=\"en\">\n",
            "  <head><meta charset=\"utf-8\" /><title>Inbox</title></head>\n",
            "  <body>\n",
            "    <h1>Team   inbox</h1>\n",
            "    <p>Read the <a href=\"/docs\">guide</a>.</p>\n",
            "  </body>\n",
            "</html>\n",
        );
        // The full stop after the link is not text to translate alone.
        assert_eq!(shown(page), ["Inbox", "Team inbox", "Read the", "guide"]);
    }

    #[test]
    fn scripts_styles_comments_and_white_space_are_not_text() {
        let page = concat!(
            "<!-- Read > me -->\n<body>\n",
            "  <script type=\"module\">document.title = 'Script'</script>\n",
            "  <SCRIPT>if (a < b) { x = '</p>' }</SCRIPT>\n",
            "  <script src=\"/main.js\" />document</scriptx>.title</script>\n",
            "  <script>const sample = \"</script-x>\"; const label = \"Read\";</script>\n",
            "  <style>p::before { content: 'Style' }</style>\n",
            "  <p>&nbsp;</p><br><img src=\"/logo.svg\" class=\"Logo\" />\n",
            "</body>\n",
        );
        assert!(shown(page).is_empty(), "{:?}", shown(page));
    }

    #[test]
    fn white_space_between_tags_is_no_piece_of_markup() {
        let source = "<ul>\n  <li> One </li>\n</ul>";
        let pieces = read(source, &[]).pieces.into_iter();
        let texts: Vec<&str> = pieces.map(|piece| &source[piece.range]).collect();
        assert_eq!(texts, [" One "]);
    }

    #[test]
    fn each_attribute_a_reader_is_told_is_text_and_no_other() {
        // The check of the running page reads the same table, so the two
        // agree on which attributes hold text.
        let table: serde_json::Value = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/fixtures/told-attributes.json"
        )))
        .unwrap();
        for row in table.as_array().unwrap() {
            let page = row["html"].as_str().unwrap();
            let told: Vec<&str> = row["told"].as_str().into_iter().collect();
            assert_eq!(shown(page), told, "{page}");
        }
    }

    #[test]
    fn only_ascii_white_space_ends_a_name_or_a_value() {
        for (page, texts) in [
            // A wide space, as a Japanese text has it.
            (
                "<p title=\u{691c}\u{7d22}\u{3000}\u{8a9e}>",
                vec!["\u{691c}\u{7d22}\u{3000}\u{8a9e}"],
            ),
            ("<p title=Hint\u{a0}here>", vec!["Hint\u{a0}here"]),
            ("<p title=Hint\u{c}here>", vec!["Hint"]),
            ("<p \u{3000}title=Hint>", vec![]),
            ("<p a\u{a0}title=Hint>", vec![]),
            ("<p \u{691c}=a title=Hint>", vec!["Hint"]),
        ] {
            assert_eq!(shown(page), texts, "{page}");
        }
    }

    #[test]
    fn a_slash_ends_the_name_of_an_attribute() {
        assert_eq!(shown("<p a/title=Hint>"), ["Hint"]);
        assert!(shown("<p title/a=Hint>").is_empty());
    }

    #[test]
    fn an_attribute_is_read_where_it_is_written_and_kept_by_its_element() {
        let page = "<p title=\" Hint\n  here \">Text</p><img alt=Logo>\n\
                    <div translate=\"no\" title=\"Brand\"><img alt=\"Acme\">\
                    <img translate=\"yes\" alt=\"Again\"></div>";
        let found = texts(page);
        let at = |needle: &str| page.find(needle).unwrap();
        // Its value starts inside its quote, at its first character other
        // than white space; an attribute comes before the text the element
        // holds.
        assert_eq!(
            found,
            [
                (at("Hint"), "Hint here".to_owned()),
                (at("Text"), "Text".to_owned()),
                (at("Logo"), "Logo".to_owned()),
                (at("Again"), "Again".to_owned()),
            ]
        );
        // So it does for an element whose content is text.
        assert_eq!(
            shown("<textarea placeholder=\"Note\">Draft</textarea>"),
            ["Note", "Draft"]
        );
    }

    #[test]
    fn a_whole_text_is_all_that_an_element_holds() {
        for (page, expected) in [
            ("<title translate=no>Acme</title>", &["Acme"][..]),
            ("<p translate=no>Acme</p>", &["Acme"]),
            ("<p translate=no>\n  Acme\n</p>", &["Acme"]),
            ("<p translate=no><b>Acme</b></p>", &["Acme"]),
            ("<p translate=no>Acme", &["Acme"]),
            ("<img translate=no alt=Acme>", &["Acme"]),
            // Nothing beside it is text.
            ("<a translate=no><img alt=''> Acme</a>", &["Acme"]),
            ("<a translate=no>Acme <img alt=''></a>", &["Acme"]),
            ("<a translate=no><img alt=Logo> Acme</a>", &["Logo", "Acme"]),
            ("<a translate=no><svg><path/></svg> Acme</a>", &["Acme"]),
            // Nor is the name of a picture, or an empty box to write in.
            (
                "<a translate=no><svg><title>Logo</title></svg> Acme</a>",
                &["Logo", "Acme"],
            ),
            (
                "<label translate=no>Acme <textarea></textarea></label>",
                &["Acme"],
            ),
            ("<a translate=no><i class=dot></i>Acme</a>", &["Acme"]),
            ("<a translate=no><!-- The brand -->Acme</a>", &["Acme"]),
            ("<p translate=no>Acme<br></p>", &["Acme"]),
            ("<p translate=no><b>•</b> Acme</p>", &["Acme"]),
            ("<ul translate=no><li>Acme<li>Beta</ul>", &["Acme", "Beta"]),
            (
                "<select translate=no><option>Acme<option>Beta</select>",
                &["Acme", "Beta"],
            ),
            ("<div translate=no><p>Acme<p>Beta</div>", &["Acme", "Beta"]),
            (
                "<p translate=no title=Acme>Read <b>on</b></p>",
                &["Acme", "on"],
            ),
            (
                "<textarea translate=no>Read <b>on</b></textarea>",
                &["Read <b>on</b>"],
            ),
            // One beside another is a part of what is read.
            ("<p translate=no>Read <b>the guide</b></p>", &["the guide"]),
            (
                "<p translate=no><b>The guide</b> to read</p>",
                &["The guide"],
            ),
            ("<p translate=no><b>The guide</b> to read", &["The guide"]),
            ("<p translate=no>Read<br>on</p>", &[]),
            ("<p translate=no>Read<input>on", &[]),
            (
                "<div translate=no>Read<textarea>the guide</textarea></div>",
                &["the guide"],
            ),
            (
                "<div translate=no><textarea>The guide</textarea> to read</div>",
                &["The guide"],
            ),
            (
                "<p translate=no>Read <b><i>the guide</i></b></p>",
                &["the guide"],
            ),
            ("<p translate=no><b>Read</b> <b>on</b></p>", &["Read", "on"]),
            (
                "<p translate=no><a>One</a>Two<a>Three</a></p>",
                &["One", "Three"],
            ),
        ] {
            // It is so whatever the elements around it and before it.
            for page in [page.to_owned(), format!("<main><i></i>{page}")] {
                let runs = held_in(&page).runs;
                let whole = runs.iter().filter(|run| run.whole);
                let texts: Vec<String> = whole.map(|run| words(&run.read)).collect();
                assert_eq!(texts, expected, "{page}");
                // Each run is kept, whole or not.
                assert!(runs.iter().all(|run| run.kept), "{page}");
            }
        }
    }

    #[test]
    fn a_script_ends_at_its_end_tag_in_any_case() {
        assert_eq!(shown("<SCRIPT>x()</Script><p>Inbox</p>"), ["Inbox"]);
    }

    #[test]
    fn an_element_marked_translate_no_keeps_its_text_unless_one_in_it_says_yes() {
        let page = concat!(
            "<nav translate=\"no\"><button>English</button><button>日本語</button>",
            "<span translate=yes>Languages</span></nav>",
            "<select translate='NO'><option>USD</option></select>",
        );
        assert_eq!(shown(page), ["Languages"]);
    }

    #[test]
    fn a_translate_value_other_than_yes_or_no_leaves_it_to_the_element_it_is_in() {
        let page = concat!(
            "<div translate=\"no\"><p translate=\"maybe\">Acme</p><p translate>Inbox</p>",
            "<p translate=\" no \">Read</p></div>",
        );
        assert_eq!(shown(page), ["Inbox"]);
    }

    #[test]
    fn a_slash_ends_no_element_that_has_content() {
        let page = "<p translate=\"no\" />Acme</p><p>Inbox</p><br/>Read";
        assert_eq!(shown(page), ["Inbox", "Read"]);
    }

    #[test]
    fn a_slash_ends_an_element_of_a_picture_or_a_formula() {
        for (page, texts) in [
            (
                "<svg><title/><path d=\"M0 0\"/></svg><p>Inbox</p>",
                &["Inbox"][..],
            ),
            ("<svg><style /><text>Sent</text></svg>", &["Sent"]),
            ("<math><script/><mn>Total</mn></math>", &["Total"]),
            // What it marks is what it holds, which is nothing.
            (
                "<svg><g translate=\"no\"/><text>Sent</text></svg>",
                &["Sent"],
            ),
            ("<svg translate=\"no\"/>Sent", &["Sent"]),
            ("<math translate=\"no\"/>Total", &["Total"]),
            ("<svg><path/></svg><p translate=\"no\"/>Acme", &[]),
        ] {
            assert_eq!(shown(page), texts, "{page}");
        }
    }

    #[test]
    fn html_in_a_picture_or_a_formula_is_read_as_it_is_anywhere() {
        for name in [
            "annotation-xml",
            "desc",
            "foreignObject",
            "mi",
            "mn",
            "mo",
            "ms",
            "mtext",
        ] {
            let page = format!("<svg><{name}><p translate=\"no\"/>Acme</{name}></svg>Sent");
            assert_eq!(shown(&page), ["Sent"], "{page}");
            // It ends nothing outside.
            let page =
                format!("<p translate=\"no\"><math><{name}><p>Acme</{name}></math>Labs</p>Sent");
            assert_eq!(shown(&page), ["Sent"], "{page}");
        }
        // A picture in it is one.
        let page = "<svg><desc><svg><g translate=\"no\"/>Sent</svg></desc></svg>";
        assert_eq!(shown(page), ["Sent"]);
    }

    #[test]
    fn a_slash_that_does_not_end_its_tag_ends_no_element() {
        for tag in [
            "<text translate=\"no\" / >",
            "<text/translate=\"no\">",
            "<text translate=\"no\" lang=en/>",
        ] {
            let page = format!("<svg>{tag}Acme</text><text>Sent</text></svg>");
            assert_eq!(shown(&page), ["Sent"], "{page}");
        }
    }

    #[test]
    fn an_end_tag_left_out_ends_where_the_next_sibling_starts() {
        let page = concat!(
            "<ul><li translate=\"no\">Acme<li>Inbox</ul>",
            "<select><option translate=\"no\">USD<option>Euro</select>",
            "<select><optgroup translate=\"no\"><option>USD<optgroup><option>Yen</select>",
            "<dl><dt translate=\"no\">Acme<dd>Mail</dl>",
            "<table><tr translate=\"no\"><td>Acme<tr><td>Sent</table>",
            "<table><tr><td translate=\"no\">Acme<td>Draft</table>",
        );
        assert_eq!(
            shown(page),
            ["Inbox", "Euro", "Yen", "Mail", "Sent", "Draft"]
        );
    }

    #[test]
    fn an_item_ends_with_what_is_open_in_it() {
        // A new `li` ends the one before, and the `b` and `p` open in it.
        let page = "<ul><li translate=\"no\">Acme <b>bold <p>note<li>Inbox</ul>";
        assert_eq!(shown(page), ["Inbox"]);
        // An item that has ended ends nothing after it.
        let ended = "<li>Acme</li><div translate=\"no\"><li>Inbox</li></div>";
        assert_eq!(shown(ended), ["Acme"]);
        // A new term ends the description open in the list inside the term
        // before it, not that term.
        let nested = "<dl><dt>Acme<ul><dd translate=\"no\">Labs<dt>Inbox</ul></dl>";
        assert_eq!(shown(nested), ["Acme", "Inbox"]);
        // But not one in a list inside it.
        let nested = "<ul><li translate=\"no\">Acme<ul><li>Mail</ul>Labs</ul>";
        assert_eq!(shown(nested), Vec::<String>::new());
    }

    #[test]
    fn a_page_that_opens_many_elements_is_read_without_walking_them() {
        // Each `div` would walk every `div` before it for an open `p`, and
        // each `li` the `div`s for an open `li`: billions of steps.
        let page = format!(
            "<p><button>{}{}",
            "<div>".repeat(50_000),
            "<li>Inbox</li>".repeat(20_000)
        );
        assert!(page.len() < 1024 * 1024);
        let (send, receive) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = send.send(texts(&page).len());
        });
        let found = receive
            .recv_timeout(std::time::Duration::from_secs(20))
            .expect("the page is read in time");
        assert_eq!(found, 20_000);
    }

    #[test]
    fn a_block_ends_an_open_paragraph_unless_a_button_is_open_in_it() {
        let page = concat!(
            "<div><p translate=\"no\">Acme<div>Read</div></div>",
            "<p translate=\"no\">Acme<hr>Sent",
            "<p translate=\"no\">Acme<ul><li>Mail</ul>",
            "<p translate=\"no\"><button>Acme<div>Labs</div></button></p>",
        );
        assert_eq!(shown(page), ["Read", "Sent", "Mail"]);
    }

    #[test]
    fn a_title_or_a_text_area_holds_text_however_it_reads() {
        let page = concat!(
            "<title><span translate=\"no\">Inbox</span></title>",
            "<textarea>Note <b>here</b></TEXTAREA>",
            "<title translate=\"no\">Acme</title>",
            "<div translate=\"no\"><textarea>Labs</textarea></div>",
            "<textarea>Draft</textarea-x></textarea>After",
        );
        assert_eq!(
            shown(page),
            [
                "<span translate=\"no\">Inbox</span>",
                "Note <b>here</b>",
                "Draft</textarea-x>",
                "After",
            ]
        );
    }

    #[test]
    fn a_run_without_a_letter_is_not_text_to_translate() {
        let page = concat!(
            "<button>×</button><footer>&copy; 2024 &nbsp;|&nbsp; 12:00 &#169;</footer>",
            "<p>&copy; 2024 Acme</p><p>AT&amp;T</p><p>& 1</p><p>日本</p>",
            "<p>&copy 2024</p><p>&hearts; &heartsuit; &copy2024 &#; &#1114112;</p>",
        );
        assert_eq!(shown(page), ["&copy; 2024 Acme", "AT&amp;T", "日本"]);
    }

    #[test]
    fn a_character_reference_is_read_as_what_it_writes() {
        let page = concat!(
            "<p>&#72;&#101;&#108;&#108;&#111;</p>",
            "<p>&#x48;&#X69;</p>",
            "<p>&eacute;</p>",
            "<p>&#72</p>",
            // A reference without a digit writes nothing: it is shown as
            // written, an x and all; so is a name HTML does not name.
            "<p>&#x;</p>",
            "<p>&unknown;</p>",
            // A name a page may write without its `;` ends where it ends;
            // another needs its `;`.
            "<p>&notit;</p>",
            "<p>&hearts 1</p>",
        );
        assert_eq!(
            shown(page),
            [
                "&#72;&#101;&#108;&#108;&#111;",
                "&#x48;&#X69;",
                "&eacute;",
                "&#72",
                "&#x;",
                "&unknown;",
                "&notit;",
                "&hearts 1",
            ]
        );
        assert_eq!(
            decoded("a &amp b &lt;c&gt; &#169; &#xa9; &x;", false),
            "a & b <c> © © &x;"
        );
        assert_eq!(
            decoded("&copy2024 &notit; &heartsuit; &fjlig; &AMP;", false),
            "©2024 ¬it; ♥ fj &"
        );
    }

    #[test]
    fn a_reference_in_an_attribute_ends_where_html_ends_it_there() {
        // So the parameters of an address stay as they are written.
        for (written, read) in [
            ("a&copy=1", "a&copy=1"),
            ("a&copy2024", "a&copy2024"),
            ("a&copyx", "a&copyx"),
            ("a&notit;", "a&notit;"),
            ("a&copy", "a©"),
            ("a&copy b", "a© b"),
            ("a&copyé", "a©é"),
            ("a&copy&reg.", "a©®."),
            ("a&copy;=1", "a©=1"),
            ("a&notin;b", "a∉b"),
            ("a&#169=1", "a©=1"),
        ] {
            let page = format!("<img alt=\"{written}\">");
            assert_eq!(shown(&page), [read], "{written}");
        }
    }

    #[test]
    fn a_number_of_a_control_character_writes_what_windows_1252_has_for_it() {
        let numbers: Vec<String> = (0x80..=0x9f).map(|number| format!("&#{number};")).collect();
        // One it has nothing for stays that character.
        assert_eq!(
            decoded(&numbers.concat(), false),
            "€\u{81}‚ƒ„…†‡ˆ‰Š‹Œ\u{8d}Ž\u{8f}\u{90}‘’“”•–—˜™š›œ\u{9d}žŸ"
        );
        assert_eq!(decoded("It&#x92s &#0128;5&#160;", true), "It’s €5\u{a0}");
    }

    #[test]
    fn a_number_that_is_no_character_writes_the_one_in_its_place() {
        assert_eq!(
            decoded("&#0;&#xd800;&#1114112;&#99999999999;", false),
            "\u{fffd}".repeat(4)
        );
    }

    #[test]
    fn a_page_cut_anywhere_is_read_without_failing() {
        let page = concat!(
            "<!doctype html><title translate=\"no\">日本語</title><!-- c -->",
            "<script>x < y</script><p a='>' b=\"日\" c=d>テキスト &amp; <b>x</b></p>",
            "<ul><li>a<li>b</ul><style>p{}</STYLE ><?x?>",
        );
        for (index, _) in page.char_indices() {
            let _ = texts(&page[..index]);
        }
        assert_eq!(shown(page), ["テキスト &amp;", "x", "a", "b"]);
    }

    #[test]
    fn a_less_than_sign_that_opens_no_tag_is_text() {
        assert_eq!(shown("<p>1 < 2 and 3 <4</p>"), ["1 < 2 and 3 <4"]);
    }

    #[test]
    fn a_void_element_holds_nothing_whatever_it_says() {
        assert_eq!(
            shown("<p>Inbox <img translate=\"no\" src=\"/a.png\"> Read</p>"),
            ["Inbox", "Read"]
        );
    }
}
