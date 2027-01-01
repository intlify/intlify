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
use std::fs;
use std::io::Read as _;
use std::path::Path;

use intlify_authoring::explanation::Explanation;
use intlify_authoring_js::markup::{collapsed, held_in, Held, Run};

use crate::deferred::{Answer, Deferrable, Record};
use crate::identity::{About, Warning};
use crate::kept::{Kept, KeptBy};
use crate::names::{self, Directories};
use crate::place::{on_one_line, Lines, Place};
use crate::sources::MODULE_UNREAD;

/// The page Vite serves, at the project root.
pub const PAGE: &str = "index.html";

/// The largest page read; a larger one is not read.
const MAX_PAGE_BYTES: u64 = 1024 * 1024;

/// The longest text a place shows, in characters.
const SHOWN: usize = 40;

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
    meaning: "The page is not read, so its text is not checked; a page is read when its path names one regular file of UTF-8 text of at most 1 MiB in the project.",
    fix: "Keep the page a regular file of UTF-8 text of at most 1 MiB in the project, with its UI text written in source files.",
};

/// What is told of a page.
#[derive(Debug, Default)]
pub struct Told {
    /// A warning for each run of text a reader sees and each attribute a reader
    /// is told, outside an element marked `translate="no"`; and one for each
    /// module written in it.
    pub warnings: Vec<Warning>,
    /// Those whose author put them off, which are not among the others.
    pub put_off: Vec<Warning>,
    /// The places whose author may put them off, those that did among them;
    /// `None` of a page that could not be read.
    pub(crate) found: Option<Vec<Deferrable>>,
    /// The text of each place that is put off, as the page holds it.
    pub(crate) texts: Vec<String>,
}

/// What is told of the page of the project at `root`, as [`told_once_read`]
/// gives it.
pub(crate) fn told_of_page(root: &Path, record: &Record) -> Option<Told> {
    told_once_read(PAGE, read_page(root), record)
}

/// What is told of each page of the project at `root` besides `index.html` that
/// `record` names, as [`told_once_read`] gives it, with its path. Only a build
/// knows which pages it serves, so a command knows of one once its author named
/// it to `intlify defer`.
pub(crate) fn told_of_others(root: &Path, record: &Record) -> Vec<(String, Told)> {
    let mut directories = Directories::default();
    let others = record.paths().filter(|path| is_other_page(path));
    let told = others.filter_map(|path| {
        let page = read_page_at(&mut directories, root, path);
        Some((path.to_owned(), told_once_read(path, page, record)?))
    });
    told.collect()
}

/// What is told of the `page` at `path`, as [`told_of`] gives it, or a warning
/// that says why for one that is there and not read; `None` where there is
/// none.
fn told_once_read(path: &str, page: PageRead, record: &Record) -> Option<Told> {
    let why = match page {
        Ok(Some(source)) => return Some(told_of(path, &source, record)),
        Ok(None) => return None,
        Err(why) => why,
    };
    let place = Place {
        path: path.to_owned(),
        line: 1,
        column: 1,
        text: why.to_owned(),
    };
    Some(Told {
        warnings: vec![Warning::explained_by(place, &PAGE_UNREAD, None)],
        ..Told::default()
    })
}

