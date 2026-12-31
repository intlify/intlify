// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! What `intlify status` writes: the messages of a project with the state of
//! their translations, or what it lists in their place, then the warnings of
//! the analysis, what is counted beside them, and what to run next; as text,
//! and as one JSON document.

use std::borrow::Cow;
use std::fmt::Write as _;

use intlify_sync::place_key;
use serde_json::json;

use crate::build::Listing;
use crate::command::{CommandOutput, Terminal};
use crate::findings::Findings;
use crate::identity::{intlify_line, Warning};
use crate::kept::{self, Kept};
use crate::place::{excerpt, on_one_line, Place};
use crate::report::{self, next_json, Context, Failure, Next};
use crate::scope::Scope;
use crate::sync;
use crate::text;
use crate::translations::{fallback_line, TranslationProblem};

/// What `intlify status` lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Shows {
    /// Each message, with the state of its translations.
    Messages,
    /// The text kept as written.
    Kept,
    /// The strings that are not asked about.
    Unasked,
    /// The places of the one kind of diagnostic `--kind` names.
    Kind,
}

/// The text a project keeps as written, as a table: where it is, what keeps
/// it, and the reason given for it.
fn kept_table(kept: &[Kept], terminal: bool) -> String {
    let header = ["Place", "Text", "Kept by", "Reason"].map(str::to_owned);
    let rows: Vec<Vec<String>> = kept
        .iter()
        .map(|kept| {
            vec![
                kept.place.location(),
                kept_texts(kept),
                kept.by.shown().to_owned(),
                // A cell holds no line or column of its own.
                kept.reason.as_deref().map_or_else(String::new, |reason| {
                    on_one_line(&reason.split_whitespace().collect::<Vec<_>>().join(" "))
                }),
            ]
        })
        .collect();
    text::table(&header, &rows, terminal)
}

/// The texts `kept` keeps, as a table shows them: the start of the first,
/// that of each after it while they fit, and how many more there are.
fn kept_texts(kept: &Kept) -> String {
    /// The most characters of two texts or more.
    const FIT: usize = 60;
    let mut out = excerpt(&kept.place.text);
    let mut shown = 0;
    for place in &kept.others {
        let text = excerpt(&place.text);
        if out.chars().count() + ", ".len() + text.chars().count() > FIT {
            break;
        }
        let _ = write!(out, ", {text}");
        shown += 1;
    }
    let more = kept.others.len() - shown;
    if more > 0 {
        let _ = write!(out, " and {more} more");
    }
    out
}

/// The text a project keeps as written, as JSON.
fn kept_json(kept: &[Kept]) -> serde_json::Value {
    kept.iter()
        .map(|kept| {
            json!({
                "by": kept.by.as_str(),
                "places": kept.places().map(report::place).collect::<Vec<_>>(),
                "reason": kept.reason,
            })
        })
        .collect()
}

/// The strings that are not asked about, as a table: where each is.
fn unasked_table(unasked: &[Place], terminal: bool) -> String {
    let header = ["Place", "Text"].map(str::to_owned);
    let rows: Vec<Vec<String>> = unasked
        .iter()
        .map(|place| vec![place.location(), place.text.clone()])
        .collect();
    text::table(&header, &rows, terminal)
}

/// How many strings are not asked about, as JSON, and each of them when it
/// `lists` them; `null` where the configuration has no string asked about.
fn unasked_json(unasked: Option<&[Place]>, lists: bool) -> serde_json::Value {
    let Some(unasked) = unasked else {
        return serde_json::Value::Null;
    };
    let mut counted = json!({ "count": unasked.len() });
    if lists {
        counted["places"] = unasked.iter().map(report::place).collect();
    }
    counted
}

/// What of `listing` is in the part `scope` of the project.
fn part_of<'a>(
    listing: &'a Listing<sync::Listed>,
    scope: &Scope,
) -> Cow<'a, Listing<sync::Listed>> {
    if scope.is_whole() {
        return Cow::Borrowed(listing);
    }
    let messages = listing.messages.iter();
    let warnings = listing.warnings.iter();
    let kept = listing.kept.iter();
    let holds = |place: &&Place| scope.holds(&place.path);
    Cow::Owned(Listing {
        messages: messages
            .filter(|listed| scope.holds(place_key(&listed.message.place).0))
            .cloned()
            .collect(),
        warnings: warnings
            .filter(|warning| holds(&&warning.place) && scope.has_kind(&warning.reason))
            .cloned()
            .collect(),
        kept: kept.filter(|kept| holds(&&kept.place)).cloned().collect(),
        unasked: listing
            .unasked
            .as_ref()
            .map(|unasked| unasked.iter().filter(holds).cloned().collect()),
    })
}

/// Each requested locale, in the order `messages` have them.
fn locales_of(messages: &[sync::Listed]) -> Vec<String> {
    let locales = messages.first().map(|listed| listed.locales.iter());
    let locales = locales.into_iter().flatten();
    locales.map(|(locale, _)| locale.clone()).collect()
}

