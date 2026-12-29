// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The text of the project's `index.html`, and of any other page a build
//! serves, which no build reads, and the modules written in it.
//!
//! Vite serves a page as it is, so the text of its elements, the title
//! among them, is shown as written in every locale, and so is the value of
//! each attribute a reader is told: the attributes HTML lists as
//! translatable, such as `alt`, `placeholder` and `title`, and the `aria-`
//! attributes that hold text, such as `aria-label`. What `<script>` and
//! `<style>` hold is not text a reader sees, nor are comments, nor is a run
//! without a letter, such as `×` or `&copy; 2024`, its character references
//! read as what they write; but a module written in a `<script>` is bundled
//! like one of a file, and no analysis reads it, so it is told of whole. An
//! element marked `translate="no"`, its own attributes, and what it holds
//! unless an element in it says `translate="yes"`, keep their text as
//! written on purpose. The page is read as HTML reads it where that decides
//! which element holds a run: what `<title>` and `<textarea>` hold is text,
//! a `/>` ends no element that has content, and an element whose end tag is
//! left out ends where HTML ends it, such as a `p` before a `div` or an
//! `li` before the next.

use std::borrow::Cow;
use std::collections::HashMap;
use std::fs;
use std::io::{self, Read as _};
use std::path::Path;

use intlify_authoring::explanation::Explanation;

use crate::identity::Warning;
use crate::kept::{Kept, KeptBy};
use crate::place::{on_one_line, Lines, Place};
use crate::sources::MODULE_UNREAD;

mod references;

use references::{LEGACY, NAMED};

/// The page Vite serves, at the project root.
pub const PAGE: &str = "index.html";

/// The largest page read; a larger one is not read.
const MAX_PAGE_BYTES: u64 = 1024 * 1024;

/// The longest text a place shows, in characters.
const SHOWN: usize = 40;

