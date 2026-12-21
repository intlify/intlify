// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The text of the project's `index.html`, which no build reads.
//!
//! Vite serves `index.html` as it is, so the text of its elements, the
//! title among them, is shown as written in every locale. What `<script>`
//! and `<style>` hold is not text a reader sees, nor are comments, nor is a
//! run without a letter, such as `×` or `&copy; 2024`, its character
//! references read as what they write. An element marked
//! `translate="no"`, and what it holds unless an element in it says
//! `translate="yes"`, keeps its text as written on purpose. The page is
//! read as HTML reads it where that decides which element holds a run: what
//! `<title>` and `<textarea>` hold is text, a `/>` ends no element that has
//! content, and an element whose end tag is left out ends where HTML ends
//! it, such as a `p` before a `div` or an `li` before the next.

use std::collections::HashMap;
use std::fs;
use std::io::{self, Read as _};
use std::path::Path;

use intlify_authoring::explanation::Explanation;

use crate::identity::{Explained, Warning};
use crate::place::Place;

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
    meaning: "Text in `index.html` is not read, so it is shown as written in every locale.",
    fix: "Write UI text in a source file with `intent()`, such as `document.title = intent('Inbox')`; mark text that stays as written, such as a language's own name, with `translate=\"no\"`.",
};

/// What the warning of a page that is there and not read means, and what
/// to do about it.
pub const PAGE_UNREAD: Explanation = Explanation {
    code: "page-unread",
    meaning: "`index.html` is not read, so its text is not checked; a page is read when it is a regular file of UTF-8 text of at most 1 MiB in the project.",
    fix: "Keep `index.html` a regular file of UTF-8 text of at most 1 MiB in the project, with its UI text written in source files.",
};

/// A warning for each run of text a reader sees in the page of the project
/// at `root`, outside an element marked `translate="no"`; none without a
/// page, and one that says why for a page that is there and not read.
pub(crate) fn page_warnings(root: &Path) -> Vec<Warning> {
    let source = match read_page(root) {
        Ok(Some(source)) => source,
        Ok(None) => return Vec::new(),
        Err(why) => {
            return vec![warning(
                Place {
                    path: PAGE.to_owned(),
                    line: 1,
                    column: 1,
                    text: why.to_owned(),
                },
                &PAGE_UNREAD,
            )];
        }
    };
    texts(&source)
        .into_iter()
        .map(|(at, text)| {
            let (line, column) = line_and_column(&source, at);
            let place = Place {
                path: PAGE.to_owned(),
                line,
                column,
                text: format!("'{}'", shortened(&text)),
            };
            warning(place, &PAGE_TEXT)
        })
        .collect()
}

fn warning(place: Place, explanation: &Explanation) -> Warning {
    Warning {
        place,
        reason: explanation.code.to_owned(),
        explained: Some(Explained {
            about: None,
            meaning: explanation.meaning.to_owned(),
            fix: explanation.fix.to_owned(),
        }),
    }
}

/// The page of the project at `root`: none when there is none, and why it
/// is not read when it is not a regular file of UTF-8 text of at most
/// [`MAX_PAGE_BYTES`] in the project. A link is read where it leads, when
/// that is in the project.
fn read_page(root: &Path) -> Result<Option<String>, &'static str> {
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

/// Each run of text a reader sees in `source`, outside an element marked
/// `translate="no"`: the byte offset of its first character other than
/// white space, and the run with its white space collapsed.
fn texts(source: &str) -> Vec<(usize, String)> {
    let mut found = Vec::new();
    let mut open = Open::default();
    let mut start = 0;
    let mut at = 0;
    while let Some(offset) = source[at..].find('<') {
        let tag = at + offset;
        let rest = &source[tag..];
        let translated = open.translating();
        // Where the text after the markup starts, and the text the markup
        // holds as text, with whether it is translated.
        let markup = if rest.starts_with("<!--") {
            Some((after(source, tag + 4, "-->"), None))
        } else if rest.starts_with("<!") || rest.starts_with("<?") {
            Some((after(source, tag + 2, ">"), None))
        } else if let Some(name) = rest.strip_prefix("</").and_then(tag_name) {
            let name = name.to_ascii_lowercase();
            if let Some(index) = open.innermost(&name) {
                open.truncate(index);
            }
            Some((after(source, tag + 2, ">"), None))
        } else if let Some(name) = rest.strip_prefix('<').and_then(tag_name) {
            let name = name.to_ascii_lowercase();
            let (end, translate) = start_tag(source, tag + 1 + name.len());
            end_implied(&mut open, &name);
            let own = translate.unwrap_or_else(|| open.translating());
            if RAW.contains(&name.as_str()) {
                // What it holds runs to its end tag, after a `/>` too.
                Some((end_tag(source, end, &name).1, None))
            } else if RCDATA.contains(&name.as_str()) {
                // What it holds is text, whatever it looks like.
                let (close, next) = end_tag(source, end, &name);
                Some((next, Some((end, close, own))))
            } else {
                // A `/>` ends no element that has content.
                if !VOID.contains(&name.as_str()) {
                    open.push(name, own);
                }
                Some((end, None))
            }
        } else {
            None
        };
        match markup {
            Some((next, held)) => {
                if translated {
                    collect(source, start, tag, &mut found);
                }
                if let Some((from, to, true)) = held {
                    collect(source, from, to, &mut found);
                }
                start = next;
                at = next;
            }
            // A `<` that opens no tag is text.
            None => at = tag + 1,
        }
    }
    if open.translating() {
        collect(source, start, source.len(), &mut found);
    }
    found
}