/// `messages` as a table: where each is, its text, its ID, and the state of
/// its translation into each of `locales`.
fn message_table(messages: &[sync::Listed], locales: &[String], terminal: bool) -> String {
    let mut header: Vec<String> = ["Place", "Text", "ID"].map(str::to_owned).to_vec();
    header.extend(locales.iter().cloned());
    let rows: Vec<Vec<String>> = messages
        .iter()
        .map(|listed| {
            let message = &listed.message;
            let mut row = vec![
                message.place.clone(),
                message.text.clone(),
                message.intent_id.clone(),
            ];
            row.extend(listed.locales.iter().map(|(_, state)| state.shown()));
            row
        })
        .collect();
    text::table(&header, &rows, terminal)
}

/// How much is `kept` as written `within` a part of the project, as a line for
/// a reader, which names the option that lists it, unless it is `listed`.
fn kept_line(kept: &[Kept], listed: bool, within: &str) -> String {
    match kept::counted(kept) {
        Some(counted) if listed => format!("Kept as written{within}: {counted}\n"),
        Some(counted) => format!("Kept as written{within}: {counted}; --kept lists each\n"),
        None if listed => format!("Nothing is kept as written{within}\n"),
        None => String::new(),
    }
}

/// How many strings are not asked about `within` a part of the project, as a
/// line for a reader, which names the option that lists them, unless they are
/// `listed`.
fn unasked_line(unasked: Option<&[Place]>, listed: bool, within: &str) -> String {
    let count = match unasked {
        None if listed => {
            return "No string is asked about: \"textCheck\" is \"off\"\n".to_owned();
        }
        Some([]) if listed => {
            return format!("Each string{within} nothing decides about is asked about\n");
        }
        None | Some([]) => return String::new(),
        Some([_]) => format!("1 string{within} that reads as a name"),
        Some(many) => format!("{} strings{within} that read as names", many.len()),
    };
    let lists = if listed { "" } else { "; --unasked lists each" };
    format!("Not asked about: {count}{lists}\n")
}

/// How many of `messages`, those `within` a part of the project, lack a
/// current translation, and in which of `locales` others fall back, as lines
/// for a reader, who is told of so many warnings, `warned`, above it.
fn translations_said(
    messages: &[sync::Listed],
    locales: &[String],
    warned: usize,
    within: &str,
) -> String {
    let mut said = String::new();
    for locale in locales {
        if let Some(line) = fallback_line(locale, &fallbacks_of(messages, locale)) {
            let _ = writeln!(said, "{line}{within}");
        }
    }
    let missing = messages.iter().filter(|listed| lacking(listed)).count();
    let look = if warned == 0 {
        String::new()
    } else {
        format!(
            "; {} above {} a look",
            text::count(warned, "warning", "warnings"),
            if warned == 1 { "needs" } else { "need" }
        )
    };
    let _ = match (missing, messages.is_empty()) {
        (0, true) => Ok(()),
        (0, false) => {
            let or = if said.is_empty() {
                ""
            } else {
                " or a fallback"
            };
            writeln!(
                said,
                "Every message{within} has a current translation{or} in each requested locale{look}"
            )
        }
        (1, _) => writeln!(said, "1 message{within} lacks a current translation{look}"),
        (many, _) => writeln!(
            said,
            "{many} messages{within} lack a current translation{look}"
        ),
    };
    said
}

/// What to do about the translations `messages` lack, for a reader; each
/// command is given `options`. A translation into a locale `Intl` does not
/// accept needs another locale; any other that a message lacks, a translation.
fn translation_steps(messages: &[sync::Listed], options: &[String]) -> String {
    let mut steps = Vec::new();
    if messages.iter().any(translatable) {
        steps.push((
            "To translate, write the work set, fill each candidate in it, and import it".to_owned(),
            vec![
                intlify_line("sync", options),
                intlify_line("import", options),
            ],
        ));
    }
    let refused = report::refused_locales(messages);
    if !refused.is_empty() {
        steps.push((report::refused_locales_fix(&refused), Vec::new()));
    }
    text::next_steps(&steps)
}

/// What a reader runs next after a list of a part of the project, in which
/// `messages` are and of which `found` is; `None` after one of all of it, or
/// where nothing is left but what `messages` lack, which a list of one kind of
/// diagnostic is not about.
fn onward(found: &Findings, messages: &[sync::Listed], context: &Context<'_>) -> Option<Next> {
    let messages = if context.scope.kind().is_some() {
        &[]
    } else {
        messages
    };
    if context.scope.is_whole() {
        None
    } else if found.stops_here() {
        Some(Next::of(
            "registry update",
            context.options,
            "After settling each warning",
        ))
    } else if found.stops_anywhere() || !messages.iter().any(lacking) {
        Some(found.elsewhere(context.options))
    } else {
        None
    }
}