/// The elements without content, which have no end tag.
const VOID: [&str; 14] = [
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

/// The elements whose content is not text a reader sees.
const RAW: [&str; 2] = ["script", "style"];

/// The elements whose content is text, which holds no element.
const RCDATA: [&str; 2] = ["textarea", "title"];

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

/// What the warning of text in the page means, and what to do about it.
pub const PAGE_TEXT: Explanation = Explanation {
    code: "page-text",
    meaning: "Text in an HTML page, or in an attribute of it a reader is told, such as `alt` or `placeholder`, is not read, so it is shown as written in every locale.",
    fix: "Take the text out of the page, and write it with `intent()` from `intlify` in a function of a source file, such as `document.title = intent('Inbox')`; mark text that stays as written, such as a language's own name, with `translate=\"no\"`, unless code writes to its element too: leave that element empty.",
};

/// What the warning of a page that is there and not read means, and what
/// to do about it.
pub const PAGE_UNREAD: Explanation = Explanation {
    code: "page-unread",
    meaning: "`index.html` is not read, so its text is not checked; a page is read when it is a regular file of UTF-8 text of at most 1 MiB in the project.",
    fix: "Keep `index.html` a regular file of UTF-8 text of at most 1 MiB in the project, with its UI text written in source files.",
};

/// The warnings of the page of the project at `root`, as
/// [`warnings_in_page`] gives them; none without a page, and one that says
/// why for a page that is there and not read.
pub(crate) fn page_warnings(root: &Path) -> Vec<Warning> {
    let source = match read_page(root) {
        Ok(Some(source)) => source,
        Ok(None) => return Vec::new(),
        Err(why) => {
            return vec![Warning::explained_by(
                Place {
                    path: PAGE.to_owned(),
                    line: 1,
                    column: 1,
                    text: why.to_owned(),
                },
                &PAGE_UNREAD,
                None,
            )];
        }
    };
    warnings_in_page(PAGE, &source)
}

/// A warning for each run of text a reader sees in the page at `path`, which
/// holds `source`, and each attribute a reader is told, outside an element
/// marked `translate="no"`; and one for each module written in it.
#[must_use]
pub fn warnings_in_page(path: &str, source: &str) -> Vec<Warning> {
    let lines = Lines::of(Cow::Borrowed(source));
    let warned = |at: usize, text: String, explanation: &Explanation| {
        let place = place_of(&lines, path, at, &text);
        (at, Warning::explained_by(place, explanation, None))
    };
    let Held { runs, modules } = held_in(source);
    let mut found: Vec<(usize, Warning)> = runs
        .into_iter()
        .filter(|run| !run.kept)
        .map(|run| warned(run.at, quoted(&run.text), &PAGE_TEXT))
        .chain(modules.into_iter().map(|(start, end)| {
            let tag = source[start..end].split_whitespace().collect::<Vec<_>>();
            warned(start, shortened(&tag.join(" ")), &MODULE_UNREAD)
        }))
        .collect();
    found.sort_by_key(|(at, _)| *at);
    found.into_iter().map(|(_, warning)| warning).collect()
}

/// The text the page of the project at `root` keeps as written on purpose:
/// each run of text and each attribute a reader is told of an element marked
/// `translate="no"`, or in one. None without a page that is read.
pub(crate) fn page_kept(root: &Path) -> Vec<Kept> {
    runs_kept(root)
        .into_iter()
        .map(|(run, place)| Kept {
            by: KeptBy::Translate,
            place: Place {
                text: format!("'{}'", collapsed(&run.read)),
                ..place
            },
            others: Vec::new(),
            reason: None,
        })
        .collect()
}

/// Each text [`page_kept`] gives that is a whole one, as the page holds it,
/// and its place.
pub(crate) fn page_kept_texts(root: &Path) -> Vec<(String, Place)> {
    runs_kept(root)
        .into_iter()
        .filter(|(run, _)| run.whole)
        .map(|(run, place)| (run.read, place))
        .collect()
}

/// Each run the page of the project at `root` keeps, and its place.
fn runs_kept(root: &Path) -> Vec<(Run, Place)> {
    let Ok(Some(source)) = read_page(root) else {
        return Vec::new();
    };
    let lines = Lines::of(Cow::Borrowed(&source));
    held_in(&source)
        .runs
        .into_iter()
        .filter(|run| run.kept)
        .map(|run| {
            let place = place_of(&lines, PAGE, run.at, &quoted(&run.text));
            (run, place)
        })
        .collect()
}

/// The place of `text`, written at the byte offset `at` of the page at
/// `path`, whose lines are `lines`.
fn place_of(lines: &Lines<'_>, path: &str, at: usize, text: &str) -> Place {
    let (line, column) = lines.line_and_column(at);
    Place {
        path: path.to_owned(),
        line,
        column,
        text: on_one_line(text),
    }
}

/// `text` as a place shows it: in quotation marks, and shortened.
fn quoted(text: &str) -> String {
    format!("'{}'", shortened(text))
}

/// What the page of a project holds, when there is one, or why it cannot be
/// read.
pub(crate) type PageRead = Result<Option<String>, &'static str>;

/// The page of the project at `root`: none when there is none, and why it
/// is not read when it is not a regular file of UTF-8 text of at most
/// [`MAX_PAGE_BYTES`] in the project. A link is read where it leads, when
/// that is in the project.
pub(crate) fn read_page(root: &Path) -> PageRead {
    const UNREADABLE: &str = "it cannot be read";
    const TOO_LARGE: &str = "it is larger than 1 MiB";
    let path = root.join(PAGE);
    match fs::symlink_metadata(&path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(UNREADABLE),
        Ok(_) => {}
    }
    let (Ok(real), Ok(base)) = (fs::canonicalize(&path), fs::canonicalize(root)) else {
        return Err(UNREADABLE);
    };
    if !real.starts_with(&base) {
        return Err("it leads outside the project");
    }
    let metadata = fs::metadata(&real).map_err(|_| UNREADABLE)?;
    if !metadata.is_file() {
        return Err("it is not a regular file");
    }
    if metadata.len() > MAX_PAGE_BYTES {
        return Err(TOO_LARGE);
    }
    let mut bytes = Vec::new();
    fs::File::open(&real)
        .and_then(|file| file.take(MAX_PAGE_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|_| UNREADABLE)?;
    if bytes.len() as u64 > MAX_PAGE_BYTES {
        return Err(TOO_LARGE);
    }
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|_| "it is not UTF-8 text")
}

/// What a page holds that a build shows or runs as it is written.
#[derive(Debug, Default, PartialEq, Eq)]
struct Held {
    /// Each run of text a reader sees that holds a letter, and each such
    /// value of an attribute a reader is told, in the order they are written.
    runs: Vec<Run>,
    /// Each module written in the page: where its `<script>` starts, and
    /// where what it holds does.
    modules: Vec<(usize, usize)>,
}

/// A run of text a reader sees, or the value of an attribute a reader is
/// told.
#[derive(Debug, PartialEq, Eq)]
struct Run {
    /// The byte offset of its first character other than white space.
    at: usize,
    /// The text as a place shows it, its white space collapsed: as the page
    /// writes it, or the value of an attribute as a reader is told it.
    text: String,
    /// The text as the page holds it, each character reference read as what
    /// it writes.
    read: String,
    /// Whether its element, or one it is in, is marked `translate="no"`.
    kept: bool,
    /// Whether it is all the text that its element holds, a title aside, or
    /// the value of an attribute, rather than a part of a text.
    whole: bool,
}

/// What the page `source` holds that is shown or run as it is written.
fn held_in(source: &str) -> Held {
    let mut found = Vec::new();
    let mut modules = Vec::new();
    let mut open = Open::default();
    // Which runs are the text of an element, each with the element.
    let mut texts = Vec::new();
    let mut start = 0;
    let mut at = 0;
    while let Some(offset) = source[at..].find('<') {
        let tag = at + offset;
        let rest = &source[tag..];
        let (translated, element) = (open.translating(), open.place());
        // Where the text after the markup starts, the text the markup holds
        // as text, with whether it is translated, and the values of its
        // attributes a reader is told, with whether they are.
        let markup = if rest.starts_with("<!--") {
            Some((after(source, tag + 4, "-->"), None, Vec::new()))
        } else if rest.starts_with("<!") || rest.starts_with("<?") {
            Some((after(source, tag + 2, ">"), None, Vec::new()))
        } else if let Some(name) = rest.strip_prefix("</").and_then(tag_name) {
            let name = name.to_ascii_lowercase();
            if let Some(index) = open.innermost(&name) {
                open.truncate(index);
            }
            Some((after(source, tag + 2, ">"), None, Vec::new()))
        } else if let Some(name) = rest.strip_prefix('<').and_then(tag_name) {
            let name = name.to_ascii_lowercase();
            let StartTag {
                end,
                translate,
                attributes,
            } = start_tag(source, tag + 1 + name.len());
            end_implied(&mut open, &name);
            let own = translate.unwrap_or_else(|| open.translating());
            // An element's own `translate` says whether its attributes are.
            let told: Vec<(Attribute, bool)> = attributes
                .iter()
                .filter(|attribute| told(&name, attribute, &attributes))
                .map(|attribute| (attribute.clone(), own))
                .collect();
            if RAW.contains(&name.as_str()) {
                // What it holds runs to its end tag, after a `/>` too.
                let (close, next) = end_tag(source, end, &name);
                if holds_a_module(&name, &attributes) && !source[end..close].trim().is_empty() {
                    modules.push((tag, end));
                }
                Some((next, None, told))
            } else if RCDATA.contains(&name.as_str()) {
                // What it holds is text, whatever it looks like.
                let (close, next) = end_tag(source, end, &name);
                // A title, of the page or of a picture, is told as an `alt`
                // is, and not read with the text it is in.
                let element = (name != "title").then(|| open.add());
                Some((next, Some((end, close, own, element)), told))
            } else {
                // A `/>` ends no element that has content.
                if !VOID.contains(&name.as_str()) {
                    open.push(name, own);
                }
                Some((end, None, told))
            }
        } else {
            None
        };
        match markup {
            Some((next, held, told)) => {
                if let Some(run) = run(source, start, tag, translated) {
                    texts.push((found.len(), element));
                    found.push(run);
                }
                for (attribute, translated) in told {
                    collect_value(&attribute, translated, &mut found);
                }
                if let Some((from, to, translated, element)) = held {
                    if let Some(run) = run(source, from, to, translated) {
                        texts.extend(element.map(|element| (found.len(), element)));
                        found.push(run);
                    }
                }
                start = next;
                at = next;
            }
            // A `<` that opens no tag is text.
            None => at = tag + 1,
        }
    }
    if let Some(run) = run(source, start, source.len(), open.translating()) {
        texts.push((found.len(), open.place()));
        found.push(run);
    }
    for run in open.parts(&texts) {
        found[run].whole = false;
    }
    Held {
        runs: found,
        modules,
    }
}

/// Whether the element `name`, which has `attributes`, is a `script` whose
/// content is a module: one of that type that names no file, as what a
/// `script` with a `src` holds is not run.
fn holds_a_module(name: &str, attributes: &[Attribute]) -> bool {
    let value_of = |name: &str| {
        attributes
            .iter()
            .find(|attribute| attribute.name == name)
            .map_or("", |attribute| attribute.value.as_str())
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
}

impl Open {
    fn push(&mut self, name: String, translated: bool) {
        self.at
            .entry(name.clone())
            .or_default()
            .push(self.elements.len());
        let place = self.add();
        self.elements.push(Element {
            name,
            translated,
            place,
        });
    }

    /// The place of one more element, in the innermost open one.
    fn add(&mut self) -> usize {
        self.around.push(self.place());
        self.around.len()
    }

    /// End the element at `index`, and each element open in it.
    fn truncate(&mut self, index: usize) {
        while self.elements.len() > index {
            if let Some(element) = self.elements.pop() {
                if let Some(indexes) = self.at.get_mut(&element.name) {
                    indexes.pop();
                }
            }
        }
    }

    /// The index of the innermost open element named `name`.
    fn innermost(&self, name: &str) -> Option<usize> {
        self.at
            .get(name)
            .and_then(|indexes| indexes.last().copied())
    }

    /// The name of the innermost open element.
    fn top(&self) -> Option<&str> {
        self.elements.last().map(|element| element.name.as_str())
    }

    /// The place of the innermost open element, or of the page.
    fn place(&self) -> usize {
        self.elements.last().map_or(0, |element| element.place)
    }

    /// Those of `texts`, each with the place of the element whose text it is,
    /// that are not the only one there: the element, or one in it, holds more.
    fn parts(&self, texts: &[(usize, usize)]) -> Vec<usize> {
        let mut held = vec![0; self.around.len() + 1];
        for (_, element) in texts {
            held[*element] += 1;
        }
        // An element comes after the one it is in.
        for (index, around) in self.around.iter().enumerate().rev() {
            held[*around] += held[index + 1];
        }
        let parts = texts.iter().filter(|(_, element)| held[*element] > 1);
        parts.map(|(text, _)| *text).collect()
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
/// before a block.
fn end_implied(open: &mut Open, name: &str) {
    match name {
        "li" => end_within(open, &["li"], &ITEM_SCOPE),
        "dd" | "dt" => end_within(open, &["dd", "dt"], &ITEM_SCOPE),
        "option" | "optgroup" => {
            if open.top() == Some("option") {
                open.truncate(open.elements.len() - 1);
            }
            if name == "optgroup" && open.top() == Some("optgroup") {
                open.truncate(open.elements.len() - 1);
            }
        }
        "tr" => end_within(open, &["tr"], &["table"]),
        "td" | "th" => end_within(open, &["td", "th"], &["tr", "table"]),
        "rb" | "rp" | "rt" | "rtc" => end_within(open, &["rb", "rp", "rt", "rtc"], &["ruby"]),
        _ => {}
    }
    if CLOSES_P.contains(&name) {
        end_within(open, &["p"], &BUTTON_SCOPE);
    }
}

/// End the innermost open element named one of `names`, with the elements
/// open in it, unless one of `bounds` is open inside it. An element named
/// in both is the one to end.
fn end_within(open: &mut Open, names: &[&str], bounds: &[&str]) {
    let Some(target) = names.iter().filter_map(|name| open.innermost(name)).max() else {
        return;
    };
    let bound = bounds.iter().filter_map(|name| open.innermost(name)).max();
    if bound.is_none_or(|bound| bound <= target) {
        open.truncate(target);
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
/// starts with a letter.
fn tag_name(rest: &str) -> Option<&str> {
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
}

/// One attribute of a start tag.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Attribute {
    /// Its name, in lower case.
    name: String,
    /// Its value as written, empty without one.
    value: String,
    /// The byte offset of its value's first character, or of its name
    /// without a value.
    at: usize,
}

/// The attributes of a start tag from `from`, after its name.
fn start_tag(source: &str, from: usize) -> StartTag {
    let bytes = source.as_bytes();
    let mut index = from;
    let mut translate = None;
    let mut attributes = Vec::new();
    while index < bytes.len() {
        match bytes[index] {
            b'>' => {
                return StartTag {
                    end: index + 1,
                    translate,
                    attributes,
                }
            }
            byte if byte == b'/' || byte.is_ascii_whitespace() => index += 1,
            // Whatever else is there is in a name, a `=` that starts one too:
            // `:title` is another attribute than `title`.
            _ => {
                let name_end = bytes[index + 1..]
                    .iter()
                    .position(|byte| byte.is_ascii_whitespace() || b"=>/".contains(byte))
                    .map_or(bytes.len(), |end| index + 1 + end);
                let name = source[index..name_end].to_ascii_lowercase();
                let mut at = index;
                index = name_end;
                while index < bytes.len() && bytes[index].is_ascii_whitespace() {
                    index += 1;
                }
                let mut value = String::new();
                if index < bytes.len() && bytes[index] == b'=' {
                    index += 1;
                    while index < bytes.len() && bytes[index].is_ascii_whitespace() {
                        index += 1;
                    }
                    let (text, start, end) = attribute_value(source, index);
                    value = text;
                    at = start;
                    index = end;
                }
                if name == "translate" {
                    translate = translation(&value);
                }
                attributes.push(Attribute { name, value, at });
            }
        }
    }
    StartTag {
        end: bytes.len(),
        translate,
        attributes,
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

/// Whether `attribute` of the element `element`, which has `attributes`, is
/// one a reader is told: one HTML lists as translatable, or an `aria-`
/// attribute that holds text. The value of an `input` is a button's name
/// only on a button, and the `content` of a `meta` only where its name or
/// property shows it.
fn told(element: &str, attribute: &Attribute, attributes: &[Attribute]) -> bool {
    let value_of = |name: &str| {
        attributes
            .iter()
            .find(|attribute| attribute.name == name)
            .map(|attribute| attribute.value.to_ascii_lowercase())
    };
    match attribute.name.as_str() {
        "title" => true,
        name if TOLD_ARIA.contains(&name) => true,
        "abbr" => element == "th",
        "alt" => matches!(element, "area" | "img" | "input"),
        "download" => matches!(element, "a" | "area"),
        "label" => matches!(element, "optgroup" | "option" | "track"),
        "placeholder" => matches!(element, "input" | "textarea"),
        "value" => {
            element == "input"
                && value_of("type")
                    .is_some_and(|kind| matches!(kind.as_str(), "button" | "reset" | "submit"))
        }
        "content" => {
            element == "meta"
                && SHOWN_META
                    .iter()
                    .any(|(key, shown)| value_of(key).as_deref() == Some(*shown))
        }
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

/// An attribute's value at `from`, quoted or not, the offset where it
/// starts, inside its quote, and the offset after it.
fn attribute_value(source: &str, from: usize) -> (String, usize, usize) {
    let rest = &source[from..];
    for quote in ['"', '\''] {
        if let Some(inner) = rest.strip_prefix(quote) {
            let end = inner.find(quote).unwrap_or(inner.len());
            return (inner[..end].to_owned(), from + 1, from + 1 + end + 1);
        }
    }
    let end = rest
        .find(|ch: char| ch.is_ascii_whitespace() || ch == '>')
        .unwrap_or(rest.len());
    (rest[..end].to_owned(), from, from + end)
}

/// Add the value of `attribute`, when it holds a letter.
fn collect_value(attribute: &Attribute, translated: bool, found: &mut Vec<Run>) {
    let read = decoded(&attribute.value, true);
    if !read.chars().any(char::is_alphabetic) {
        return;
    }
    found.push(Run {
        at: attribute.at + space_before(&attribute.value),
        text: collapsed(&read),
        read,
        kept: !translated,
        whole: true,
    });
}

/// The text of `source[start..end]`, when it holds a letter.
fn run(source: &str, start: usize, end: usize, translated: bool) -> Option<Run> {
    let text = &source[start..end];
    let read = decoded(text, false);
    if !read.chars().any(char::is_alphabetic) {
        return None;
    }
    Some(Run {
        at: start + space_before(text),
        text: collapsed(text),
        read,
        kept: !translated,
        whole: true,
    })
}

/// The words of `text`, with one space between them, whatever white space the
/// text has there.
pub(crate) fn words(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `text` with each run of white space as one space, and none around it, as a
/// page shows it. What a page takes for white space is ASCII: a wide space, or
/// one that does not break, is a character of the text.
pub(crate) fn collapsed(text: &str) -> String {
    text.split_ascii_whitespace().collect::<Vec<_>>().join(" ")
}

/// How many bytes of white space `text` starts with.
fn space_before(text: &str) -> usize {
    text.len() - text.trim_ascii_start().len()
}

/// `text` with each character reference, such as `&nbsp;`, `&#169;`, or
/// `&#xA9;`, as the text it writes; one HTML does not name is shown as it
/// is written. An `attribute` has its own rule of where one ends.
fn decoded(text: &str, attribute: bool) -> String {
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

fn shortened(text: &str) -> String {
    if text.chars().count() <= SHOWN {
        text.to_owned()
    } else {
        let mut shown: String = text.chars().take(SHOWN - 1).collect();
        shown.push('…');
        shown
    }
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

    /// Each warning of a page as its code, its place, and the text there.
    fn told_of(source: &str) -> Vec<String> {
        warnings_in_page("a.html", source)
            .iter()
            .map(|warning| format!("{} {}", warning.reason, warning.place))
            .collect()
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
        assert_eq!(
            warnings_in_page("about.html", page)
                .iter()
                .map(|warning| warning.place.to_string())
                .collect::<Vec<_>>(),
            [
                "about.html:1:12  'Hint here'",
                "about.html:2:10  'Text'",
                "about.html:2:27  'Logo'",
                "about.html:3:77  'Again'",
            ]
        );
    }

    #[test]
    fn a_module_written_in_a_page_is_told_of_where_it_starts() {
        let page = concat!(
            "<title>Inbox</title>\n",
            "<body>\n",
            "  <script type=\"module\">\n    document.title = 'Script'\n  </script>\n",
            "  <p>Read</p>\n",
            "  <SCRIPT\n    async\n    TYPE=Module>show('</p>')</SCRIPT>\n",
            "</body>\n",
        );
        assert_eq!(
            told_of(page),
            [
                "page-text a.html:1:8  'Inbox'",
                "module-unread a.html:3:3  <script type=\"module\">",
                "page-text a.html:6:6  'Read'",
                "module-unread a.html:7:3  <SCRIPT async TYPE=Module>",
            ]
        );
    }

    #[test]
    fn a_script_that_holds_no_module_is_not_told_of() {
        for page in [
            // One that names its file, whose content is not run.
            "<script type=\"module\" src=\"/src/main.ts\"></script>",
            "<script type=\"module\" src=\"/src/main.ts\">show('Read')</script>",
            // One that holds nothing.
            "<script type=\"module\"></script>",
            "<script type=\"module\">\n  </script>",
            // One of another type, which is not bundled.
            "<script>show('Read')</script>",
            "<script type=\"application/json\">{ \"a\": \"Read\" }</script>",
            "<script type=\"importmap\">{ \"imports\": {} }</script>",
            // What only looks like one.
            "<!-- <script type=\"module\">show('Read')</script> -->",
            "<title translate=\"no\"><script type=\"module\">show('Read')</script></title>",
            "<style type=\"module\">p::before { content: 'Read' }</style>",
        ] {
            assert_eq!(told_of(page), Vec::<String>::new(), "{page}");
        }
        // An empty `src` names no file, as a build reads it.
        let page = "<script type=\"module\" src=\"\">show('Read')</script>";
        assert_eq!(told_of(page).len(), 1);
    }

    #[test]
    fn a_control_character_of_a_page_is_escaped() {
        assert_eq!(
            told_of("<p>Read\u{1b}[31m\tme\r\nnow</p>"),
            ["page-text a.html:1:4  'Read\\x1b[31m me now'"]
        );
    }

    #[test]
    fn a_page_of_many_texts_is_placed_without_reading_it_for_each() {
        // Read again for each text, 200,000 of them would take minutes.
        let page = "<p>a</p>\n".repeat(200_000);
        let started = std::time::Instant::now();
        let warnings = warnings_in_page("licenses.html", &page);
        assert!(started.elapsed() < std::time::Duration::from_secs(20));
        assert_eq!(warnings.len(), 200_000);
        assert_eq!(
            warnings[199_999].place.to_string(),
            "licenses.html:200000:4  'a'"
        );
    }

    #[test]
    fn what_a_page_keeps_is_what_its_translate_attributes_say() {
        let dir = tempfile::tempdir().unwrap();
        assert!(page_kept(dir.path()).is_empty());
        fs::write(
            dir.path().join(PAGE),
            concat!(
                "<title translate=\"no\">Acme</title>\n",
                "<nav translate=\"no\"><button title=\"Nihongo\">日本語</button> × ",
                "<b translate=\"yes\">Languages</b></nav>\n",
                "<img translate=\"no\" alt=\"Acme logo\"><p>Shown</p>\n",
                "<!-- none --><script translate=\"no\">const a = 'code'</script>\n",
            ),
        )
        .unwrap();
        let kept = page_kept(dir.path());
        let places: Vec<String> = kept.iter().map(|kept| kept.place.to_string()).collect();
        assert_eq!(
            places,
            [
                "index.html:1:23  'Acme'",
                "index.html:2:36  'Nihongo'",
                "index.html:2:45  '日本語'",
                "index.html:3:26  'Acme logo'",
            ]
        );
        assert!(kept
            .iter()
            .all(|kept| kept.by == KeptBy::Translate && kept.reason.is_none()));
        // The rest is warned of, and nothing is both.
        let warned: Vec<String> = page_warnings(dir.path())
            .iter()
            .map(|warning| warning.place.text.clone())
            .collect();
        assert_eq!(warned, ["'Languages'", "'Shown'"]);
    }

    #[test]
    fn a_reference_a_kept_text_shows_is_read_once() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join(PAGE),
            concat!(
                "<img translate=\"no\" alt=\" &amp;lt;b&amp;gt;\n for bold\">",
                "<p translate=\"no\"> &amp;lt;b&amp;gt;\n for bold</p>",
            ),
        )
        .unwrap();
        let read: Vec<String> = page_kept_texts(dir.path())
            .into_iter()
            .map(|(text, _)| text)
            .collect();
        assert_eq!(read, [" &lt;b&gt;\n for bold", " &lt;b&gt;\n for bold"]);
        // So it is where the text is listed, on one line.
        let kept = page_kept(dir.path());
        let listed: Vec<&str> = kept.iter().map(|kept| kept.place.text.as_str()).collect();
        assert_eq!(listed, ["'&lt;b&gt; for bold'", "'&lt;b&gt; for bold'"]);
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
                let dir = tempfile::tempdir().unwrap();
                fs::write(dir.path().join(PAGE), &page).unwrap();
                let texts: Vec<String> = page_kept_texts(dir.path())
                    .into_iter()
                    .map(|(text, _)| words(&text))
                    .collect();
                assert_eq!(texts, expected, "{page}");
                // Each run is kept, whole or not.
                let kept = page_kept(dir.path()).len();
                assert_eq!(kept, held_in(&page).runs.len(), "{page}");
            }
        }
    }

    #[test]
    fn all_of_a_text_the_page_keeps_is_given_as_a_reader_sees_it() {
        let dir = tempfile::tempdir().unwrap();
        let long = "Acme Mail, the mail of the people who make everything at ";
        fs::write(
            dir.path().join(PAGE),
            format!("<title translate=\"no\">{long}\n  Tom &amp; Co</title>"),
        )
        .unwrap();
        let kept = page_kept(dir.path());
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].place.location(), "index.html:1:23");
        assert_eq!(kept[0].place.text, format!("'{long}Tom & Co'"));
    }

    /// The whole of each text the page `source` keeps.
    fn kept_whole(source: &str) -> Vec<String> {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(PAGE), source).unwrap();
        page_kept(dir.path())
            .into_iter()
            .map(|kept| kept.place.text)
            .collect()
    }

    #[test]
    fn a_space_that_is_a_character_of_a_kept_text_stays_in_it() {
        assert_eq!(
            kept_whole(concat!(
                "<p translate=\"no\">\n  \u{3000}お問い合わせ\u{3000}窓口</p>",
                "<img translate=\"no\" alt=\"\tNo.&nbsp;5\r\n  of\u{c}six\">",
            )),
            ["'\u{3000}お問い合わせ\u{3000}窓口'", "'No.\u{a0}5 of six'"]
        );
    }

    #[test]
    fn the_value_of_an_attribute_is_shown_as_a_reader_is_told_it() {
        assert_eq!(
            told_of("<img alt=\"Tom &amp; Co\"><p>Tom &amp; Co</p>"),
            [
                "page-text a.html:1:11  'Tom & Co'",
                "page-text a.html:1:28  'Tom &amp; Co'",
            ]
        );
    }

    #[test]
    fn a_text_that_starts_with_a_wide_space_is_placed_at_it() {
        assert_eq!(
            told_of("<p> \u{3000}窓口</p><img alt=\" \u{3000}Desk\">"),
            [
                "page-text a.html:1:5  '\u{3000}窓口'",
                "page-text a.html:1:23  '\u{3000}Desk'",
            ]
        );
    }

    #[test]
    fn text_after_the_last_tag_is_kept_by_an_element_that_never_ends() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join(PAGE),
            "<p translate=\"no\"><b>Acme</b> Mail",
        )
        .unwrap();
        let kept: Vec<String> = page_kept(dir.path())
            .iter()
            .map(|kept| kept.place.to_string())
            .collect();
        assert_eq!(kept, ["index.html:1:22  'Acme'", "index.html:1:31  'Mail'"]);
        assert!(page_warnings(dir.path()).is_empty());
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
    fn each_text_is_placed_at_its_first_character() {
        let page = "<title>\n  Inbox</title>\n<p>日本語 <b>bold</b></p>\n";
        let found = texts(page);
        assert_eq!(
            found
                .iter()
                .map(|(at, _)| Lines::of(Cow::Borrowed(page)).line_and_column(*at))
                .collect::<Vec<_>>(),
            [(2, 3), (3, 4), (3, 11)]
        );
    }

    #[test]
    fn the_page_of_a_project_is_warned_of_text_by_text() {
        let dir = tempfile::tempdir().unwrap();
        assert!(page_warnings(dir.path()).is_empty());
        let long = "word ".repeat(20);
        fs::write(
            dir.path().join(PAGE),
            format!("<title>Inbox</title>\n<p translate=\"no\">Acme</p>\n<p>{long}</p>\n"),
        )
        .unwrap();
        let warnings = page_warnings(dir.path());
        let places: Vec<String> = warnings
            .iter()
            .map(|warning| warning.place.to_string())
            .collect();
        assert_eq!(
            places,
            [
                "index.html:1:8  'Inbox'",
                "index.html:3:4  'word word word word word word word word…'",
            ]
        );
        assert!(warnings.iter().all(|warning| warning.reason == "page-text"));
        // A page that is not UTF-8 text is not read, and says so.
        fs::write(dir.path().join(PAGE), b"<title>Inbox\xff</title>").unwrap();
        assert_eq!(unread(dir.path()), ["index.html:1:1  it is not UTF-8 text"]);
        // So does one larger than the bound, and one that is a directory.
        let large = format!("<title>Inbox</title>{}", " ".repeat(1024 * 1024));
        fs::write(dir.path().join(PAGE), large).unwrap();
        assert_eq!(
            unread(dir.path()),
            ["index.html:1:1  it is larger than 1 MiB"]
        );
        fs::remove_file(dir.path().join(PAGE)).unwrap();
        fs::create_dir(dir.path().join(PAGE)).unwrap();
        assert_eq!(
            unread(dir.path()),
            ["index.html:1:1  it is not a regular file"]
        );
    }

    /// The places of the warnings that `root`'s page is not read.
    fn unread(root: &Path) -> Vec<String> {
        let warnings = page_warnings(root);
        assert!(warnings
            .iter()
            .all(|warning| warning.reason == "page-unread"));
        warnings
            .iter()
            .map(|warning| warning.place.to_string())
            .collect()
    }

    #[test]
    fn a_void_element_holds_nothing_whatever_it_says() {
        assert_eq!(
            shown("<p>Inbox <img translate=\"no\" src=\"/a.png\"> Read</p>"),
            ["Inbox", "Read"]
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_page_is_read_through_a_link_in_the_project_and_a_pipe_is_not_waited_on() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("app");
        fs::create_dir(&root).unwrap();
        let real = root.join("real.html");
        fs::write(&real, "<title>Inbox</title>").unwrap();
        std::os::unix::fs::symlink(&real, root.join(PAGE)).unwrap();
        assert_eq!(page_warnings(&root)[0].reason, "page-text");
        // A link out of the project is not read, and says so.
        let outside = dir.path().join("outside.html");
        fs::write(&outside, "<title>Secret</title>").unwrap();
        fs::remove_file(root.join(PAGE)).unwrap();
        std::os::unix::fs::symlink(&outside, root.join(PAGE)).unwrap();
        assert_eq!(
            unread(&root),
            ["index.html:1:1  it leads outside the project"]
        );
        // Nor is a link that leads nowhere.
        fs::remove_file(root.join(PAGE)).unwrap();
        std::os::unix::fs::symlink(dir.path().join("gone.html"), root.join(PAGE)).unwrap();
        assert_eq!(unread(&root), ["index.html:1:1  it cannot be read"]);
        fs::remove_file(root.join(PAGE)).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let status = std::process::Command::new("mkfifo")
            .arg(dir.path().join(PAGE))
            .status()
            .unwrap();
        assert!(status.success());
        let (send, receive) = std::sync::mpsc::channel();
        let root = dir.path().to_owned();
        std::thread::spawn(move || {
            let _ = send.send(unread(&root));
        });
        let found = receive
            .recv_timeout(std::time::Duration::from_secs(20))
            .expect("the page waits on a pipe");
        assert_eq!(found, ["index.html:1:1  it is not a regular file"]);
    }
}
