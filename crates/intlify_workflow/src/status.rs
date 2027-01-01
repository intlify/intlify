// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! What `intlify status` writes: the messages of a project with the state of
//! their translations, or what it lists in their place, then the warnings of
//! the analysis, what is counted beside them, and what to run next; as text,
//! and as one JSON document.

use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt::Write as _;

use intlify_sync::place_key;
use serde_json::json;

use crate::build::Listing;
use crate::command::{CommandOutput, Terminal};
use crate::deferral;
use crate::deferred::{places_of, Deferred};
use crate::findings::{Findings, Onward};
use crate::fit::{fitted, room_of, Form, ASIDE};
use crate::identity::{self, intlify_line, option_words, Warning};
use crate::kept::{self, Kept};
use crate::place::{excerpt, on_one_line, Place, SHORTENED};
use crate::report::{self, next_json, Context, Failure, Next};
use crate::scope::Scope;
use crate::sync;
use crate::table;
use crate::text;
use crate::translations::{fallback_line, first_fallbacks, TranslationProblem};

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

impl Shows {
    /// The switch that asks for it, without its `--`, if one does.
    fn option(self) -> Option<&'static str> {
        match self {
            Self::Kept => Some(table::KEPT.name),
            Self::Unasked => Some(table::UNASKED.name),
            Self::Messages | Self::Kind => None,
        }
    }
}

/// What the rows of a table are.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Rows {
    /// Each message.
    #[default]
    Messages,
    /// Each message that lacks a current translation, of so many messages.
    Lacking(usize),
    /// Each text kept as written.
    Kept,
    /// The same, with the start of its reason.
    KeptInShort,
    /// Each string that is not asked about.
    Strings,
    /// The same, one row for all that read alike.
    Alike,
}

/// What `intlify status` lists as a table.
#[derive(Default)]
struct Table {
    header: Vec<String>,
    /// Its rows, each of which starts with its place, in the order of those.
    rows: Vec<Vec<String>>,
    of: Rows,
    /// How many rows come before the place it starts at.
    before: usize,
}

impl Table {
    /// What `shows` names of `part`: each message, with the state of its
    /// translation into each of `locales`; each text that is kept; or each
    /// string that is not asked about.
    fn of(part: &Listing<sync::Listed>, locales: &[String], shows: Shows) -> Self {
        let table = match shows {
            Shows::Messages => Self::of_messages(&part.messages, locales),
            Shows::Kept => Self::of_kept(&part.kept, str::to_owned),
            Shows::Unasked => Self::of_unasked(part.unasked.as_deref().unwrap_or_default()),
            Shows::Kind => return Self::default(),
        };
        table.in_order()
    }

    /// What a reader needs most of that: the messages that lack a translation;
    /// each text that is kept, with the start of its reason; or each string
    /// that is not asked about, once.
    fn in_short(part: &Listing<sync::Listed>, locales: &[String], shows: Shows) -> Self {
        let table = match shows {
            Shows::Messages => Self {
                of: Rows::Lacking(part.messages.len()),
                ..Self::of_messages(
                    part.messages.iter().filter(|listed| lacking(listed)),
                    locales,
                )
            },
            Shows::Kept => Self {
                of: Rows::KeptInShort,
                ..Self::of_kept(&part.kept, excerpt)
            },
            Shows::Unasked => Self::of_strings(part.unasked.as_deref().unwrap_or_default()),
            Shows::Kind => return Self::default(),
        };
        table.in_order()
    }

    /// The same rows, in the order of their places.
    fn in_order(mut self) -> Self {
        self.rows
            .sort_by(|one, other| place_key(&one[0]).cmp(&place_key(&other[0])));
        self
    }

    /// The same table, from the row at `start` on, or from the first after it;
    /// from the very first without one.
    fn from(self, start: Option<&str>) -> Self {
        let before = start.map_or(0, |start| {
            let is_before = |row: &Vec<String>| place_key(&row[0]) < place_key(start);
            self.rows.partition_point(is_before)
        });
        Self { before, ..self }
    }

    /// `messages`: where each is, its text, its ID, and the state of its
    /// translation into each of `locales`.
    fn of_messages<'a>(
        messages: impl IntoIterator<Item = &'a sync::Listed>,
        locales: &[String],
    ) -> Self {
        let mut header: Vec<String> = ["Place", "Text", "ID"].map(str::to_owned).to_vec();
        header.extend(locales.iter().cloned());
        let rows = messages.into_iter().map(|listed| {
            let message = &listed.message;
            let mut row = vec![
                message.place.clone(),
                message.text.clone(),
                message.intent_id.clone(),
            ];
            row.extend(listed.locales.iter().map(|(_, state)| state.shown()));
            row
        });
        Self {
            header,
            rows: rows.collect(),
            ..Self::default()
        }
    }

    /// The text a project keeps as written: where it is, what keeps it, and
    /// the reason given for it, as `shorten` leaves it.
    fn of_kept(kept: &[Kept], shorten: impl Fn(&str) -> String) -> Self {
        let rows = kept.iter().map(|kept| {
            vec![
                kept.place.location(),
                kept_texts(kept),
                kept.by.shown().to_owned(),
                // A cell holds no line or column of its own.
                kept.reason.as_deref().map_or_else(String::new, |reason| {
                    let words: Vec<&str> = reason.split_whitespace().collect();
                    shorten(&on_one_line(&words.join(" ")))
                }),
            ]
        });
        Self {
            header: ["Place", "Text", "Kept by", "Reason"]
                .map(str::to_owned)
                .to_vec(),
            rows: rows.collect(),
            of: Rows::Kept,
            ..Self::default()
        }
    }

    /// The strings that are not asked about: where each is.
    fn of_unasked(unasked: &[Place]) -> Self {
        let rows = unasked.iter();
        Self {
            header: ["Place", "Text"].map(str::to_owned).to_vec(),
            rows: rows
                .map(|place| vec![place.location(), place.text.clone()])
                .collect(),
            of: Rows::Strings,
            ..Self::default()
        }
    }

    /// The strings that are not asked about, each once: the first place it is
    /// at, and at how many it is.
    fn of_strings(unasked: &[Place]) -> Self {
        let mut strings: Vec<(&Place, usize)> = Vec::new();
        let mut seen: HashMap<&str, usize> = HashMap::new();
        for place in unasked {
            let next = strings.len();
            let index = *seen.entry(&place.text).or_insert(next);
            // Of a long one, only the start is at hand.
            if index == next || place.text.ends_with(SHORTENED) {
                strings.push((place, 1));
            } else {
                strings[index].1 += 1;
            }
        }
        let rows = strings
            .into_iter()
            .map(|(place, places)| vec![place.location(), place.text.clone(), places.to_string()]);
        Self {
            header: ["Place", "Text", "Places"].map(str::to_owned).to_vec(),
            rows: rows.collect(),
            of: Rows::Alike,
            ..Self::default()
        }
    }

    /// The rows a report shows that has room for `most`.
    fn shown(&self, most: usize) -> &[Vec<String>] {
        let rows = &self.rows[self.before..];
        &rows[..rows.len().min(most)]
    }

    /// The place of the first row after those.
    fn next(&self, most: usize) -> Option<&str> {
        let row = self.rows[self.before..].get(most)?;
        Some(&row[0])
    }

    /// Those rows below the header.
    fn text(&self, most: usize, terminal: bool) -> String {
        text::table(&self.header, self.shown(most), terminal)
    }

    /// What those rows are of all there is, as a line for a reader, with the
    /// option that lists what they are not; empty where they are all.
    fn said(&self, most: usize) -> String {
        let (shown, all) = (self.shown(most).len(), self.rows.len());
        let has_all = shown == all;
        let (said, others) = match self.of {
            Rows::Messages | Rows::Kept | Rows::Strings if has_all => return String::new(),
            Rows::Messages => (format!("{shown} of {all} messages"), ""),
            Rows::Kept => (format!("{shown} of {all} texts kept as written"), ""),
            Rows::Strings => (format!("{shown} of {all} strings"), ""),
            Rows::Lacking(messages) => {
                let of = format!("of {messages} in all");
                let lack = match all {
                    1 => "1 message that lacks a current translation".to_owned(),
                    many => format!("{many} messages that lack a current translation"),
                };
                let said = if has_all {
                    format!("only the {lack}, {of}")
                } else {
                    format!("{shown} of the {lack}, {of}")
                };
                (said, "each message of a file or directory")
            }
            Rows::KeptInShort => {
                let each = "with the start of its reason";
                let said = if has_all {
                    format!("each text kept as written, {each}")
                } else {
                    format!("{shown} of {all} texts kept as written, each {each}")
                };
                (said, "those of a file or directory with the whole of it")
            }
            Rows::Alike => {
                let said = if has_all {
                    "each string at its first place".to_owned()
                } else {
                    format!("{shown} of {all} strings, each at its first place")
                };
                (said, "each place in a file or directory")
            }
        };
        let after = match self.before {
            0 => String::new(),
            before => format!(", after {before} before them"),
        };
        let path = if others.is_empty() {
            String::new()
        } else {
            format!("; --{} lists {others}", table::PATH.name)
        };
        format!("Listed: {said}{after}{path}\n")
    }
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
        deferral: listing.deferral.within(scope),
    })
}