/// Each message with the state of its translations, as a table on
/// standard output, or what `shows` names in its place; and on standard
/// error, the warnings of the analysis, how much is kept as written and not
/// asked about, and how many messages lack a current translation, with
/// what to run when some do. All of it is of the part of the project that
/// `context` says, and a list of one kind of diagnostic is among the warnings.
/// On a terminal, a blank line parts the table from what follows it.
pub(crate) fn listed_text(
    listing: &Listing<sync::Listed>,
    context: &Context<'_>,
    terminal: Terminal,
    check: bool,
    shows: Shows,
) -> CommandOutput {
    let found = Findings::new(&[], &listing.warnings, context.scope);
    let part = part_of(listing, context.scope);
    let within = context.scope.within();
    let unasked = part.unasked.as_deref();
    // The columns are those of the whole project.
    let locales = locales_of(&listing.messages);
    let has_rows = match shows {
        Shows::Messages => !part.messages.is_empty(),
        Shows::Kept => !part.kept.is_empty(),
        Shows::Unasked => unasked.is_some_and(|unasked| !unasked.is_empty()),
        Shows::Kind => false,
    };
    // On a terminal, a table without rows is not worth its header.
    let stdout = match shows {
        Shows::Kind => String::new(),
        _ if terminal.stdout && !has_rows => String::new(),
        Shows::Messages => message_table(&part.messages, &locales, terminal.stdout),
        Shows::Kept => kept_table(&part.kept, terminal.stdout),
        Shows::Unasked => unasked_table(unasked.unwrap_or_default(), terminal.stdout),
    };
    // On a terminal, the table and what follows it share the screen, so a
    // blank line parts them.
    let mut stderr = if terminal.stdout && has_rows {
        "\n".to_owned()
    } else {
        String::new()
    };
    let warnings = found.warnings_text();
    if !warnings.is_empty() {
        stderr.push_str(&warnings);
        stderr.push('\n');
    }
    if let Some(nothing) = found.nothing_left() {
        let _ = writeln!(stderr, "{nothing}");
    }
    if shows != Shows::Kind {
        if part.messages.is_empty() {
            let sources = if within.is_empty() {
                " in the sources"
            } else {
                &within
            };
            let _ = writeln!(stderr, "No messages{sources}");
        }
        stderr.push_str(&kept_line(&part.kept, shows == Shows::Kept, &within));
        stderr.push_str(&unasked_line(unasked, shows == Shows::Unasked, &within));
        let warned = part.warnings.len();
        stderr.push_str(&translations_said(
            &part.messages,
            &locales,
            warned,
            &within,
        ));
    }
    match onward(&found, &part.messages, context) {
        Some(next) => {
            if !stderr.ends_with("\n\n") {
                stderr.push('\n');
            }
            stderr.push_str(&text::steps(&[next], 1));
        }
        None => stderr.push_str(&translation_steps(&part.messages, context.options)),
    }
    // What fails a check comes last, after what the table shows.
    let exit_code = match checked(check, &listing.messages, &listing.warnings) {
        Some(headline) => {
            let _ = writeln!(stderr, "\nError: {headline}");
            1
        }
        None => 0,
    };
    // The table comes first: what follows it is about it.
    CommandOutput {
        exit_code,
        stdout,
        stderr,
        stderr_first: false,
    }
}

/// The locale each of `messages` that falls back in `requested` is shown
/// in, and why its translation cannot be used.
fn fallbacks_of<'a>(
    messages: &'a [sync::Listed],
    requested: &str,
) -> Vec<(&'a str, &'a TranslationProblem)> {
    messages
        .iter()
        .flat_map(|listed| &listed.locales)
        .filter(|(locale, _)| locale == requested)
        .filter_map(|(_, state)| match state {
            sync::LocaleState::Fallback {
                definition_locale,
                problem,
            } => Some((definition_locale.as_str(), problem)),
            _ => None,
        })
        .collect()
}

/// What fails `intlify status --check`, as one sentence: the messages that
/// lack a current translation and the warnings that remain, of the sources
/// or of the page; `None` without `check`, or when nothing fails it. A
/// warning of the configuration does not.
fn checked(check: bool, messages: &[sync::Listed], warnings: &[Warning]) -> Option<String> {
    if !check {
        return None;
    }
    let lacking = messages.iter().filter(|listed| lacking(listed)).count();
    let warned = warnings
        .iter()
        .filter(|warning| warning.stops_a_check())
        .count();
    let mut parts = Vec::new();
    if lacking > 0 {
        parts.push(if lacking == 1 {
            "1 message lacks a current translation".to_owned()
        } else {
            format!("{lacking} messages lack a current translation")
        });
    }
    if warned > 0 {
        parts.push(if warned == 1 {
            "1 warning remains".to_owned()
        } else {
            format!("{warned} warnings remain")
        });
    }
    (!parts.is_empty()).then(|| format!("The check failed: {}.", parts.join(" and ")))
}

