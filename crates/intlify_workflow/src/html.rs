// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The text of the project's `index.html`, which no build reads.
//!
//! Vite serves `index.html` as it is, so the text of its elements, the
//! title among them, is shown as written in every locale. What `<script>`
//! and `<style>` hold is not text a reader sees, nor are comments, nor is a
//! run without a letter, such as `×`. An element marked `translate="no"`,
//! and what it holds unless an element in it says `translate="yes"`, keeps
//! its text as written on purpose. The page is read as HTML reads it in
//! these respects: a `/>` ends no element that has content, and an `li`, a
//! `p`, or an `option` whose end tag is left out ends where the next one
//! starts.

use std::fs;
use std::io::Read as _;
use std::path::Path;

use intlify_authoring::explanation::Explanation;

use crate::identity::{Explained, Warning};
use crate::place::Place;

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

/// The elements whose end tag may be left out before another of the same
/// name, such as an `li` before the next `li`.
const SIBLINGS: [&str; 11] = [
    "dd", "dt", "li", "optgroup", "option", "p", "rp", "rt", "td", "th", "tr",
];

/// What the warning of text in the page means, and what to do about it.
pub const PAGE_TEXT: Explanation = Explanation {
    code: "page-text",
    meaning: "Text in `index.html` is not read, so it is shown as written in every locale.",
    fix: "Write UI text in a source file with `intent()`, such as `document.title = intent('Inbox')`; mark text that stays as written, such as a language's own name, with `translate=\"no\"`.",
};

/// A warning for each run of text a reader sees in the page of the project
/// at `root`, outside an element marked `translate="no"`; none without a
/// page, or with one that is not a regular file of UTF-8 text of at most
/// [`MAX_PAGE_BYTES`], a link followed.
pub(crate) fn page_warnings(root: &Path) -> Vec<Warning> {
    let Some(source) = read_page(&root.join(PAGE)) else {
        return Vec::new();
    };
    texts(&source)
        .into_iter()
        .map(|(at, text)| {
            let (line, column) = line_and_column(&source, at);
            Warning {
                place: Place {
                    path: PAGE.to_owned(),
                    line,
                    column,
                    text: format!("'{}'", shortened(&text)),
                },
                reason: PAGE_TEXT.code.to_owned(),
                explained: Some(Explained {
                    about: None,
                    meaning: PAGE_TEXT.meaning.to_owned(),
                    fix: PAGE_TEXT.fix.to_owned(),
                }),
            }
        })
        .collect()
}