/// What is told of the page at `path`, which holds `source`, whose author put
/// off what `record` has.
#[must_use]
pub fn told_of(path: &str, source: &str, record: &Record) -> Told {
    let lines = Lines::of(Cow::Borrowed(source));
    let warned = |at: usize, text: &str, explanation: &Explanation, about: Option<About>| {
        let place = place_of(&lines, path, at, text);
        (at, Warning::explained_by(place, explanation, about))
    };
    let Held { runs, modules } = held_in(source);
    let runs: Vec<Run> = runs.into_iter().filter(|run| !run.kept).collect();
    let found: Vec<Deferrable> = runs
        .iter()
        .map(|run| Deferrable::of_page(&run.text))
        .collect();
    let mut warnings: Vec<(usize, Warning)> = Vec::new();
    let (mut put_off, mut texts) = (Vec::new(), Vec::new());
    for (run, answer) in runs.into_iter().zip(record.answers(path, &found)) {
        let (at, warning) = warned(run.at, &quoted(&run.text), &PAGE_TEXT, answer.about());
        match answer {
            Answer::PutOff => {
                put_off.push(warning);
                texts.push(run.read);
            }
            Answer::Told | Answer::TooMany { .. } => warnings.push((at, warning)),
        }
    }
    warnings.extend(modules.into_iter().map(|(start, end)| {
        let tag = source[start..end].split_whitespace().collect::<Vec<_>>();
        warned(start, &shortened(&tag.join(" ")), &MODULE_UNREAD, None)
    }));
    warnings.sort_by_key(|(at, _)| *at);
    Told {
        warnings: warnings.into_iter().map(|(_, warning)| warning).collect(),
        put_off,
        found: Some(found),
        texts,
    }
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

/// Whether the project at `root` has a page, whether that can be read or not.
pub(crate) fn has_page(root: &Path) -> bool {
    names::is_there(&root.join(PAGE))
}

/// What the page of a project holds, when there is one, or why it cannot be
/// read.
pub(crate) type PageRead = Result<Option<String>, &'static str>;

/// The page of the project at `root`, as [`read_page_at`] reads another.
pub(crate) fn read_page(root: &Path) -> PageRead {
    read(root, &root.join(PAGE))
}

/// Whether the file at `path` is a page, by its name.
pub(crate) fn is_page(path: &str) -> bool {
    Path::new(path)
        .extension()
        .is_some_and(|name| name == "html")
}

/// Whether the file at `path` is a page that a build may serve besides that of
/// the project.
pub(crate) fn is_other_page(path: &str) -> bool {
    is_page(path) && path != PAGE
}

/// The page at `path`, which is composed, in the project at `root`: none when
/// there is none, and why it is not read when there are two, or when it is not a
/// regular file of UTF-8 text of at most [`MAX_PAGE_BYTES`] in the project. A
/// link is read where it leads, when that is in the project.
pub(crate) fn read_page_at(directories: &mut Directories, root: &Path, path: &str) -> PageRead {
    const TWO: &str = "another page has the same path but for how a letter with a mark, such as `é`, is spelled, and the record of what is deferred cannot tell the two apart; rename one";
    match &*directories.all_at(root, path) {
        [] => Ok(None),
        [at] => read(root, at),
        _ => Err(TWO),
    }
}

/// The page that is `at` a path below `root`, as [`read_page_at`] reads it.
fn read(root: &Path, at: &Path) -> PageRead {
    const UNREADABLE: &str = "it cannot be read";
    const TOO_LARGE: &str = "it is larger than 1 MiB";
    if !names::is_there(at) {
        return Ok(None);
    }
    let (Ok(real), Ok(base)) = (fs::canonicalize(at), fs::canonicalize(root)) else {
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

    /// The warnings of a page at `path` that holds `source`.
    fn warnings_in_page(path: &str, source: &str) -> Vec<Warning> {
        super::told_of(path, source, &Record::default()).warnings
    }

    /// The warnings of the page of the project at `root`.
    fn page_warnings(root: &Path) -> Vec<Warning> {
        let told = told_of_page(root, &Record::default());
        told.map(|told| told.warnings).unwrap_or_default()
    }

    /// Each warning of a page as its code, its place, and the text there.
    fn told_of(source: &str) -> Vec<String> {
        warnings_in_page("a.html", source)
            .iter()
            .map(|warning| format!("{} {}", warning.reason, warning.place))
            .collect()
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
    fn each_text_and_attribute_of_a_page_is_told_of_where_it_is_written() {
        let page = "<p title=\" Hint\n  here \">Text</p><img alt=Logo>\n\
                    <div translate=\"no\" title=\"Brand\"><img alt=\"Acme\">\
                    <img translate=\"yes\" alt=\"Again\"></div>";
        assert_eq!(
            told_of(page),
            [
                "page-text a.html:1:12  'Hint here'",
                "page-text a.html:2:10  'Text'",
                "page-text a.html:2:27  'Logo'",
                "page-text a.html:3:77  'Again'",
            ]
        );
    }

    #[test]
    fn only_a_whole_text_a_page_keeps_is_given_as_one() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join(PAGE),
            "<p translate=no>Read <b>the guide</b></p>\n<p translate=no>Acme</p>\n",
        )
        .unwrap();
        let texts: Vec<String> = page_kept_texts(dir.path())
            .into_iter()
            .map(|(text, place)| format!("{text} {}", place.location()))
            .collect();
        // One beside another is a part of what is read.
        assert_eq!(texts, ["the guide index.html:1:25", "Acme index.html:2:17"]);
        assert_eq!(page_kept(dir.path()).len(), 3);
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
    fn each_text_is_placed_at_its_first_character() {
        let page = "<title>\n  Inbox</title>\n<p>日本語 <b>bold</b></p>\n";
        assert_eq!(
            told_of(page),
            [
                "page-text a.html:2:3  'Inbox'",
                "page-text a.html:3:4  '日本語'",
                "page-text a.html:3:11  'bold'",
            ]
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
    fn a_page_is_gone_where_its_directory_is() {
        let dir = tempfile::tempdir().unwrap();
        let read = || read_page_at(&mut Directories::default(), dir.path(), "about/index.html");
        assert_eq!(read(), Ok(None));
        // Another file may have the name of the directory since.
        fs::write(dir.path().join("about"), "").unwrap();
        assert_eq!(read(), Ok(None));
    }

    #[test]
    fn a_page_that_goes_while_others_are_read_is_gone() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["about.html", "menu.html"] {
            fs::write(dir.path().join(name), name).unwrap();
        }
        let mut directories = Directories::default();
        let mut read = |path| read_page_at(&mut directories, dir.path(), path);
        assert_eq!(read("about.html"), Ok(Some("about.html".to_owned())));
        fs::remove_file(dir.path().join("menu.html")).unwrap();
        assert_eq!(read("menu.html"), Ok(None));
    }

    #[test]
    fn a_page_that_is_put_off_is_not_read_beside_another_of_its_path() {
        let dir = tempfile::tempdir().unwrap();
        let (apart, composed) = ("e\u{301}te\u{301}.html", "\u{e9}t\u{e9}.html");
        fs::write(dir.path().join(apart), "<p>Menu</p>").unwrap();
        let mut record = Record::default();
        let found = [Deferrable::of_page("Menu")];
        assert_eq!(record.add(composed, &found, |_| true).len(), 1);
        let told = || {
            let others = told_of_others(dir.path(), &record).into_iter();
            let others = others.map(|(path, told)| {
                let why = told.warnings.first();
                let why = why.map(|warning| (warning.reason.clone(), warning.place.to_string()));
                (path, told.found.is_some(), told.put_off.len(), why)
            });
            others.collect::<Vec<_>>()
        };
        let as_it_was = vec![(composed.to_owned(), true, 1, None)];
        assert_eq!(told(), as_it_was);
        // One file system tells the two apart, and another has one file.
        fs::write(dir.path().join(composed), "<p>Menu</p>").unwrap();
        let (reads, others) = (told(), fs::read_dir(dir.path()).unwrap().count());
        if others == 1 {
            assert_eq!(reads, as_it_was);
            return;
        }
        let [(_, false, 0, Some((reason, place)))] = reads.as_slice() else {
            panic!("{reads:?}");
        };
        assert_eq!(reason, PAGE_UNREAD.code);
        let why = format!("{composed}:1:1  another page has the same path but for how");
        assert!(place.starts_with(&why), "{place}");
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