/// Why the `check` of what `listing` holds fails, which names each string that
/// is not asked about when `shows` does; the commands that recover are given
/// `options`. `None` without a check, or where nothing fails it.
pub(crate) fn check_failed(
    listing: &Listing<sync::Listed>,
    options: &[String],
    check: bool,
    shows: Shows,
) -> Option<Failure> {
    let Listing {
        messages, warnings, ..
    } = listing;
    let headline = checked(check, messages, warnings)?;
    let failure = report::check_failure(
        messages,
        warnings,
        listed_summary(messages),
        &headline,
        options,
    );
    Some(failure.with("kept", kept_json(&listing.kept)).with(
        "unasked",
        unasked_json(listing.unasked.as_deref(), shows == Shows::Unasked),
    ))
}

/// How many messages there are, and how many of their translations are in
/// each state, as a JSON summary.
fn listed_summary(messages: &[sync::Listed]) -> serde_json::Value {
    let count = |wanted: &str| {
        messages
            .iter()
            .flat_map(|listed| listed.locales.iter())
            .filter(|(_, state)| state.as_str() == wanted)
            .count()
    };
    json!({
        "messages": messages.len(),
        "translated": count("translated"),
        "fallback": count("fallback"),
        "missing": count("missing"),
        "stale": count("stale"),
        "invalid": count("invalid"),
    })
}

/// Whether a build stops for `listed` in some requested locale, for want of
/// a translation it can use.
fn lacking(listed: &sync::Listed) -> bool {
    listed
        .locales
        .iter()
        .any(|(_, state)| matches!(state, sync::LocaleState::Lacking { .. }))
}

/// Whether a build stops for `listed` in some requested locale, and a
/// translation mends that.
fn translatable(listed: &sync::Listed) -> bool {
    listed
        .locales
        .iter()
        .any(|(_, state)| state.wants_translation())
}

/// Each message with the state of its translations, the text kept as
/// written, how many strings are not asked about, and each when `shows` names
/// them, and the warnings of the analysis, all of the part of the project that
/// `context` says, and what to run next: the sync, when a translation would
/// give a message what it lacks, or what follows such a part, as a JSON
/// document.
pub(crate) fn listed_json(
    listing: &Listing<sync::Listed>,
    context: &Context<'_>,
    shows: Shows,
) -> serde_json::Value {
    let found = Findings::new(&[], &listing.warnings, context.scope);
    let part = part_of(listing, context.scope);
    let next = onward(&found, &part.messages, context).or_else(|| {
        part.messages.iter().any(translatable).then(|| {
            Next::of(
                "sync",
                context.options,
                "To translate each message that lacks a current translation",
            )
        })
    });
    let totals = json!({
        "messages": listing.messages.len(),
        "warnings": listing.warnings.len(),
    });
    let mut document: serde_json::Map<String, serde_json::Value> =
        report::part(context.scope, totals).into_iter().collect();
    for (name, value) in [
        ("messages", part.messages.iter().map(message_json).collect()),
        ("summary", listed_summary(&part.messages)),
        ("kept", kept_json(&part.kept)),
        (
            "unasked",
            unasked_json(part.unasked.as_deref(), shows == Shows::Unasked),
        ),
        ("warnings", report::warned(&found.here().warned).into()),
        ("next", next_json(next.as_slice()).into()),
    ] {
        document.insert(name.to_owned(), value);
    }
    document.into()
}