/// The elements open at a point of the page, innermost last, with where
/// each name is open, so that what a tag ends is found without walking
/// them.
#[derive(Default)]
struct Open {
    /// Each open element's name, and whether its text is translated.
    elements: Vec<(String, bool)>,
    /// The index in `elements` of each open element of each name, in order.
    at: HashMap<String, Vec<usize>>,
}

impl Open {
    fn push(&mut self, name: String, translated: bool) {
        self.at
            .entry(name.clone())
            .or_default()
            .push(self.elements.len());
        self.elements.push((name, translated));
    }

    /// End the element at `index`, and each element open in it.
    fn truncate(&mut self, index: usize) {
        while self.elements.len() > index {
            if let Some((name, _)) = self.elements.pop() {
                if let Some(indexes) = self.at.get_mut(&name) {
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
        self.elements.last().map(|(name, _)| name.as_str())
    }

    /// Whether the text in the innermost open element is translated.
    fn translating(&self) -> bool {
        self.elements
            .last()
            .is_none_or(|(_, translated)| *translated)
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

/// The attributes of a start tag from `from`, after its name: the offset
/// after its `>`, and what its `translate` attribute says, if anything.
fn start_tag(source: &str, from: usize) -> (usize, Option<bool>) {
    let bytes = source.as_bytes();
    let mut index = from;
    let mut translate = None;
    while index < bytes.len() {
        match bytes[index] {
            b'>' => return (index + 1, translate),
            byte if byte.is_ascii_alphabetic() => {
                let name_end = source[index..]
                    .find(|ch: char| ch.is_whitespace() || matches!(ch, '=' | '>' | '/'))
                    .map_or(bytes.len(), |end| index + end);
                let name = source[index..name_end].to_ascii_lowercase();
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
                    let (text, end) = attribute_value(source, index);
                    value = text;
                    index = end;
                }
                if name == "translate" {
                    translate = translation(&value);
                }
            }
            _ => index += 1,
        }
    }
    (bytes.len(), translate)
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

/// An attribute's value at `from`, quoted or not, and the offset after it.
fn attribute_value(source: &str, from: usize) -> (String, usize) {
    let rest = &source[from..];
    for quote in ['"', '\''] {
        if let Some(inner) = rest.strip_prefix(quote) {
            let end = inner.find(quote).unwrap_or(inner.len());
            return (inner[..end].to_owned(), from + 1 + end + 1);
        }
    }
    let end = rest
        .find(|ch: char| ch.is_whitespace() || ch == '>')
        .unwrap_or(rest.len());
    (rest[..end].to_owned(), from + end)
}

/// Add the text of `source[start..end]`, when it holds a letter, its
/// character references read as what they write.
fn collect(source: &str, start: usize, end: usize, found: &mut Vec<(usize, String)>) {
    let text = &source[start..end];
    if !decoded(text).chars().any(char::is_alphabetic) {
        return;
    }
    let first = text.len() - text.trim_start().len();
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    found.push((start + first, collapsed));
}

/// `text` with each character reference, such as `&nbsp;`, `&#169;`, or
/// `&#xA9;`, as the text it writes; one HTML does not name is shown as it
/// is written.
fn decoded(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(index) = rest.find('&') {
        out.push_str(&rest[..index]);
        let after = &rest[index + 1..];
        if let Some((written, length)) = reference(after) {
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
/// A number is read with or without its `;`. A name is one HTML names with
/// its `;`, or else the longest name a page may write without its `;` that
/// starts it, as `&copy` in `&copy2024`.
fn reference(text: &str) -> Option<(String, usize)> {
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
            .and_then(char::from_u32)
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
    (1..=length).rev().find_map(|end| {
        let prefix = &name[..end];
        LEGACY
            .binary_search(&prefix)
            .ok()
            .and_then(|_| named(prefix))
            .map(|written| (written.to_owned(), end))
    })
}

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

/// The line and the column, both from 1, of the byte offset `at` of
/// `source`, the column counted in characters.
fn line_and_column(source: &str, at: usize) -> (usize, usize) {
    let before = &source[..at];
    let line = before.matches('\n').count() + 1;
    let column = before
        .rsplit('\n')
        .next()
        .map_or(0, |last| last.chars().count())
        + 1;
    (line, column)
}

#[cfg(test)]
mod tests {
    use super::*;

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
            "  <p>&nbsp;</p><br><img alt=\"Logo\" src=\"/logo.svg\" />\n",
            "</body>\n",
        );
        assert!(shown(page).is_empty(), "{:?}", shown(page));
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
            decoded("a &amp b &lt;c&gt; &#169; &#xa9; &x;"),
            "a & b <c> © © &x;"
        );
        assert_eq!(
            decoded("&copy2024 &notit; &heartsuit; &fjlig; &AMP;"),
            "©2024 ¬it; ♥ fj &"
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
                .map(|(at, _)| line_and_column(page, *at))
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