fn read_page(path: &Path) -> Option<String> {
    let metadata = fs::metadata(path).ok()?;
    if !metadata.is_file() || metadata.len() > MAX_PAGE_BYTES {
        return None;
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .and_then(|file| file.take(MAX_PAGE_BYTES + 1).read_to_end(&mut bytes))
        .ok()?;
    if bytes.len() as u64 > MAX_PAGE_BYTES {
        return None;
    }
    String::from_utf8(bytes).ok()
}

/// Each run of text a reader sees in `source`, outside an element marked
/// `translate="no"`: the byte offset of its first character other than
/// white space, and the run with its white space collapsed.
fn texts(source: &str) -> Vec<(usize, String)> {
    let mut found = Vec::new();
    // Each open element's name, and whether its text is translated.
    let mut open: Vec<(String, bool)> = Vec::new();
    let mut start = 0;
    let mut at = 0;
    while let Some(offset) = source[at..].find('<') {
        let tag = at + offset;
        let rest = &source[tag..];
        let translated = translating(&open);
        let next = if rest.starts_with("<!--") {
            Some(after(source, tag + 4, "-->"))
        } else if rest.starts_with("<!") || rest.starts_with("<?") {
            Some(after(source, tag + 2, ">"))
        } else if let Some(name) = rest.strip_prefix("</").and_then(tag_name) {
            let name = name.to_ascii_lowercase();
            if let Some(index) = open.iter().rposition(|(open, _)| *open == name) {
                open.truncate(index);
            }
            Some(after(source, tag + 2, ">"))
        } else if let Some(name) = rest.strip_prefix('<').and_then(tag_name) {
            let name = name.to_ascii_lowercase();
            let (end, translate) = start_tag(source, tag + 1 + name.len());
            if RAW.contains(&name.as_str()) {
                // What it holds runs to its end tag, after a `/>` too.
                Some(raw_end(source, end, &name))
            } else {
                if SIBLINGS.contains(&name.as_str())
                    && open.last().is_some_and(|(last, _)| *last == name)
                {
                    open.pop();
                }
                // A `/>` ends no element that has content.
                if !VOID.contains(&name.as_str()) {
                    let inherited = translating(&open);
                    open.push((name, translate.unwrap_or(inherited)));
                }
                Some(end)
            }
        } else {
            None
        };
        match next {
            Some(next) => {
                if translated {
                    collect(source, start, tag, &mut found);
                }
                start = next;
                at = next;
            }
            // A `<` that opens no tag is text.
            None => at = tag + 1,
        }
    }
    if translating(&open) {
        collect(source, start, source.len(), &mut found);
    }
    found
}

/// Whether the text in the innermost of `open` is translated.
fn translating(open: &[(String, bool)]) -> bool {
    open.last().is_none_or(|(_, translated)| *translated)
}

/// The offset after the first `end` at or after `from`, or the end of
/// `source`.
fn after(source: &str, from: usize, end: &str) -> usize {
    source
        .get(from..)
        .and_then(|rest| rest.find(end))
        .map_or(source.len(), |index| from + index + end.len())
}

/// The offset after the end tag of the element `name` whose content starts
/// at `from`, written in any case, or the end of `source`.
fn raw_end(source: &str, from: usize, name: &str) -> usize {
    let mut at = from;
    while let Some(offset) = source.get(at..).and_then(|rest| rest.find("</")) {
        let word = at + offset + 2;
        let named = source
            .get(word..word + name.len())
            .is_some_and(|word| word.eq_ignore_ascii_case(name));
        let ended = source
            .get(word + name.len()..)
            .is_some_and(|rest| !rest.starts_with(|ch: char| ch.is_ascii_alphanumeric()));
        if named && ended {
            return after(source, word + name.len(), ">");
        }
        at = word;
    }
    source.len()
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

/// Add the text of `source[start..end]`, when it holds a letter outside its
/// character references, such as `&nbsp;`.
fn collect(source: &str, start: usize, end: usize, found: &mut Vec<(usize, String)>) {
    let text = &source[start..end];
    if !without_references(text).chars().any(char::is_alphabetic) {
        return;
    }
    let first = text.len() - text.trim_start().len();
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    found.push((start + first, collapsed));
}

/// `text` without its character references, such as `&nbsp;` or `&#169;`.
fn without_references(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(index) = rest.find('&') {
        out.push_str(&rest[..index]);
        let after = &rest[index + 1..];
        let name = after
            .find(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '#'))
            .unwrap_or(after.len());
        if name > 0 && after[name..].starts_with(';') {
            rest = &after[name + 1..];
        } else {
            out.push('&');
            rest = after;
        }
    }
    out.push_str(rest);
    out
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
            "<div><p translate=\"no\">Acme<div>Read</div></div>",
        );
        assert_eq!(shown(page), ["Inbox", "Euro"]);
    }

    #[test]
    fn a_run_without_a_letter_is_not_text_to_translate() {
        let page = concat!(
            "<button>×</button><footer>&copy; 2024 &nbsp;|&nbsp; 12:00 &#169;</footer>",
            "<p>&copy; 2024 Acme</p><p>AT&amp;T</p><p>& 1</p><p>日本</p>",
        );
        assert_eq!(shown(page), ["&copy; 2024 Acme", "AT&amp;T", "日本"]);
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
        // A page that is not UTF-8 text is not read.
        fs::write(dir.path().join(PAGE), b"<title>Inbox\xff</title>").unwrap();
        assert!(page_warnings(dir.path()).is_empty());
        // Nor is one larger than the bound.
        let large = format!("<title>Inbox</title>{}", " ".repeat(1024 * 1024));
        fs::write(dir.path().join(PAGE), large).unwrap();
        assert!(page_warnings(dir.path()).is_empty());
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
    fn a_page_is_read_through_a_link_and_a_pipe_is_not_waited_on() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real.html");
        fs::write(&real, "<title>Inbox</title>").unwrap();
        std::os::unix::fs::symlink(&real, dir.path().join(PAGE)).unwrap();
        assert_eq!(page_warnings(dir.path()).len(), 1);
        fs::remove_file(dir.path().join(PAGE)).unwrap();
        let status = std::process::Command::new("mkfifo")
            .arg(dir.path().join(PAGE))
            .status()
            .unwrap();
        assert!(status.success());
        let (send, receive) = std::sync::mpsc::channel();
        let root = dir.path().to_owned();
        std::thread::spawn(move || {
            let _ = send.send(page_warnings(&root).len());
        });
        let found = receive
            .recv_timeout(std::time::Duration::from_secs(20))
            .expect("the page waits on a pipe");
        assert_eq!(found, 0);
    }
}