/// One message, its place, the state of its translation into each requested
/// locale, and, for each it falls back in, the locale it is shown in and why.
fn message_json(listed: &sync::Listed) -> serde_json::Value {
    let message = &listed.message;
    let mut locales = serde_json::Map::new();
    let mut fallbacks = serde_json::Map::new();
    for (locale, state) in &listed.locales {
        locales.insert(locale.clone(), json!(state.as_str()));
        if let sync::LocaleState::Fallback {
            definition_locale,
            problem,
        } = state
        {
            fallbacks.insert(
                locale.clone(),
                json!({
                    "definitionLocale": definition_locale,
                    "reason": report::translation_reason(problem),
                    "message": report::translation_message(&message.text, locale, problem),
                }),
            );
        }
    }
    json!({
        "id": message.intent_id,
        "revision": message.revision,
        "place": report::place_of(&message.place, &message.text),
        "source": intlify_sync::simplest(&message.mf2_source),
        "usage": message.usage,
        "locales": locales,
        "fallbacks": fallbacks,
    })
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::command::DEFAULT_CONFIG;
    use crate::kept::KeptBy;
    use crate::scope::WHOLE;

    /// What `test` gives in the context of `intlify status`, run where the
    /// configuration file is, with no options.
    fn in_context<T>(test: impl FnOnce(&Context<'_>) -> T) -> T {
        test(&Context {
            words: "status",
            root: Path::new("."),
            config: Path::new(DEFAULT_CONFIG),
            options: &[],
            located: &[],
            own: &[],
            scope: &WHOLE,
        })
    }

    /// What `intlify status` shows of a project with `messages` and
    /// `warnings` that keeps nothing as written.
    fn listing(messages: &[sync::Listed], warnings: &[Warning]) -> Listing<sync::Listed> {
        Listing {
            messages: messages.to_vec(),
            warnings: warnings.to_vec(),
            kept: Vec::new(),
            unasked: None,
        }
    }

    /// The document of all that `found` lists.
    fn documented(found: &Listing<sync::Listed>) -> serde_json::Value {
        in_context(|context| listed_json(found, context, Shows::Messages))
    }

    /// What `by` keeps on the line `line`: `texts`, each at a column after
    /// the one before.
    fn kept(by: KeptBy, line: usize, texts: &[&str], reason: Option<&str>) -> Kept {
        let mut places = (5..).step_by(10).zip(texts).map(|(column, text)| Place {
            path: "src/app.ts".to_owned(),
            line,
            column,
            text: (*text).to_owned(),
        });
        Kept {
            by,
            place: places.next().unwrap(),
            others: places.collect(),
            reason: reason.map(str::to_owned),
        }
    }

    #[test]
    fn a_row_shows_as_many_kept_strings_as_fit_and_counts_the_rest() {
        let long = format!("'{}'", "a".repeat(46));
        for (texts, shown) in [
            (vec!["'a'"], "'a'".to_owned()),
            (vec!["'a'", "'b'", "'c'"], "'a', 'b', 'c'".to_owned()),
            // Sixty characters fit, and not one more.
            (vec![&long, "'12345678'"], format!("{long}, '12345678'")),
            (vec![&long, "'123456789'"], format!("{long} and 1 more")),
            (
                vec!["'a'", &long, &long, "'b'"],
                format!("'a', {long} and 2 more"),
            ),
            // What is counted in characters takes more bytes.
            (
                vec!["'保存'"; 11],
                format!("{} and 1 more", ["'保存'"; 10].join(", ")),
            ),
        ] {
            assert_eq!(
                kept_texts(&kept(KeptBy::Annotation, 1, &texts, None)),
                shown
            );
        }
    }

    #[test]
    fn a_row_shows_the_start_of_a_long_text_and_a_document_all_of_it() {
        let long = format!("`<p>\n{}</p>`", "a".repeat(60));
        let after_a_short_one = kept(KeptBy::Annotation, 1, &["'b'", &long], None);
        let kept = kept(KeptBy::Annotation, 1, &[&long, &long, "'b'"], None);
        let start = format!("`<p>\\n{}…", "a".repeat(43));
        assert_eq!(kept_texts(&kept), format!("{start} and 2 more"));
        assert_eq!(kept_texts(&after_a_short_one), format!("'b', {start}"));
        let places = &kept_json(std::slice::from_ref(&kept))[0]["places"];
        assert_eq!(places[0]["text"], long);
        assert_eq!(places[1]["text"], long);
    }

    #[test]
    fn a_reason_changes_nothing_of_how_a_terminal_shows_it() {
        let kept = [kept(
            KeptBy::Annotation,
            1,
            &["'a'"],
            Some("Red\u{1b}[31m and\u{7}\ta\r\nbell"),
        )];
        for terminal in [false, true] {
            let table = kept_table(&kept, terminal);
            assert!(table.ends_with("Red\\x1b[31m and\\x07 a bell\n"), "{table}");
        }
        // A document holds it as it was written.
        assert_eq!(
            kept_json(&kept)[0]["reason"],
            "Red\u{1b}[31m and\u{7}\ta\r\nbell"
        );
    }

    #[test]
    fn a_document_holds_each_string_an_annotation_keeps() {
        let kept = [kept(KeptBy::Annotation, 2, &["'a'", "'b'"], Some("Modes"))];
        assert_eq!(
            kept_json(&kept),
            json!([{
                "by": "annotation",
                "places": [
                    { "path": "src/app.ts", "line": 2, "column": 5, "text": "'a'" },
                    { "path": "src/app.ts", "line": 2, "column": 15, "text": "'b'" },
                ],
                "reason": "Modes",
            }])
        );
    }

    #[test]
    fn status_counts_what_is_kept_as_written_and_lists_it_when_asked() {
        let mut found = listing(&[], &[]);
        found.kept = vec![
            kept(KeptBy::NoIntent, 1, &["'a'"], Some("The\tbrand\nname")),
            kept(KeptBy::Annotation, 2, &["'b'", "'c'"], Some("Modes")),
            kept(KeptBy::Translate, 3, &["'d'"], None),
        ];
        let status = |found: &Listing<sync::Listed>, stdout, shows| {
            in_context(|context| listed_text(found, context, Terminal { stdout }, false, shows))
        };
        let count = "Kept as written: 1 value with noIntent(), 1 statement with an annotation, and 1 text with translate=\"no\"";
        let counted = status(&found, false, Shows::Messages);
        assert_eq!(counted.stdout, "Place\tText\tID\n");
        assert_eq!(
            counted.stderr,
            format!("No messages in the sources\n{count}; --kept lists each\n")
        );
        // Listed, it takes the table's place, each cell on its own line.
        let listed = status(&found, false, Shows::Kept);
        assert_eq!(
            listed.stdout,
            concat!(
                "Place\tText\tKept by\tReason\n",
                "src/app.ts:1:5\t'a'\tnoIntent()\tThe brand name\n",
                "src/app.ts:2:5\t'b', 'c'\tannotation\tModes\n",
                "src/app.ts:3:5\t'd'\ttranslate=\"no\"\t\n",
            )
        );
        assert_eq!(
            listed.stderr,
            format!("No messages in the sources\n{count}\n")
        );
        // On a terminal, a blank line parts the table from what follows it.
        let shown = status(&found, true, Shows::Kept);
        assert!(
            shown.stdout.starts_with("Place           Text"),
            "{}",
            shown.stdout
        );
        assert!(
            shown.stderr.starts_with("\nNo messages"),
            "{}",
            shown.stderr
        );
        // Nothing kept is said only when it is asked for.
        found.kept.clear();
        assert_eq!(
            status(&found, false, Shows::Messages).stderr,
            "No messages in the sources\n"
        );
        let none = status(&found, true, Shows::Kept);
        assert_eq!(
            (none.stdout.as_str(), none.stderr.as_str()),
            (
                "",
                "No messages in the sources\nNothing is kept as written\n"
            )
        );
    }

    #[test]
    fn status_counts_what_is_not_asked_about_and_lists_it_when_asked() {
        let mut found = listing(&[], &[]);
        let place = |line, text: &str| Place {
            path: "src/app.ts".to_owned(),
            line,
            column: 5,
            text: text.to_owned(),
        };
        let status = |found: &Listing<sync::Listed>, stdout, shows| {
            in_context(|context| listed_text(found, context, Terminal { stdout }, false, shows))
        };
        let none = "No messages in the sources\n";
        found.unasked = Some(vec![place(1, "'done'")]);
        assert_eq!(
            status(&found, false, Shows::Messages).stderr,
            format!("{none}Not asked about: 1 string that reads as a name; --unasked lists each\n")
        );
        found.unasked = Some(vec![place(1, "'done'"), place(12, "`tab-${id}`")]);
        let count = "Not asked about: 2 strings that read as names";
        let counted = status(&found, false, Shows::Messages);
        assert_eq!(counted.stdout, "Place\tText\tID\n");
        assert_eq!(
            counted.stderr,
            format!("{none}{count}; --unasked lists each\n")
        );
        // Listed, it takes the table's place.
        let listed = status(&found, false, Shows::Unasked);
        assert_eq!(
            (listed.stdout.as_str(), listed.stderr),
            (
                "Place\tText\nsrc/app.ts:1:5\t'done'\nsrc/app.ts:12:5\t`tab-${id}`\n",
                format!("{none}{count}\n")
            )
        );
        // The other list leaves it counted.
        assert!(status(&found, false, Shows::Kept)
            .stderr
            .ends_with("; --unasked lists each\n"));
        // On a terminal, a blank line parts the table from what follows it.
        let shown = status(&found, true, Shows::Unasked);
        assert!(
            shown.stdout.starts_with("Place            Text") && shown.stderr.starts_with('\n'),
            "{shown:?}"
        );
    }

    #[test]
    fn status_says_why_no_string_is_listed_as_not_asked_about_only_when_asked() {
        let mut found = listing(&[], &[]);
        for (unasked, said) in [
            (
                Some(Vec::new()),
                "Each string nothing decides about is asked about\n",
            ),
            (None, "No string is asked about: \"textCheck\" is \"off\"\n"),
        ] {
            found.unasked = unasked;
            let status = |shows| {
                let terminal = Terminal { stdout: true };
                in_context(|context| listed_text(&found, context, terminal, false, shows))
            };
            let none = "No messages in the sources\n";
            assert_eq!(status(Shows::Messages).stderr, none);
            let listed = status(Shows::Unasked);
            assert_eq!(
                (listed.stdout.as_str(), listed.stderr),
                ("", format!("{none}{said}"))
            );
        }
    }

    #[test]
    fn a_document_counts_what_is_not_asked_about_and_lists_it_when_asked() {
        let place = Place {
            path: "src/app.ts".to_owned(),
            line: 3,
            column: 5,
            text: "'done'".to_owned(),
        };
        assert_eq!(unasked_json(None, true), json!(null));
        assert_eq!(unasked_json(Some(&[]), false), json!({ "count": 0 }));
        assert_eq!(
            unasked_json(Some(&[]), true),
            json!({ "count": 0, "places": [] })
        );
        let unasked = [place];
        assert_eq!(unasked_json(Some(&unasked), false), json!({ "count": 1 }));
        assert_eq!(
            unasked_json(Some(&unasked), true),
            json!({
                "count": 1,
                "places": [{ "path": "src/app.ts", "line": 3, "column": 5, "text": "'done'" }],
            })
        );
    }

    #[test]
    fn status_says_so_when_the_sources_declare_no_message() {
        let messages: Vec<sync::Listed> = Vec::new();
        // Piped, the table keeps its header; on a terminal, nothing is
        // printed but the sentence on standard error.
        let piped = in_context(|context| {
            listed_text(
                &listing(&messages, &[]),
                context,
                Terminal::default(),
                false,
                Shows::Messages,
            )
        });
        assert_eq!(
            (
                piped.exit_code,
                piped.stdout.as_str(),
                piped.stderr.as_str()
            ),
            (0, "Place\tText\tID\n", "No messages in the sources\n")
        );
        let shown = in_context(|context| {
            listed_text(
                &listing(&messages, &[]),
                context,
                Terminal { stdout: true },
                false,
                Shows::Messages,
            )
        });
        assert_eq!(
            (shown.stdout.as_str(), shown.stderr.as_str()),
            ("", "No messages in the sources\n")
        );
        assert_eq!(
            documented(&listing(&messages, &[])),
            json!({
                "messages": [],
                "summary": { "messages": 0, "translated": 0, "fallback": 0, "missing": 0, "stale": 0, "invalid": 0 },
                "kept": [],
                "unasked": null,
                "warnings": [],
                "next": [],
            })
        );
    }

    fn listed_at(place: &str, id: &str) -> sync::Listed {
        sync::Listed {
            message: intlify_sync::SourceMessage {
                intent_id: id.to_owned(),
                revision: "r1".to_owned(),
                definition: serde_json::from_value(json!({
                    "declarations": [],
                    "body": { "kind": "pattern", "parts": [] },
                }))
                .unwrap(),
                mf2_source: "Hi".to_owned(),
                parameters: Vec::new(),
                kinds: Vec::new(),
                description: None,
                usage: None,
                place: place.to_owned(),
                text: "'Hi'".to_owned(),
                assembled: false,
            },
            locales: vec![
                ("en".to_owned(), sync::LocaleState::Source),
                ("ja".to_owned(), lacks(TranslationProblem::Missing)),
            ],
        }
    }

    /// The state of a translation a build cannot use, for `problem`, with
    /// nothing to stand in.
    fn lacks(problem: TranslationProblem) -> sync::LocaleState {
        sync::LocaleState::Lacking {
            problem,
            tried: Vec::new(),
        }
    }

    #[test]
    fn the_check_says_how_many_messages_lack_a_translation_and_how_many_warnings_remain() {
        let warning = |reason: &str| Warning {
            place: crate::place::Place {
                path: "index.html".to_owned(),
                line: 1,
                column: 8,
                text: "'Inbox'".to_owned(),
            },
            reason: reason.to_owned(),
            explained: None,
        };
        let with = |state: sync::LocaleState| {
            let mut listed = listed_at("src/a.ts:1:1", "0a");
            listed.locales[1].1 = state;
            listed
        };
        let check =
            |messages: &[sync::Listed], warnings: &[Warning]| checked(true, messages, warnings);
        // Without --check, nothing fails.
        assert_eq!(
            checked(
                false,
                &[with(lacks(TranslationProblem::Missing))],
                &[warning("page-text")]
            ),
            None
        );
        // A warning of the configuration is no reason to stop.
        assert_eq!(
            check(
                &[with(sync::LocaleState::Translated)],
                &[warning(crate::reason::FALLBACK_UNUSED)]
            ),
            None
        );
        assert_eq!(
            check(&[with(lacks(TranslationProblem::Missing))], &[]).as_deref(),
            Some("The check failed: 1 message lacks a current translation.")
        );
        // A stale or invalid translation is not current either.
        assert_eq!(
            check(
                &[
                    with(lacks(TranslationProblem::Missing)),
                    with(lacks(TranslationProblem::Stale)),
                    with(lacks(TranslationProblem::Invalid("it is empty".to_owned()))),
                ],
                &[warning("page-text"), warning("text-unfollowed")]
            )
            .as_deref(),
            Some("The check failed: 3 messages lack a current translation and 2 warnings remain.")
        );
        assert_eq!(
            check(
                &[with(sync::LocaleState::Translated)],
                &[warning("page-text")]
            )
            .as_deref(),
            Some("The check failed: 1 warning remains.")
        );
    }

    #[test]
    fn the_status_shows_what_falls_back_with_the_locale_shown() {
        let falls_back = |place: &str, to: &str, problem: TranslationProblem| {
            let mut listed = listed_at(place, "0a");
            listed.locales[1].1 = sync::LocaleState::Fallback {
                definition_locale: to.to_owned(),
                problem,
            };
            listed
        };
        let messages = [
            falls_back("src/a.ts:1:1", "fr", TranslationProblem::Missing),
            falls_back("src/a.ts:2:1", "en", TranslationProblem::Stale),
        ];
        let status = |messages: &[sync::Listed], check: bool| {
            in_context(|context| {
                listed_text(
                    &listing(messages, &[]),
                    context,
                    Terminal::default(),
                    check,
                    Shows::Messages,
                )
            })
        };
        let shown = status(&messages, true);
        let states: Vec<&str> = shown
            .stdout
            .lines()
            .skip(1)
            .map(|line| line.rsplit('\t').next().unwrap())
            .collect();
        assert_eq!(states, ["fallback fr", "fallback en (stale)"]);
        // Nothing is left to do, so the check passes and names no command.
        assert_eq!(shown.exit_code, 0);
        assert_eq!(
            shown.stderr,
            "ja falls back for 2 messages: 1 to en, 1 to fr (1 with a stale translation)\nEvery message has a current translation or a fallback in each requested locale\n"
        );
        // Beside a message that lacks a translation, both are said.
        let [first, _] = messages.clone();
        let lacking = status(&[first, listed_at("src/a.ts:3:1", "1b")], true);
        assert_eq!(lacking.exit_code, 1);
        assert!(
            lacking.stderr.starts_with(
                "ja falls back to fr for 1 message\n1 message lacks a current translation\n"
            ),
            "{}",
            lacking.stderr
        );
        // The document names the state, and what is shown beside it.
        let document = documented(&listing(&messages, &[]));
        assert_eq!(document["summary"]["fallback"], 2);
        assert_eq!(document["next"], json!([]));
        assert_eq!(document["messages"][1]["locales"]["ja"], "fallback");
        assert_eq!(
            document["messages"][1]["fallbacks"],
            json!({ "ja": {
                "definitionLocale": "en",
                "reason": "translation_stale",
                "message": "'Hi' has only a translation of an earlier revision in ja",
            } })
        );
        let translated = [listed_at("src/a.ts:3:1", "1b")];
        let none = documented(&listing(&translated, &[]));
        assert_eq!(none["messages"][0]["fallbacks"], json!({}));
    }

    #[test]
    fn the_last_line_of_the_status_counts_the_warnings_above_it() {
        let warning = |column| Warning {
            place: Place {
                path: "src/app.ts".to_owned(),
                line: 3,
                column,
                text: "name".to_owned(),
            },
            reason: "attribute-value-dynamic".to_owned(),
            explained: None,
        };
        let messages = [listed_at("src/app.ts:2:5", "0a")];
        let status = |warnings: &[Warning]| {
            in_context(|context| {
                listed_text(
                    &listing(&messages, warnings),
                    context,
                    Terminal::default(),
                    false,
                    Shows::Messages,
                )
                .stderr
            })
        };
        let one = status(&[warning(5)]);
        assert!(one.starts_with("Warning: "), "{one}");
        assert!(
            one.contains(
                "\n\n1 message lacks a current translation; 1 warning above needs a look\n"
            ),
            "{one}"
        );
        let two = status(&[warning(5), warning(9)]);
        assert!(
            two.contains(
                "\n\n1 message lacks a current translation; 2 warnings above need a look\n"
            ),
            "{two}"
        );
        // Every translation is current: the last line says so, with the
        // warnings above it.
        let mut done = listed_at("src/app.ts:2:5", "0a");
        done.locales[1].1 = sync::LocaleState::Translated;
        let stderr = in_context(|context| {
            listed_text(
                &listing(&[done], &[warning(5)]),
                context,
                Terminal::default(),
                false,
                Shows::Messages,
            )
            .stderr
        });
        assert!(
            stderr.ends_with("\n\nEvery message has a current translation in each requested locale; 1 warning above needs a look\n"),
            "{stderr}"
        );
        // No messages: nothing on a terminal, the header alone when piped.
        let none = in_context(|context| {
            listed_text(
                &listing(&[], &[]),
                context,
                Terminal { stdout: true },
                false,
                Shows::Messages,
            )
        });
        assert_eq!(
            (none.stdout.as_str(), none.stderr.as_str()),
            ("", "No messages in the sources\n")
        );
        let none = in_context(|context| {
            listed_text(
                &listing(&[], &[]),
                context,
                Terminal::default(),
                false,
                Shows::Messages,
            )
        });
        assert_eq!(
            (none.stdout.as_str(), none.stderr.as_str()),
            ("Place\tText\tID\n", "No messages in the sources\n")
        );
    }
}