/// Each requested locale, in the order `messages` have them.
fn locales_of(messages: &[sync::Listed]) -> Vec<String> {
    let locales = messages.first().map(|listed| listed.locales.iter());
    let locales = locales.into_iter().flatten();
    locales.map(|(locale, _)| locale.clone()).collect()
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
/// for a reader, in a report in `form`; the last one ends with `look`, what
/// else needs one.
fn translations_said(
    messages: &[sync::Listed],
    locales: &[String],
    look: &str,
    within: &str,
    form: Form,
) -> String {
    let mut said = String::new();
    let falls_back = |locale: &String| fallback_line(locale, &fallbacks_of(messages, locale));
    let mut fallbacks: Vec<String> = locales.iter().filter_map(falls_back).collect();
    let bytes = |line: &String| line.len() + within.len() + "\n".len();
    // Those of very many locales would take the room of all else.
    if !form.is_whole() && fallbacks.iter().map(bytes).sum::<usize>() > ASIDE {
        fallbacks = first_fallbacks(&fallbacks, form.items);
    }
    for line in fallbacks {
        let _ = writeln!(said, "{line}{within}");
    }
    let missing = messages.iter().filter(|listed| lacking(listed)).count();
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

/// What a reader runs after a list of a part of the project that leaves out
/// nothing, or once what it leaves out is settled too: `messages` are in that
/// part, and `found` is what is found there. `None` after a list of the whole
/// project, or where nothing is left but what `messages` lack, which a list of
/// one kind of diagnostic is not about.
fn after(found: &Findings, messages: &[sync::Listed], context: &Context<'_>) -> Option<Next> {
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
/// Where that is more than a reader takes in, each list is shorter, and a
/// command lists what is left out. On a terminal, a blank line parts the table
/// from what follows it.
pub(crate) fn listed_text(
    listing: &Listing<sync::Listed>,
    context: &Context<'_>,
    terminal: Terminal,
    check: bool,
    shows: Shows,
) -> CommandOutput {
    let part = part_of(listing, context.scope);
    let deferred = part.deferral.count();
    // The columns are those of the whole project.
    let locales = locales_of(&listing.messages);
    let first = context.scope.without_start();
    let failure = checked(
        check,
        &listing.messages,
        &listing.warnings,
        places_of(&listing.deferral.gone),
    );
    let mut listed = Status {
        found: Findings::new(&[], &listing.warnings, context.scope)
            .beside_deferred(deferred.places),
        table: Table::of(&part, &locales, shows),
        checks_deferred: check && deferred.places > 0,
        failure,
        deferred,
        part,
        locales,
        shows,
        context: Context {
            scope: &first,
            ..*context
        },
        terminal,
    };
    // Where a report of a whole project has no room for each row of its table,
    // that has what a reader needs most of it. A page after the first is of the
    // same table, so whether the first has room decides for each. Of the files
    // a reader names, it has each row.
    if shows != Shows::Kind && !context.scope.lists_each() {
        match listed.with_each_row() {
            Some(output) if context.scope.start().is_none() => return output,
            Some(_) => {}
            None => listed.shorten(),
        }
    }
    listed.context.scope = context.scope;
    listed.table = listed.table.from(context.scope.start());
    listed.fitted().0
}

/// What `intlify status` is about to write for a reader.
struct Status<'a> {
    /// The warnings.
    found: Findings,
    table: Table,
    /// What of the project it was asked for.
    part: Cow<'a, Listing<sync::Listed>>,
    /// How much its author put off there.
    deferred: Deferred,
    /// Each requested locale.
    locales: Vec<String>,
    shows: Shows,
    /// What fails its check, if it is one and something does.
    failure: Option<String>,
    /// Whether it is a check where something is put off, which says so once it
    /// passes.
    checks_deferred: bool,
    context: Context<'a>,
    terminal: Terminal,
}

impl Status<'_> {
    /// It as one report, with the form that has room for.
    fn fitted(&self) -> (CommandOutput, Form) {
        let rows = self.found.places_on() + self.table.shown(usize::MAX).len();
        // A list that goes on has to come to an end.
        let least = usize::from(self.goes_on() || self.shows == Shows::Kind);
        let onward = Onward::from(&self.found, self.context.options);
        fitted(rows, least, |form| (self.text(form, &onward), form))
    }

    /// It as one report, if that has room for each row of the table.
    fn with_each_row(&self) -> Option<CommandOutput> {
        // Where the table alone is too long, nothing else is written.
        let table = self.table.text(usize::MAX, self.terminal.stdout);
        if table.len() > room_of(self.failure.is_some()) {
            return None;
        }
        let (output, form) = self.fitted();
        (form.rows >= self.table.rows.len()).then_some(output)
    }

    /// Leave in the table what a reader needs most of it. One of nothing says
    /// less, and so does one that is no shorter.
    fn shorten(&mut self) {
        let size = |table: &Table| table.text(usize::MAX, self.terminal.stdout).len();
        let shorter = Table::in_short(&self.part, &self.locales, self.shows);
        if !shorter.rows.is_empty() && size(&shorter) < size(&self.table) {
            self.table = shorter;
        }
    }

    /// Whether its list goes on from a place.
    fn goes_on(&self) -> bool {
        self.context.scope.start().is_some()
    }

    /// All of it, with as much of each list as `form` says, and the commands
    /// that list the rest, which `onward` names.
    fn text(&self, form: Form, onward: &Onward<'_>) -> CommandOutput {
        let has_rows = !self.table.shown(form.rows).is_empty();
        // On a terminal, a table without rows is not worth its header.
        let stdout = if self.shows == Shows::Kind || self.terminal.stdout && !has_rows {
            String::new()
        } else {
            self.table.text(form.rows, self.terminal.stdout)
        };
        // There, the table and what follows it share the screen, so a blank
        // line parts them.
        let mut stderr = if self.terminal.stdout && has_rows {
            "\n".to_owned()
        } else {
            String::new()
        };
        // A page of a table that goes on says no more than how many there are
        // of what the first page listed.
        let goes_on = self.goes_on() && self.shows != Shows::Kind;
        let more = onward.more(form).filter(|_| !goes_on);
        let warnings = if goes_on {
            self.found.warnings_counted()
        } else {
            self.found.warnings_text(form)
        };
        for part in [self.rows_said(form), warnings, onward.below(form)] {
            if !part.is_empty() {
                stderr.push_str(&part);
                stderr.push('\n');
            }
        }
        stderr.push_str(&self.counted(form));
        let after = after(&self.found, &self.part.messages, &self.context);
        let translates = after.is_none();
        // The rest of the list comes before any other file, but the update after
        // what is settled of it does not wait for the rest.
        let after = after.filter(|_| more.is_none() || self.found.stops_here());
        let next: Vec<Next> = more.into_iter().chain(after).collect();
        if !next.is_empty() {
            if !stderr.ends_with("\n\n") {
                stderr.push('\n');
            }
            stderr.push_str(&text::steps(&next, next.len(), form));
        }
        if translates {
            stderr.push_str(&translation_steps(
                &self.part.messages,
                self.context.options,
            ));
        }
        // What a check comes to is last, after what the table shows.
        if let Some(headline) = &self.failure {
            let _ = writeln!(stderr, "\nError: {headline}");
        } else if self.checks_deferred {
            stderr.push_str("\nThe check passes: what is deferred does not fail it\n");
        }
        // The table comes first: what follows it is about it.
        CommandOutput {
            exit_code: i32::from(self.failure.is_some()),
            stdout,
            stderr,
            stderr_first: false,
        }
    }

    /// Which rows of the table a report in `form` shows, and the command that
    /// goes on after them. Empty where it shows a row for each of what it
    /// lists.
    fn rows_said(&self, form: Form) -> String {
        let said = self.table.said(form.rows);
        let is_past = self.table.before > 0 && self.table.shown(usize::MAX).is_empty();
        let (from, when) = match self.table.next(form.rows) {
            Some(next) => (option_words("--next", next), "To go on from there"),
            None if is_past => (Vec::new(), "To list each from the first"),
            None => return said,
        };
        let shows = self.shows.option().map(|option| format!("--{option}"));
        let words = shows.into_iter().chain(self.context.scope.words());
        let words = words
            .chain(from)
            .chain(self.context.options.iter().cloned());
        let on = Next::of("status", &words.collect::<Vec<_>>(), when);
        said + &text::steps(&[on], 1, form)
    }

    /// That its warnings need a look, to go after how many messages lack a
    /// translation, in a report in `form`; empty without one, and on a page of
    /// a table that goes on, which lists none.
    fn look(&self, form: Form) -> String {
        let warned = self.part.warnings.len();
        if warned == 0 || self.goes_on() {
            return String::new();
        }
        // Of many it lists the first few, and no reader is to look for the
        // others there.
        let above = if self.found.lists_each_warning(form) {
            " above"
        } else {
            ""
        };
        let need = if warned == 1 { "needs" } else { "need" };
        let warnings = text::count(warned, "warning", "warnings");
        format!("; {warnings}{above} {need} a look")
    }

    /// How much there is of what it does not list, and how many messages lack
    /// a translation, as lines for a reader of a report in `form`. A list of
    /// one kind of diagnostic is about nothing but that kind.
    fn counted(&self, form: Form) -> String {
        let mut out = String::new();
        let deferred = if let Some(nothing) = self.found.nothing_left() {
            // Which says how much is put off, if anything is.
            let _ = writeln!(out, "{nothing}");
            String::new()
        } else {
            deferral::counted(self.deferred, self.context.scope)
        };
        if self.shows == Shows::Kind {
            return out + &deferred + &self.gone(form);
        }
        let within = self.context.scope.within();
        let messages = &self.part.messages;
        if messages.is_empty() {
            let sources = if within.is_empty() {
                " in the sources"
            } else {
                &within
            };
            let _ = writeln!(out, "No messages{sources}");
        }
        let is_listed = |shows: Shows| self.shows == shows;
        let unasked = self.part.unasked.as_deref();
        let mut look = self.look(form);
        // A text that is put off is no message, so none of them lacks its
        // translation.
        if self.deferred.places > 0 && !messages.iter().any(lacking) {
            look.insert_str(0, "; what is deferred has none");
        }
        out + &kept_line(&self.part.kept, is_listed(Shows::Kept), &within)
            + &unasked_line(unasked, is_listed(Shows::Unasked), &within)
            + &deferred
            + &self.gone(form)
            + &translations_said(messages, &self.locales, &look, &within, form)
    }

    /// The places that were put off and that the sources hold no more, for a
    /// reader of a report in `form`. Where a table goes on, they were named
    /// before, and are counted.
    fn gone(&self, form: Form) -> String {
        let gone = &self.part.deferral.gone;
        let (scope, options) = (self.context.scope, self.context.options);
        if self.goes_on() {
            let counted = deferral::gone_counted(gone, scope, options);
            return counted.map_or_else(String::new, |counted| counted + "\n");
        }
        deferral::gone(gone, scope, options, form)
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
/// lack a current translation, the warnings that remain, of the sources or of
/// the page, and how many places that were put off are `gone`; `None` without
/// `check`, or when nothing fails it. A warning of the configuration does not.
fn checked(
    check: bool,
    messages: &[sync::Listed],
    warnings: &[Warning],
    gone: usize,
) -> Option<String> {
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
    if gone > 0 {
        parts.push(deferral::no_more(gone, ""));
    }
    (!parts.is_empty()).then(|| format!("The check failed: {}.", identity::listing(&parts)))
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
    let gone = places_of(&listing.deferral.gone);
    let headline = checked(check, messages, warnings, gone)?;
    let mut failure = report::check_failure(
        messages,
        warnings,
        listed_summary(messages),
        &headline,
        options,
    );
    failure.next.extend(update_of(gone, options));
    let unasked = unasked_json(listing.unasked.as_deref(), shows == Shows::Unasked);
    Some(
        failure
            .with("kept", kept_json(&listing.kept))
            .with("unasked", unasked)
            .with("deferred", deferral::json_of_each(&listing.deferral)),
    )
}

/// The command that takes the places that are `gone` out of the record of what
/// is put off, given `options`; `None` where none is.
fn update_of(gone: usize, options: &[String]) -> Option<Next> {
    let when = "To take the deferred places that are gone out of their record";
    (gone > 0).then(|| Next::of("registry update", options, when))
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
    let next = after(&found, &part.messages, context).or_else(|| {
        part.messages.iter().any(translatable).then(|| {
            Next::of(
                "sync",
                context.options,
                "To translate each message that lacks a current translation",
            )
        })
    });
    let deferred = deferral::json_of_each(&part.deferral);
    // One update does both that follows what is settled, and that takes out
    // what is gone.
    let update = update_of(places_of(&part.deferral.gone), context.options);
    let update = update.filter(|update| next.as_ref().is_none_or(|next| next.argv != update.argv));
    let next: Vec<Next> = next.into_iter().chain(update).collect();
    let totals = json!({
        "messages": listing.messages.len(),
        "warnings": listing.warnings.len(),
        "deferred": listing.deferral.count().places,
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
        ("deferred", deferred),
        ("warnings", report::warned(&found.here().warned).into()),
        ("next", next_json(&next).into()),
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
    use crate::args;
    use crate::command::DEFAULT_CONFIG;
    use crate::deferred::Deferral;
    use crate::fit::{Lists, FAILED, MOST};
    use crate::kept::KeptBy;
    use crate::scope::WHOLE;
    use crate::test_support::{put_off, warning};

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
            deferral: Deferral::default(),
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
            let table = Table::of_kept(&kept, str::to_owned).text(usize::MAX, terminal);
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
    fn what_is_kept_is_counted_within_the_part_it_is_in() {
        let kept = [kept(KeptBy::NoIntent, 1, &["'a'"], None)];
        let within = " in src/ui";
        for (kept, listed, line) in [
            (
                &kept[..],
                false,
                "Kept as written in src/ui: 1 value with noIntent(); --kept lists each\n",
            ),
            (
                &kept[..],
                true,
                "Kept as written in src/ui: 1 value with noIntent()\n",
            ),
            (&[], false, ""),
            (&[], true, "Nothing is kept as written in src/ui\n"),
        ] {
            assert_eq!(kept_line(kept, listed, within), line);
        }
    }

    #[test]
    fn what_is_not_asked_about_is_counted_within_the_part_it_is_in() {
        let places = unasked(2, &["'done'"]);
        let within = " in src/ui";
        for (unasked, listed, line) in [
            (
                Some(&places[..1]),
                false,
                "Not asked about: 1 string in src/ui that reads as a name; --unasked lists each\n",
            ),
            (
                Some(&places[..]),
                true,
                "Not asked about: 2 strings in src/ui that read as names\n",
            ),
            (Some(&[]), false, ""),
            (
                Some(&[]),
                true,
                "Each string in src/ui nothing decides about is asked about\n",
            ),
            // That is so of all of the project.
            (
                None,
                true,
                "No string is asked about: \"textCheck\" is \"off\"\n",
            ),
        ] {
            assert_eq!(unasked_line(unasked, listed, within), line);
        }
    }

    #[test]
    fn the_translations_are_counted_within_the_part_they_are_of() {
        let falls_back = |place: &str| {
            let mut listed = listed_at(place, "0a");
            listed.locales[1].1 = sync::LocaleState::Fallback {
                definition_locale: "en".to_owned(),
                problem: TranslationProblem::Missing,
            };
            listed
        };
        let lacks_one = listed_at("src/ui/a.ts:1:1", "0a");
        let locales = ["en", "ja"].map(str::to_owned);
        let within = " in src/ui";
        for (messages, said) in [
            (vec![], ""),
            (
                translated(1),
                "Every message in src/ui has a current translation in each requested locale\n",
            ),
            (
                vec![falls_back("src/ui/a.ts:1:1")],
                "ja falls back to en for 1 message in src/ui\nEvery message in src/ui has a current translation or a fallback in each requested locale\n",
            ),
            (
                vec![lacks_one.clone()],
                "1 message in src/ui lacks a current translation\n",
            ),
            (
                vec![lacks_one.clone(), lacks_one],
                "2 messages in src/ui lack a current translation\n",
            ),
        ] {
            assert_eq!(
                translations_said(&messages, &locales, "", within, Form::WHOLE),
                said
            );
        }
        let lacking = [1, 2].map(|line| listed_at(&format!("src/ui/a.ts:{line}:1"), "0a"));
        let look = "; 3 warnings above need a look";
        assert_eq!(
            translations_said(&lacking, &locales, look, within, Form::WHOLE),
            "2 messages in src/ui lack a current translation; 3 warnings above need a look\n"
        );
    }

    #[test]
    fn the_locales_that_fall_back_are_counted_where_their_lines_take_the_room_of_the_rest() {
        let locales: Vec<String> = (10..30).map(|n| format!("x{n}")).collect();
        let mut message = listed_at("src/a.ts:1:1", "0a");
        let shown_in = |locale: &String| {
            let state = sync::LocaleState::Fallback {
                definition_locale: "en".to_owned(),
                problem: TranslationProblem::Missing,
            };
            (locale.clone(), state)
        };
        message.locales = locales.iter().map(shown_in).collect();
        let line = "x10 falls back to en for 1 message\n".len();
        // As long as the twenty lines take all that is for them, with the part
        // that each names.
        let within = |bytes: usize| " in ".to_owned() + &"d".repeat(bytes - " in ".len());
        let most = within(ASIDE / locales.len() - line);
        assert_eq!(locales.len() * (line + most.len()), ASIDE);
        let said = |within: &str, form: Form| {
            let messages = [message.clone()];
            let said = translations_said(&messages, &locales, "", within, form);
            let lines = said.lines().filter(|line| line.contains(" back")).count();
            let more = said.contains(&format!("\n15 more locales fall back{within}\n"));
            (lines, more)
        };
        let short = Form {
            files: 0,
            rows: 0,
            lists: crate::fit::Lists::First(5),
            ..Form::WHOLE
        };
        assert_eq!(said(&most, short), (20, false));
        let longer = format!("{most}d");
        assert_eq!(said(&longer, short), (6, true));
        // A report that has room for all it has to say has each.
        assert_eq!(said(&longer, Form::WHOLE), (20, false));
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
    fn a_document_of_a_part_has_what_is_there_and_how_much_the_project_has() {
        let in_state = |line: usize, state: sync::LocaleState| {
            let mut listed = listed_at(&format!("src/app.ts:{line}:1"), &format!("{line:032x}"));
            listed.locales[1].1 = state;
            listed
        };
        let falls_back = sync::LocaleState::Fallback {
            definition_locale: "fr".to_owned(),
            problem: TranslationProblem::Missing,
        };
        let elsewhere = |place: &Place| Place {
            path: "src/b.ts".to_owned(),
            ..place.clone()
        };
        let here = kept(KeptBy::NoIntent, 5, &["'Acme'"], Some("a brand"));
        let there = Kept {
            place: elsewhere(&here.place),
            ..here.clone()
        };
        let unasked = [here.place.clone(), elsewhere(&here.place)];
        let note = warning("text-kept-elsewhere", "src/b.ts", 1);
        let found = Listing {
            messages: vec![
                in_state(1, lacks(TranslationProblem::Missing)),
                in_state(2, falls_back),
                in_state(3, sync::LocaleState::Translated),
                listed_at("src/b.ts:1:1", "0a"),
            ],
            warnings: vec![note],
            kept: vec![here, there],
            unasked: Some(unasked.to_vec()),
            deferral: put_off(
                vec![
                    warning("text-undecided", "src/app.ts", 11),
                    warning("page-text", "src/b.ts", 12),
                    warning("page-text", "src/b.ts", 13),
                ],
                &[("src/app.ts", 2), ("src/b.ts", 3)],
            ),
        };
        let options = ["--profile", "web"].map(str::to_owned);
        let scope = Scope::of(&["src/app.ts"], None);
        let document = |shows: Shows| {
            in_context(|context| {
                let context = Context {
                    scope: &scope,
                    options: &options,
                    ..*context
                };
                listed_json(&found, &context, shows)
            })
        };
        let mut told = document(Shows::Unasked);
        let messages = told["messages"].take();
        let places = messages.as_array().unwrap().iter();
        let lines: Vec<&serde_json::Value> =
            places.map(|message| &message["place"]["line"]).collect();
        assert_eq!(lines, [1, 2, 3]);
        let acme = json!({ "path": "src/app.ts", "line": 5, "column": 5, "text": "'Acme'" });
        assert_eq!(
            told,
            json!({
                "filter": { "path": ["src/app.ts"], "kind": null },
                "totals": { "messages": 4, "warnings": 1, "deferred": 3 },
                "messages": null,
                "summary": {
                    "messages": 3,
                    "translated": 1,
                    "fallback": 1,
                    "missing": 1,
                    "stale": 0,
                    "invalid": 0,
                },
                "kept": [{ "by": "noIntent", "places": [acme], "reason": "a brand" }],
                "unasked": { "count": 1, "places": [acme] },
                "deferred": {
                    "count": 1,
                    "files": 1,
                    "unread": [],
                    "gone": [{ "reason": "page-text", "path": "src/app.ts", "text": "Gone", "count": 2 }],
                },
                "warnings": [],
                "next": [
                    {
                        "command": "intlify sync --profile web",
                        "argv": ["intlify", "sync", "--profile", "web"],
                        "when": "To translate each message that lacks a current translation",
                    },
                    {
                        "command": "intlify registry update --profile web",
                        "argv": ["intlify", "registry", "update", "--profile", "web"],
                        "when": "To take the deferred places that are gone out of their record",
                    },
                ],
            })
        );
        assert_eq!(document(Shows::Messages)["unasked"], json!({ "count": 1 }));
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
                "deferred": { "count": 0, "files": 0, "unread": [], "gone": [] },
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
            |messages: &[sync::Listed], warnings: &[Warning]| checked(true, messages, warnings, 0);
        // Without --check, nothing fails.
        assert_eq!(
            checked(
                false,
                &[with(lacks(TranslationProblem::Missing))],
                &[warning("page-text")],
                1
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
        // So does what was put off, and is no more.
        let lacking = [with(lacks(TranslationProblem::Missing))];
        assert_eq!(
            checked(true, &lacking, &[warning("page-text")], 1).as_deref(),
            Some("The check failed: 1 message lacks a current translation, 1 warning remains, and 1 deferred place is gone from the sources.")
        );
        assert_eq!(
            checked(true, &[], &[], 2).as_deref(),
            Some("The check failed: 2 deferred places are gone from the sources.")
        );
    }

    /// A message for which each of `count` locales falls back to English.
    fn falling_back(place: &str, count: usize) -> sync::Listed {
        let state = |n: usize| {
            let state = sync::LocaleState::Fallback {
                definition_locale: "en".to_owned(),
                problem: TranslationProblem::Missing,
            };
            (format!("l{n:03}"), state)
        };
        sync::Listed {
            locales: (0..count).map(state).collect(),
            ..listed_at(place, "0a")
        }
    }

    #[test]
    fn the_locales_that_fall_back_are_said_as_there_is_room_for_them() {
        let messages = [falling_back("src/a.ts:1:1", 200)];
        let locales: Vec<String> = (0..200).map(|n| format!("l{n:03}")).collect();
        let said = |count: usize, items: usize| {
            let form = Form {
                lists: Lists::First(0),
                items,
                ..Form::WHOLE
            };
            let said = translations_said(&messages, &locales[..count], "", "", form);
            said.matches(" falls back to en ").count()
        };
        // They take less than the room there is for them, and then more.
        assert_eq!([said(100, 5), said(100, 0)], [100, 100]);
        assert_eq!([said(200, 5), said(200, 2), said(200, 0)], [5, 2, 0]);
    }

    #[test]
    fn a_status_without_room_says_the_first_of_very_many_locales_that_fall_back() {
        let status = |locales: usize| {
            let message = falling_back("src/a.ts:1:1", locales);
            in_context(|context| {
                listed_text(
                    &listing(&[message], &[]),
                    context,
                    Terminal::default(),
                    false,
                    Shows::Messages,
                )
            })
        };
        let line = |n: usize| format!("l{n:03} falls back to en for 1 message\n");
        // Each is said while the whole of it fits.
        let shown = status(200);
        assert_eq!(shown.stderr.matches(" falls back to en ").count(), 200);
        let shown = status(400);
        let first: String = (0..5).map(line).collect();
        assert!(
            shown.stderr.starts_with(&format!(
                "{first}395 more locales fall back\nEvery message "
            )),
            "{}",
            shown.stderr
        );
        assert!(shown.stdout.len() + shown.stderr.len() <= MOST);
        // The table still has a state for each of them.
        assert_eq!(shown.stdout.matches("\tfallback en").count(), 400);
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

    /// What `intlify status --profile web`, asked for `shows` in `scope`,
    /// writes of `listing`.
    fn told(listing: &Listing<sync::Listed>, scope: &Scope, shows: Shows) -> CommandOutput {
        let options = ["--profile", "web"].map(str::to_owned);
        in_context(|context| {
            let context = Context {
                scope,
                options: &options,
                ..*context
            };
            listed_text(listing, &context, Terminal::default(), false, shows)
        })
    }

    /// What `intlify status --profile web` says of the part `scope` of a project
    /// whose one message is translated, whose author put off `deferral`, and
    /// which `warnings` are of.
    fn beside(deferral: &Deferral, scope: &Scope, warnings: &[Warning]) -> String {
        let found = Listing {
            deferral: deferral.clone(),
            ..listing(&translated(1), warnings)
        };
        let shows = scope.kind().map_or(Shows::Messages, |_| Shows::Kind);
        told(&found, scope, shows).stderr
    }

    #[test]
    fn a_check_that_passes_says_so_beside_what_is_put_off() {
        let passes = "\nThe check passes: what is deferred does not fail it\n";
        let checked = |deferral: &Deferral, check: bool| {
            let listing = Listing {
                deferral: deferral.clone(),
                ..listing(&translated(1), &[])
            };
            in_context(|context| {
                listed_text(
                    &listing,
                    context,
                    Terminal::default(),
                    check,
                    Shows::Messages,
                )
            })
        };
        let deferral = put_off(vec![warning("text-undecided", "src/a.ts", 3)], &[]);
        let output = checked(&deferral, true);
        assert_eq!(output.exit_code, 0);
        assert!(output.stderr.ends_with(passes), "{}", output.stderr);
        // Nothing else says that a check passes, nor one where nothing is put
        // off.
        for (deferral, check) in [(&deferral, false), (&Deferral::default(), true)] {
            let output = checked(deferral, check);
            assert_eq!(output.exit_code, 0);
            assert!(!output.stderr.contains("passes"), "{}", output.stderr);
        }
        // One that fails says why instead.
        let gone = put_off(
            vec![warning("text-undecided", "src/a.ts", 3)],
            &[("src/a.ts", 1)],
        );
        let output = checked(&gone, true);
        assert_eq!(output.exit_code, 1);
        assert!(!output.stderr.contains("passes"), "{}", output.stderr);
    }

    #[test]
    fn a_status_counts_what_is_put_off_and_what_of_it_is_gone() {
        let deferral = put_off(
            vec![
                warning("text-undecided", "src/a.ts", 3),
                warning("page-text", "src/b.ts", 4),
                warning("text-undecided", "src/b.ts", 5),
            ],
            &[("src/a.ts", 1), ("src/c.ts", 2)],
        );
        assert_eq!(
            beside(&deferral, &WHOLE, &[]),
            concat!(
                "Deferred: 3 places in 2 files are not settled yet; --deferred lists them\n",
                "3 deferred places are gone from the sources; `intlify registry update --profile web` takes them out of the record:\n",
                "  src/a.ts  Gone\n",
                "  src/c.ts  Gone  (2 places)\n",
                "Every message has a current translation in each requested locale; what is deferred has none\n",
            )
        );
        // Of a part, what is there, which the sentence that nothing is left
        // counts.
        assert_eq!(
            beside(&deferral, &Scope::of(&["src/a.ts"], None), &[]),
            concat!(
                "No diagnostic is left in src/a.ts, but 1 place is deferred; --deferred lists it.\n",
                "1 deferred place in src/a.ts is gone from the sources; `intlify registry update --profile web` takes it out of the record:\n",
                "  src/a.ts  Gone\n",
                "Every message in src/a.ts has a current translation in each requested locale; what is deferred has none\n",
                "\n",
                "To check the whole project, run:\n",
                "    intlify status --check --profile web\n",
            )
        );
        // Of what is gone alone, that.
        assert_eq!(
            beside(&put_off(Vec::new(), &[("src/a.ts", 1)]), &WHOLE, &[]),
            concat!(
                "1 deferred place is gone from the sources; `intlify registry update --profile web` takes it out of the record:\n",
                "  src/a.ts  Gone\n",
                "Every message has a current translation in each requested locale\n",
            )
        );
    }

    #[test]
    fn a_page_of_a_table_that_goes_on_counts_what_is_gone_which_the_first_one_named() {
        let all = Listing {
            deferral: put_off(Vec::new(), &[("src/b.ts", 2)]),
            ..listing(&translated(700), &[])
        };
        let first = told(&all, &WHOLE, Shows::Messages);
        let last = told(&all, &WHOLE.from("src/a.ts:699:1"), Shows::Messages);
        let counted = "2 deferred places are gone from the sources; `intlify registry update --profile web` takes them out of the record";
        for (page, said) in [
            (
                &first,
                format!("{counted}:\n  src/b.ts  Gone  (2 places)\n"),
            ),
            (&last, format!("{counted}\nEvery message")),
        ] {
            assert!(page.stderr.contains(&said), "{}", page.stderr);
        }
    }

    #[test]
    fn a_list_of_one_kind_says_what_of_that_is_put_off_or_gone_and_nothing_else() {
        let deferral = put_off(
            vec![
                warning("text-undecided", "src/a.ts", 3),
                warning("page-text", "src/b.ts", 4),
                warning("text-undecided", "src/b.ts", 5),
            ],
            &[("src/a.ts", 1)],
        );
        let of = |kind: &str| Scope::of(&[], Some(kind));
        assert_eq!(
            beside(&deferral, &of("text-undecided"), &[]).lines().next(),
            Some("No text-undecided is left, but 2 are deferred; --deferred lists them.")
        );
        let left = [warning("text-undecided", "src/c.ts", 7)];
        let told = beside(&deferral, &of("text-undecided"), &left);
        assert!(
            told.contains("\nDeferred: 2 text-undecided in 2 files are not settled yet; --deferred lists them\n"),
            "{told}"
        );
        assert!(!told.contains("gone from the sources"), "{told}");
        // What is gone was of another kind, whose list names it.
        let told = beside(&deferral, &of("page-text"), &[]);
        assert!(
            told.starts_with(concat!(
                "No page-text is left in index.html, but 1 is deferred; --deferred lists it. A build reads each other page it serves too.\n",
                "1 deferred place is gone from the sources; `intlify registry update --profile web` takes it out of the record:\n",
                "  src/a.ts  Gone\n",
                "\n",
            )),
            "{told}"
        );
        // Another kind has none.
        let told = beside(&deferral, &of("markup-text"), &left);
        assert!(!told.contains("eferred"), "{told}");
    }

    #[test]
    fn what_is_put_off_is_no_message_that_lacks_a_translation() {
        let deferral = put_off(vec![warning("text-undecided", "src/a.ts", 3)], &[]);
        let lacking = Listing {
            deferral,
            ..listing(&[listed_at("src/a.ts:1:1", "0a")], &[])
        };
        let told = told(&lacking, &WHOLE, Shows::Messages).stderr;
        assert!(
            told.starts_with(concat!(
                "Deferred: 1 place in 1 file is not settled yet; --deferred lists it\n",
                "1 message lacks a current translation\n",
            )),
            "{told}"
        );
    }

    #[test]
    fn a_check_fails_for_what_is_gone_and_not_for_what_is_put_off() {
        let checked_with = |deferral: Deferral| {
            let found = Listing {
                deferral,
                ..listing(&translated(1), &[])
            };
            let failure = check_failed(&found, &[], true, Shows::Messages);
            let text = in_context(|context| {
                listed_text(&found, context, Terminal::default(), true, Shows::Messages)
            });
            (text, failure)
        };
        let left = vec![warning("text-undecided", "src/a.ts", 3)];
        let (text, failure) = checked_with(put_off(left.clone(), &[]));
        assert_eq!(text.exit_code, 0, "{}", text.stderr);
        assert!(failure.is_none());
        let (text, failure) = checked_with(put_off(left, &[("src/a.ts", 1), ("src/b.ts", 2)]));
        assert_eq!(text.exit_code, 1);
        assert!(
            text.stderr.ends_with(
                "\nError: The check failed: 3 deferred places are gone from the sources.\n"
            ),
            "{}",
            text.stderr
        );
        let failure = failure.unwrap();
        assert_eq!(
            failure.data["deferred"],
            json!({
                "count": 1,
                "files": 1,
                "unread": [],
                "gone": [
                    { "reason": "page-text", "path": "src/a.ts", "text": "Gone", "count": 1 },
                    { "reason": "page-text", "path": "src/b.ts", "text": "Gone", "count": 2 },
                ],
            })
        );
        let commands =
            |failure: &Failure| -> Vec<String> { failure.next.iter().map(Next::line).collect() };
        assert_eq!(commands(&failure), ["intlify registry update"]);
        let (_, failure) = checked_with(put_off(Vec::new(), &[("src/a.ts", 1)]));
        assert_eq!(commands(&failure.unwrap()), ["intlify registry update"]);
    }

    #[test]
    fn one_update_follows_what_is_settled_and_takes_out_what_is_gone() {
        let warned = [warning("text-undecided", "src/a.ts", 3)];
        for (gone, warnings) in [
            (&[][..], &warned[..]),
            (&[("src/a.ts", 1)][..], &[][..]),
            (&[("src/a.ts", 1)][..], &warned[..]),
        ] {
            let found = Listing {
                deferral: put_off(Vec::new(), gone),
                ..listing(&translated(1), warnings)
            };
            let document = in_context(|context| {
                let scope = Scope::of(&["src/a.ts"], None);
                let context = Context {
                    scope: &scope,
                    ..*context
                };
                listed_json(&found, &context, Shows::Messages)
            });
            let next = document["next"].as_array().unwrap();
            let updates = next
                .iter()
                .filter(|next| next["argv"] == json!(["intlify", "registry", "update"]));
            assert_eq!(updates.count(), 1, "{document}");
        }
    }

    /// The command that a report goes on with, as its words.
    fn goes_on(output: &CommandOutput) -> Option<String> {
        let (_, on) = output
            .stderr
            .split_once("To go on from there, run:\n    ")?;
        Some(on.lines().next().unwrap().to_owned())
    }

    /// The place that the command a report goes on with starts from.
    fn next_of(output: &CommandOutput) -> Option<String> {
        let line = goes_on(output)?;
        let words = args::read(
            &line
                .split(' ')
                .skip(1)
                .map(str::to_owned)
                .collect::<Vec<_>>(),
        );
        let Some(Ok(args::Asked::Run(given))) = words else {
            panic!("{line}");
        };
        Some(given.value(&table::NEXT).unwrap().to_owned())
    }

    /// The first cell of each row of `output`, page after page of `listing`.
    fn places_of_pages(
        listing: &Listing<sync::Listed>,
        scope: &Scope,
        shows: Shows,
    ) -> Vec<Vec<String>> {
        let mut pages = Vec::new();
        let mut scope = scope.clone();
        loop {
            let output = told(listing, &scope, shows);
            assert!(output.stdout.len() + output.stderr.len() <= MOST);
            let rows = output.stdout.lines().skip(1);
            let places = rows.map(|row| row.split('\t').next().unwrap().to_owned());
            pages.push(places.collect());
            match next_of(&output) {
                Some(next) => scope = scope.from(&next),
                None => return pages,
            }
        }
    }

    /// So many messages, one on each line of `src/a.ts` from the first, each of
    /// whose translations is there.
    fn translated(count: usize) -> Vec<sync::Listed> {
        let listed = (1..=count).map(|line| {
            let mut listed = listed_at(&format!("src/a.ts:{line}:1"), &format!("{line:032x}"));
            listed.locales[1].1 = sync::LocaleState::Translated;
            listed
        });
        listed.collect()
    }

    #[test]
    fn a_table_with_room_for_it_is_whole_and_says_nothing_of_its_rows() {
        let few = told(&listing(&translated(3), &[]), &WHOLE, Shows::Messages);
        assert_eq!(few.stdout.lines().count(), 4);
        assert_eq!(
            few.stderr,
            "Every message has a current translation in each requested locale\n"
        );
    }

    #[test]
    fn a_part_without_a_message_has_the_columns_of_the_project() {
        let few = listing(&translated(1), &[]);
        let output = told(&few, &Scope::of(&["src/b.ts"], None), Shows::Messages);
        assert_eq!(output.stdout, "Place\tText\tID\ten\tja\n");
        assert_eq!(
            output.stderr,
            concat!(
                "No diagnostic is left in src/b.ts.\n",
                "No messages in src/b.ts\n",
                "\n",
                "To check the whole project, run:\n",
                "    intlify status --check --profile web\n",
            )
        );
    }

    #[test]
    fn a_report_with_as_much_as_there_is_room_for_is_of_each_message() {
        // How many rows it has, and how many bytes, where the first of two
        // messages lacks a translation, and the other has a text so long.
        let of = |text: usize| {
            let mut messages = translated(2);
            messages[0] = listed_at("src/a.ts:1:1", "0a");
            messages[1].message.text = "a".repeat(text);
            let output = told(&listing(&messages, &[]), &WHOLE, Shows::Messages);
            let rows = output.stdout.lines().count() - 1;
            (rows, output.stdout.len() + output.stderr.len())
        };
        let (_, least) = of(0);
        assert_eq!(of(MOST - least), (2, MOST));
        assert_eq!(of(MOST - least + 1).0, 1);
    }

    #[test]
    fn beside_many_warnings_a_table_is_of_what_lacks_a_translation_where_not_each_row_fits() {
        // Alone, each table would fit.
        let warned: Vec<Warning> = (1..=300)
            .map(|line| warning("page-text", "src/w.ts", line))
            .collect();
        let of = |count: usize| {
            let mut messages = translated(count);
            let last = messages.len() - 1;
            messages[last] = listed_at(&format!("src/a.ts:{count}:1"), "0a");
            let table = Table::of_messages(&messages, &locales_of(&messages));
            assert!(table.text(usize::MAX, false).len() <= MOST);
            listing(&messages, &warned)
        };
        // Each row has room beside the first few of the warnings.
        let few = told(&of(100), &WHOLE, Shows::Messages);
        assert_eq!(few.stdout.lines().count(), 101);
        assert!(few.stderr.starts_with("Warning: "), "{}", few.stderr);
        let many = of(200);
        let first = told(&many, &WHOLE, Shows::Messages);
        let rows: Vec<&str> = first.stdout.lines().skip(1).collect();
        assert_eq!(rows.len(), 1);
        assert!(rows[0].starts_with("src/a.ts:200:1\t"), "{}", rows[0]);
        assert!(
            first.stderr.starts_with(
                "Listed: only the 1 message that lacks a current translation, of 200 in all; "
            ),
            "{}",
            first.stderr
        );
        // A page after the first says no more than how many warnings there
        // are, and so has more room, but it is of the same table.
        let on = told(&many, &WHOLE.from("src/a.ts:150:1"), Shows::Messages);
        assert_eq!(on.stdout.lines().skip(1).collect::<Vec<_>>(), rows);
        let past = told(&many, &WHOLE.from("src/b.ts:1:1"), Shows::Messages);
        assert!(
            past.stderr.starts_with(
                "Listed: 0 of the 1 message that lacks a current translation, of 200 in all, after 1 before them; "
            ),
            "{}",
            past.stderr
        );
        // So has one of a table with room for each row on the first.
        let on = told(&of(100), &WHOLE.from("src/a.ts:99:1"), Shows::Messages);
        assert_eq!(on.stdout.lines().count(), 3);
        assert!(
            on.stderr
                .starts_with("Listed: 2 of 100 messages, after 98 before them\n"),
            "{}",
            on.stderr
        );
    }

    #[test]
    fn a_check_that_fails_has_less_room_for_its_table_than_one_that_passes() {
        // Of so many messages, one after the other lacks a translation.
        let checked = |lacking: bool| {
            let mut messages = translated(150);
            if lacking {
                messages[149] = listed_at("src/a.ts:150:1", "0a");
            }
            let all = listing(&messages, &[]);
            in_context(|context| {
                listed_text(&all, context, Terminal::default(), true, Shows::Messages)
            })
        };
        let passes = checked(false);
        assert_eq!(passes.exit_code, 0);
        assert_eq!(passes.stdout.lines().count() - 1, 150);
        let size = passes.stdout.len() + passes.stderr.len();
        assert!((FAILED + 1..=MOST).contains(&size), "{size}");
        let fails = checked(true);
        assert_eq!(fails.exit_code, 1);
        assert_eq!(fails.stdout.lines().count() - 1, 1);
        assert!(
            fails.stderr.starts_with(
                "Listed: only the 1 message that lacks a current translation, of 150 in all; "
            ),
            "{}",
            fails.stderr
        );
    }

    #[test]
    fn a_table_is_measured_as_it_is_written() {
        // On a terminal, the place of each row is as wide as the longest.
        let mut messages = translated(60);
        messages[0] = listed_at(&format!("src/{}.ts:1:1", "a".repeat(300)), "0a");
        let all = listing(&messages, &[]);
        for (stdout, rows, said) in [
            (false, 60, "1 message lacks"),
            (
                true,
                1,
                "\nListed: only the 1 message that lacks a current translation, of 60 in all; --path lists each message of a file or directory\n\n1 message lacks",
            ),
        ] {
            let terminal = Terminal { stdout };
            let output =
                in_context(|context| listed_text(&all, context, terminal, false, Shows::Messages));
            assert_eq!(output.stdout.lines().count() - 1, rows);
            assert!(output.stderr.starts_with(said), "{}", output.stderr);
        }
    }

    #[test]
    fn a_long_table_is_listed_page_by_page() {
        let all = listing(&translated(700), &[]);
        let first = told(&all, &WHOLE, Shows::Messages);
        let rows = first.stdout.lines().count() - 1;
        assert!(first.stderr.starts_with(&format!(
            "Listed: {rows} of 700 messages\nTo go on from there, run:\n    intlify status --next src/a.ts:{}:1 --profile web\n\nEvery message",
            rows + 1
        )), "{}", first.stderr);
        // Another row would not fit.
        let row = first.stdout.lines().last().unwrap().len() + 1;
        assert!(first.stdout.len() + first.stderr.len() + row > MOST);
        let pages = places_of_pages(&all, &WHOLE, Shows::Messages);
        assert!(pages.len() > 2);
        let places = translated(700)
            .into_iter()
            .map(|listed| listed.message.place);
        assert_eq!(pages.concat(), places.collect::<Vec<_>>());
    }

    #[test]
    fn a_page_after_the_first_says_how_many_come_before_it() {
        let all = listing(&translated(700), &[]);
        let last = told(&all, &WHOLE.from("src/a.ts:699:1"), Shows::Messages);
        assert_eq!(last.stdout.lines().count(), 3);
        assert!(last
            .stderr
            .starts_with("Listed: 2 of 700 messages, after 698 before them\n\nEvery message"));
        assert_eq!(goes_on(&last), None);
        let past = told(&all, &WHOLE.from("src/b.ts:1:1"), Shows::Messages);
        assert_eq!(past.stdout, "Place\tText\tID\ten\tja\n");
        assert!(past.stderr.starts_with(concat!(
            "Listed: 0 of 700 messages, after 700 before them\n",
            "To list each from the first, run:\n    intlify status --profile web\n",
            "\nEvery message",
        )));
        // Of a table without a row, there is no first.
        let none = told(
            &listing(&[], &[]),
            &WHOLE.from("src/b.ts:1:1"),
            Shows::Messages,
        );
        assert_eq!(none.stderr, "No messages in the sources\n");
    }

    #[test]
    fn a_page_starts_in_the_order_of_the_lines_and_not_of_their_digits() {
        let all = listing(&translated(700), &[]);
        for line in [9, 10, 99, 100] {
            let place = format!("src/a.ts:{line}:1");
            let page = told(&all, &WHOLE.from(&place), Shows::Messages);
            let first = page.stdout.lines().nth(1).unwrap();
            assert!(first.starts_with(&format!("{place}\t")), "{first}");
            assert!(
                page.stderr
                    .contains(&format!(" of 700 messages, after {} before", line - 1)),
                "{}",
                page.stderr
            );
        }
    }

    #[test]
    fn a_table_of_rows_longer_than_a_report_comes_to_an_end() {
        let mut messages = translated(3);
        for listed in &mut messages {
            listed.message.text = "a".repeat(MOST);
        }
        let warned = [1, 2, 3].map(|n| warning("page-text", "src/a.ts", n));
        let all = listing(&messages, &warned);
        let page = |scope: &Scope| {
            let output = told(&all, scope, Shows::Messages);
            let rows = output.stdout.lines().skip(1);
            let places = rows.map(|row| row.split('\t').next().unwrap().to_owned());
            (places.collect::<Vec<_>>(), next_of(&output))
        };
        // The first page has no room for a row, and each after it has one all
        // the same.
        let [first, second, third] = [1, 2, 3].map(|line| format!("src/a.ts:{line}:1"));
        assert_eq!(page(&WHOLE), (vec![], Some(first.clone())));
        assert_eq!(
            page(&WHOLE.from(&first)),
            (vec![first], Some(second.clone()))
        );
        assert_eq!(
            page(&WHOLE.from(&second)),
            (vec![second], Some(third.clone()))
        );
        assert_eq!(page(&WHOLE.from(&third)), (vec![third], None));
    }

    #[test]
    fn a_terminal_has_no_header_where_no_row_fits_below_it() {
        let mut messages = translated(1);
        messages[0].message.text = "a".repeat(MOST);
        let output = in_context(|context| {
            let terminal = Terminal { stdout: true };
            let all = listing(&messages, &[]);
            listed_text(&all, context, terminal, false, Shows::Messages)
        });
        assert_eq!(output.stdout, "");
        assert!(
            output.stderr.starts_with("Listed: 0 of 1 messages\n"),
            "{}",
            output.stderr
        );
    }

    #[test]
    fn the_messages_of_a_long_table_that_lack_a_translation_are_all_it_has() {
        let mut messages = translated(700);
        for line in [3, 500, 690] {
            messages[line - 1] = listed_at(&format!("src/a.ts:{line}:1"), "0a");
        }
        let few = listing(&messages, &[]);
        let output = told(&few, &WHOLE, Shows::Messages);
        assert_eq!(
            places_of_pages(&few, &WHOLE, Shows::Messages),
            [["src/a.ts:3:1", "src/a.ts:500:1", "src/a.ts:690:1"]]
        );
        assert!(
            output.stderr.starts_with(concat!(
                "Listed: only the 3 messages that lack a current translation, of 700 in all",
                "; --path lists each message of a file or directory\n",
                "\n3 messages lack a current translation\n"
            )),
            "{}",
            output.stderr
        );
        // A page has the same rows as the first, from its place on.
        let on = told(&few, &WHOLE.from("src/a.ts:400:1"), Shows::Messages);
        assert_eq!(on.stdout.lines().count(), 3);
        assert!(
            on.stderr.starts_with(concat!(
                "Listed: 2 of the 3 messages that lack a current translation, of 700 in all",
                ", after 1 before them; --path lists each message of a file or directory\n",
            )),
            "{}",
            on.stderr
        );
        // One of them is said to be one.
        messages[2] = translated(3).remove(2);
        messages[499] = translated(500).remove(499);
        let one = listing(&messages, &[]);
        for (scope, said) in [
            (
                WHOLE.clone(),
                "only the 1 message that lacks a current translation, of 700 in all; ",
            ),
            (
                WHOLE.from("src/a.ts:695:1"),
                "0 of the 1 message that lacks a current translation, of 700 in all, after 1 before them; ",
            ),
        ] {
            let told = told(&one, &scope, Shows::Messages).stderr;
            assert!(told.starts_with(&format!("Listed: {said}")), "{told}");
        }
        // With room for all, each message is there.
        let all = listing(&messages[..5], &[]);
        assert_eq!(
            told(&all, &WHOLE, Shows::Messages).stdout.lines().count(),
            6
        );
        // Where each lacks one, they are the messages there are.
        let lacking: Vec<sync::Listed> = (1..=300)
            .map(|line| listed_at(&format!("src/a.ts:{line}:1"), &format!("{line:032x}")))
            .collect();
        let first = told(&listing(&lacking, &[]), &WHOLE, Shows::Messages);
        let rows = first.stdout.lines().count() - 1;
        let listed = format!("Listed: {rows} of 300 messages\nTo go on");
        assert!(first.stderr.starts_with(&listed), "{}", first.stderr);
    }

    #[test]
    fn a_long_list_of_the_files_named_has_each_item() {
        let mut messages = translated(700);
        messages[2] = listed_at("src/a.ts:3:1", "0a");
        let reason = "This name is written so in every language it is sold in";
        let all = Listing {
            unasked: Some(unasked(2_000, &["'a'", "'b'"])),
            kept: (1..=900)
                .map(|line| kept(KeptBy::Annotation, line, &["'a'"], Some(reason)))
                .collect(),
            ..listing(&messages, &[])
        };
        for (shows, items) in [
            (Shows::Messages, 700),
            (Shows::Unasked, 2_000),
            (Shows::Kept, 900),
        ] {
            // The root is all of the project, asked for by its name.
            for part in [Scope::of(&["src"], None), Scope::files(&[])] {
                let pages = places_of_pages(&all, &part, shows);
                assert_eq!(pages.concat().len(), items, "{shows:?}");
                let first = told(&all, &part, shows);
                assert!(!first.stderr.contains("--path lists"), "{}", first.stderr);
            }
        }
        let first = told(&all, &Scope::of(&["src"], None), Shows::Kept);
        assert!(first.stdout.contains(reason), "{}", first.stdout);
    }

    #[test]
    fn a_long_list_that_nothing_shortens_is_as_it_was() {
        // Strings that differ, and reasons that are short.
        let differ: Vec<String> = (1..=1_000).map(|at| format!("'name-{at}'")).collect();
        let differ: Vec<&str> = differ.iter().map(String::as_str).collect();
        let all = Listing {
            unasked: Some(unasked(1_000, &differ)),
            kept: (1..=900)
                .map(|line| kept(KeptBy::Annotation, line, &["'a'"], Some("A brand")))
                .collect(),
            ..listing(&[], &[])
        };
        for (shows, header, what) in [
            (Shows::Unasked, "Place\tText\n", "of 1000 strings"),
            (
                Shows::Kept,
                "Place\tText\tKept by\tReason\n",
                "of 900 texts kept as written",
            ),
        ] {
            let first = told(&all, &WHOLE, shows);
            let rows = first.stdout.lines().count() - 1;
            assert!(first.stdout.starts_with(header), "{}", first.stdout);
            let listed = format!("Listed: {rows} {what}\nTo go on from there, run:\n");
            assert!(first.stderr.starts_with(&listed), "{}", first.stderr);
        }
    }

    /// The places from the line `1` to the line `last` of `src/a.ts`, whose
    /// texts are `texts` in turn.
    fn unasked(last: usize, texts: &[&str]) -> Vec<Place> {
        let places = (1..=last).zip(texts.iter().cycle());
        let places = places.map(|(line, text)| Place {
            path: "src/a.ts".to_owned(),
            line,
            column: 1,
            text: (*text).to_owned(),
        });
        places.collect()
    }

    #[test]
    fn a_long_list_of_what_is_not_asked_about_has_each_string_once() {
        let all = |count: usize, texts: &[&str]| Listing {
            unasked: Some(unasked(count, texts)),
            ..listing(&translated(1), &[])
        };
        let few = told(&all(3, &["'a'", "'b'"]), &WHOLE, Shows::Unasked);
        assert_eq!(few.stdout.lines().count(), 4);
        assert!(few.stderr.starts_with("Not asked about: 3 strings"));
        let many = told(&all(2_000, &["'a'", "'b'", "'a'"]), &WHOLE, Shows::Unasked);
        assert_eq!(
            many.stdout,
            "Place\tText\tPlaces\nsrc/a.ts:1:1\t'a'\t1333\nsrc/a.ts:2:1\t'b'\t667\n"
        );
        assert!(
            many.stderr.starts_with(concat!(
                "Listed: each string at its first place",
                "; --path lists each place in a file or directory\n",
                "\nNot asked about: 2000 "
            )),
            "{}",
            many.stderr
        );
    }

    #[test]
    fn a_list_with_no_room_left_for_what_is_said_of_it_is_cut() {
        // Alone, all of its rows would fit.
        let count = 845;
        let listed = |texts: &[&str]| {
            let places = unasked(count, texts);
            assert!(Table::of_unasked(&places).text(usize::MAX, false).len() <= MOST);
            Listing {
                unasked: Some(places),
                ..listing(&translated(1), &[])
            }
        };
        // Of strings that read alike, a row for each says all there is.
        let alike = told(&listed(&["'a'", "'b'"]), &WHOLE, Shows::Unasked);
        assert_eq!(
            alike.stdout,
            "Place\tText\tPlaces\nsrc/a.ts:1:1\t'a'\t423\nsrc/a.ts:2:1\t'b'\t422\n"
        );
        // Nothing is shorter of those that differ.
        let differ: Vec<String> = ('\u{4e00}'..).take(count).map(String::from).collect();
        let differ: Vec<&str> = differ.iter().map(String::as_str).collect();
        let all = listed(&differ);
        let first = told(&all, &WHOLE, Shows::Unasked);
        let rows = first.stdout.lines().count() - 1;
        assert!(rows < count, "{rows}");
        assert!(first
            .stdout
            .starts_with("Place\tText\nsrc/a.ts:1:1\t\u{4e00}\n"));
        assert!(
            first
                .stderr
                .starts_with(&format!("Listed: {rows} of {count} strings\nTo go on")),
            "{}",
            first.stderr
        );
        let pages = places_of_pages(&all, &WHOLE, Shows::Unasked);
        assert_eq!(pages.concat().len(), count);
    }

    #[test]
    fn strings_of_which_only_the_start_is_shown_are_not_taken_for_one() {
        let long = "'the start of a long one…";
        let all = Listing {
            unasked: Some(unasked(1_000, &[long, "'b'"])),
            ..listing(&[], &[])
        };
        let pages = places_of_pages(&all, &WHOLE, Shows::Unasked);
        assert_eq!(pages.concat().len(), 501);
        let first = told(&all, &WHOLE, Shows::Unasked);
        assert!(first.stdout.starts_with(&format!(
            "Place\tText\tPlaces\nsrc/a.ts:1:1\t{long}\t1\nsrc/a.ts:2:1\t'b'\t500\nsrc/a.ts:3:1\t{long}\t1\n"
        )));
        let rows = first.stdout.lines().count() - 1;
        assert!(first.stderr.starts_with(&format!(
            "Listed: {rows} of 501 strings, each at its first place; --path lists each place in "
        )));
        assert!(goes_on(&first)
            .unwrap()
            .starts_with("intlify status --unasked --next src/a.ts:"));
    }

    #[test]
    fn a_long_list_of_what_is_kept_has_the_start_of_each_reason() {
        let reason = "This name is written so in every language it is sold in";
        let all = |count: usize| Listing {
            kept: (1..=count)
                .map(|line| kept(KeptBy::Annotation, line, &["'a'"], Some(reason)))
                .collect(),
            ..listing(&translated(1), &[])
        };
        let few = told(&all(3), &WHOLE, Shows::Kept);
        assert_eq!(few.stdout.matches(reason).count(), 3);
        let many = told(&all(900), &WHOLE, Shows::Kept);
        let start = excerpt(reason);
        assert_eq!(many.stdout.matches(reason).count(), 0);
        let rows = many.stdout.lines().count() - 1;
        assert_eq!(many.stdout.matches(&start).count(), rows);
        let listed = format!(
            "Listed: {rows} of 900 texts kept as written, each with the start of its reason{}\n",
            "; --path lists those of a file or directory with the whole of it"
        );
        assert!(many.stderr.starts_with(&listed), "{}", many.stderr);
        assert!(goes_on(&many)
            .unwrap()
            .starts_with("intlify status --kept --next src/app.ts:"));
        let pages = places_of_pages(&all(900), &WHOLE, Shows::Kept);
        assert_eq!(pages.concat().len(), 900);
    }

    #[test]
    fn a_page_of_a_part_is_of_the_same_part() {
        let mut messages = translated(700);
        messages.extend(translated(5).into_iter().map(|mut listed| {
            listed.message.place = listed.message.place.replace("src/a.ts", "src/b.ts");
            listed
        }));
        let all = listing(&messages, &[]);
        let part = Scope::of(&["src/a.ts"], None);
        let first = told(&all, &part, Shows::Messages);
        assert!(goes_on(&first)
            .unwrap()
            .starts_with("intlify status --path src/a.ts --next src/a.ts:"));
        let pages = places_of_pages(&all, &part, Shows::Messages);
        assert_eq!(pages.concat().len(), 700);
    }

    #[test]
    fn the_diagnostics_have_the_room_before_the_table() {
        let warned: Vec<Warning> = (1..=1_000)
            .map(|line| {
                let path = if line % 3 == 0 {
                    "src/b.ts"
                } else {
                    "src/a.ts"
                };
                warning("page-text", path, line)
            })
            .collect();
        let output = told(&listing(&translated(700), &warned), &WHOLE, Shows::Messages);
        let rows = output.stdout.lines().count() - 1;
        assert!(
            output.stderr.starts_with(&format!(
                concat!(
                    "Listed: {} of 700 messages\n",
                    "To go on from there, run:\n",
                    "    intlify status --next src/a.ts:{}:1 --profile web\n",
                    "\n",
                    "Warning: The project has 1000 warnings that stop a production build\n",
                    "  page-text: It is page-text.\n",
                    "  fix: Fix it.\n",
                    "  1000 places in 2 files; the first 5:\n",
                    "    src/a.ts:1:1  'a'\n",
                    "    src/a.ts:2:1  'a'\n",
                    "    src/b.ts:3:1  'a'\n",
                    "    src/a.ts:4:1  'a'\n",
                    "    src/a.ts:5:1  'a'\n",
                    "\n",
                    "Files to settle first, by their warnings:\n",
                    "  src/a.ts  667 warnings\n",
                    "  src/b.ts  333 warnings\n",
                    "\n",
                    "Whether to settle only a part of this now is for a person to decide: \"Putting off what is not settled\" in node_modules/intlify/README.md shows how\n",
                    "\n",
                    "Every message has a current translation in each requested locale; 1000 warnings need a look\n",
                    "\n",
                    "To list each page-text in the first file to settle, run:\n",
                    "    intlify status --path src/a.ts --kind page-text --profile web\n",
                ),
                rows,
                rows + 1
            )),
            "{}",
            output.stderr
        );
        assert!(rows > 100, "{rows}");
        // A page of the table counts them, and lists them no more, nor sends a
        // reader to look at them.
        let page = told(
            &listing(&translated(700), &warned),
            &WHOLE.from("src/a.ts:2:1"),
            Shows::Messages,
        );
        assert!(goes_on(&page).is_some());
        assert!(
            page.stderr.contains(concat!(
                "\n\nWarning: The project has 1000 warnings that stop a production build\n",
                "\nEvery message has a current translation in each requested locale\n",
            )),
            "{}",
            page.stderr
        );
    }

    #[test]
    fn a_list_of_one_kind_is_all_that_is_listed_page_by_page() {
        let warned: Vec<Warning> = (1..=1_200)
            .map(|line| warning("page-text", "src/a.ts", line))
            .collect();
        let all = listing(&translated(700), &warned);
        let mut scope = Scope::of(&["src"], Some("page-text"));
        let mut places = 0;
        loop {
            let page = told(&all, &scope, Shows::Kind);
            assert_eq!(page.stdout, "");
            assert!(page.stderr.len() <= MOST);
            assert!(page.stderr.starts_with(
                "Warning: All of the project's 1200 warnings are page-text in src; they stop a production build\n"
            ));
            places += page.stderr.matches("\n    src/a.ts:").count();
            let after =
                "\nAfter settling each warning, run:\n    intlify registry update --profile web\n";
            let Some(next) = next_of(&page) else {
                assert!(
                    page.stderr.ends_with(&format!("\n{after}")),
                    "{}",
                    page.stderr
                );
                break;
            };
            assert_eq!(
                goes_on(&page).unwrap(),
                format!("intlify status --path src --kind page-text --next {next} --profile web")
            );
            assert!(page.stderr.ends_with(after), "{}", page.stderr);
            scope = scope.from(&next);
        }
        assert_eq!(places, 1_200);
    }

    #[test]
    fn a_list_of_what_stops_nothing_goes_on_before_the_next_file_to_settle() {
        let mut warned: Vec<Warning> = (1..=1_200)
            .map(|line| warning("message-repeated", "src/a.ts", line))
            .collect();
        warned.push(warning("page-text", "index.html", 1));
        let all = listing(&translated(3), &warned);
        let other = "\nTo list what is left in the next file to settle, run:\n    intlify status --path index.html --profile web\n";
        let mut scope = Scope::of(&[], Some("message-repeated"));
        let first = told(&all, &scope, Shows::Kind);
        let next = next_of(&first).unwrap();
        assert!(!first.stderr.contains(other), "{}", first.stderr);
        assert!(
            first.stderr.ends_with(&format!(
                "\nTo go on from there, run:\n    intlify status --kind message-repeated --next {next} --profile web\n"
            )),
            "{}",
            first.stderr
        );
        // Its last page is followed by that file.
        let mut page = first;
        while let Some(next) = next_of(&page) {
            scope = scope.from(&next);
            page = told(&all, &scope, Shows::Kind);
        }
        assert!(page.stderr.ends_with(other), "{}", page.stderr);
    }

    #[test]
    fn one_blank_line_comes_before_what_to_run_next() {
        let warned = [warning("page-text", "src/a.ts", 1)];
        let all = listing(&translated(1), &warned);
        for (kind, shows, before) in [
            // Nothing is counted below a list of one kind.
            (Some("page-text"), Shows::Kind, "    src/a.ts:1:1  'a'\n"),
            (None, Shows::Messages, "1 warning above needs a look\n"),
        ] {
            let output = told(&all, &Scope::of(&["src"], kind), shows);
            assert!(
                output.stderr.contains(&format!(
                    "{before}\nAfter settling each warning, run:\n    intlify"
                )),
                "{}",
                output.stderr
            );
        }
    }

    #[test]
    fn a_list_of_one_kind_comes_to_an_end_where_the_command_after_it_takes_all_the_room() {
        // The command names each of the paths again.
        let dir = format!("src/{}/", "a".repeat(200));
        let paths: Vec<String> = (10..90).map(|n| format!("{dir}{n}.ts")).collect();
        let warned = paths.iter().map(|path| warning("page-text", path, 1));
        let all = listing(&translated(1), &warned.collect::<Vec<_>>());
        let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
        let part = Scope::of(&paths, Some("page-text"));
        // The files a page has a place in, and the one the next starts from.
        let page = |scope: &Scope| {
            let output = told(&all, scope, Shows::Kind);
            let place = format!("\n    {dir}");
            let places = output.stderr.split(&place).skip(1);
            let files = places.map(|rest| rest[..2].to_owned());
            let next = next_of(&output).map(|next| next[dir.len()..].to_owned());
            (files.collect::<Vec<_>>(), next)
        };
        let from = |file: &str| part.from(&format!("{dir}{file}.ts:1:1"));
        let at = |file: &str| Some(format!("{file}.ts:1:1"));
        assert_eq!(page(&part), (vec!["10".to_owned()], at("11")));
        assert_eq!(page(&from("11")), (vec!["11".to_owned()], at("12")));
        assert_eq!(page(&from("89")), (vec!["89".to_owned()], None));
    }

    #[test]
    fn on_a_terminal_the_columns_are_as_wide_as_what_a_page_shows() {
        let mut messages = translated(700);
        let path = "src/a/long/path/to/the/last/one.ts";
        messages.push(listed_at(&format!("{path}:1:1"), "0a"));
        for listed in &mut messages {
            listed.locales[1].1 = sync::LocaleState::Translated;
        }
        // The rows are in the order of their places, whatever they come in.
        messages.rotate_left(300);
        let output = in_context(|context| {
            listed_text(
                &listing(&messages, &[]),
                context,
                Terminal { stdout: true },
                false,
                Shows::Messages,
            )
        });
        assert!(output
            .stdout
            .lines()
            .nth(1)
            .unwrap()
            .starts_with("src/a.ts:1:1"));
        assert!(!output.stdout.contains(path));
        let first = output.stdout.lines().next().unwrap();
        assert!(first.starts_with("Place           Text"), "{first}");
        assert!(output.stderr.starts_with("\nListed: "), "{}", output.stderr);
    }
}
