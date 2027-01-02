// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Initializing and updating a project's identity registry, kept in its
//! `.intlify/registry` directory.
//!
//! Both operations run the in-memory host under an explicitly test-owned
//! authority held by one local principal. Initialization creates an empty
//! registry only where no state exists. An update resumes the host from the
//! kept state, captures and analyzes the sources, derives the edit of each
//! changed unit from the bytes kept with the registry, and lets the host
//! reconcile. A plan is published and kept with the sources it was made from;
//! an unchanged registry writes nothing; and when some identity is not
//! established, nothing is written and the report says which declaration and
//! why, with each ID its edit replaced at that place, or the update removed
//! with the same meaning, as a candidate, the command that confirms keeping
//! it, and the command that gives each declaration a new ID instead.
//!
//! Explicit choices are taken only as [`confirm`] names them: keeping an
//! active ID through an edit, a new ID drawn for a declaration, or a retired
//! ID given back. Each is the developer's choice, confirmed for exactly the
//! registry and the sources current then, and published in the same
//! invocation. Nothing of a choice is kept but what the update publishes; an
//! ID drawn for an allocation that is not published is never seen again.

use std::borrow::Cow;
use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{self, Write as _};
use std::fs;
use std::ops::Range;
use std::path::{Path, PathBuf};

use intlify_authoring::explanation::Explanation;
use intlify_authoring::test_context::TestContext;
use intlify_authoring::{
    AdmissionFailure, AdmittedInventory, AuthoringContext, AuthoringInventory, ByteRange,
    DeclarationFacts, Diagnostic, MessageIntentId, Occurrence, SourceSnapshot, UnitName,
};
use intlify_authoring_identity::{
    admit_update, detail, AdmittedRegistry, AllocationBasis, BasisGap, Classification,
    ContinuationBasis, ContinuityFailure, DeclarationClass, EntryClass, EntryState, ExplicitBasis,
    ExplicitDecision, IdentityAdmissionFailure, IdentityDecision, IdentityLimitKind,
    ReconcileFailure, RegistryEntry, RetainedSourceFailure, RetainedSources, SnapshotFailure,
    SourceEdit, Unresolved, UpdateFailure,
};
use intlify_local_host::host::{
    create_state, read_state, settle_state, write_state, Acquisition, DeriveFailure, HostFailure,
    HostLimits, HostSetup, MemoryHost, OsRandomness, Preparation, PrepareInputs, RestoreFailure,
    StateFailure, StoredSource, StoredState, StoredStep,
};
use intlify_local_host::test_authority::TestAuthority;
use intlify_local_host::{Action, Principal, UpdateMode};
use intlify_sync::place_key;

use crate::analysis::{self, AnalysisFailure, Strings};
use crate::build::Mode;
use crate::command::DEFAULT_CONFIG;
use crate::config::ProjectConfig;
use crate::deferred::{Deferral, Deferred, RecordFailure, Unfound};
use crate::describe;
use crate::fit::{fitted_in, Form, ASIDE, FAILED};
use crate::limits::{host_limits, identity_limits, CAPTURE_LIMITS, CONFIRMATIONS, STATE_LIMITS};
use crate::log;
use crate::names::composed;
use crate::place::{is_same, on_one_line, Former, Lines, Place, Places};
use crate::project::{
    capture_and_analyze, edits_from_kept, read_kept, restored, state_dir, warned_and_noted, Survey,
    LAST_UPDATE, STATE_DIR,
};
use crate::remains::{Gone, Sources};
use crate::replaced::{meets, Replaced};
use crate::report::{slashed, Next};
use crate::sources::{capture_sources, CaptureFailure, CapturedUnit};
use crate::sync::STORE_DIR;
use crate::text::{self, SHOWN};

/// The host's identity for the project's registry destination.
const BINDING: &str = "intlify-local-registry";

/// The one principal the local host establishes.
const PRINCIPAL: &str = "local-developer";

/// What one update did, and the warnings its analysis of the sources gave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateOutcome {
    /// What the update did.
    pub report: UpdateReport,
    /// The diagnostics that stopped nothing, in reporting order.
    pub warnings: Vec<Warning>,
    /// How much the author still puts off.
    pub deferred: Deferred,
    /// What the update took out of the record of that, as the sources hold it no
    /// more; `None` where it left the record as it was.
    pub removed: Option<Vec<Unfound>>,
}

/// What one update did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateReport {
    /// Every declaration keeps its identity and nothing else changed, so
    /// nothing was written.
    Unchanged,
    /// A new registry was published and kept.
    Updated(Changes),
}

/// The identities an update kept, carried, allocated and retired.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Changes {
    /// Declarations that keep their ID unchanged, including those an edit
    /// elsewhere in their unit only moved.
    pub kept: usize,
    /// Declarations an edit changed, or a confirmation named, with the ID
    /// they keep.
    pub continued: Vec<(String, Place)>,
    /// New declarations, or ones a confirmation named, with the ID
    /// allocated to each.
    pub allocated: Vec<(String, Place)>,
    /// Retired IDs a confirmation gave back, with the declaration each
    /// returns to.
    pub restored: Vec<(String, Place)>,
    /// IDs whose declaration is gone.
    pub retired: Vec<Retired>,
}

/// An ID an update retired.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Retired {
    /// The Intent ID.
    pub id: String,
    /// Where its message was declared.
    pub was: Former,
    /// The source text it was declared by, shortened.
    pub text: String,
}

impl Changes {
    /// A line for each retired ID, with where its message was.
    pub(crate) fn retirements(&self) -> Vec<String> {
        self.retired
            .iter()
            .map(|Retired { id, was, text }| format!("retired    {id}  was at {was}  {text}"))
            .collect()
    }

    /// Those lines, indented, or the first of them, as many as a report in
    /// `form` has rows, and where the others are, since no command names an ID
    /// once it is retired.
    pub(crate) fn retired_text(&self, form: Form) -> String {
        let lines = self.retirements();
        let (shown, others) = lines.split_at(lines.len().min(form.rows));
        let mut out = text::indented(shown);
        if !others.is_empty() {
            let gone = self.retired[shown.len()..].iter();
            let paths = gone.map(|gone| place_key(&gone.was.location).0);
            let _ = writeln!(
                out,
                "  and {} more{}; until the next update, {LAST_UPDATE} holds each as a \"retire\" decision",
                others.len(),
                text::files(paths, form.items)
            );
        }
        out
    }

    /// How many IDs changed, and below that those that were retired: what a
    /// development session says of an update.
    #[must_use]
    pub fn in_short(&self) -> String {
        let counts = format!(
            "{} continued, {} allocated, {} retired",
            self.continued.len(),
            self.allocated.len(),
            self.retired.len()
        );
        fitted_in(ASIDE, self.retired.len(), SHOWN, |form| {
            text::below(&counts, &self.retired_text(form))
        })
    }
}

/// One identity the evidence does not establish.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unestablished {
    /// A current declaration whose identity is not shown, why, and each ID
    /// that may be its own, the likeliest first: replaced at its place by its
    /// edit, or that of a message the same update removed, with the same
    /// meaning or text.
    Declaration(Place, String, Vec<Candidate>),
    /// An ID whose declaration's fate is not shown.
    Entry(String, String),
}

/// An ID that may be a stopped declaration's own, which an explicit
/// continuation could keep. It is shown, never taken.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    /// The Intent ID.
    pub id: String,
    /// The source text it was declared by, shortened.
    pub text: String,
    /// Whether the declaration says all that its message did, in any quotes,
    /// or means the same.
    pub same: bool,
    /// Where the update removed its declaration, when the message may have
    /// moved; none when the edit replaced it at the stopped declaration's
    /// place.
    pub removed: Option<Former>,
}

impl Unestablished {
    /// What a report says of it, with at most the first `most` of its
    /// candidates, each line after the first indented; the command it names is
    /// given `options`.
    pub(crate) fn told(&self, options: &[String], most: usize) -> String {
        match self {
            Self::Declaration(place, reason, candidates) => {
                let mut told = format!("{place}\n  {reason}");
                let shown = candidates.len().min(most);
                for candidate in &candidates[..shown] {
                    let _ = match &candidate.removed {
                        None => write!(
                            told,
                            "\n  the edit replaced {} here: {}",
                            candidate.id, candidate.text
                        ),
                        Some(was) => write!(
                            told,
                            "\n  the update removed {} from {was}: {}",
                            candidate.id, candidate.text
                        ),
                    };
                }
                let more = candidates.len() - shown;
                if more > 0 {
                    let _ = write!(
                        told,
                        "\n  and {more} more, which `{} --json` names",
                        intlify_line("registry update", options)
                    );
                }
                told
            }
            Self::Entry(id, reason) => format!("{id}\n  {reason}"),
        }
    }
}

/// How many of a declaration's candidates a text names.
pub(crate) const CANDIDATES_SHOWN: usize = 8;

/// How many of them one names that has no room for all it has to say.
pub(crate) const CANDIDATES_IN_BRIEF: usize = 3;

/// One explicit choice a developer names for the current declaration at
/// `place`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    /// The current declaration, as `path:line:column`.
    pub place: String,
    /// What the declaration is given.
    pub kind: ChoiceKind,
    /// Why, in the developer's words. Without them, the reason says what
    /// the declaration was and is.
    pub reason: Option<String>,
}

/// What a choice gives its declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChoiceKind {
    /// This active Intent ID, kept through the edit.
    Continue(String),
    /// A new Intent ID, drawn for it.
    Allocate,
    /// This retired Intent ID, given back.
    Restore(String),
}

impl Choice {
    /// The Intent ID the choice names, when it names one.
    #[must_use]
    pub fn id(&self) -> Option<&str> {
        match &self.kind {
            ChoiceKind::Continue(id) | ChoiceKind::Restore(id) => Some(id),
            ChoiceKind::Allocate => None,
        }
    }

    /// The command-line options that name this choice again. The reason is
    /// one `--reason=` word, so no reason reads as another option, and so
    /// is a place that starts with `-`.
    #[must_use]
    pub fn options(&self) -> Vec<String> {
        let mut options = match &self.kind {
            ChoiceKind::Continue(from) => [
                option_words("--continue", &self.place),
                option_words("--from", from),
            ]
            .concat(),
            ChoiceKind::Allocate => option_words("--allocate", &self.place),
            ChoiceKind::Restore(from) => [
                option_words("--restore", &self.place),
                option_words("--from", from),
            ]
            .concat(),
        };
        if let Some(reason) = &self.reason {
            options.push(format!("--reason={reason}"));
        }
        options
    }
}

/// Why a named choice does not fit the sources or the registry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChoiceFailure {
    /// No current declaration is at this place.
    NoDeclaration(String),
    /// The registry keeps no such ID.
    NoEntry(String),
    /// The ID is retired: it can be given back, not kept.
    Retired(String),
    /// The ID is active: it can be kept, not given back.
    Active(String),
    /// Two choices name this place or ID.
    Repeated(String),
    /// So many are named, more than one update confirms.
    TooMany(usize),
}

impl fmt::Display for ChoiceFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoDeclaration(place) => {
                write!(f, "no declaration is at {}", text::echoed(place))
            }
            Self::NoEntry(id) => write!(f, "the registry keeps no ID {}", text::echoed(id)),
            Self::Retired(id) => write!(f, "{id} is retired; give it back with --restore"),
            Self::Active(id) => write!(f, "{id} is active; keep it with --continue"),
            Self::Repeated(what) => write!(f, "{} is named by two choices", text::echoed(what)),
            Self::TooMany(count) => write!(
                f,
                "{count} choices are named, more than the {CONFIRMATIONS} one update confirms"
            ),
        }
    }
}

/// A diagnostic that blocks the analysis, at the place it is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Blocking {
    /// Where it is; only the unit's name at line 0 for a whole unit.
    pub place: Place,
    /// Why it blocks the analysis: the diagnostic's code.
    pub reason: String,
    /// What the code means and how to fix it.
    pub explained: Option<Explained>,
}

/// A diagnostic that does not stop the analysis, at the place it is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Warning {
    /// Where it is; only the unit's name at line 0 for a whole unit.
    pub place: Place,
    /// What it reports: the diagnostic's code, or a sentence when the build
    /// reports it.
    pub reason: String,
    /// What the code means and how to fix it, when it is a code.
    pub explained: Option<Explained>,
}

/// The most places a line for a reader names of those a diagnostic is about.
pub(crate) const NAMED_PLACES: usize = 3;

/// How many places a sentence of a report in `form` names: fewer where there is
/// room for fewer items than that.
pub(crate) fn places_named(form: Form) -> usize {
    NAMED_PLACES.min(form.items.max(1))
}

/// What a diagnostic is about besides its place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum About {
    /// A parameter, as `$name`, the bound it exhausted, a member of the
    /// configuration, or some of the places that keep a text.
    Name(String),
    /// Other places, each as `path:line:column`, after what is said of them.
    Places(Cow<'static, str>, Vec<String>),
    /// How many places of its file hold its text, and how many of them the
    /// record of what is put off has, which are fewer.
    Deferred { there: usize, put_off: usize },
}

impl About {
    /// All of it, as a document holds it: each of the places.
    #[must_use]
    pub fn whole(&self) -> String {
        match self {
            Self::Name(name) => name.clone(),
            Self::Places(said, places) => format!("{said} {}", listing(places)),
            Self::Deferred { there, put_off } => {
                // None of them is, as nothing says which of them were.
                let were = if *put_off == 1 { "was" } else { "were" };
                format!(
                    "{there} places hold the same text, and {put_off} of them {were} deferred: settle any {}",
                    there - put_off
                )
            }
        }
    }

    /// The same with at most `most` of the places, and how many more there are.
    fn naming(&self, most: usize) -> String {
        match self {
            Self::Places(said, places) if places.len() > most => {
                let (named, rest) = places.split_at(most);
                let more = text::count(rest.len(), "more place", "more places");
                format!("{said} {}", listing(&[named, &[more]].concat()))
            }
            whole => whole.whole(),
        }
    }

    /// The same without the line and the column of any place, as
    /// [`Told::subject`](crate::kinds::Told::subject) says it.
    pub(crate) fn subject(&self) -> String {
        match self {
            Self::Name(name) => name.clone(),
            Self::Places(said, places) => {
                let path = |place: &String| match place.rsplitn(3, ':').nth(2) {
                    Some(path) => path.to_owned(),
                    None => place.clone(),
                };
                format!(
                    "{said} {}",
                    listing(&places.iter().map(path).collect::<Vec<_>>())
                )
            }
            Self::Deferred { .. } => self.whole(),
        }
    }
}

impl fmt::Display for About {
    /// As a line for a reader holds it: some of the places, and how many
    /// more there are.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.naming(NAMED_PLACES))
    }
}

/// `items` as a sentence names them.
pub(crate) fn listing(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [only] => only.clone(),
        [first, second] => format!("{first} and {second}"),
        [firsts @ .., last] => format!("{}, and {last}", firsts.join(", ")),
    }
}

/// What a diagnostic's code means and how to fix it, for a reader.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Explained {
    /// What the diagnostic is about besides its place.
    pub about: Option<About>,
    /// What happened, in one sentence.
    pub meaning: String,
    /// What to do about it, in one sentence.
    pub fix: String,
}

/// One diagnostic as a reader is told of it: where it is, what it reports,
/// and what that means.
pub trait Reported {
    /// Where it is.
    fn place(&self) -> &Place;
    /// Its code, or a sentence when it has none.
    fn reason(&self) -> &str;
    /// What the code means and how to fix it, when it is a code.
    fn explained(&self) -> Option<&Explained>;
}

impl Reported for Blocking {
    fn place(&self) -> &Place {
        &self.place
    }

    fn reason(&self) -> &str {
        &self.reason
    }

    fn explained(&self) -> Option<&Explained> {
        self.explained.as_ref()
    }
}

impl Warning {
    /// The warning at `place` that `explanation` explains, about `about`.
    pub(crate) fn explained_by(
        place: Place,
        explanation: &Explanation,
        about: Option<About>,
    ) -> Self {
        Self {
            place,
            reason: explanation.code.to_owned(),
            explained: Some(Explained {
                about,
                meaning: explanation.meaning.to_owned(),
                fix: explanation.fix.to_owned(),
            }),
        }
    }

    /// Whether the warning fails `intlify status --check` and stops a
    /// production build: each one does, but one of the configuration that
    /// says a fallback is written to no effect, and a note on what two
    /// places say of one text, which may be what their author wants.
    #[must_use]
    pub fn stops_a_check(&self) -> bool {
        stops_a_check(&self.reason)
    }
}

/// Whether a warning that reports `reason` fails a check, as
/// [`Warning::stops_a_check`] says.
pub(crate) fn stops_a_check(reason: &str) -> bool {
    ![
        crate::reason::FALLBACK_UNUSED,
        crate::notes::TEXT_KEPT_ELSEWHERE.code,
        crate::notes::MESSAGE_REPEATED.code,
    ]
    .contains(&reason)
}

impl Reported for Warning {
    fn place(&self) -> &Place {
        &self.place
    }

    fn reason(&self) -> &str {
        &self.reason
    }

    fn explained(&self) -> Option<&Explained> {
        self.explained.as_ref()
    }
}

/// Why an operation did not complete.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdentityFailure {
    /// No registry is kept yet.
    Uninitialized(PathBuf),
    /// A registry is already kept.
    AlreadyInitialized(PathBuf),
    /// The kept state cannot be read.
    State(StateFailure),
    /// The state cannot be written, so what was kept is kept still.
    Unsaved(StateFailure),
    /// The kept registry is not admitted.
    Registry(IdentityAdmissionFailure<SnapshotFailure>),
    /// The kept update is not admitted.
    Update(IdentityAdmissionFailure<UpdateFailure>),
    /// The kept inventory is not admitted.
    Inventory(AdmissionFailure),
    /// The kept or captured sources are not the bytes their snapshots name.
    RetainedSources(RetainedSourceFailure),
    /// The kept state does not fit the project.
    Restore(RestoreFailure),
    /// The sources cannot be captured.
    Capture(CaptureFailure),
    /// The sources cannot be analyzed.
    Analysis(AnalysisFailure),
    /// Some unit was not checked: these declarations block the analysis,
    /// and the warnings of the same analysis come with them, so that one
    /// run names everything to fix. So does what the author put off.
    Blocked(Vec<Blocking>, Vec<Warning>, Box<Deferral>),
    /// The record of what the author put off cannot be used.
    Deferral(RecordFailure),
    /// The record of what the author put off cannot be written, so nothing was
    /// put off.
    Undeferred(RecordFailure),
    /// The registry was updated, but the places that are there no more could not
    /// be taken out of that record.
    Unsettled(RecordFailure),
    /// An edit cannot be derived for a unit.
    Derive(String, DeriveFailure),
    /// The edits since the last update are more than one update may record,
    /// the most of them in the unit, when one is known; nothing was written.
    TooMuchChanged(Option<MostChanged>),
    /// These messages are declared no more, but the text of each is still a
    /// string there, which was not decided about; nothing was written.
    Undeclared(Vec<Undeclared>),
    /// A development session would retire the IDs of these messages, each
    /// with where its text is commented out; nothing was written.
    CommentedOut(Vec<(Place, String)>),
    /// The host refused an operation.
    Host(HostFailure),
    /// A named choice does not fit; nothing was written.
    Choice(ChoiceFailure),
    /// Some identity is not established; nothing was written. The messages
    /// whose IDs an update would retire though their text is commented out
    /// come with them, as [`Self::CommentedOut`] holds them.
    Unresolved(Vec<Unestablished>, Vec<(Place, String)>),
}

/// A message that is declared no more, while its text is still in its file, in a
/// string that was not decided about.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Undeclared {
    /// Its ID.
    pub id: String,
    /// Where its text is.
    pub place: Place,
    /// Where else it may be, when that is not known to be what is left of it.
    pub others: Vec<Place>,
}

impl Undeclared {
    /// What a report says of it, each line after the first indented.
    pub(crate) fn told(&self) -> String {
        let others = self.about_others();
        let others = others.map_or_else(String::new, |others| format!("\n  {others}"));
        format!("{}\n  {}{others}", self.place, self.id)
    }

    /// Where else its text may be, for a reader, when it may be.
    pub(crate) fn about_others(&self) -> Option<About> {
        let others: Vec<String> = self.others.iter().map(Place::location).collect();
        (!others.is_empty()).then_some(About::Places("or at".into(), others))
    }
}

/// The unit the most of what an update would record is in.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MostChanged {
    /// The path of the unit.
    pub unit: String,
    /// How many places changed in it.
    pub places: usize,
    /// How many of those one update records at most, where that is not each: a
    /// change of a unit with many messages is recorded with each of them.
    pub recorded: Option<usize>,
}

impl fmt::Display for MostChanged {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "the most of it in {}, where {}",
            on_one_line(&self.unit),
            text::count(self.places, "place changed", "places changed")
        )?;
        match self.recorded {
            Some(most) => write!(f, ", of which one update records {most} at most"),
            None => Ok(()),
        }
    }
}

/// What is put back where the registry is not as Intlify wrote it: the registry
/// and the Store together, and not the record of what is put off, which a merge
/// leaves whole. Of a project that has none it says no more than it has to.
pub(crate) const fn put_back(has_deferred: bool) -> &'static str {
    if has_deferred {
        "all of .intlify but .intlify/deferred"
    } else {
        ".intlify"
    }
}

/// The same, where it is not known whether the project has such a record.
const ALL_BUT_ANY_DEFERRED: &str = "all of .intlify but any .intlify/deferred";

/// To which state a file of the registry or the Store is put back that is
/// not as Intlify wrote it. The copy committed last may be broken already.
pub(crate) const BEFORE_IT_BROKE: &str =
    "back as it was before a merge, an editor, or a formatter broke it, such as from version control";

/// When nothing can be put back in place of such a file, and it is made anew.
pub(crate) const NO_COPY: &str = "no copy from before is left";

/// What putting the registry and the Store back loses.
pub(crate) const MADE_SINCE: &str =
    "the IDs and translations made since, and those of the other side of a merge";

/// What putting one file of the Store back loses.
pub(crate) const IMPORTED_SINCE: &str =
    "the translations imported since, and those of the other side of a merge";

/// How to recover when the configuration's `members` are not those the
/// registry was made with: they changed since, or another profile has others.
/// The commands are given `options`, as [`made_anew`] gives them.
fn changed_since_init(members: &str, options: Option<&[String]>) -> String {
    format!(
        "give each profile the {members} the registry was made with; only when they did not change, {}",
        made_anew(options)
    )
}

/// How to make the registry anew, which is what is left when the kept one
/// cannot be taken. The commands are given `options`, those of the command
/// that failed; when they are not known, the commands are said to name the
/// same configuration and profile.
fn made_anew(options: Option<&[String]>) -> String {
    let same = if options.is_some() {
        ""
    } else {
        " for the same configuration and profile"
    };
    let options = options.unwrap_or_default();
    format!(
        "remove the {STATE_DIR} directory beside the configuration file, then run `{}` and `{}`{same}, which give every message a new ID, so no translation in {STORE_DIR} applies any more",
        intlify_line("registry init", options),
        intlify_line("registry update", options),
    )
}

/// That no registry is kept in `dir`, and how to recover: a new registry is
/// only for a project that never had one, as it gives every message a new ID.
/// The commands are given `options`.
fn registry_missing(dir: &Path, options: &[String]) -> String {
    format!(
        "no identity registry is kept in {}; if the project had one, put .intlify back, such as from version control, so that each message keeps its ID and its translations; if it never had one, run `{}` first",
        dir.display(),
        intlify_line("registry init", options)
    )
}

/// That more changed than one update records, where the `most` of it is, and
/// how to go on. The command is given `options`.
fn too_much_changed(most: Option<&MostChanged>, options: &[String]) -> String {
    let most = most.map_or_else(String::new, |most| format!(", {most}"));
    format!(
        "too much changed since the last update for one update to record{most}, so nothing was updated; put part of the change back as it was, run `{}`, and bring that part in again after it",
        intlify_line("registry update", options)
    )
}

/// That messages are declared no more while their text is still there, as many
/// of them as a report in `form` shows, and how to go on with their IDs or
/// without them. The command that shows them all is given `options`.
fn said_of_undeclared(messages: &[Undeclared], form: Form, options: &[String]) -> String {
    let headline = format!(
        "{} message(s) are declared no more, but their text is still there, so nothing was updated",
        messages.len()
    );
    let each: Vec<String> = messages.iter().map(Undeclared::told).collect();
    // That stops at them too, so it writes nothing.
    let options = [options, &["--json".to_owned()]].concat();
    let all = Next::of("registry update", &options, "to see them all");
    text::above(&headline, &each, Some(&all), form)
        + "Mend what broke each, such as a misspelt import or property, so that it is declared as it was, and it keeps its ID and translations. To go on without it, keep its text as written wherever it is named here, with `noIntent()` or an annotation whose reason is new to the file, or remove it."
}

/// That messages are commented out, so that a development session updates
/// nothing, as many of them as a report in `form` shows, and how to go on. The
/// command is given `options`.
fn said_of_comments(messages: &[(Place, String)], form: Form, options: &[String]) -> String {
    let headline = format!(
        "{} message(s) are commented out, so nothing was updated",
        messages.len()
    );
    let each = messages
        .iter()
        .map(|(place, id)| format!("{place}\n  {id}"));
    format!(
        "{}Uncommented, they keep their IDs and translations. To retire the IDs and go on, run:\n  {}",
        text::above(&headline, &each.collect::<Vec<_>>(), None, form),
        intlify_line("registry update", options)
    )
}

/// What to do first about the messages that are commented out, which a command
/// that settles an update retires or continues with another text, with at most
/// `most` of their places; nothing when there is none.
pub(crate) fn uncomment_first(commented: &[(Place, String)], most: usize) -> Option<String> {
    let (are, they, them, theirs) = match commented.len() {
        0 => return None,
        1 => ("is", "it is", "it", "its ID and its translations"),
        _ => (
            "are",
            "they are",
            "them",
            "their IDs and their translations",
        ),
    };
    let places: Vec<String> = commented
        .iter()
        .map(|(place, _)| place.location())
        .collect();
    Some(format!(
        "{} {are} commented out, {}: if {they} to come back, uncomment {them} first, which keeps {theirs}.",
        text::count(commented.len(), "message", "messages"),
        About::Places("at".into(), places).naming(most)
    ))
}

impl fmt::Display for IdentityFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Uninitialized(dir) => f.write_str(&registry_missing(dir, &[])),
            Self::AlreadyInitialized(dir) => write!(
                f,
                "an identity registry is already kept in {}; use `intlify registry update`",
                dir.display()
            ),
            Self::State(_)
            | Self::Registry(_)
            | Self::Update(_)
            | Self::Inventory(_)
            | Self::RetainedSources(_)
            | Self::Restore(_) => f.write_str(&self.kept_refused(None)),
            Self::Unsaved(StateFailure::Overtaken) => f.write_str(
                "another command updated the identity registry meanwhile, so nothing was written; once that is done, run `intlify registry update`, or save a source file again",
            ),
            Self::Unsaved(failure) => write!(
                f,
                "the identity registry could not be written, so it is as it was: {}",
                describe::state(failure)
            ),
            Self::Capture(failure) => write!(f, "{failure}"),
            Self::Analysis(failure) => write!(f, "{failure}"),
            Self::Blocked(items, warnings, deferral) => {
                let blocked = log::blocked(Mode::Production, items, warnings, deferral, &[]);
                f.write_str(&blocked)
            }
            Self::Deferral(failure) => {
                write!(
                    f,
                    "which places are deferred cannot be read: {}",
                    failure.said(slashed)
                )?;
                match failure.fix() {
                    Some(fix) => write!(f, "; {fix}"),
                    None => Ok(()),
                }
            }
            Self::Undeferred(failure) => {
                write!(f, "nothing was deferred: {}", failure.said(slashed))
            }
            Self::Unsettled(failure) => write!(
                f,
                "the identity registry was updated, but the deferred places that are gone could not be taken out of their record: {}",
                failure.said(slashed)
            ),
            Self::Derive(unit, failure) => write!(
                f,
                "no edit can be derived for {unit}: {}",
                describe::derive(*failure)
            ),
            Self::TooMuchChanged(most) => f.write_str(&too_much_changed(most.as_ref(), &[])),
            Self::Undeclared(messages) => {
                f.write_str(&said_of_undeclared(messages, Form::WHOLE, &[]))
            }
            Self::CommentedOut(messages) => {
                f.write_str(&said_of_comments(messages, Form::WHOLE, &[]))
            }
            Self::Host(failure) => {
                write!(f, "the registry host refused: {}", describe::host(failure))
            }
            Self::Choice(failure) => write!(f, "{failure}, so nothing was updated"),
            Self::Unresolved(items, commented) => {
                f.write_str(&unresolved_report(items, commented, Form::WHOLE, &[], &[]))
            }
        }
    }
}

impl IdentityFailure {
    /// Whether the files of the kept registry are not as Intlify wrote them,
    /// such as after a merge, so that the ones kept before have to take their
    /// place.
    pub(crate) const fn is_damaged(&self) -> bool {
        match self {
            Self::State(failure) => matches!(
                failure,
                StateFailure::Unreadable(..) | StateFailure::TooLarge(..)
            ),
            Self::Registry(_) | Self::Update(_) | Self::RetainedSources(_) => true,
            // The configuration changed, or another version made it.
            Self::Inventory(failure) => !matches!(
                failure,
                AdmissionFailure::BasisMismatch
                    | AdmissionFailure::OwnerMismatch
                    | AdmissionFailure::Unsupported
            ),
            Self::Restore(failure) => matches!(failure, RestoreFailure::Step),
            _ => false,
        }
    }

    /// Why the kept registry is not taken, and how to recover: from a
    /// configuration that changed since the registry was made, or from files
    /// that are not as Intlify wrote them. The commands are given `options`,
    /// when they are known. Empty for a failure that is not about it.
    fn kept_refused(&self, options: Option<&[String]>) -> String {
        let why = match self {
            Self::State(failure) => format!(
                "the kept registry cannot be read: {}",
                describe::state(failure)
            ),
            Self::Registry(failure) => format!(
                "the kept registry is not admitted: {}",
                describe::identity_admission(failure)
            ),
            Self::Update(failure) => format!(
                "the kept update is not admitted: {}",
                describe::identity_admission(failure)
            ),
            Self::Inventory(failure) => format!(
                "the kept inventory is not admitted: {}",
                describe::admission(failure)
            ),
            Self::RetainedSources(failure) => format!(
                "the kept sources are not the ones the registry was updated from: {}",
                describe::retained(*failure)
            ),
            Self::Restore(failure) => format!(
                "the kept registry does not fit this project: {}",
                describe::restore(failure)
            ),
            _ => return String::new(),
        };
        let recover = match self {
            Self::State(StateFailure::Outdated(_)) => made_anew(options),
            Self::State(StateFailure::Overtaken) => "run the command again".to_owned(),
            Self::Inventory(AdmissionFailure::BasisMismatch) => {
                changed_since_init("`projectId` and `defaultSourceLocale`", options)
            }
            Self::Restore(RestoreFailure::OtherBinding) => {
                changed_since_init("`projectId` and `selectionScope`", options)
            }
            damaged if damaged.is_damaged() => format!(
                "put {ALL_BUT_ANY_DEFERRED} {BEFORE_IT_BROKE}, which loses {MADE_SINCE}, then run `{}`; only when {NO_COPY}, {}",
                intlify_line("registry update", options.unwrap_or_default()),
                made_anew(options)
            ),
            _ => return why,
        };
        format!("{why}; {recover}")
    }

    /// The failure without the warnings it carries besides what stopped the
    /// operation, for a reader who is told of them elsewhere.
    pub(crate) fn without_warnings(self) -> Self {
        match self {
            Self::Blocked(items, _, deferral) => Self::Blocked(items, Vec::new(), deferral),
            other => other,
        }
    }

    /// What to tell the developer: the failure, and when some identity is
    /// not established, the commands that settle it, given `options` first;
    /// when the registry no longer fits the configuration, the commands that
    /// make it again are given `options` too.
    #[must_use]
    pub fn report(&self, options: &[String]) -> String {
        self.report_with(options, &[])
    }

    /// The same for the reader of a build of `mode`, or, in development, of an
    /// update a dev server makes.
    #[must_use]
    pub fn report_in(&self, mode: Mode, options: &[String]) -> String {
        match self {
            Self::Blocked(items, warnings, deferral) => {
                log::blocked(mode, items, warnings, deferral, options)
            }
            other => fitted_in(mode.room(), 0, 0, |form| other.text(form, options, &[])),
        }
    }

    /// What to tell the developer after a confirmation of `choices`: as
    /// [`Self::report`], with the choices the update did not refuse named
    /// again in each command, and the refused ones left out.
    #[must_use]
    pub fn report_with(&self, options: &[String], choices: &[Choice]) -> String {
        match self {
            Self::Blocked(..) => self.text(Form::WHOLE, options, choices),
            other => fitted_in(FAILED, 0, 0, |form| other.text(form, options, choices)),
        }
    }

    /// What a report in `form` says of it, after a confirmation of `choices`,
    /// if any, with `options` given to each command.
    pub(crate) fn text(&self, form: Form, options: &[String], choices: &[Choice]) -> String {
        match self {
            Self::Uninitialized(dir) => registry_missing(dir, options),
            Self::AlreadyInitialized(dir) => format!(
                "an identity registry is already kept in {}; use `{}`",
                dir.display(),
                intlify_line("registry update", options)
            ),
            Self::Blocked(items, warnings, deferral) => {
                log::blocked(Mode::Production, items, warnings, deferral, options)
            }
            Self::Capture(failure) => failure.text(form),
            Self::Unresolved(items, commented) => {
                unresolved_report(items, commented, form, options, choices)
            }
            Self::TooMuchChanged(most) => too_much_changed(most.as_ref(), options),
            Self::Undeclared(messages) => said_of_undeclared(messages, form, options),
            Self::CommentedOut(messages) => said_of_comments(messages, form, options),
            Self::State(_)
            | Self::Registry(_)
            | Self::Update(_)
            | Self::Inventory(_)
            | Self::RetainedSources(_)
            | Self::Restore(_) => self.kept_refused(Some(options)),
            other => other.to_string(),
        }
    }
}

/// The options that make a suggested command read the configuration file at
/// `config` and the profile from any directory: `--config` with the file's
/// absolute path, and `--profile` when one is named.
#[must_use]
pub fn options_from_anywhere(config: &Path, profile: Option<&str>) -> Vec<String> {
    let config = std::path::absolute(config).unwrap_or_else(|_| config.to_path_buf());
    let mut options = option_words("--config", &config.display().to_string());
    options.extend(profile_words(profile));
    options
}

/// The options that make a suggested command, run in the directory `from`,
/// read the configuration file at `config` and the profile. A command reads
/// [`DEFAULT_CONFIG`] of the directory it runs in, so `--config` names any
/// other file, by its path from there when it is below it.
#[must_use]
pub fn options_from(from: &Path, config: &Path, profile: Option<&str>) -> Vec<String> {
    let path = config.strip_prefix(from).unwrap_or(config);
    let mut options = if path == Path::new(DEFAULT_CONFIG) {
        Vec::new()
    } else {
        option_words("--config", &slashed(path))
    };
    options.extend(profile_words(profile));
    options
}

/// `--profile` with `profile`, when one is named.
fn profile_words(profile: Option<&str>) -> Vec<String> {
    profile.map_or_else(Vec::new, |profile| option_words("--profile", profile))
}

/// The report of an update that stopped, in `form`: each identity not
/// established, the messages that are `commented` out, and how to settle them.
/// A suggested command is given `options` first, then each of `choices` the
/// update did not refuse.
fn unresolved_report(
    items: &[Unestablished],
    commented: &[(Place, String)],
    form: Form,
    options: &[String],
    choices: &[Choice],
) -> String {
    // A moved message is reported twice, by its declaration and by the ID it
    // left, so the count is of what needs a choice.
    let declarations = items
        .iter()
        .filter(|item| matches!(item, Unestablished::Declaration(..)))
        .count();
    let headline = if declarations > 0 {
        format!("{declarations} declaration(s) need an ID chosen, so nothing was updated")
    } else {
        format!(
            "{} ID(s) lost their declarations in a way the update cannot settle, so nothing was updated",
            items.len()
        )
    };
    let candidates = if form.is_whole() {
        CANDIDATES_SHOWN
    } else {
        CANDIDATES_IN_BRIEF
    };
    let first = items.iter().take(form.items);
    let first: Vec<String> = first.map(|item| item.told(options, candidates)).collect();
    let list = text::indented(&first);
    let all = intlify_line("registry update", options);
    let mut out = match items.len() - first.len() {
        0 => format!("{headline}:\n{list}"),
        _ if first.is_empty() => format!("{headline}; `{all} --json` names each\n"),
        more => {
            format!("{headline}:\n{list}  and {more} more, which `{all} --json` names\n")
        }
    };
    if let Some(first) = uncomment_first(commented, places_named(form)) {
        let _ = writeln!(out, "{first}");
    }
    let Some(steps) = settlement(items, options, choices) else {
        out.push_str("Undo the edit, or remove the declaration and update.");
        return out;
    };
    for step in &steps {
        let _ = match step {
            Settle::Refused(place) => writeln!(
                out,
                "The choice for {place} was not taken, so the commands below leave it out."
            ),
            Settle::Update(command) => {
                writeln!(out, "To update without it, run:\n  {}", shell_line(command))
            }
            Settle::ConfirmOthers(command) => writeln!(
                out,
                "To confirm the other choices, run:\n  {}",
                shell_line(command)
            ),
            Settle::TooMany { count, update } => writeln!(
                out,
                "{} Put part of the change back as it was, run this, and bring that part in again after it:\n  {}",
                too_many_choices(*count),
                shell_line(update)
            ),
            Settle::Keep {
                command,
                allocates,
                of_several,
            } => {
                let which = if *of_several { OF_SEVERAL } else { "" };
                let rest = if *allocates {
                    " and give the other declarations new IDs"
                } else {
                    ""
                };
                writeln!(
                    out,
                    "To keep the candidate ID(s){which}{rest}, run:\n  {}",
                    shell_line(command)
                )
                .and_then(|()| out.write_str(&kept_translations(options)))
            }
            Settle::Choose { command, ids, .. } => writeln!(
                out,
                "To keep candidate IDs, write one in place of each <ID>, or --allocate <PLACE> for a declaration that keeps none, and run:\n  {}",
                shell_line_but(command, ids)
            )
            .and_then(|()| out.write_str(&kept_translations(options))),
            Settle::Allocate { command, instead } => {
                let instead = if *instead { " instead" } else { "" };
                writeln!(
                    out,
                    "To give each declaration a new ID{instead}, run:\n  {}",
                    shell_line(command)
                )
                .and_then(|()| out.write_str("A new ID starts without translations.\n"))
            }
        };
    }
    out.push_str("Otherwise, undo the edit.");
    out
}

/// That settling every declaration takes `count` choices, too many for one
/// confirmation.
pub(crate) fn too_many_choices(count: usize) -> String {
    format!(
        "Choosing for each takes {count} choices, more than the {CONFIRMATIONS} one update confirms."
    )
}

/// Which candidate a command takes where there are several.
pub(crate) const OF_SEVERAL: &str =
    " (where there are several, the one with the same text, or else the only one left)";

/// One way a report offers to settle an update that stopped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Settle {
    /// A named choice did not settle its declaration, so the commands that
    /// follow leave it out: the choice's place.
    Refused(String),
    /// Update again without the refused choices: the command.
    Update(Vec<String>),
    /// Confirm the choices that were taken: the command.
    ConfirmOthers(Vec<String>),
    /// More choices than one confirmation takes, so only a part of the change
    /// at a time is settled.
    TooMany {
        /// How many.
        count: usize,
        /// The command that updates once the rest is as it was.
        update: Vec<String>,
    },
    /// Keep the candidate ID each declaration likeliest continues, and give a
    /// new ID to each that is left without one when `allocates`.
    Keep {
        /// The command.
        command: Vec<String>,
        /// Whether it gives some declaration a new ID too.
        allocates: bool,
        /// Whether it takes one of several candidates for some declaration:
        /// the one whose text is the same, or else the only one whose text no
        /// other declaration has.
        of_several: bool,
    },
    /// Keep candidate IDs, some of which are left to choose.
    Choose {
        /// The command, which settles every declaration: `<ID>` where the
        /// ID to keep is chosen, and a new ID for each declaration that is
        /// left without one.
        command: Vec<String>,
        /// The index in `command` of each `<ID>`.
        ids: Vec<usize>,
        /// The place of the declaration each of those is for.
        places: Vec<String>,
    },
    /// Give each declaration a new ID.
    Allocate {
        /// The command.
        command: Vec<String>,
        /// Whether keeping an ID is offered too.
        instead: bool,
    },
}

/// What a command gives a declaration an update stopped at.
enum Given<'a> {
    /// The ID it likeliest had.
    Id(&'a str),
    /// One of its candidates, left to choose.
    OneOf,
    /// A new ID.
    New,
}

/// What a command gives each declaration, by the candidates of `each`. An ID
/// goes to the declaration that says what its message did. Another one is
/// given the only ID those leave it, as where a message was rewritten, or a
/// new one when they leave it none. What two would be given is left to
/// choose, as is one of several.
fn given<'a>(each: &[&'a [Candidate]]) -> Vec<Given<'a>> {
    let own = |candidates: &'a [Candidate]| -> Vec<&'a str> {
        let same = candidates.iter().filter(|candidate| candidate.same);
        same.map(|candidate| candidate.id.as_str()).collect()
    };
    let said: BTreeSet<&str> = each.iter().flat_map(|candidates| own(candidates)).collect();
    let likely: Vec<Vec<&str>> = each
        .iter()
        .map(|candidates| {
            let own = own(candidates);
            if own.is_empty() {
                let all = candidates.iter().map(|candidate| candidate.id.as_str());
                all.filter(|id| !said.contains(id)).collect()
            } else {
                own
            }
        })
        .collect();
    let would_have = |id: &str| likely.iter().filter(|ids| ids[..] == [id]).count();
    likely
        .iter()
        .map(|ids| match ids[..] {
            [] => Given::New,
            [id] if would_have(id) == 1 => Given::Id(id),
            _ => Given::OneOf,
        })
        .collect()
}

/// How to settle an update that stopped at `items`, each command its words
/// with `options` first and then each of `choices` that was not refused;
/// `None` when no declaration stopped, so no command settles it.
#[must_use]
pub fn settlement(
    items: &[Unestablished],
    options: &[String],
    choices: &[Choice],
) -> Option<Vec<Settle>> {
    let stopped: Vec<(&Place, &[Candidate])> = items
        .iter()
        .filter_map(|item| match item {
            Unestablished::Declaration(place, _, candidates) => {
                Some((place, candidates.as_slice()))
            }
            Unestablished::Entry(..) => None,
        })
        .collect();
    if stopped.is_empty() {
        return None;
    }
    // A choice for a declaration that still stopped was refused, and naming
    // it again, or another choice for the same place, settles nothing.
    let (refused, taken): (Vec<&Choice>, Vec<&Choice>) = choices.iter().partition(|choice| {
        stopped
            .iter()
            .any(|(place, _)| is_same(&place.location(), &choice.place))
    });
    let mut steps: Vec<Settle> = refused
        .iter()
        .map(|choice| Settle::Refused(choice.place.clone()))
        .collect();
    let open: Vec<&(&Place, &[Candidate])> = stopped
        .iter()
        .filter(|(place, _)| {
            refused
                .iter()
                .all(|choice| !is_same(&choice.place, &place.location()))
        })
        .collect();
    let words = |command: &str| -> Vec<String> {
        let mut words: Vec<String> = ["intlify", "registry", command]
            .into_iter()
            .map(str::to_owned)
            .collect();
        words.extend(options.iter().cloned());
        words
    };
    let mut command = words("confirm");
    command.extend(taken.iter().flat_map(|choice| choice.options()));
    if open.is_empty() {
        steps.push(if taken.is_empty() {
            Settle::Update(words("update"))
        } else {
            Settle::ConfirmOthers(command)
        });
        return Some(steps);
    }
    // One confirmation takes only so many choices.
    let count = taken.len() + open.len();
    if count > CONFIRMATIONS {
        steps.push(Settle::TooMany {
            count,
            update: words("update"),
        });
        return Some(steps);
    }
    let each: Vec<&[Candidate]> = open.iter().map(|(_, candidates)| *candidates).collect();
    let given = given(&each);
    let new = given
        .iter()
        .filter(|given| matches!(given, Given::New))
        .count();
    if new < open.len() {
        // One run settles every declaration or none, so each has its choice
        // in this command, `<ID>` where that is left to the reader.
        let mut keep = command.clone();
        let mut ids = Vec::new();
        let mut places = Vec::new();
        for ((place, _), given) in open.iter().zip(&given) {
            let place = place.location();
            if let Given::New = given {
                keep.extend(option_words("--allocate", &place));
                continue;
            }
            keep.extend(option_words("--continue", &place));
            if let Given::Id(id) = given {
                keep.extend(option_words("--from", id));
            } else {
                keep.push("--from".to_owned());
                ids.push(keep.len());
                keep.push("<ID>".to_owned());
                places.push(place);
            }
        }
        steps.push(if ids.is_empty() {
            Settle::Keep {
                command: keep,
                allocates: new > 0,
                of_several: each.iter().any(|candidates| candidates.len() > 1),
            }
        } else {
            Settle::Choose {
                command: keep,
                ids,
                places,
            }
        });
    }
    let mut allocate = command;
    for (place, _) in &open {
        allocate.extend(option_words("--allocate", &place.location()));
    }
    steps.push(Settle::Allocate {
        command: allocate,
        instead: new < open.len(),
    });
    Some(steps)
}

/// `words` as one shell command line, each word quoted where it needs it.
pub(crate) fn shell_line(words: &[String]) -> String {
    shell_line_but(words, &[])
}

/// `words` as one shell command line, each word quoted where it needs it
/// but those at the indexes `replaced`, such as `<ID>`, which are written
/// as they are, to be replaced.
pub(crate) fn shell_line_but(words: &[String], replaced: &[usize]) -> String {
    words
        .iter()
        .enumerate()
        .map(|(index, word)| {
            if replaced.contains(&index) {
                Cow::Borrowed(word.as_str())
            } else {
                shell_word(word)
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// `intlify` followed by `words` and then `options`, as one shell command
/// line: each option is quoted where it needs it.
#[must_use]
pub fn intlify_line(words: &str, options: &[String]) -> String {
    let mut line = format!("intlify {words}");
    for option in options {
        line.push(' ');
        line.push_str(&shell_word(option));
    }
    line
}

/// `name` and `value` as the words of a suggested command: the value after
/// `=` when it starts with `-`, since the parser takes no option as the
/// value of another.
pub(crate) fn option_words(name: &str, value: &str) -> Vec<String> {
    if value.starts_with('-') {
        vec![format!("{name}={value}")]
    } else {
        vec![name.to_owned(), value.to_owned()]
    }
}

/// What keeping an ID does to its translations; the command it names is
/// given `options`.
fn kept_translations(options: &[String]) -> String {
    format!(
        "Keeping an ID keeps its translations: they still apply where the message did not change, and `{}` asks for the others again.\n",
        intlify_line("sync", options)
    )
}

/// What ends a text in single quotes: PowerShell takes curved ones for them.
const SINGLE_QUOTES: [char; 5] = ['\'', '‘', '’', '‚', '‛'];

/// What ends a text in double quotes, or is replaced within them.
const NOT_IN_DOUBLE_QUOTES: [char; 7] = ['"', '“', '”', '„', '$', '`', '!'];

/// `word` as one word of bash, zsh, and PowerShell: as it is when that is
/// safe, else quoted. `cmd.exe` of Windows reads double quotes alone, so
/// single ones are for what a shell does not leave as it is within those.
///
/// Where neither will do for the whole of it, what ends single quotes is in
/// double ones of its own. The start of it that is safe as it is stays without
/// any then, as PowerShell ends a word that starts with a quote where that
/// text ends. So PowerShell alone reads more than one word in one that has no
/// such start, or a lone `.` as that. It does in one such as `-out.d` too: a
/// parameter up to the `.`, and the rest.
pub(crate) fn shell_word(word: &str) -> Cow<'_, str> {
    let (plain, mut rest) = word.split_at(plain_start(word));
    if !plain.is_empty() && rest.is_empty() {
        return Cow::Borrowed(word);
    }
    // A `\` is not left as it is before another, the end of a line, or the
    // quote that ends the text.
    let is_replaced = word.contains(NOT_IN_DOUBLE_QUOTES)
        || word.contains(r"\\")
        || word.contains("\\\n")
        || word.ends_with('\\');
    if !is_replaced {
        return Cow::Owned(format!("\"{word}\""));
    }
    if !word.contains(SINGLE_QUOTES) {
        return Cow::Owned(format!("'{word}'"));
    }
    let mut quoted = plain.to_owned();
    while !rest.is_empty() {
        // Those in a row are in one text: where one ends and another starts,
        // PowerShell reads the two quotes as one of the text.
        let is_quote = rest.starts_with(SINGLE_QUOTES);
        let other = |c: char| SINGLE_QUOTES.contains(&c) != is_quote;
        let (part, after) = rest.split_at(rest.find(other).unwrap_or(rest.len()));
        let quote = if is_quote { '"' } else { '\'' };
        quoted.push(quote);
        quoted.push_str(part);
        quoted.push(quote);
        rest = after;
    }
    Cow::Owned(quoted)
}

/// How much of `word`, from its start, each shell takes as it is. PowerShell
/// ends a word at a `,`. One that starts with `@` is a variable to it, and one
/// that starts with `=` the path of a command to zsh.
fn plain_start(word: &str) -> usize {
    let is_plain = |at: usize, c: char| {
        c.is_ascii_alphanumeric() || "_-./".contains(c) || (at > 0 && ":@%+=".contains(c))
    };
    word.char_indices()
        .find(|&(at, c)| !is_plain(at, c))
        .map_or(word.len(), |(at, _)| at)
}

/// Create an empty registry for the project, where none is kept.
pub fn init(config: &ProjectConfig) -> Result<String, IdentityFailure> {
    let dir = state_dir(&config.root);
    let first = StoredState {
        registry: first_registry(config)?,
        step: None,
        sources: vec![],
    };
    if let Some(holder) = dir.parent() {
        fs::create_dir_all(holder).map_err(|error| {
            IdentityFailure::Unsaved(StateFailure::Io(holder.to_owned(), error.kind()))
        })?;
    }
    match create_state(&dir, &first, &STATE_LIMITS) {
        Ok(()) => Ok(dir.display().to_string()),
        // Where what is there is no registry, the failure says what it is.
        Err(StateFailure::Exists) => Err(match read_state(&dir, &STATE_LIMITS) {
            Err(failure) => IdentityFailure::State(failure),
            Ok(_) => IdentityFailure::AlreadyInitialized(dir),
        }),
        Err(failure @ StateFailure::Unreadable(..)) => Err(IdentityFailure::State(failure)),
        Err(failure) => Err(IdentityFailure::Unsaved(failure)),
    }
}

/// An empty registry for the project.
fn first_registry(config: &ProjectConfig) -> Result<Vec<u8>, IdentityFailure> {
    let context = analysis::context_for(config).map_err(IdentityFailure::Analysis)?;
    let host = MemoryHost::new(setup(config, &context, host_limits()), OsRandomness)
        .map_err(|error| IdentityFailure::Restore(RestoreFailure::Destination(error)))?;
    host.enroll().map_err(IdentityFailure::Host)?;
    grant(&host)?;
    let principal = principal();
    host.open(&principal, Acquisition::default())
        .and_then(|session| session.initialize())
        .map_err(IdentityFailure::Host)?;
    current_registry(&host)
}

/// The strings there were in each of `units`, as it was `kept`. What cannot be
/// read now has none that are known.
fn strings_kept(
    config: &ProjectConfig,
    context: &TestContext,
    kept: &StoredState,
    units: &[CapturedUnit],
) -> Strings {
    let kept: Vec<CapturedUnit> = units
        .iter()
        .filter_map(|unit| {
            let is_unit = |source: &&StoredSource| source.snapshot.unit() == unit.snapshot.unit();
            let source = kept.sources.iter().find(is_unit)?;
            Some(CapturedUnit {
                path: unit.path.clone(),
                kind: unit.kind,
                bytes: source.bytes.clone(),
                snapshot: source.snapshot.clone(),
            })
        })
        .collect();
    Strings::of(config, context, &kept).unwrap_or_default()
}

/// Update the registry from the project's current sources, as an explicit
/// manual update.
pub fn update(config: &ProjectConfig) -> Result<UpdateOutcome, IdentityFailure> {
    update_in(config, UpdateMode::Manual, &[])
}

/// Update the registry in an explicitly enabled development session: only
/// proven continuations, new declarations and retirements are published,
/// and a plan that needs an explicit decision is refused as manual work. So
/// is one that retires the ID of a message that is commented out, since it
/// may be back at the next save. One that was overtaken is not made again:
/// what overtook it may be version control, which is still putting the files of
/// another branch there, and a message whose file is not there yet would lose
/// its ID. Where another session saw the same save, it made the update.
pub fn update_in_development(config: &ProjectConfig) -> Result<UpdateOutcome, IdentityFailure> {
    match update_in(config, UpdateMode::Development, &[]) {
        Err(IdentityFailure::Unsaved(StateFailure::Overtaken))
            if is_updated_from_the_sources(config) =>
        {
            Ok(UpdateOutcome {
                report: UpdateReport::Unchanged,
                warnings: Vec::new(),
                deferred: Deferred::default(),
                removed: None,
            })
        }
        updated => updated,
    }
}

/// Whether the last update of the registry was made from the sources as they
/// are now.
fn is_updated_from_the_sources(config: &ProjectConfig) -> bool {
    let units = capture_sources(
        &config.root,
        &config.owner,
        &CAPTURE_LIMITS,
        &config.exclude,
    );
    let (Ok(units), Ok(kept)) = (units, read_kept(&state_dir(&config.root))) else {
        return false;
    };
    let kept = kept.sources.iter().map(|source| &source.snapshot);
    units.iter().map(|unit| &unit.snapshot).eq(kept)
}

/// Keep each ID `choices` name through the edit to the declaration at its
/// place, as the developer's explicit choice, and update the registry with
/// them in the same invocation, as an explicit manual update. Each choice is
/// confirmed for exactly the registry and the sources current now, and when
/// some identity is still not established, nothing is written.
pub fn confirm(
    config: &ProjectConfig,
    choices: &[Choice],
) -> Result<UpdateOutcome, IdentityFailure> {
    if choices.len() > CONFIRMATIONS {
        return Err(IdentityFailure::Choice(ChoiceFailure::TooMany(
            choices.len(),
        )));
    }
    update_in(config, UpdateMode::Manual, choices)
}

fn update_in(
    config: &ProjectConfig,
    mode: UpdateMode,
    choices: &[Choice],
) -> Result<UpdateOutcome, IdentityFailure> {
    update_within(config, mode, choices, host_limits())
}

fn update_within(
    config: &ProjectConfig,
    mode: UpdateMode,
    choices: &[Choice],
    limits: HostLimits,
) -> Result<UpdateOutcome, IdentityFailure> {
    let dir = state_dir(&config.root);
    let kept = read_kept(&dir)?;
    let context = analysis::context_for(config).map_err(IdentityFailure::Analysis)?;
    let host = MemoryHost::restore(
        setup(config, &context, limits),
        OsRandomness,
        restored(&context, &kept)?,
    )
    .map_err(IdentityFailure::Restore)?;
    if mode == UpdateMode::Development {
        host.start_development_session()
            .map_err(IdentityFailure::Host)?;
    }
    grant(&host)?;

    let survey = capture_and_analyze(config, &context)?;
    let warnings = warned_and_noted(config, &survey);
    let Survey {
        units,
        analysis,
        deferral,
        ..
    } = survey;
    let deferred = deferral.count();

    let (edits, retained) = edits_from_kept(&kept, &units)?;
    let retained = RetainedSources::new(retained).map_err(IdentityFailure::RetainedSources)?;
    let membership: Vec<UnitName> = units
        .iter()
        .map(|unit| unit.snapshot.unit().clone())
        .collect();

    let principal = principal();
    let session = host
        .open(
            &principal,
            Acquisition {
                sources: units.iter().map(|unit| unit.snapshot.clone()).collect(),
                pins: vec![],
            },
        )
        .map_err(IdentityFailure::Host)?;
    let places = Places::new(&units);
    let read = session.read(None).map_err(IdentityFailure::Host)?;
    let base = read.registry();
    // Each choice is confirmed before the plan it is part of is accepted.
    let explicit = decisions(
        choices,
        |count| session.draw_intent_ids(count),
        base,
        &analysis.inventory,
        &places,
        &kept,
    )?;
    let confirmations = explicit
        .iter()
        .map(|decision| session.confirm(&analysis.inventory, decision))
        .collect::<Result<Vec<_>, _>>()
        .map_err(IdentityFailure::Host)?;
    let most = || most_changed(&edits, base, analysis.inventory.inventory(), &places);
    let prepare = |explicit: &[ExplicitDecision]| {
        let inputs = PrepareInputs {
            sources: &retained,
            edits: &edits,
            membership: &membership,
            explicit,
            links: &[],
        };
        let prepared = session.prepare(&analysis.inventory, &inputs);
        prepared.map_err(|failure| unplanned(failure, most))
    };
    let stopped = Stopped {
        base,
        edits: &edits,
        kept: &kept,
        places: &places,
    };
    // The messages that are declared no more once an update is made so.
    let gone_in = |preparation: &Preparation| match preparation {
        Preparation::Unchanged => Vec::new(),
        Preparation::Unresolved(report) => stopped.gone(report.classification()),
        Preparation::Prepared(prepared) => retired_by(prepared.plan().classification(), base),
    };
    // Those that are so whatever was chosen.
    let anyway = if explicit.is_empty() {
        None
    } else {
        Some(gone_in(&prepare(&[])?))
    };
    // Of messages that are declared no more, those that are commented out;
    // the update stops at one whose text nothing decides about.
    let commented = |classification: &Classification, gone: Vec<&RegistryEntry>| {
        if gone.is_empty() {
            return Ok(Vec::new());
        }
        let are = Strings::of_analyzed(config, &context, &units, &analysis)
            .map_err(IdentityFailure::Analysis)?;
        let is_given_up = |entry: &RegistryEntry| {
            let is_gone = |gone: &&RegistryEntry| gone.intent_id() == entry.intent_id();
            anyway
                .as_ref()
                .is_some_and(|anyway| !anyway.iter().any(is_gone))
        };
        let gone = gone.into_iter().map(|entry| Gone {
            entry,
            is_given_up: is_given_up(entry),
        });
        let gone: Vec<Gone<'_>> = gone.collect();
        // Nothing is left where there are none, whatever there was.
        let were = if are.is_empty() {
            Strings::default()
        } else {
            strings_kept(config, &context, &kept, &units)
        };
        let remains = Sources {
            base,
            kept: &kept,
            edits: &edits,
            units: &units,
            places: &places,
        }
        .remains_of(classification, &gone, (&were, &are));
        if remains.undecided.is_empty() {
            Ok(remains.commented)
        } else {
            Err(IdentityFailure::Undeclared(remains.undecided))
        }
    };
    let preparation = prepare(&explicit)?;
    let gone = gone_in(&preparation);
    let prepared = match preparation {
        Preparation::Unchanged => {
            // The registry is as it should be, whatever this does.
            let _ = settle_state(&dir, &STATE_LIMITS);
            return Ok(UpdateOutcome {
                report: UpdateReport::Unchanged,
                warnings,
                deferred,
                removed: settle_record(config, mode, deferral)?,
            });
        }
        Preparation::Unresolved(report) => {
            let commented = commented(report.classification(), gone)?;
            let items = unestablished(&report, &stopped);
            return Err(IdentityFailure::Unresolved(items, commented));
        }
        Preparation::Prepared(prepared) => prepared,
    };
    let plan = prepared.plan();
    let classification = plan.classification();
    let commented = commented(classification, gone)?;
    if mode == UpdateMode::Development && !commented.is_empty() {
        return Err(IdentityFailure::CommentedOut(commented));
    }
    let update = serde_json::to_vec(plan.update().artifact()).expect("an update serializes");
    // What is kept has to be read again, and one file holds only so much.
    admit_update(&update, &identity_limits())
        .map_err(|_| IdentityFailure::TooMuchChanged(most()))?;
    session
        .publish(&prepared, &confirmations, mode)
        .map_err(IdentityFailure::Host)?;

    let result = plan.result();
    let mut changes = Changes::default();
    for (occurrence, class) in plan.classification().declarations() {
        match class {
            DeclarationClass::Retained(_) => changes.kept += 1,
            DeclarationClass::Continued(id) if !edited(base, &kept, &units, id, occurrence) => {
                changes.kept += 1;
            }
            DeclarationClass::Continued(id) => changes
                .continued
                .push((id.value().as_str().to_owned(), places.of(occurrence))),
            DeclarationClass::Explicit(id) => {
                let named = (id.value().as_str().to_owned(), places.of(occurrence));
                match explicit
                    .iter()
                    .map(ExplicitDecision::decision)
                    .find(|decision| decision.intent_id() == id)
                {
                    Some(IdentityDecision::Allocate(_)) => changes.allocated.push(named),
                    Some(IdentityDecision::Restore(_)) => changes.restored.push(named),
                    _ => changes.continued.push(named),
                }
            }
            DeclarationClass::New => {
                // A retired ID keeps its last declaration, which may be this
                // very occurrence when the same bytes come back.
                let id = result
                    .entries()
                    .iter()
                    .find(|entry| {
                        entry.state() == EntryState::Active && entry.declaration() == occurrence
                    })
                    .map_or_else(String::new, |entry| {
                        entry.intent_id().value().as_str().to_owned()
                    });
                changes.allocated.push((id, places.of(occurrence)));
            }
            _ => {}
        }
    }
    let were = KeptPlaces::new(&kept);
    changes.retired = retired_by(plan.classification(), base)
        .into_iter()
        .map(|entry| {
            let (was, text) = were.place(&places, entry.declaration());
            Retired {
                id: entry.intent_id().value().as_str().to_owned(),
                was,
                text,
            }
        })
        .collect();

    write_state(
        &dir,
        &kept,
        &StoredState {
            registry: current_registry(&host)?,
            step: Some(StoredStep {
                update,
                inventory: analysis.artifact,
            }),
            sources: units
                .into_iter()
                .map(|unit| StoredSource {
                    snapshot: unit.snapshot,
                    bytes: unit.bytes,
                })
                .collect(),
        },
        &STATE_LIMITS,
    )
    .map_err(IdentityFailure::Unsaved)?;
    Ok(UpdateOutcome {
        report: UpdateReport::Updated(changes),
        warnings,
        deferred,
        removed: settle_record(config, mode, deferral)?,
    })
}

/// Write the record of what the author put off as `deferral` says it is now,
/// once an update made it into the registry, and give what that takes out;
/// `None` where it leaves the record as it is. An update that a dev server makes
/// does: a place may be back at the next save, as one that is commented out is.
/// So does one of a record that another command wrote meanwhile, which may have
/// places of files that this update did not look for them in.
fn settle_record(
    config: &ProjectConfig,
    mode: UpdateMode,
    deferral: Deferral,
) -> Result<Option<Vec<Unfound>>, IdentityFailure> {
    let (record, renewed) = (deferral.record(), deferral.renewed());
    if mode == UpdateMode::Development || renewed == record {
        return Ok(None);
    }
    let is_settled = record
        .replaced_by(renewed, &config.root)
        .map_err(IdentityFailure::Unsettled)?;
    Ok(is_settled.then_some(deferral.gone))
}

/// One choice checked against the sources and the registry: the current
/// declaration it names, and the entry it keeps or gives back.
enum Fitted<'a> {
    Continue(&'a RegistryEntry, &'a Occurrence),
    Allocate(&'a Occurrence),
    Restore(&'a RegistryEntry, &'a Occurrence),
}

/// The explicit decisions `choices` name, each bound to the registry and
/// the inventory it is made for. The IDs of allocations are drawn with
/// `draw` once every choice fits, so a refused choice draws nothing.
fn decisions(
    choices: &[Choice],
    draw: impl FnOnce(usize) -> Result<Vec<MessageIntentId>, HostFailure>,
    base: &AdmittedRegistry,
    inventory: &AdmittedInventory,
    places: &Places<'_>,
    kept: &StoredState,
) -> Result<Vec<ExplicitDecision>, IdentityFailure> {
    let refuse = |failure| Err(IdentityFailure::Choice(failure));
    let (mut named_places, mut named_ids) = (BTreeSet::new(), BTreeSet::new());
    let mut fitted = Vec::with_capacity(choices.len());
    for choice in choices {
        if !named_places.insert(composed(&choice.place)) {
            return refuse(ChoiceFailure::Repeated(choice.place.clone()));
        }
        if let Some(id) = choice.id() {
            if !named_ids.insert(id) {
                return refuse(ChoiceFailure::Repeated(id.to_owned()));
            }
        }
        let Some(to) = inventory
            .inventory()
            .declarations()
            .iter()
            .map(DeclarationFacts::occurrence)
            .find(|occurrence| is_same(&places.of(occurrence).location(), &choice.place))
        else {
            return refuse(ChoiceFailure::NoDeclaration(choice.place.clone()));
        };
        let entry = |id: &str| {
            base.snapshot()
                .entries()
                .iter()
                .find(|entry| entry.intent_id().value().as_str() == id)
                .ok_or_else(|| IdentityFailure::Choice(ChoiceFailure::NoEntry(id.to_owned())))
        };
        fitted.push(match &choice.kind {
            ChoiceKind::Continue(id) => {
                let entry = entry(id)?;
                if entry.state() == EntryState::Retired {
                    return refuse(ChoiceFailure::Retired(id.clone()));
                }
                Fitted::Continue(entry, to)
            }
            ChoiceKind::Allocate => Fitted::Allocate(to),
            ChoiceKind::Restore(id) => {
                let entry = entry(id)?;
                if entry.state() == EntryState::Active {
                    return refuse(ChoiceFailure::Active(id.clone()));
                }
                Fitted::Restore(entry, to)
            }
        });
    }
    let allocations = fitted
        .iter()
        .filter(|fit| matches!(fit, Fitted::Allocate(_)))
        .count();
    let mut fresh = if allocations == 0 {
        Vec::new()
    } else {
        draw(allocations).map_err(IdentityFailure::Host)?
    }
    .into_iter();
    let was = KeptPlaces::new(kept);
    let mut decisions = Vec::with_capacity(fitted.len());
    for (choice, fit) in choices.iter().zip(fitted) {
        let reason = |default: String| {
            let reason = match choice.reason.as_deref() {
                Some(reason) if !reason.is_empty() => reason.to_owned(),
                _ => default,
            };
            ExplicitBasis::new(&reason).expect("a reason is nonempty")
        };
        let decision = match fit {
            Fitted::Continue(entry, to) => IdentityDecision::continuation(
                entry.intent_id().clone(),
                entry.declaration().clone(),
                to.clone(),
                ContinuationBasis::Explicit(reason(format!(
                    "Continued by hand: {} → {}",
                    was.text(entry.declaration()),
                    places.of(to).text
                ))),
            ),
            Fitted::Allocate(to) => IdentityDecision::allocation(
                fresh.next().expect("one ID is drawn for each allocation"),
                to.clone(),
                AllocationBasis::Explicit(reason(format!(
                    "Allocated by hand: {}",
                    places.of(to).text
                ))),
            ),
            Fitted::Restore(entry, to) => IdentityDecision::restoration(
                entry.intent_id().clone(),
                entry.declaration().clone(),
                to.clone(),
                reason(format!("Restored by hand: {}", places.of(to).text)),
            ),
        };
        decisions.push(
            ExplicitDecision::new(base.reference(), inventory.reference(), decision)
                .expect("a chosen decision is explicit"),
        );
    }
    Ok(decisions)
}

/// The sources kept with the registry, and the lines of each once a place in
/// it was asked for.
struct KeptPlaces<'a>(Vec<(&'a StoredSource, OnceCell<Lines<'a>>)>);

impl<'a> KeptPlaces<'a> {
    fn new(kept: &'a StoredState) -> Self {
        Self(
            kept.sources
                .iter()
                .map(|source| (source, OnceCell::new()))
                .collect(),
        )
    }

    /// The lines of the source a kept declaration was in, when its bytes are
    /// kept.
    fn lines(&self, occurrence: &Occurrence) -> Option<&Lines<'a>> {
        self.0
            .iter()
            .find(|(source, _)| &source.snapshot == occurrence.source())
            .map(|(source, lines)| lines.get_or_init(|| Lines::new(&source.bytes)))
    }

    /// The source text a kept declaration was, shortened; empty when its
    /// bytes are not kept.
    fn text(&self, occurrence: &Occurrence) -> String {
        self.lines(occurrence).map_or_else(String::new, |lines| {
            lines.place("", occurrence.range()).text
        })
    }

    /// Where a kept declaration was, by its unit's captured path while the
    /// unit is captured and by the unit's name else, and its source text,
    /// shortened. The line is 0 when its bytes are not kept.
    fn place(&self, places: &Places<'_>, occurrence: &Occurrence) -> (Former, String) {
        let unit = occurrence.source().unit().as_str();
        let path = places.path(unit);
        let place = self.lines(occurrence).map_or_else(
            || Place {
                path: path.unwrap_or(unit).to_owned(),
                line: 0,
                column: 0,
                text: String::new(),
            },
            |lines| lines.place(path.unwrap_or(unit), occurrence.range()),
        );
        let was = Former {
            location: place.location(),
            is_read: path.is_some(),
        };
        (was, place.text)
    }
}

/// What a stopped update has at hand to report what it could not establish.
struct Stopped<'a> {
    base: &'a AdmittedRegistry,
    edits: &'a [SourceEdit],
    kept: &'a StoredState,
    places: &'a Places<'a>,
}

/// Each identity `report` does not establish: a declaration that stopped, with
/// the IDs it may have had, and an ID left open. A new declaration that says
/// what the message of such an ID did is one of the first, since that message
/// may have moved there, and what stopped have taken its place. The IDs are
/// left out where there are more declarations than one confirmation settles,
/// since no command could name them.
fn unestablished(report: &Unresolved, stopped: &Stopped<'_>) -> Vec<Unestablished> {
    let classification = report.classification();
    let left = stopped.left_open(classification);
    // What the messages did that are at none of the declarations it stopped at.
    let moved = stopped.said_by_fewer(classification, is_stopped);
    let declarations: Vec<(&Occurrence, String)> = classification
        .declarations()
        .iter()
        .filter_map(|(declaration, class)| {
            let reason = match class {
                DeclarationClass::Unresolved(gap) => gap_reason(*gap).to_owned(),
                DeclarationClass::Conflict(conflict) => {
                    format!("inputs conflict: {}", describe::conflict(*conflict))
                }
                DeclarationClass::New if moved.contains(&stopped.said_by(declaration).words) => {
                    gap_reason(BasisGap::Moved).to_owned()
                }
                _ => return None,
            };
            Some((declaration, reason))
        })
        .collect();
    let offers = if declarations.len() <= CONFIRMATIONS {
        let each: Vec<(&Occurrence, Said<'_>)> = declarations
            .iter()
            .map(|(declaration, _)| (*declaration, stopped.said_by(declaration)))
            .collect();
        Offers::of(&each, left, report.diagnostics())
    } else {
        Offers::default()
    };
    let mut items: Vec<Unestablished> = declarations
        .into_iter()
        .enumerate()
        .map(|(index, (declaration, reason))| {
            let place = stopped.places.of(declaration);
            Unestablished::Declaration(place, reason, offers.candidates(index))
        })
        .collect();
    items.extend(
        classification
            .entries()
            .iter()
            .filter_map(|(id, class)| match class {
                EntryClass::Unresolved(gap) => Some(Unestablished::Entry(
                    id.value().as_str().to_owned(),
                    gap_reason(*gap).to_owned(),
                )),
                EntryClass::Conflict(conflict) => Some(Unestablished::Entry(
                    id.value().as_str().to_owned(),
                    format!("inputs conflict: {}", describe::conflict(*conflict)),
                )),
                _ => None,
            }),
    );
    items
}

/// Whether an update stopped at a declaration of this class.
const fn is_stopped(class: &DeclarationClass) -> bool {
    matches!(
        class,
        DeclarationClass::Unresolved(_) | DeclarationClass::Conflict(_)
    )
}

/// Whether a declaration of this class goes on with the ID of none before it.
const fn is_without_id(class: &DeclarationClass) -> bool {
    is_stopped(class) || matches!(class, DeclarationClass::New)
}

impl<'a> Stopped<'a> {
    /// What the text of a current declaration says.
    fn said_by(&self, declaration: &Occurrence) -> Said<'a> {
        Said::by(self.places.text(declaration.source(), declaration.range()))
    }

    /// What the text of a declaration of the registry said, when it is kept.
    fn said_before(&self, declaration: &Occurrence) -> Option<Said<'a>> {
        let bytes = kept_bytes(self.kept, declaration)?;
        std::str::from_utf8(bytes).ok().map(Said::by)
    }

    /// What more messages said whose entries `classification` leaves open than
    /// declarations say now that are of a class `is` holds for.
    fn said_by_fewer(
        &self,
        classification: &Classification,
        is: impl Fn(&DeclarationClass) -> bool,
    ) -> BTreeSet<Cow<'a, str>> {
        let mut fewer: BTreeMap<Cow<'a, str>, i64> = BTreeMap::new();
        for entry in open_in(classification, self.base) {
            if let Some(said) = self.said_before(entry.declaration()) {
                *fewer.entry(said.words).or_default() += 1;
            }
        }
        for (declaration, class) in classification.declarations() {
            if is(class) {
                *fewer.entry(self.said_by(declaration).words).or_default() -= 1;
            }
        }
        fewer.retain(|_, fewer| *fewer > 0);
        fewer.into_keys().collect()
    }

    /// The entries whose messages are declared no more: those the update
    /// `classification` is of would retire, and those it leaves open while
    /// fewer declarations without an ID say what their messages did.
    fn gone(&self, classification: &Classification) -> Vec<&'a RegistryEntry> {
        let gone = self.said_by_fewer(classification, is_without_id);
        entries_of(classification, self.base, |class, entry| match class {
            EntryClass::Absent => true,
            EntryClass::Unresolved(_) => self
                .said_before(entry.declaration())
                .is_some_and(|said| gone.contains(&said.words)),
            _ => false,
        })
    }

    /// The entries `classification` leaves open.
    fn left_open(&self, classification: &Classification) -> Vec<Left<'a>> {
        let replaced: Vec<Replaced<'a>> = self.edits.iter().map(Replaced::by).collect();
        let kept = KeptPlaces::new(self.kept);
        open_in(classification, self.base)
            .into_iter()
            .map(|entry| {
                let old = entry.declaration();
                let now = replaced
                    .iter()
                    .find(|replaced| replaced.edit.before() == Some(old.source()))
                    .and_then(|replaced| {
                        Some((replaced.edit.after()?, replaced.reach(old.range())))
                    });
                Left {
                    entry,
                    was: kept.place(self.places, old),
                    said: self.said_before(old),
                    now,
                }
            })
            .collect()
    }
}

/// An entry a stopped update left open.
struct Left<'a> {
    entry: &'a RegistryEntry,
    /// Where it was declared, and its source text.
    was: (Former, String),
    /// What its text said, when that is kept.
    said: Option<Said<'a>>,
    /// What is there now, unless its unit is gone.
    now: Option<(&'a SourceSnapshot, Range<u64>)>,
}

impl Left<'_> {
    /// Whether `new` is declared where it was: in what the edit wrote there,
    /// at an end of it too, or in its own text, as where a literal was
    /// wrapped in `intent()`.
    fn is_under(&self, new: &Occurrence) -> bool {
        self.now
            .as_ref()
            .is_some_and(|(source, bytes)| *source == new.source() && meets(new.range(), bytes))
    }
}

/// The entries a stopped update left open, and for each declaration it leaves
/// without an ID, which of them it may have had, by their indexes.
#[derive(Default)]
struct Offers<'a> {
    left: Vec<Left<'a>>,
    /// Those declared where the declaration is now.
    here: Vec<BTreeSet<usize>>,
    /// Those that said what it does, where it is or where the update removed
    /// its meaning. Where there is none, or each is another's too, those that
    /// did and are so near to none; and where there is none of these, those
    /// that meant what it does.
    own: Vec<BTreeSet<usize>>,
    /// Those that are the own of any declaration.
    owned: BTreeSet<usize>,
}

impl<'a> Offers<'a> {
    /// What each of `declarations`, with what it says, may have had of `left`.
    /// The update's `diagnostics` tell which one was removed with a meaning.
    fn of(
        declarations: &[(&Occurrence, Said<'_>)],
        left: Vec<Left<'a>>,
        diagnostics: &[Diagnostic],
    ) -> Self {
        let indexes = |is: &dyn Fn(&Left<'_>) -> bool| -> BTreeSet<usize> {
            let found = left.iter().enumerate().filter(|(_, left)| is(left));
            found.map(|(index, _)| index).collect()
        };
        let here: Vec<BTreeSet<usize>> = declarations
            .iter()
            .map(|(declaration, _)| indexes(&|left| left.is_under(declaration)))
            .collect();
        let removed: Vec<BTreeSet<usize>> = declarations
            .iter()
            .map(|(declaration, _)| {
                let removed: Vec<&Occurrence> = diagnostics
                    .iter()
                    .filter(|diagnostic| {
                        diagnostic.occurrence() == Some(*declaration)
                            && diagnostic.detail() == Some(detail::message_moved())
                    })
                    .flat_map(Diagnostic::related)
                    .collect();
                indexes(&|left| removed.contains(&left.entry.declaration()))
            })
            .collect();
        let mut same: Vec<BTreeSet<usize>> = declarations
            .iter()
            .map(|(_, says)| indexes(&|left| left.said.as_ref() == Some(says)))
            .collect();
        // Where none did as it is written, with the tag or without, those that
        // did in the other way, but for those that did as another is written.
        let as_written: BTreeSet<usize> = same.iter().flatten().copied().collect();
        for ((_, says), same) in declarations.iter().zip(&mut same) {
            if same.is_empty() {
                let said = |left: &Left<'_>| {
                    let said = left.said.as_ref();
                    said.is_some_and(|said| said.words == says.words)
                };
                *same = &indexes(&said) - &as_written;
            }
        }
        // Those that said what each does, where it is or where the update
        // removed its meaning, and to how many each of them is so near.
        let near: Vec<BTreeSet<usize>> = same
            .iter()
            .zip(here.iter().zip(&removed))
            .map(|(same, (here, removed))| {
                let near = same
                    .iter()
                    .filter(|index| here.contains(index) || removed.contains(index));
                near.copied().collect()
            })
            .collect();
        let mut times: BTreeMap<usize, usize> = BTreeMap::new();
        for index in near.iter().flatten() {
            *times.entry(*index).or_default() += 1;
        }
        let own: Vec<BTreeSet<usize>> = near
            .into_iter()
            .zip(same.into_iter().zip(removed))
            .map(|(mut own, (same, removed))| {
                // One that is near to none may be its own too, as where two
                // messages changed places.
                if own.iter().all(|index| times[index] > 1) {
                    own.extend(same.into_iter().filter(|index| !times.contains_key(index)));
                }
                // One that meant the same may have been written in another way.
                if own.is_empty() {
                    removed
                } else {
                    own
                }
            })
            .collect();
        let owned = own.iter().flatten().copied().collect();
        Self {
            left,
            here,
            own,
            owned,
        }
    }

    /// The IDs the declaration at `index` may have had, the likeliest first,
    /// since a text names only some of many: its own, and then those that are
    /// no other declaration's own.
    fn candidates(&self, index: usize) -> Vec<Candidate> {
        let (Some(here), Some(own)) = (self.here.get(index), self.own.get(index)) else {
            return Vec::new();
        };
        let mut offered: Vec<usize> = here.iter().chain(own.difference(here)).copied().collect();
        if own.is_empty() && here.is_subset(&self.owned) {
            offered.extend(self.left_by_others(here));
        }
        offered.sort_by_cached_key(|left| (!own.contains(left), self.owned.contains(left)));
        offered
            .into_iter()
            .map(|index| {
                let left = &self.left[index];
                Candidate {
                    id: left.entry.intent_id().value().as_str().to_owned(),
                    text: left.was.1.clone(),
                    same: own.contains(&index),
                    removed: (!here.contains(&index)).then(|| left.was.0.clone()),
                }
            })
            .collect()
    }

    /// The entries that are left where each one `here` is another
    /// declaration's own: those that were where that declaration is, or, where
    /// they are another's too, those that were where that one is, and so on.
    /// So are they found where messages changed places and one was rewritten.
    fn left_by_others(&self, here: &BTreeSet<usize>) -> BTreeSet<usize> {
        let mut open: Vec<usize> = here.iter().copied().collect();
        let (mut followed, mut left) = (BTreeSet::new(), BTreeSet::new());
        while let Some(entry) = open.pop() {
            if !self.owned.contains(&entry) {
                left.insert(entry);
            }
            for (index, (own, here)) in self.own.iter().zip(&self.here).enumerate() {
                if own.contains(&entry) && followed.insert(index) {
                    open.extend(here);
                }
            }
        }
        left
    }
}

/// The entries of `base` that the plan `classification` is of retires.
fn retired_by<'a>(
    classification: &Classification,
    base: &'a AdmittedRegistry,
) -> Vec<&'a RegistryEntry> {
    entries_of(classification, base, |class, _| {
        matches!(class, EntryClass::Absent)
    })
}

/// The entries of `base` that the plan `classification` is of leaves open.
fn open_in<'a>(
    classification: &Classification,
    base: &'a AdmittedRegistry,
) -> Vec<&'a RegistryEntry> {
    entries_of(classification, base, |class, _| {
        matches!(class, EntryClass::Unresolved(_))
    })
}

/// The entries of `base` that `are` holds for, with their classes in
/// `classification`, which has one for each active entry: in the order their
/// declarations were written, not in that of their IDs.
fn entries_of<'a>(
    classification: &Classification,
    base: &'a AdmittedRegistry,
    are: impl Fn(&EntryClass, &RegistryEntry) -> bool,
) -> Vec<&'a RegistryEntry> {
    let classes: BTreeMap<&str, &EntryClass> = classification
        .entries()
        .iter()
        .map(|(id, class)| (id.value().as_str(), class))
        .collect();
    let mut entries: Vec<&RegistryEntry> = base
        .snapshot()
        .entries()
        .iter()
        .filter(|entry| {
            classes
                .get(entry.intent_id().value().as_str())
                .is_some_and(|class| are(class, entry))
        })
        .collect();
    entries.sort_by_key(|entry| written_at(entry.declaration()));
    entries
}

/// The bytes of the kept declaration `old`, when its source is kept.
pub(crate) fn kept_bytes<'k>(kept: &'k StoredState, old: &Occurrence) -> Option<&'k [u8]> {
    kept.sources
        .iter()
        .find(|source| &source.snapshot == old.source())
        .and_then(|source| bytes_at(&source.bytes, old.range()))
}

/// Whether the declaration `new` that carries `id` reads otherwise than the
/// ID's kept declaration: an edit changed its bytes, rather than only moving
/// it or writing around it. Bytes that are not kept count as changed.
fn edited(
    base: &AdmittedRegistry,
    kept: &StoredState,
    units: &[CapturedUnit],
    id: &MessageIntentId,
    new: &Occurrence,
) -> bool {
    let Some(old) = base
        .snapshot()
        .entries()
        .iter()
        .find(|entry| entry.intent_id() == id)
        .map(RegistryEntry::declaration)
    else {
        return true;
    };
    let before = kept_bytes(kept, old);
    let after = units
        .iter()
        .find(|unit| &unit.snapshot == new.source())
        .and_then(|unit| bytes_at(&unit.bytes, new.range()));
    match (before, after) {
        (Some(before), Some(after)) => before != after,
        _ => true,
    }
}

/// The bytes `range` names, when `bytes` has them.
fn bytes_at(bytes: &[u8], range: ByteRange) -> Option<&[u8]> {
    bytes.get(usize::try_from(range.start()).ok()?..usize::try_from(range.end()).ok()?)
}

/// Where a declaration was written, to put several in that order.
fn written_at(declaration: &Occurrence) -> (&str, u64, u64) {
    let range = declaration.range();
    (
        declaration.source().unit().as_str(),
        range.start(),
        range.end(),
    )
}

/// What a declaration's source text says.
#[derive(Debug, PartialEq, Eq)]
struct Said<'a> {
    /// Its words, whichever quotes it is written in.
    words: Cow<'a, str>,
    /// Whether it has the `mf2` tag.
    is_tagged: bool,
}

impl<'a> Said<'a> {
    fn by(text: &'a str) -> Self {
        let quoted = text.find(QUOTES).map_or(text, |at| &text[at..]);
        Self {
            words: unquoted(quoted),
            is_tagged: quoted.len() < text.len(),
        }
    }
}

/// The marks a declaration's source text is in.
const QUOTES: [char; 3] = ['\'', '"', '`'];

/// `text` without the quotes it is in: a formatter that changes them leaves
/// out the backslash before a quote.
fn unquoted(text: &str) -> Cow<'_, str> {
    let inner = text.strip_prefix(QUOTES).unwrap_or(text);
    let inner = inner.strip_suffix(QUOTES).unwrap_or(inner);
    if inner.contains('\\') {
        let unescaped = QUOTES.iter().fold(inner.to_owned(), |inner, quote| {
            inner.replace(&format!("\\{quote}"), &quote.to_string())
        });
        Cow::Owned(unescaped)
    } else {
        Cow::Borrowed(inner)
    }
}

/// Why the host planned no update: more changed than one update may record,
/// `most` of it in one unit, or what else it says.
fn unplanned(failure: HostFailure, most: impl FnOnce() -> Option<MostChanged>) -> IdentityFailure {
    let too_much = match &failure {
        // What an update records was too large to write.
        HostFailure::Reconcile(ReconcileFailure::Unsealable) => true,
        HostFailure::Reconcile(
            ReconcileFailure::Limit(kind)
            | ReconcileFailure::Evidence(ContinuityFailure::Limit(kind)),
        ) => is_of_a_change(*kind),
        _ => false,
    };
    if too_much {
        IdentityFailure::TooMuchChanged(most())
    } else {
        IdentityFailure::Host(failure)
    }
}

/// Where the most of what an update of `edits` records is: each message of
/// `base` that has a declaration of `inventory` where it was records all of
/// the edit of its unit.
fn most_changed(
    edits: &[SourceEdit],
    base: &AdmittedRegistry,
    inventory: &AuthoringInventory,
    places: &Places<'_>,
) -> Option<MostChanged> {
    let recorded = |edit: &SourceEdit| {
        let (before, after) = (edit.before()?, edit.after()?);
        // In the order they are written, as an inventory has them.
        let declared: Vec<ByteRange> = inventory
            .declarations()
            .iter()
            .map(DeclarationFacts::occurrence)
            .filter(|declaration| declaration.source() == after)
            .map(Occurrence::range)
            .collect();
        let replaced = Replaced::by(edit);
        let carried = base
            .snapshot()
            .entries()
            .iter()
            .filter(|entry| {
                entry.state() == EntryState::Active && entry.declaration().source() == before
            })
            .filter(|entry| {
                let now = replaced.reach(entry.declaration().range());
                let next = declared.partition_point(|range| range.end() <= now.start);
                declared.get(next).is_some_and(|range| meets(*range, &now))
            })
            .count();
        if carried == 0 {
            return None;
        }
        let size = serde_json::to_vec(edit).map_or(0, |edit| edit.len());
        let changed = edit.replacements().len();
        let most = usize::try_from(identity_limits().replacements).unwrap_or(usize::MAX);
        let changed = MostChanged {
            unit: places.path(after.unit().as_str())?.to_owned(),
            places: changed,
            recorded: Some(most / carried).filter(|most| *most < changed),
        };
        Some((carried * size, changed))
    };
    // From the last, so that of two with as much the first is named.
    let of_each = edits.iter().rev().filter_map(recorded);
    let (_, changed) = of_each.max_by_key(|(recorded, _)| *recorded)?;
    Some(changed)
}

/// Whether what `kind` bounds is as much as changed, so that a smaller change
/// stays in it, and not all that the project has.
const fn is_of_a_change(kind: IdentityLimitKind) -> bool {
    match kind {
        IdentityLimitKind::Decisions
        | IdentityLimitKind::LineageLinks
        | IdentityLimitKind::LineageMembers
        | IdentityLimitKind::SourceEdits
        | IdentityLimitKind::Replacements
        | IdentityLimitKind::ReplacementBytes
        | IdentityLimitKind::Candidates
        | IdentityLimitKind::Diagnostics => true,
        IdentityLimitKind::Entries
        | IdentityLimitKind::HistorySteps
        | IdentityLimitKind::Targets => false,
    }
}

/// The sealed bytes of the host's current registry.
fn current_registry(host: &MemoryHost<OsRandomness>) -> Result<Vec<u8>, IdentityFailure> {
    let session = host
        .open(&principal(), Acquisition::default())
        .map_err(IdentityFailure::Host)?;
    let read = session.read(None).map_err(IdentityFailure::Host)?;
    Ok(serde_json::to_vec(read.registry().artifact()).expect("a registry serializes"))
}

fn setup<'a>(
    config: &'a ProjectConfig,
    context: &TestContext,
    limits: HostLimits,
) -> HostSetup<'a> {
    HostSetup {
        binding: BINDING,
        owner: config.owner.clone(),
        scope: config.scope.as_str(),
        context: context.basis().clone(),
        limits,
    }
}

fn grant(host: &MemoryHost<OsRandomness>) -> Result<(), IdentityFailure> {
    host.set_grants(vec![(principal(), Action::ALL.to_vec())])
        .map_err(IdentityFailure::Host)
}

fn principal() -> Principal {
    TestAuthority::principal(PRINCIPAL).expect("the principal is a token")
}

/// Why the evidence does not establish an identity, for a reader.
fn gap_reason(gap: BasisGap) -> &'static str {
    match gap {
        BasisGap::EditAtBoundary => {
            "the edit meets or crosses an end of the declaration, so whether it is the same one is not shown"
        }
        BasisGap::DeclarationReplaced => "the edit replaces the whole declaration",
        BasisGap::Moved => {
            "the update removes one declaration and adds another that means the same, so the message may have moved"
        }
        BasisGap::MappedElsewhere => "the declaration moved to another place or role",
        BasisGap::Ambiguous => "more than one declaration could be this one",
        BasisGap::NewUnproven => "the edit does not show that the declaration is new",
        BasisGap::AbsenceUnproven => "the edit does not show that the declaration is gone",
        BasisGap::EditMissing => "no edit starts from the kept source",
        BasisGap::EditDisagrees => "the edit does not end at the captured source",
        BasisGap::SourceUnavailable => "the kept source bytes are missing",
        BasisGap::ReplayMismatch => "replaying the edit does not give the captured source",
        BasisGap::MembershipMismatch => "the units are not the inventory's units",
        BasisGap::BasisChanged | BasisGap::BasisUnknown => "the analysis context changed",
        BasisGap::UnresolvedPlan => "another association is not established",
        _ => "the evidence does not establish it",
    }
}

#[cfg(test)]
mod tests {
    use intlify_authoring::{OwnerIdentity, OwnerKind};
    use intlify_authoring_identity::Conflict;
    use std::io;

    use crate::place::excerpt;
    use crate::project::STATE_DIR;
    use crate::test_support::{copy_of, former, retired_at, CONFIG};

    use super::*;
    use crate::fit::{LINE, STOPPED};

    /// What an update did, without the warnings it gave.
    fn update(config: &ProjectConfig) -> Result<UpdateReport, IdentityFailure> {
        super::update(config).map(|outcome| outcome.report)
    }

    /// What a confirmation did, without the warnings it gave.
    fn confirm(
        config: &ProjectConfig,
        choices: &[Choice],
    ) -> Result<UpdateReport, IdentityFailure> {
        super::confirm(config, choices).map(|outcome| outcome.report)
    }

    fn place(line: usize, column: usize, text: &str) -> Place {
        Place {
            path: "src/app.ts".to_owned(),
            line,
            column,
            text: text.to_owned(),
        }
    }

    /// The report of an update that stopped where no message is commented out.
    fn reported(items: &[Unestablished], options: &[String], choices: &[Choice]) -> String {
        unresolved_report(items, &[], Form::WHOLE, options, choices)
    }

    /// Where the update removed the declaration of `candidate`.
    fn removed_from(candidate: &Candidate) -> Option<&str> {
        candidate.removed.as_ref().map(|was| was.location.as_str())
    }

    fn candidate(id: &str, text: &str) -> Candidate {
        Candidate {
            id: id.to_owned(),
            text: text.to_owned(),
            same: false,
            removed: None,
        }
    }

    /// The candidate a declaration with the same `text` has.
    fn own(id: &str, text: &str) -> Candidate {
        Candidate {
            same: true,
            ..candidate(id, text)
        }
    }

    /// A declaration that stopped, whose `candidates` have its text where they
    /// are written with it.
    fn stopped(place: Place, mut candidates: Vec<Candidate>) -> Unestablished {
        for candidate in &mut candidates {
            candidate.same = unquoted(&candidate.text) == unquoted(&place.text);
        }
        Unestablished::Declaration(
            place,
            gap_reason(BasisGap::EditAtBoundary).to_owned(),
            candidates,
        )
    }

    /// An explanation of `meaning`, with one fix.
    fn explained(meaning: &str) -> Explained {
        Explained {
            about: None,
            meaning: meaning.to_owned(),
            fix: "Fix it.".to_owned(),
        }
    }

    #[test]
    fn a_line_names_some_of_the_places_and_a_document_each_of_them() {
        for (count, shown, whole) in [
            (1, "at a:1", "at a:1"),
            (2, "at a:1 and a:2", "at a:1 and a:2"),
            (3, "at a:1, a:2, and a:3", "at a:1, a:2, and a:3"),
            (
                4,
                "at a:1, a:2, a:3, and 1 more place",
                "at a:1, a:2, a:3, and a:4",
            ),
            (
                6,
                "at a:1, a:2, a:3, and 3 more places",
                "at a:1, a:2, a:3, a:4, a:5, and a:6",
            ),
        ] {
            let places: Vec<String> = (1..=count).map(|line| format!("a:{line}")).collect();
            let about = About::Places("at".into(), places);
            assert_eq!(
                (about.to_string().as_str(), about.whole().as_str()),
                (shown, whole)
            );
        }
        let name = About::Name("$size".to_owned());
        assert_eq!(
            (name.to_string(), name.whole()),
            ("$size".to_owned(), "$size".to_owned())
        );
    }

    #[test]
    fn every_warning_but_one_of_what_its_author_may_want_stops_a_check() {
        let warning = |reason: &str| Warning {
            place: place(1, 1, "'a'"),
            reason: reason.to_owned(),
            explained: None,
        };
        assert!(warning("page-text").stops_a_check());
        assert!(warning("markup-not-assembled").stops_a_check());
        assert!(warning("module-unread").stops_a_check());
        assert!(!warning(crate::reason::FALLBACK_UNUSED).stops_a_check());
        assert!(!warning("text-kept-elsewhere").stops_a_check());
        assert!(!warning("message-repeated").stops_a_check());
    }

    #[test]
    fn a_blocked_analysis_lists_each_kind_under_its_heading() {
        let failure = IdentityFailure::Blocked(
            vec![
                Blocking {
                    place: place(3, 7, "'Hi'"),
                    reason: "code-a".to_owned(),
                    explained: Some(explained("It is a.")),
                },
                Blocking {
                    place: place(8, 7, "'Bye'"),
                    reason: "code-a".to_owned(),
                    explained: Some(explained("It is a.")),
                },
            ],
            vec![Warning {
                place: place(4, 3, "'b'"),
                reason: "code-b".to_owned(),
                explained: Some(explained("It is b.")),
            }],
            Box::default(),
        );
        assert_eq!(
            failure.to_string(),
            concat!(
                "the sources have 2 blocking diagnostic(s):\n",
                "  code-a: It is a.\n",
                "  fix: Fix it.\n",
                "    src/app.ts:3:7  'Hi'\n",
                "    src/app.ts:8:7  'Bye'\n",
                "warning: the project also has 1 warning(s):\n",
                "  code-b: It is b.\n",
                "  fix: Fix it.\n",
                "    src/app.ts:4:3  'b'",
            )
        );
        let unwarned = IdentityFailure::Blocked(vec![], vec![], Box::default());
        assert_eq!(
            unwarned.to_string(),
            "the sources have 0 blocking diagnostic(s):"
        );
    }

    #[test]
    fn every_unestablished_identity_names_its_place_and_reason() {
        let failure = IdentityFailure::Unresolved(
            vec![
                Unestablished::Declaration(
                    place(3, 7, "'Hi'"),
                    gap_reason(BasisGap::NewUnproven).to_owned(),
                    vec![],
                ),
                Unestablished::Entry(
                    "0123".to_owned(),
                    gap_reason(BasisGap::EditAtBoundary).to_owned(),
                ),
            ],
            Vec::new(),
        );
        let text = failure.to_string();
        assert!(text.starts_with("1 declaration(s) need an ID chosen, so nothing was updated:"));
        assert!(text.contains(
            "src/app.ts:3:7  'Hi'\n    the edit does not show that the declaration is new"
        ));
        assert!(text.contains("0123\n    the edit meets or crosses an end of the declaration"));
    }

    #[test]
    fn a_stopped_declaration_names_each_id_its_edit_replaced() {
        let item = stopped(
            place(3, 7, "intent('Hi {$name}', { name })"),
            vec![candidate("0a1b", "intent('Hi')")],
        );
        assert_eq!(
            item.told(&[], CANDIDATES_SHOWN),
            concat!(
                "src/app.ts:3:7  intent('Hi {$name}', { name })\n",
                "  the edit meets or crosses an end of the declaration, so whether it is the same one is not shown\n",
                "  the edit replaced 0a1b here: intent('Hi')"
            )
        );
    }

    #[test]
    fn without_a_candidate_the_report_offers_a_new_id() {
        let report = reported(&[stopped(place(3, 7, "'Hi'"), vec![])], &[], &[]);
        assert!(!report.contains("To keep"));
        assert!(!report.contains("--continue"));
        assert!(report.starts_with("1 declaration(s) need an ID chosen, so nothing was updated:\n"));
        assert!(report.ends_with(concat!(
            "\nTo give each declaration a new ID, run:\n",
            "  intlify registry confirm --allocate src/app.ts:3:7\n",
            "A new ID starts without translations.\n",
            "Otherwise, undo the edit."
        )));
    }

    #[test]
    fn without_a_stopped_declaration_the_report_says_how_to_settle_the_ids() {
        let report = reported(
            &[Unestablished::Entry("0a1b".to_owned(), "why".to_owned())],
            &[],
            &[],
        );
        assert!(!report.contains("intlify registry confirm"));
        assert!(report.starts_with(
            "1 ID(s) lost their declarations in a way the update cannot settle, so nothing was updated:\n"
        ));
        assert!(report.ends_with("\nUndo the edit, or remove the declaration and update."));
    }

    #[test]
    fn a_moved_candidate_names_where_the_update_removed_it() {
        let item = Unestablished::Declaration(
            place(9, 22, "'Save'"),
            gap_reason(BasisGap::Moved).to_owned(),
            vec![Candidate {
                id: "0a1b".to_owned(),
                text: "'Save'".to_owned(),
                same: true,
                removed: Some(former("src/app.ts:6:22")),
            }],
        );
        assert!(item
            .told(&[], CANDIDATES_SHOWN)
            .ends_with("\n  the update removed 0a1b from src/app.ts:6:22: 'Save'"));
    }

    #[test]
    fn one_candidate_for_each_declaration_gives_the_command_to_run() {
        let report = reported(
            &[
                stopped(place(3, 7, "'a'"), vec![candidate("0a1b", "'a'")]),
                stopped(place(9, 2, "'b'"), vec![candidate("2c3d", "'b'")]),
                Unestablished::Entry("0a1b".to_owned(), "why".to_owned()),
            ],
            &["--profile".to_owned(), "web".to_owned()],
            &[],
        );
        assert!(report.starts_with("2 declaration(s) need an ID chosen, so nothing was updated:\n"));
        assert!(report.contains(concat!(
            "To keep the candidate ID(s), run:\n",
            "  intlify registry confirm --profile web --continue src/app.ts:3:7 --from 0a1b",
            " --continue src/app.ts:9:2 --from 2c3d\n",
            "Keeping an ID keeps its translations: they still apply where the message did not change, and `intlify sync --profile web` asks for the others again.\n",
            "To give each declaration a new ID instead, run:\n",
            "  intlify registry confirm --profile web --allocate src/app.ts:3:7 --allocate src/app.ts:9:2\n",
            "A new ID starts without translations.\n",
            "Otherwise, undo the edit."
        )));
    }

    #[test]
    fn several_candidates_for_a_declaration_ask_for_a_choice_of_each_in_one_command() {
        // No candidate has the text of its declaration.
        let several = || vec![candidate("0a1b", "'a'"), candidate("2c3d", "'b'")];
        let report = reported(
            &[
                stopped(place(3, 7, "'d'"), several()),
                stopped(place(5, 1, "'c'"), vec![]),
                stopped(place(9, 2, "'e'"), several()),
            ],
            &["--config".to_owned(), "a b.json".to_owned()],
            &[],
        );
        assert!(report.contains(concat!(
            "To keep candidate IDs, write one in place of each <ID>, or --allocate <PLACE> for a declaration that keeps none, and run:\n",
            "  intlify registry confirm --config \"a b.json\" --continue src/app.ts:3:7 --from <ID>",
            " --allocate src/app.ts:5:1 --continue src/app.ts:9:2 --from <ID>\n",
            "Keeping an ID keeps its translations: they still apply where the message did not change, and `intlify sync --config \"a b.json\"` asks for the others again.\n",
            "To give each declaration a new ID instead, run:\n",
            "  intlify registry confirm --config \"a b.json\" --allocate src/app.ts:3:7 --allocate src/app.ts:5:1 --allocate src/app.ts:9:2\n",
            "A new ID starts without translations.\n",
        )), "{report}");
    }

    /// The commands of a report of an update that stopped at `items`.
    fn commands_for(items: &[Unestablished]) -> Vec<String> {
        settlement(items, &[], &[])
            .unwrap()
            .into_iter()
            .filter_map(|step| match step {
                Settle::Keep { command, .. }
                | Settle::Choose { command, .. }
                | Settle::Allocate { command, .. } => Some(command[3..].join(" ")),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn of_several_candidates_the_command_takes_the_one_with_the_same_text() {
        let several = || vec![candidate("0a1b", "'a'"), candidate("2c3d", "\"b\"")];
        let items = [
            stopped(place(3, 7, "'b'"), several()),
            stopped(place(9, 2, "'a'"), several()),
        ];
        assert_eq!(
            commands_for(&items)[0],
            "--continue src/app.ts:3:7 --from 2c3d --continue src/app.ts:9:2 --from 0a1b"
        );
        let report = reported(&items, &[], &[]);
        assert!(
            report.contains(
                "\nTo keep the candidate ID(s) (where there are several, the one with the same text, or else the only one left), run:\n"
            ),
            "{report}"
        );
    }

    #[test]
    fn only_the_candidates_as_likely_as_another_are_left_to_choose() {
        let same = || vec![candidate("0a1b", "'a'"), candidate("2c3d", "'a'")];
        assert_eq!(
            commands_for(&[
                stopped(place(3, 7, "'a'"), same()),
                stopped(
                    place(5, 1, "'b'"),
                    vec![candidate("4e5f", "'b'"), candidate("0a1b", "'a'")]
                ),
                stopped(place(9, 2, "'a'"), same()),
            ])[0],
            "--continue src/app.ts:3:7 --from <ID> --continue src/app.ts:5:1 --from 4e5f --continue src/app.ts:9:2 --from <ID>"
        );
    }

    #[test]
    fn an_id_goes_to_the_declaration_that_has_its_text() {
        // The first has it alone, but its text is the second's.
        assert_eq!(
            commands_for(&[
                stopped(place(3, 7, "'c'"), vec![candidate("0a1b", "'a'")]),
                stopped(
                    place(9, 2, "'a'"),
                    vec![candidate("0a1b", "'a'"), candidate("2c3d", "'b'")]
                ),
            ])[0],
            "--allocate src/app.ts:3:7 --continue src/app.ts:9:2 --from 0a1b"
        );
    }

    #[test]
    fn a_declaration_whose_text_no_candidate_has_takes_the_only_one_left() {
        let both = || vec![candidate("0a1b", "'a'"), candidate("2c3d", "'b'")];
        let items = [
            stopped(place(3, 7, "'c'"), both()),
            stopped(place(9, 2, "'a'"), both()),
        ];
        assert_eq!(
            commands_for(&items)[0],
            "--continue src/app.ts:3:7 --from 2c3d --continue src/app.ts:9:2 --from 0a1b"
        );
    }

    #[test]
    fn an_id_two_declarations_would_keep_is_left_to_choose() {
        // Neither has its text, and the third takes the other from one of them.
        assert_eq!(
            commands_for(&[
                stopped(place(3, 7, "'c'"), vec![candidate("0a1b", "'a'")]),
                stopped(
                    place(5, 1, "'d'"),
                    vec![candidate("0a1b", "'a'"), candidate("2c3d", "'b'")]
                ),
                stopped(place(9, 2, "'b'"), vec![candidate("2c3d", "'b'")]),
            ])[0],
            "--continue src/app.ts:3:7 --from <ID> --continue src/app.ts:5:1 --from <ID> --continue src/app.ts:9:2 --from 2c3d"
        );
    }

    #[test]
    fn a_declaration_without_a_candidate_takes_a_new_id_in_the_command_that_keeps_the_others() {
        let report = reported(
            &[
                stopped(place(3, 7, "'a'"), vec![candidate("0a1b", "'a'")]),
                stopped(place(9, 2, "'b'"), vec![]),
            ],
            &[],
            &[],
        );
        assert!(report.contains(concat!(
            "To keep the candidate ID(s) and give the other declarations new IDs, run:\n",
            "  intlify registry confirm --continue src/app.ts:3:7 --from 0a1b",
            " --allocate src/app.ts:9:2\n"
        )));
    }

    #[test]
    fn a_refused_choice_is_left_out_of_the_suggested_commands() {
        let choice = |place: &str, kind| Choice {
            place: place.to_owned(),
            kind,
            reason: None,
        };
        let report = reported(
            &[
                stopped(place(3, 7, "'a'"), vec![candidate("0a1b", "'a'")]),
                stopped(place(9, 2, "'b'"), vec![candidate("2c3d", "'b'")]),
            ],
            &[],
            &[
                choice("src/app.ts:3:7", ChoiceKind::Allocate),
                choice("src/app.ts:5:1", ChoiceKind::Continue("4e5f".to_owned())),
            ],
        );
        assert!(report.contains(
            "The choice for src/app.ts:3:7 was not taken, so the commands below leave it out.\n"
        ));
        assert!(report.contains(concat!(
            "To keep the candidate ID(s), run:\n",
            "  intlify registry confirm --continue src/app.ts:5:1 --from 4e5f",
            " --continue src/app.ts:9:2 --from 2c3d\n"
        )));
        let commands: Vec<&str> = report
            .lines()
            .filter(|line| line.starts_with("  intlify "))
            .collect();
        assert!(
            commands.iter().all(|line| !line.contains("3:7")),
            "{report}"
        );
        // With every stopped declaration refused, the rest is confirmed or
        // the update runs without them.
        let alone = reported(
            &[stopped(place(3, 7, "'a'"), vec![])],
            &["--profile".to_owned(), "web".to_owned()],
            &[choice("src/app.ts:3:7", ChoiceKind::Allocate)],
        );
        assert!(
            alone.contains("To update without it, run:\n  intlify registry update --profile web\n")
        );
        let others = reported(
            &[stopped(place(3, 7, "'a'"), vec![])],
            &[],
            &[
                choice("src/app.ts:3:7", ChoiceKind::Allocate),
                choice("src/app.ts:5:1", ChoiceKind::Allocate),
            ],
        );
        assert!(others.contains(
            "To confirm the other choices, run:\n  intlify registry confirm --allocate src/app.ts:5:1\n"
        ));
    }

    #[test]
    fn a_refused_choice_is_known_by_its_place_in_any_spelling() {
        let stopped_at = Place {
            path: "src/cafe\u{301}.ts".to_owned(),
            ..place(3, 7, "'a'")
        };
        let written = "src/caf\u{e9}.ts:3:7";
        assert_eq!(
            settlement(&[stopped(stopped_at, vec![])], &[], &[allocate(written)]),
            Some(vec![
                Settle::Refused(written.to_owned()),
                Settle::Update(["intlify", "registry", "update"].map(str::to_owned).into()),
            ])
        );
    }

    #[test]
    fn more_choices_than_one_update_confirms_ask_for_a_part_of_the_change_first() {
        let items: Vec<Unestablished> = (1..=CONFIRMATIONS + 1)
            .map(|line| stopped(place(line, 1, "'a'"), vec![]))
            .collect();
        let report = reported(&items, &["--profile".to_owned(), "app".to_owned()], &[]);
        assert!(
            report.ends_with(concat!(
                "Choosing for each takes 257 choices, more than the 256 one update confirms. ",
                "Put part of the change back as it was, run this, and bring that part in again after it:\n",
                "  intlify registry update --profile app\n",
                "Otherwise, undo the edit."
            )),
            "{report}"
        );
        // As many as it confirms still give the command.
        let fits = reported(&items[1..], &[], &[]);
        assert!(fits.contains("To give each declaration a new ID, run:"));
    }

    #[test]
    fn a_stopped_update_shows_a_few_and_says_what_names_the_others() {
        let items: Vec<Unestablished> = (1..=SHOWN + 2)
            .map(|line| stopped(place(line, 1, "'a'"), vec![]))
            .collect();
        let options = ["--profile".to_owned(), "app".to_owned()];
        let report = reported(&items, &options, &[]);
        assert!(report.contains("\n  src/app.ts:5:1  'a'\n"), "{report}");
        assert!(!report.contains("\n  src/app.ts:6:1  'a'\n"), "{report}");
        assert!(
            report.contains(
                "\n  and 2 more, which `intlify registry update --profile app --json` names\n"
            ),
            "{report}"
        );
        // The command that settles them names each all the same.
        assert!(report.contains(" --allocate src/app.ts:7:1\n"), "{report}");
        let few = reported(&items[2..], &options, &[]);
        assert!(!few.contains(" more, which"), "{few}");
    }

    #[test]
    fn a_candidate_two_declarations_share_asks_for_a_choice() {
        let report = reported(
            &[
                stopped(place(3, 7, "'a'"), vec![candidate("0a1b", "'a'")]),
                stopped(place(4, 7, "'a'"), vec![candidate("0a1b", "'a'")]),
            ],
            &[],
            &[],
        );
        // One of the two keeps it at most, and the other takes a new ID.
        assert!(report.contains(concat!(
            "or --allocate <PLACE> for a declaration that keeps none, and run:\n",
            "  intlify registry confirm --continue src/app.ts:3:7 --from <ID> --continue src/app.ts:4:7 --from <ID>\n",
        )));
    }

    #[test]
    fn the_suggested_command_is_given_the_options_first() {
        let options = ["--config".to_owned(), "conf/intlify.config.json".to_owned()];
        let report = reported(
            &[stopped(place(3, 7, "'a'"), vec![candidate("0a1b", "'a'")])],
            &options,
            &[],
        );
        assert!(report.contains(
            "  intlify registry confirm --config conf/intlify.config.json --continue src/app.ts:3:7 --from 0a1b\n"
        ));
    }

    #[test]
    fn a_stopped_update_reports_the_command_with_the_options() {
        let failure = IdentityFailure::Unresolved(
            vec![stopped(place(3, 7, "'a'"), vec![candidate("0a1b", "'a'")])],
            Vec::new(),
        );
        let options = ["--profile".to_owned(), "web".to_owned()];
        assert!(failure.report(&options).contains(
            "  intlify registry confirm --profile web --continue src/app.ts:3:7 --from 0a1b\n"
        ));
    }

    #[test]
    fn another_failure_reports_itself() {
        let failure = IdentityFailure::Choice(ChoiceFailure::NoEntry("0a1b".to_owned()));
        let options = ["--profile".to_owned(), "web".to_owned()];
        assert_eq!(failure.report(&options), failure.to_string());
    }

    #[test]
    fn a_configuration_is_named_by_its_absolute_path() {
        let options = options_from_anywhere(Path::new("conf/intlify.config.json"), None);
        assert_eq!(options.len(), 2);
        assert_eq!(options[0], "--config");
        let config = Path::new(&options[1]);
        assert!(config.is_absolute(), "{}", config.display());
        assert!(config.ends_with("conf/intlify.config.json"));
    }

    #[test]
    fn a_named_profile_follows_the_configuration() {
        let options = options_from_anywhere(Path::new("intlify.config.json"), Some("web-app"));
        assert_eq!(options[2..], ["--profile", "web-app"]);
    }

    #[test]
    fn a_command_names_the_configuration_only_where_it_would_not_find_it() {
        let options = |config: &str, profile: Option<&str>| {
            options_from(Path::new("/work"), Path::new(config), profile)
        };
        assert!(options("/work/intlify.config.json", None).is_empty());
        assert_eq!(options("/work/web.json", None), ["--config", "web.json"]);
        assert_eq!(
            options("/work/my app/intlify.config.json", Some("web")),
            ["--config", "my app/intlify.config.json", "--profile", "web"]
        );
        assert_eq!(
            options("/other/intlify.config.json", None),
            ["--config", "/other/intlify.config.json"]
        );
        assert_eq!(
            options("/work/intlify.config.json", Some("-web")),
            ["--profile=-web"]
        );
    }

    #[test]
    fn too_much_changed_names_the_update_with_the_options_it_was_given() {
        let failure = IdentityFailure::TooMuchChanged(None);
        assert!(failure
            .to_string()
            .contains(", run `intlify registry update`, and bring"));
        assert!(failure
            .report(&["--config".to_owned(), "web.json".to_owned()])
            .contains(", run `intlify registry update --config web.json`, and bring"));
    }

    #[test]
    fn too_much_changed_names_the_unit_the_most_of_it_is_in() {
        let said = |unit: &str, places, recorded| {
            let most = MostChanged {
                unit: unit.to_owned(),
                places,
                recorded,
            };
            IdentityFailure::TooMuchChanged(Some(most)).to_string()
        };
        let many = said("src/app.ts", 400, None);
        assert!(
            many.starts_with("too much changed since the last update for one update to record, the most of it in src/app.ts, where 400 places changed, so nothing was updated; "),
            "{many}"
        );
        let some = said("src/app.ts", 400, Some(327));
        assert!(
            some.contains(" in src/app.ts, where 400 places changed, of which one update records 327 at most, so nothing was updated; "),
            "{some}"
        );
        let one = said("src/a\nb.ts", 1, None);
        assert!(
            one.contains(" in src/a\\nb.ts, where 1 place changed, so "),
            "{one}"
        );
        assert!(IdentityFailure::TooMuchChanged(None)
            .to_string()
            .starts_with("too much changed since the last update for one update to record, so nothing was updated; "));
    }

    /// Where the most of what an update records of the project's sources is.
    fn most_of(config: &ProjectConfig) -> Option<MostChanged> {
        let kept = read_kept(&state_dir(&config.root)).unwrap();
        let context = analysis::context_for(config).unwrap();
        let survey = capture_and_analyze(config, &context).unwrap();
        let (edits, _) = edits_from_kept(&kept, &survey.units).unwrap();
        let base = restored(&context, &kept).unwrap().registry;
        let inventory = survey.analysis.inventory.inventory();
        most_changed(&edits, &base, inventory, &Places::new(&survey.units))
    }

    /// A project of two units with four messages each, `a.ts` and `b.ts`,
    /// whose registry is current.
    fn project_of_two() -> (tempfile::TempDir, ProjectConfig) {
        let (dir, config) = project_from("");
        for name in ["a.ts", "b.ts"] {
            std::fs::write(dir.path().join("src").join(name), lines_of(4)).unwrap();
        }
        update(&config).unwrap();
        (dir, config)
    }

    /// Put a space more into the declaration of each of `messages`, in the
    /// unit of [`project_of_two`] called `name`.
    fn space_out(dir: &Path, name: &str, messages: &[usize]) {
        let path = dir.join("src").join(name);
        let source = std::fs::read_to_string(&path).unwrap();
        let spaced = messages.iter().fold(source, |source, index| {
            source.replace(&format!("const m{index} "), &format!("const m{index}  "))
        });
        std::fs::write(path, spaced).unwrap();
    }

    /// A module whose one message, `length` characters of text, starts at
    /// `start`, where other modules say other things.
    fn message_at(start: usize, length: usize) -> String {
        let head = "import { intent } from 'intlify'\nexport const all = () => intent(";
        let above = "-".repeat(start - head.len() - "//\n".len());
        format!("//{above}\n{head}'{}')\n", "a".repeat(length))
    }

    fn most_in(unit: &str, places: usize) -> MostChanged {
        MostChanged {
            unit: unit.to_owned(),
            places,
            recorded: None,
        }
    }

    #[test]
    fn the_most_of_a_change_is_in_the_unit_with_most_changed_places() {
        let (dir, config) = project_of_two();
        assert_eq!(most_of(&config), None);
        space_out(dir.path(), "a.ts", &[1, 3]);
        assert_eq!(most_of(&config), Some(most_in("src/a.ts", 2)));
        // Of two with as much, the first is named.
        space_out(dir.path(), "b.ts", &[0, 2]);
        assert_eq!(most_of(&config), Some(most_in("src/a.ts", 2)));
        space_out(dir.path(), "b.ts", &[1]);
        assert_eq!(most_of(&config), Some(most_in("src/b.ts", 3)));
    }

    #[test]
    fn the_most_of_a_change_is_not_where_new_messages_are() {
        let (dir, config) = project_of_two();
        space_out(dir.path(), "a.ts", &[1, 3]);
        // Each is given an ID, which records nothing of what changed.
        std::fs::write(dir.path().join("src/new.ts"), lines_of(40)).unwrap();
        assert_eq!(most_of(&config), Some(most_in("src/a.ts", 2)));
    }

    #[test]
    fn the_most_of_a_change_is_not_where_the_messages_are_gone() {
        let (dir, config) = project_of_two();
        space_out(dir.path(), "a.ts", &[1]);
        std::fs::write(dir.path().join("src/b.ts"), "1\n".repeat(40)).unwrap();
        assert_eq!(most_of(&config), Some(most_in("src/a.ts", 1)));
    }

    #[test]
    fn the_most_of_a_change_is_where_what_was_written_is_long() {
        let (dir, config) = project_of_two();
        space_out(dir.path(), "a.ts", &[0, 1, 2, 3]);
        let data = format!("export const data = [{}]\n", "1, ".repeat(4000));
        std::fs::write(dir.path().join("src/b.ts"), lines_of(4) + &data).unwrap();
        assert_eq!(most_of(&config), Some(most_in("src/b.ts", 1)));
    }

    #[test]
    fn the_most_of_a_change_is_where_many_messages_record_it() {
        let (dir, config) = project_of_two();
        std::fs::write(dir.path().join("src/many.ts"), lines_of(40)).unwrap();
        update(&config).unwrap();
        space_out(dir.path(), "a.ts", &[1, 3]);
        space_out(dir.path(), "many.ts", &[1]);
        assert_eq!(most_of(&config), Some(most_in("src/many.ts", 1)));
    }

    #[test]
    fn the_most_of_a_change_is_where_most_texts_have_other_quotes() {
        let (dir, config) = project_of_two();
        let path = dir.path().join("src/a.ts");
        let source = std::fs::read_to_string(&path).unwrap();
        std::fs::write(path, source.replace('\'', "\"")).unwrap();
        space_out(dir.path(), "b.ts", &[0, 1, 2]);
        // One of the places is the import.
        assert_eq!(most_of(&config), Some(most_in("src/a.ts", 5)));
    }

    #[test]
    fn the_most_of_a_change_is_not_where_texts_are_messages_no_more() {
        let (dir, config) = project_of_two();
        let path = dir.path().join("src/a.ts");
        let source = std::fs::read_to_string(&path).unwrap();
        let no_more = |source: &str| source.replace("intent('", "String('");
        space_out(dir.path(), "b.ts", &[0, 1]);
        // What is still declared is before those that are not, or after them.
        let (first, rest) = source.split_once("const m1 ").unwrap();
        std::fs::write(&path, format!("{first}const m1 {}", no_more(rest))).unwrap();
        assert_eq!(most_of(&config), Some(most_in("src/b.ts", 2)));
        let (rest, last) = source.split_once("const m3 ").unwrap();
        std::fs::write(&path, format!("{}const m3 {last}", no_more(rest))).unwrap();
        assert_eq!(most_of(&config), Some(most_in("src/b.ts", 2)));
    }

    #[test]
    fn the_most_of_a_change_is_told_by_the_messages_of_each_unit_alone() {
        let (dir, config) = project_of_two();
        // One message is where all of those of both units are in theirs, and
        // the messages of the last are past that.
        let far = format!("//{}\n{}", "-".repeat(1000), lines_of(4));
        for (name, source) in [("long.ts", message_at(70, 800)), ("far.ts", far)] {
            std::fs::write(dir.path().join("src").join(name), source).unwrap();
        }
        update(&config).unwrap();
        space_out(dir.path(), "far.ts", &[1]);
        let path = dir.path().join("src/long.ts");
        let source = std::fs::read_to_string(&path).unwrap();
        std::fs::write(path, source + "export const end = 1\n").unwrap();
        assert_eq!(most_of(&config), Some(most_in("src/far.ts", 1)));
    }

    #[test]
    fn a_change_that_no_message_records_is_the_most_of_nothing() {
        let (dir, config) = project_of_two();
        std::fs::write(dir.path().join("src/b.ts"), "1\n".repeat(40)).unwrap();
        assert_eq!(most_of(&config), None);
    }

    #[test]
    fn the_most_of_a_change_is_not_where_retired_messages_were() {
        let (dir, config) = project_of_two();
        // The unit is as it was, and each of its messages has a new ID.
        for source in ["1\n".to_owned(), lines_of(4)] {
            std::fs::write(dir.path().join("src/b.ts"), source).unwrap();
            update(&config).unwrap();
        }
        space_out(dir.path(), "a.ts", &[1, 3]);
        space_out(dir.path(), "b.ts", &[1]);
        assert_eq!(most_of(&config), Some(most_in("src/a.ts", 2)));
    }

    #[test]
    fn a_word_a_shell_would_split_is_quoted() {
        assert_eq!(shell_word("src/my app.ts:1:2"), r#""src/my app.ts:1:2""#);
        assert_eq!(shell_word("src/[id].ts:1:2"), r#""src/[id].ts:1:2""#);
        assert_eq!(shell_word("src/a,b.ts:1:2"), r#""src/a,b.ts:1:2""#);
        assert_eq!(shell_word("it's"), r#""it's""#);
        assert_eq!(shell_word(r"C:\my app\a.json"), r#""C:\my app\a.json""#);
        assert_eq!(shell_word(""), r#""""#);
    }

    #[test]
    fn a_word_a_shell_would_change_within_double_quotes_is_in_single_ones() {
        assert_eq!(shell_word("src/$id.ts:1:2"), "'src/$id.ts:1:2'");
        assert_eq!(shell_word("src/`a`.ts"), "'src/`a`.ts'");
        assert_eq!(shell_word("src/now!.ts"), "'src/now!.ts'");
        assert_eq!(shell_word(r#"say "it""#), r#"'say "it"'"#);
        assert_eq!(shell_word(r"\\host\apps"), r"'\\host\apps'");
        assert_eq!(shell_word(r"C:\apps\"), r"'C:\apps\'");
        assert_eq!(shell_word("a\\\nb"), "'a\\\nb'");
    }

    #[test]
    fn each_character_a_shell_reads_by_itself_is_quoted() {
        for c in " \n\r\t,;&|<>()[]{}*?~#^".chars() {
            assert_eq!(shell_word(&format!("a{c}b")), format!("\"a{c}b\""));
        }
    }

    #[test]
    fn a_word_neither_quotes_do_for_is_in_both() {
        let word = |word| shell_word(word).into_owned();
        assert_eq!(word("src/it's!.ts:1:2"), r#"src/it"'"'s!.ts:1:2'"#);
        assert_eq!(word("src/a'$''.ts"), r#"src/a"'"'$'"''"'.ts'"#);
        assert_eq!(word("'$"), r#""'"'$'"#);
    }

    #[test]
    fn curved_quotes_end_a_text_as_straight_ones_do() {
        assert_eq!(shell_word("src/what’s.ts"), "\"src/what’s.ts\"");
        assert_eq!(shell_word("src/“a”.ts"), "'src/“a”.ts'");
        assert_eq!(shell_word("src/what’s “a”.ts"), r#"src/what"’"'s “a”.ts'"#);
        for quote in ['\'', '‘', '’', '‚', '‛'] {
            let quoted = shell_word(&format!("a{quote}b$")).into_owned();
            assert_eq!(quoted, format!("a\"{quote}\"'b$'"));
        }
        for quote in ['"', '“', '”', '„'] {
            assert_eq!(shell_word(&format!("a{quote}b")), format!("'a{quote}b'"));
        }
    }

    #[test]
    fn a_plain_word_is_left_as_it_is() {
        assert_eq!(shell_word("src/app-1.ts:3:7"), "src/app-1.ts:3:7");
        assert_eq!(shell_word("a/@b/c+d=e%.ts"), "a/@b/c+d=e%.ts");
    }

    #[test]
    fn a_word_that_starts_with_what_a_shell_reads_there_is_quoted() {
        assert_eq!(shell_word("@app/page.ts:1:2"), r#""@app/page.ts:1:2""#);
        assert_eq!(shell_word("=app.ts"), r#""=app.ts""#);
    }

    /// The words the shell of this system reads in `line`.
    #[cfg(unix)]
    fn read_by_the_shell(line: &str) -> Vec<String> {
        let read = std::process::Command::new("sh")
            .args(["-c", &format!("printf '%s\\0' {line}")])
            .output()
            .unwrap();
        let read = String::from_utf8(read.stdout).unwrap();
        read.split_terminator('\0').map(str::to_owned).collect()
    }

    /// The words the shell of this system reads in `line`. It writes each as
    /// the numbers of its characters, which are the same in every encoding.
    #[cfg(windows)]
    fn read_by_the_shell(line: &str) -> Vec<String> {
        let numbers = "($word.ToCharArray() | ForEach-Object { [int]$_ }) -join ' '";
        let told = format!("function told {{ foreach ($word in $args) {{ {numbers} }} }}");
        let read = std::process::Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command"])
            .arg(format!("{told}; told {line}"))
            .output()
            .unwrap();
        let read = String::from_utf8(read.stdout).unwrap();
        let character = |number: &str| char::from_u32(number.parse().unwrap()).unwrap();
        read.lines()
            .map(|word| word.split(' ').map(character).collect())
            .collect()
    }

    #[test]
    fn a_shell_reads_each_word_as_it_was() {
        let words = [
            "src/app.ts:3:7",
            "src/my app.ts",
            "src/routes/[id].ts",
            "src/(a)/{b}.ts",
            "src/a,b;c&d|e.ts",
            "src/#a~b*c?.ts",
            "src/$id.ts",
            "src/`a`.ts",
            "src/now!.ts",
            "src/it's.ts",
            "src/it's!.ts",
            "src/a'$''.ts",
            "src/what’s.ts",
            "src/“a”.ts",
            "src/what’s “a”.ts",
            "@app/page.ts",
            "=app.ts",
            r"C:\my app\a.json",
            "in \\\n two lines",
        ];
        let line = words.map(shell_word).join(" ");
        assert_eq!(read_by_the_shell(&line), words, "{line}");
    }

    #[test]
    fn a_choice_that_does_not_fit_says_which_part() {
        for (failure, text) in [
            (
                ChoiceFailure::NoDeclaration("src/app.ts:9:1".to_owned()),
                "no declaration is at src/app.ts:9:1",
            ),
            (
                ChoiceFailure::NoEntry("0a1b".to_owned()),
                "the registry keeps no ID 0a1b",
            ),
            (
                ChoiceFailure::Retired("0a1b".to_owned()),
                "0a1b is retired; give it back with --restore",
            ),
            (
                ChoiceFailure::Active("0a1b".to_owned()),
                "0a1b is active; keep it with --continue",
            ),
            (
                ChoiceFailure::Repeated("0a1b".to_owned()),
                "0a1b is named by two choices",
            ),
            (
                ChoiceFailure::TooMany(300),
                "300 choices are named, more than the 256 one update confirms",
            ),
        ] {
            assert_eq!(
                IdentityFailure::Choice(failure).to_string(),
                format!("{text}, so nothing was updated")
            );
        }
    }

    #[test]
    fn what_a_choice_names_is_said_back_by_its_two_ends() {
        let ends = ["a".repeat(LINE / 4), "b".repeat(LINE / 4)];
        let given = ends.join(&"-".repeat(LINE));
        for refused in [
            ChoiceFailure::NoDeclaration(given.clone()),
            ChoiceFailure::NoEntry(given.clone()),
            ChoiceFailure::Repeated(given),
        ] {
            let said = refused.to_string();
            assert!(said.contains(&ends.join("…")), "{said}");
        }
    }

    const APP: &str = concat!(
        "import { intent } from 'intlify'\n",
        "\n",
        "export function render(): void {\n",
        "  const save = document.querySelector('#save')!\n",
        "  const heading = document.querySelector('#heading')!\n",
        "  save.textContent = 'Save'\n",
        "  heading.textContent = intent('Welcome')\n",
        "  const draft = document.querySelector('#draft')!\n",
        "  draft.textContent = 'Draft'\n",
        "}\n",
    );

    /// A project whose registry is current, and the ID of each declaration
    /// by its text.
    fn project() -> (tempfile::TempDir, ProjectConfig, BTreeMap<String, String>) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("intlify.config.json"), CONFIG).unwrap();
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::write(dir.path().join("src/app.ts"), APP).unwrap();
        let config =
            crate::config::read_config(&dir.path().join("intlify.config.json"), None).unwrap();
        init(&config).unwrap();
        let UpdateReport::Updated(changes) = update(&config).unwrap() else {
            panic!("the first update allocates");
        };
        let ids = changes
            .allocated
            .into_iter()
            .map(|(id, place)| (place.text, id))
            .collect();
        (dir, config, ids)
    }

    /// The IDs an update retired.
    fn retired(changes: &Changes) -> Vec<&str> {
        changes.retired.iter().map(|one| one.id.as_str()).collect()
    }

    #[test]
    fn init_makes_a_registry_where_there_is_none_and_writes_over_nothing() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("intlify.config.json"), CONFIG).unwrap();
        let config =
            crate::config::read_config(&dir.path().join("intlify.config.json"), None).unwrap();
        let registry = dir.path().join(STATE_DIR);
        // What a run that was stopped left is in nothing's way.
        std::fs::create_dir_all(registry.join("pending/artifacts")).unwrap();
        std::fs::write(registry.join("pending/artifacts/registry.json"), "{").unwrap();
        init(&config).unwrap();
        assert!(!registry.join("pending").exists());
        // A registry that is there stays as it is.
        let pointer = std::fs::read(registry.join("current.json")).unwrap();
        let failure = init(&config).unwrap_err();
        assert!(
            matches!(&failure, IdentityFailure::AlreadyInitialized(at) if at == &registry),
            "{failure:?}"
        );
        assert_eq!(
            std::fs::read(registry.join("current.json")).unwrap(),
            pointer
        );
        // A directory that holds something else is named as unreadable, and
        // left as it is.
        std::fs::remove_dir_all(&registry).unwrap();
        std::fs::create_dir_all(&registry).unwrap();
        std::fs::write(registry.join("stray"), "").unwrap();
        let failure = init(&config).unwrap_err();
        assert!(
            matches!(
                &failure,
                IdentityFailure::State(StateFailure::Unreadable(..))
            ),
            "{failure:?}"
        );
        assert!(registry.join("stray").is_file());
        // What holds the registry, when it is not a directory, is named.
        std::fs::remove_dir_all(dir.path().join(".intlify")).unwrap();
        std::fs::write(dir.path().join(".intlify"), "").unwrap();
        let failure = init(&config).unwrap_err();
        assert!(
            matches!(&failure, IdentityFailure::Unsaved(StateFailure::Io(at, _)) if at == &dir.path().join(".intlify")),
            "{failure:?}"
        );
        assert!(dir.path().join(".intlify").is_file());
    }

    #[test]
    fn init_tells_what_is_in_the_place_of_a_registry() {
        for place in ["", "/artifacts", "/sources"] {
            let (dir, config, _) = project();
            std::fs::remove_dir_all(dir.path().join(STATE_DIR)).unwrap();
            let at = dir.path().join(format!("{STATE_DIR}{place}"));
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(&at, "").unwrap();
            assert_eq!(
                init(&config),
                Err(IdentityFailure::State(StateFailure::Unreadable(
                    at.clone(),
                    "not a directory"
                )))
            );
            assert!(at.is_file(), "{}", at.display());
        }
    }

    /// As Git has it open while it looks for changes.
    #[test]
    #[cfg(windows)]
    fn a_registry_another_program_has_open_for_a_moment_is_updated_after_it() {
        use std::os::windows::fs::OpenOptionsExt as _;
        let (dir, config) = project_of(1);
        std::fs::write(dir.path().join("src/app.ts"), lines_of(2)).unwrap();
        let current = dir.path().join(STATE_DIR).join("current.json");
        let open = std::fs::File::options()
            .read(true)
            .share_mode(0)
            .open(current)
            .unwrap();
        std::thread::scope(|scope| {
            let updated = scope.spawn(|| update(&config).is_ok());
            std::thread::sleep(std::time::Duration::from_millis(50));
            drop(open);
            assert!(updated.join().unwrap());
        });
    }

    #[test]
    #[cfg(unix)]
    fn a_registry_that_cannot_be_written_is_named_as_one_that_was_not() {
        use std::os::unix::fs::PermissionsExt as _;
        let allow = |path: &Path, mode: u32| {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
        };
        let refused = |failure: IdentityFailure| {
            matches!(
                failure,
                IdentityFailure::Unsaved(StateFailure::Io(_, io::ErrorKind::PermissionDenied))
            )
        };
        let (dir, config) = project_of(1);
        let registry = dir.path().join(STATE_DIR);
        std::fs::write(dir.path().join("src/app.ts"), lines_of(2)).unwrap();
        allow(&registry, 0o500);
        let failure = update(&config).unwrap_err();
        allow(&registry, 0o700);
        assert!(refused(failure));
        std::fs::remove_dir_all(&registry).unwrap();
        let holder = registry.parent().unwrap();
        allow(holder, 0o500);
        let failure = init(&config).unwrap_err();
        allow(holder, 0o700);
        assert!(refused(failure));
    }

    #[test]
    fn an_update_that_changes_nothing_removes_what_a_stopped_one_left() {
        let (dir, config, _) = project();
        let pending = dir.path().join(STATE_DIR).join("pending");
        std::fs::create_dir(&pending).unwrap();
        std::fs::write(pending.join("update.json"), "{").unwrap();
        assert!(matches!(update(&config), Ok(UpdateReport::Unchanged)));
        assert!(!pending.exists());
    }

    /// A unit that holds `count` messages, one on a line.
    fn lines_of(count: usize) -> String {
        let mut source = "import { intent } from 'intlify'\n".to_owned();
        for index in 0..count {
            let _ = writeln!(source, "export const m{index} = () => intent('M{index}')");
        }
        source
    }

    /// A project of one unit that holds `count` messages, one on a line,
    /// whose registry is current.
    fn project_of(count: usize) -> (tempfile::TempDir, ProjectConfig) {
        project_from(&lines_of(count))
    }

    /// A project of one unit, `source`, whose registry is current.
    fn project_from(source: &str) -> (tempfile::TempDir, ProjectConfig) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("intlify.config.json"), CONFIG).unwrap();
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::write(dir.path().join("src/app.ts"), source).unwrap();
        let config =
            crate::config::read_config(&dir.path().join("intlify.config.json"), None).unwrap();
        init(&config).unwrap();
        update(&config).unwrap();
        (dir, config)
    }

    /// The ID of the message that is the last one in the source it is kept with.
    fn declared_last(config: &ProjectConfig) -> String {
        let kept = read_kept(&state_dir(&config.root)).unwrap();
        let context = analysis::context_for(config).unwrap();
        let registry = restored(&context, &kept).unwrap().registry;
        let entries = registry.snapshot().entries().iter();
        let last = entries.max_by_key(|entry| entry.declaration().range().start());
        last.unwrap().intent_id().value().as_str().to_owned()
    }

    #[test]
    fn a_line_at_the_top_of_a_unit_of_many_messages_moves_each_of_them() {
        let (dir, config) = project_of(300);
        edit(dir.path(), "import {", "// About the messages.\nimport {");
        let Ok(UpdateReport::Updated(changes)) = update(&config) else {
            panic!("each message keeps its ID");
        };
        assert_eq!(changes.kept, 300);
        assert!(changes.continued.is_empty() && changes.allocated.is_empty());
        assert!(changes.retired.is_empty());
        // What was kept is read again.
        assert_eq!(update(&config), Ok(UpdateReport::Unchanged));
    }

    /// That more changed than one update records, in the one unit of
    /// [`project_of`].
    fn all_in_the_app(places: usize) -> IdentityFailure {
        IdentityFailure::TooMuchChanged(Some(most_in("src/app.ts", places)))
    }

    #[test]
    fn an_update_that_could_not_be_read_again_is_not_written() {
        let (dir, config) = project_of(2);
        let pointer = dir.path().join(STATE_DIR).join("current.json");
        let kept = std::fs::read(&pointer).unwrap();
        // JSON writes each of these characters as six, which makes the text
        // longer than one string of what is kept may be.
        let line = format!("// {}\nimport {{", "\u{1}".repeat(1_500_000));
        edit(dir.path(), "import {", &line);
        assert_eq!(update(&config), Err(all_in_the_app(1)));
        assert_eq!(std::fs::read(&pointer).unwrap(), kept);
    }

    #[test]
    fn a_formatter_may_change_each_line_of_a_file_of_many_messages() {
        // Each of 330 messages records each of 330 changed lines.
        let (dir, config) = project_of(330);
        let path = dir.path().join("src/app.ts");
        let source = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, source.replace("intent('", "intent( '")).unwrap();
        assert!(
            matches!(update(&config), Ok(UpdateReport::Updated(changes)) if changes.kept == 330)
        );
    }

    #[test]
    fn more_places_than_one_update_records_of_a_unit_say_how_many_it_does() {
        // Each of 800 messages would record each of 800 changed lines.
        let (dir, config) = project_of(800);
        let path = dir.path().join("src/app.ts");
        let source = std::fs::read_to_string(&path).unwrap();
        let space = |lines: usize| {
            let spaced = source.replacen("intent('", "intent( '", lines);
            std::fs::write(&path, spaced).unwrap();
        };
        for places in [800, 656] {
            space(places);
            let most = MostChanged {
                recorded: Some(655),
                ..most_in("src/app.ts", places)
            };
            assert_eq!(
                update(&config),
                Err(IdentityFailure::TooMuchChanged(Some(most)))
            );
        }
        // Of so many, each is recorded, and nothing is said of it.
        space(655);
        assert_eq!(most_of(&config), Some(most_in("src/app.ts", 655)));
    }

    #[test]
    fn a_bound_of_what_changed_says_that_too_much_did() {
        for kind in [
            IdentityLimitKind::Decisions,
            IdentityLimitKind::LineageLinks,
            IdentityLimitKind::LineageMembers,
            IdentityLimitKind::SourceEdits,
            IdentityLimitKind::Replacements,
            IdentityLimitKind::ReplacementBytes,
            IdentityLimitKind::Candidates,
            IdentityLimitKind::Diagnostics,
        ] {
            for failure in [
                ReconcileFailure::Limit(kind),
                ReconcileFailure::Evidence(ContinuityFailure::Limit(kind)),
            ] {
                assert_eq!(
                    unplanned(HostFailure::Reconcile(failure), || None),
                    IdentityFailure::TooMuchChanged(None),
                    "{kind:?}"
                );
            }
        }
    }

    #[test]
    fn an_update_too_large_to_write_says_that_too_much_changed() {
        assert_eq!(
            unplanned(HostFailure::Reconcile(ReconcileFailure::Unsealable), || {
                None
            }),
            IdentityFailure::TooMuchChanged(None)
        );
    }

    #[test]
    fn a_refusal_that_a_smaller_change_does_not_help_is_said_as_it_is() {
        for failure in [
            HostFailure::Reconcile(ReconcileFailure::Limit(IdentityLimitKind::Entries)),
            HostFailure::Reconcile(ReconcileFailure::Limit(IdentityLimitKind::HistorySteps)),
            HostFailure::Reconcile(ReconcileFailure::Limit(IdentityLimitKind::Targets)),
            HostFailure::Reconcile(ReconcileFailure::Cancelled),
            HostFailure::HistoryFull,
        ] {
            assert_eq!(
                unplanned(failure.clone(), || None),
                IdentityFailure::Host(failure.clone())
            );
        }
    }

    /// The items an update of `config` stops at.
    fn stopped_at(config: &ProjectConfig) -> Vec<Unestablished> {
        match update(config) {
            Err(IdentityFailure::Unresolved(items, _)) => items,
            other => panic!("the update stops: {other:?}"),
        }
    }

    /// Write the messages of [`project_of`] anew, all in one replacement: in
    /// other quotes, and with a line put in before each `every` of them.
    fn write_anew(dir: &Path, every: usize) {
        let path = dir.join("src/app.ts");
        let source = std::fs::read_to_string(&path).unwrap();
        let mut anew = String::new();
        for (index, line) in source.lines().enumerate() {
            if index % every == 0 {
                anew.push_str("/* put in */\n");
            }
            anew.push_str(&line.replace('\'', "\""));
            anew.push('\n');
        }
        std::fs::write(&path, anew).unwrap();
    }

    #[test]
    fn each_message_of_a_part_written_anew_names_each_id_the_part_had() {
        // So many that their IDs, drawn at random, are not in their order.
        let (dir, config) = project_of(9);
        write_anew(dir.path(), 1);
        let items = stopped_at(&config);
        // The one that says the same first, and the others as they were written.
        for (line, named) in [
            (4, [0, 1, 2, 3, 4, 5, 6, 7, 8]),
            (12, [4, 0, 1, 2, 3, 5, 6, 7, 8]),
            (20, [8, 0, 1, 2, 3, 4, 5, 6, 7]),
        ] {
            let texts: Vec<&str> = candidates_at(&items, line, 32)
                .iter()
                .map(|candidate| candidate.text.as_str())
                .collect();
            assert_eq!(
                texts,
                named.map(|index| format!("'M{index}'")),
                "line {line}"
            );
        }
    }

    #[test]
    fn the_ids_of_a_message_that_was_repeated_are_named_as_it_was_written() {
        // One declaration takes the place of nine, in a line of its own.
        let source = |declared: &str, text: &str| {
            let mut source = format!("import {{ intent, mf2 }} from 'intlify'\n{declared}\n");
            for index in 0..9 {
                let _ = writeln!(source, "export const open{index} = () => intent({text})");
            }
            source
        };
        let (dir, config) = project_from(&source("// Shared.", "'Open'"));
        std::fs::write(
            dir.path().join("src/app.ts"),
            source("const open = mf2`Open`", "open"),
        )
        .unwrap();
        let items = stopped_at(&config);
        let removed: Vec<&str> = candidates_at(&items, 2, 14)
            .iter()
            .filter_map(removed_from)
            .collect();
        assert_eq!(
            removed,
            (3..12)
                .map(|line| format!("src/app.ts:{line}:35"))
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn a_text_names_some_of_many_candidates_and_counts_the_rest() {
        let named = |count: usize, most: usize| {
            let candidates = (0..count).map(|index| candidate(&format!("id{index}"), "'a'"));
            stopped(place(3, 7, "'a'"), candidates.collect())
                .told(&["--profile".to_owned(), "web".to_owned()], most)
        };
        for most in [CANDIDATES_IN_BRIEF, CANDIDATES_SHOWN] {
            let all = named(most, most);
            assert_eq!(all.matches("the edit replaced").count(), most);
            assert!(!all.contains("more"));
            let some = named(most + 2, most);
            assert_eq!(some.matches("the edit replaced").count(), most);
            assert!(
                some.ends_with(
                    "\n  and 2 more, which `intlify registry update --profile web --json` names"
                ),
                "{some}"
            );
        }
    }

    /// How many IDs each declaration of `items` that stopped names.
    fn named_by_each(items: &[Unestablished]) -> Vec<usize> {
        items
            .iter()
            .filter_map(|item| match item {
                Unestablished::Declaration(_, _, candidates) => Some(candidates.len()),
                Unestablished::Entry(..) => None,
            })
            .collect()
    }

    #[test]
    fn a_change_that_one_confirmation_settles_names_the_ids_to_keep() {
        let (dir, config) = project_of(CONFIRMATIONS);
        write_anew(dir.path(), 1);
        assert_eq!(
            named_by_each(&stopped_at(&config)),
            [CONFIRMATIONS; CONFIRMATIONS]
        );
    }

    #[test]
    fn a_change_that_no_one_confirmation_settles_names_no_ids_to_keep() {
        let (dir, config) = project_of(CONFIRMATIONS + 1);
        write_anew(dir.path(), 1);
        assert_eq!(named_by_each(&stopped_at(&config)), [0; CONFIRMATIONS + 1]);
    }

    #[test]
    fn an_update_of_more_replacements_than_the_bound_is_said_as_one_too_large() {
        let (dir, config) = project_of(10);
        let path = dir.path().join("src/app.ts");
        let source = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, source.replace("intent('", "intent( '")).unwrap();
        // Each of ten messages records each of ten changed lines.
        let within = |replacements| {
            let mut limits = host_limits();
            limits.identity.replacements = replacements;
            update_within(&config, UpdateMode::Manual, &[], limits).map(|outcome| outcome.report)
        };
        assert_eq!(within(99), Err(all_in_the_app(10)));
        assert!(matches!(within(100), Ok(UpdateReport::Updated(changes)) if changes.kept == 10));
    }

    /// More lines than one derived edit may carry.
    fn filler() -> String {
        "// filler\n".repeat(5000)
    }

    #[test]
    fn a_unit_without_a_declaration_changed_beyond_one_edit_stops_no_update() {
        let (dir, config, _) = project();
        let main = dir.path().join("src/main.ts");
        std::fs::write(&main, "export const ready = true\n").unwrap();
        // An update that publishes keeps a copy of every unit.
        edit(dir.path(), "'Save'", "'Save now'");
        assert!(matches!(update(&config), Ok(UpdateReport::Updated(_))));
        let copy = copy_of(dir.path(), "src/main.ts");
        assert!(copy.exists());

        std::fs::write(&main, format!("{}export const ready = true\n", filler())).unwrap();
        assert_eq!(update(&config), Ok(UpdateReport::Unchanged));
        // The copy stays the evidence of the update that kept it.
        assert_eq!(
            std::fs::read_to_string(&copy).unwrap(),
            "|export const ready = true\n"
        );
    }

    #[test]
    fn a_unit_with_declarations_changed_beyond_one_edit_leaves_them_to_a_choice() {
        let (dir, config, ids) = project();
        let path = dir.path().join("src/app.ts");
        std::fs::write(&path, format!("{}{APP}", filler())).unwrap();
        let Err(IdentityFailure::Unresolved(items, _)) = update(&config) else {
            panic!("without an edit, nothing establishes the IDs");
        };
        assert!(!items.is_empty());
        let Ok(UpdateReport::Updated(changes)) = confirm(
            &config,
            &[
                keep("src/app.ts:5006:22", &ids["'Save'"]),
                keep("src/app.ts:5007:32", &ids["'Welcome'"]),
                keep("src/app.ts:5009:23", &ids["'Draft'"]),
            ],
        ) else {
            panic!("the choices keep every ID");
        };
        assert_eq!(changes.continued.len(), 3);
        assert!(changes.allocated.is_empty() && changes.retired.is_empty());
    }

    #[test]
    fn an_update_gives_the_notes_after_the_warnings() {
        let (dir, config, _) = project();
        edit(
            dir.path(),
            "  draft.textContent = 'Draft'\n",
            "  draft.textContent = 'Draft'\n  draft.title = 'Draft'\n  const state = 'Not yet'\n",
        );
        let outcome = super::update(&config).unwrap();
        assert!(matches!(outcome.report, UpdateReport::Updated(_)));
        assert_eq!(
            outcome
                .warnings
                .iter()
                .map(|warning| (warning.reason.as_str(), warning.place.location()))
                .collect::<Vec<_>>(),
            [
                ("text-undecided", "src/app.ts:11:17".to_owned()),
                ("message-repeated", "src/app.ts:9:23".to_owned()),
            ]
        );
    }

    #[test]
    fn an_update_gives_the_warnings_of_its_analysis_and_goes_on() {
        let (dir, config, _) = project();
        edit(
            dir.path(),
            "  draft.textContent = 'Draft'\n",
            "  draft.textContent = 'Draft'\n  draft.title = intent('Read the {#b}docs{/b}')\n",
        );
        let outcome = super::update(&config).unwrap();
        assert!(matches!(outcome.report, UpdateReport::Updated(_)));
        assert_eq!(
            outcome.warnings,
            [Warning {
                place: place(10, 24, "'Read the {#b}docs{/b}'"),
                reason: "markup-not-assembled".to_owned(),
                explained: Some(Explained {
                    about: None,
                    meaning: "The message has markup, but it is only formatted to text, so the markup is never shown.".to_owned(),
                    fix: "Assemble the message into nodes with `intentNodes()` from `intlify/dom`, and put them into the element with `replaceChildren()`, or remove the markup.".to_owned(),
                }),
            }]
        );
        // Nothing about it is kept: the next update finds the same.
        assert_eq!(
            super::update(&config).unwrap(),
            UpdateOutcome {
                report: UpdateReport::Unchanged,
                warnings: outcome.warnings,
                deferred: Deferred::default(),
                removed: None,
            }
        );
    }

    fn edit(dir: &Path, from: &str, to: &str) {
        let path = dir.join("src/app.ts");
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text.matches(from).count(), 1, "{from}");
        std::fs::write(path, text.replacen(from, to, 1)).unwrap();
    }

    /// Every file kept under the registry directory, with its bytes.
    fn kept_files(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
        fn walk(dir: &Path, files: &mut Vec<(PathBuf, Vec<u8>)>) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    walk(&path, files);
                } else {
                    let bytes = std::fs::read(&path).unwrap();
                    files.push((path, bytes));
                }
            }
        }
        let mut files = Vec::new();
        walk(&dir.join(STATE_DIR), &mut files);
        files.sort();
        files
    }

    fn kept_update(dir: &Path) -> String {
        std::fs::read_to_string(dir.join(STATE_DIR).join("artifacts/update.json")).unwrap()
    }

    /// The candidates of the stopped declaration at `line` and `column`.
    fn candidates_at(items: &[Unestablished], line: usize, column: usize) -> &[Candidate] {
        items
            .iter()
            .find_map(|item| match item {
                Unestablished::Declaration(place, _, candidates)
                    if (place.line, place.column) == (line, column) =>
                {
                    Some(candidates.as_slice())
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("a stopped declaration at {line}:{column}"))
    }

    #[test]
    fn a_value_that_starts_with_a_dash_follows_its_equals_sign() {
        assert_eq!(
            option_words("--config", "web.json"),
            ["--config", "web.json"]
        );
        assert_eq!(
            option_words("--config", "-web.json"),
            ["--config=-web.json"]
        );
        let options = options_from_anywhere(Path::new("intlify.config.json"), Some("-web"));
        assert_eq!(options[2..], ["--profile=-web"]);
        assert_eq!(
            keep("-app.ts:3:7", "0a1b").options(),
            ["--continue=-app.ts:3:7", "--from", "0a1b"]
        );
        assert_eq!(
            allocate("-app.ts:3:7").options(),
            ["--allocate=-app.ts:3:7"]
        );
        assert_eq!(
            restore("-app.ts:3:7", "0a1b").options(),
            ["--restore=-app.ts:3:7", "--from", "0a1b"]
        );
        let at = |line, column| Place {
            path: "-app.ts".to_owned(),
            ..place(line, column, "'a'")
        };
        let report = reported(
            &[
                stopped(at(3, 7), vec![candidate("0a1b", "'a'")]),
                stopped(at(9, 2), vec![]),
            ],
            &[],
            &[],
        );
        assert!(
            report.contains(concat!(
                "  intlify registry confirm --continue=-app.ts:3:7 --from 0a1b",
                " --allocate=-app.ts:9:2\n"
            )),
            "{report}"
        );
        assert!(
            report.contains(
                "  intlify registry confirm --allocate=-app.ts:3:7 --allocate=-app.ts:9:2\n"
            ),
            "{report}"
        );
        // A place the shell would split is quoted, `=` and all.
        let at = |path: &str, line, column| Place {
            path: path.to_owned(),
            ..place(line, column, "'a'")
        };
        let report = reported(
            &[
                stopped(at("src/my app.ts", 3, 7), vec![candidate("0a1b", "'a'")]),
                stopped(at("-my app.ts", 9, 2), vec![]),
            ],
            &[],
            &[],
        );
        assert!(
            report.contains(concat!(
                "  intlify registry confirm --continue \"src/my app.ts:3:7\" --from 0a1b",
                " \"--allocate=-my app.ts:9:2\"\n"
            )),
            "{report}"
        );
    }

    fn keep(place: &str, from: &str) -> Choice {
        Choice {
            place: place.to_owned(),
            kind: ChoiceKind::Continue(from.to_owned()),
            reason: None,
        }
    }

    fn allocate(place: &str) -> Choice {
        Choice {
            place: place.to_owned(),
            kind: ChoiceKind::Allocate,
            reason: None,
        }
    }

    fn restore(place: &str, from: &str) -> Choice {
        Choice {
            place: place.to_owned(),
            kind: ChoiceKind::Restore(from.to_owned()),
            reason: None,
        }
    }

    #[test]
    fn an_edit_across_an_end_stops_with_the_id_it_replaced_as_a_candidate() {
        let (dir, config, ids) = project();
        // A parameter goes in after the wording: the edit rewrites the
        // closing quote, so it crosses the literal's end.
        edit(dir.path(), "'Welcome'", "'Welcome {$name}', { name }");
        let Err(IdentityFailure::Unresolved(items, _)) = update(&config) else {
            panic!("the update stops");
        };
        assert_eq!(
            candidates_at(&items, 7, 32),
            [candidate(&ids["'Welcome'"], "'Welcome'")]
        );
    }

    #[test]
    fn a_literal_wrapped_in_intent_stops_with_the_id_it_replaced_as_a_candidate() {
        let (dir, config, ids) = project();
        // Inside `intent()` the literal is no longer the element's text by
        // itself, so at the same place it means something else.
        edit(dir.path(), "'Save'\n", "intent('Save')\n");
        let Err(IdentityFailure::Unresolved(items, _)) = update(&config) else {
            panic!("the update stops");
        };
        assert_eq!(
            candidates_at(&items, 6, 29),
            [own(&ids["'Save'"], "'Save'")]
        );
    }

    #[test]
    fn a_semicolon_after_a_literal_keeps_its_id_and_counts_it_kept() {
        let (dir, config, _) = project();
        // The literal's bytes stay as they were, and it means the same.
        edit(dir.path(), "'Save'\n", "'Save';\n");
        let Ok(UpdateReport::Updated(changes)) = update(&config) else {
            panic!("the edit updates");
        };
        assert_eq!(changes.kept, 3);
        assert_eq!(changes.continued, []);
    }

    #[test]
    fn a_space_before_a_literal_keeps_its_id_and_counts_it_kept() {
        let (dir, config, _) = project();
        edit(dir.path(), "intent('Welcome')", "intent( 'Welcome')");
        let Ok(UpdateReport::Updated(changes)) = update(&config) else {
            panic!("the edit updates");
        };
        assert_eq!(changes.kept, 3);
        assert_eq!(changes.continued, []);
    }

    #[test]
    fn a_change_of_quotes_keeps_the_id_and_counts_it_continued() {
        let (dir, config, ids) = project();
        // The edit replaces the whole literal with one that means the same.
        edit(dir.path(), "intent('Welcome')", "intent(\"Welcome\")");
        let Ok(UpdateReport::Updated(changes)) = update(&config) else {
            panic!("the edit updates");
        };
        assert_eq!(changes.kept, 2);
        assert_eq!(
            changes.continued,
            [(ids["'Welcome'"].clone(), place(7, 32, "\"Welcome\""))]
        );
    }

    #[test]
    fn confirming_the_candidate_keeps_its_id_and_updates() {
        let (dir, config, ids) = project();
        edit(dir.path(), "'Save'\n", "intent('Save')\n");
        let save = &ids["'Save'"];
        let Ok(UpdateReport::Updated(changes)) = confirm(&config, &[keep("src/app.ts:6:29", save)])
        else {
            panic!("the confirmation updates");
        };
        assert!(changes
            .continued
            .contains(&(save.clone(), place(6, 29, "'Save'"))));
        assert_eq!(update(&config), Ok(UpdateReport::Unchanged));
    }

    #[test]
    fn a_confirmed_declaration_is_continued_and_the_others_in_its_unit_kept() {
        let (dir, config, ids) = project();
        edit(dir.path(), "'Save'\n", "intent('Save')\n");
        let save = &ids["'Save'"];
        let Ok(UpdateReport::Updated(changes)) = confirm(&config, &[keep("src/app.ts:6:29", save)])
        else {
            panic!("the confirmation updates");
        };
        assert_eq!(changes.kept, 2);
        assert_eq!(changes.continued, [(save.clone(), place(6, 29, "'Save'"))]);
    }

    #[test]
    fn a_declaration_confirmed_through_a_move_is_continued() {
        let (dir, config, ids) = project();
        // Moving a line deletes it and adds it elsewhere, so no replacement
        // falls on both of its declarations.
        edit(dir.path(), "  save.textContent = 'Save'\n", "");
        edit(
            dir.path(),
            "  draft.textContent = 'Draft'\n",
            "  draft.textContent = 'Draft'\n  save.textContent = 'Save'\n",
        );
        let save = &ids["'Save'"];
        let Ok(UpdateReport::Updated(changes)) = confirm(&config, &[keep("src/app.ts:9:22", save)])
        else {
            panic!("the confirmation updates");
        };
        assert_eq!(changes.kept, 2);
        assert_eq!(changes.continued, [(save.clone(), place(9, 22, "'Save'"))]);
    }

    #[test]
    fn an_edited_declaration_is_continued_and_the_others_in_its_unit_kept() {
        let (dir, config, ids) = project();
        edit(dir.path(), "'Save'", "'Save now'");
        let Ok(UpdateReport::Updated(changes)) = update(&config) else {
            panic!("the edit updates");
        };
        assert_eq!(changes.kept, 2);
        assert_eq!(
            changes.continued,
            [(ids["'Save'"].clone(), place(6, 22, "'Save now'"))]
        );
    }

    #[test]
    fn edits_inside_literals_on_adjacent_lines_each_keep_their_id() {
        let (dir, config, ids) = project();
        edit(dir.path(), "'Save'", "'Save now'");
        edit(dir.path(), "'Welcome'", "'Welcome back'");
        let Ok(UpdateReport::Updated(changes)) = update(&config) else {
            panic!("the edits update");
        };
        assert_eq!(changes.kept, 1);
        assert_eq!(
            changes.continued,
            [
                (ids["'Save'"].clone(), place(6, 22, "'Save now'")),
                (ids["'Welcome'"].clone(), place(7, 32, "'Welcome back'")),
            ]
        );
    }

    #[test]
    fn changes_of_quotes_on_adjacent_lines_each_keep_their_id() {
        let (dir, config, ids) = project();
        edit(dir.path(), "'Save'", "\"Save\"");
        edit(dir.path(), "'Welcome'", "\"Welcome\"");
        let Ok(UpdateReport::Updated(changes)) = update(&config) else {
            panic!("the edits update");
        };
        assert_eq!(
            changes.continued,
            [
                (ids["'Save'"].clone(), place(6, 22, "\"Save\"")),
                (ids["'Welcome'"].clone(), place(7, 32, "\"Welcome\"")),
            ]
        );
    }

    #[test]
    fn a_semicolon_beside_a_change_of_quotes_on_the_next_line_keeps_both_ids() {
        let (dir, config, ids) = project();
        edit(dir.path(), "'Save'\n", "'Save';\n");
        edit(dir.path(), "'Welcome'", "\"Welcome\"");
        let Ok(UpdateReport::Updated(changes)) = update(&config) else {
            panic!("the edits update");
        };
        assert_eq!(changes.kept, 2);
        assert_eq!(
            changes.continued,
            [(ids["'Welcome'"].clone(), place(7, 32, "\"Welcome\""))]
        );
    }

    #[test]
    fn declarations_an_edit_only_moved_are_kept() {
        let (dir, config, _) = project();
        edit(
            dir.path(),
            "export function render",
            "// The page's text.\nexport function render",
        );
        let Ok(UpdateReport::Updated(changes)) = update(&config) else {
            panic!("the moved declarations update");
        };
        assert_eq!(changes.kept, 3);
        assert_eq!(changes.continued, []);
    }

    #[test]
    fn a_declaration_whose_description_alone_changed_is_kept() {
        let (dir, config, _) = project();
        edit(
            dir.path(),
            "  save.textContent",
            "  /* @intlify { \"description\": \"Saves the form\" } */\n  save.textContent",
        );
        update(&config).unwrap();
        edit(dir.path(), "Saves the form", "Saves the draft");
        // The revision changes, so the update publishes; the ID stays.
        let Ok(UpdateReport::Updated(changes)) = update(&config) else {
            panic!("the description updates");
        };
        assert_eq!(changes.kept, 3);
        assert_eq!(changes.continued, []);
    }

    #[test]
    fn the_default_reason_says_what_the_declaration_was_and_is() {
        let (dir, config, ids) = project();
        edit(dir.path(), "'Welcome'", "'Welcome {$name}', { name }");
        let welcome = &ids["'Welcome'"];
        // Without the choice, this edit stops the update; the confirmation
        // keeps the ID.
        let Ok(UpdateReport::Updated(changes)) =
            confirm(&config, &[keep("src/app.ts:7:32", welcome)])
        else {
            panic!("the confirmation updates");
        };
        assert!(changes
            .continued
            .contains(&(welcome.clone(), place(7, 32, "'Welcome {$name}'"))));
        assert!(kept_update(dir.path())
            .contains("\"Continued by hand: 'Welcome' → 'Welcome {$name}'\""));
    }

    #[test]
    fn a_given_reason_is_kept_as_it_is() {
        let (dir, config, ids) = project();
        edit(dir.path(), "'Save'\n", "intent('Save')\n");
        let mut choice = keep("src/app.ts:6:29", &ids["'Save'"]);
        choice.reason = Some("Only wrapped in intent()".to_owned());
        confirm(&config, &[choice]).unwrap();
        assert!(kept_update(dir.path()).contains("\"Only wrapped in intent()\""));
    }

    #[test]
    fn a_confirmation_leaving_another_identity_stopped_writes_nothing() {
        let (dir, config, ids) = project();
        edit(dir.path(), "'Save'\n", "intent('Save')\n");
        edit(dir.path(), "'Draft'\n", "intent('Draft')\n");
        let before = kept_files(dir.path());
        let Err(IdentityFailure::Unresolved(items, _)) =
            confirm(&config, &[keep("src/app.ts:6:29", &ids["'Save'"])])
        else {
            panic!("the confirmation stops");
        };
        assert_eq!(
            candidates_at(&items, 9, 30),
            [own(&ids["'Draft'"], "'Draft'")]
        );
        assert_eq!(kept_files(dir.path()), before);
    }

    #[test]
    fn each_stopped_declaration_gets_only_the_id_replaced_at_its_place() {
        let (dir, config, ids) = project();
        // A second unit with the very same bytes, edited the same way.
        std::fs::copy(
            dir.path().join("src/app.ts"),
            dir.path().join("src/other.ts"),
        )
        .unwrap();
        let Ok(UpdateReport::Updated(changes)) = update(&config) else {
            panic!("the second unit is allocated");
        };
        let other = changes
            .allocated
            .iter()
            .find(|(_, place)| place.path == "src/other.ts" && place.text == "'Save'")
            .map(|(id, _)| id.clone())
            .unwrap();
        for unit in ["src/app.ts", "src/other.ts"] {
            let path = dir.path().join(unit);
            let text = std::fs::read_to_string(&path).unwrap();
            std::fs::write(path, text.replacen("'Save'\n", "intent('Save')\n", 1)).unwrap();
        }
        let Err(IdentityFailure::Unresolved(items, _)) = update(&config) else {
            panic!("the update stops");
        };
        let named: Vec<(&str, Vec<&str>)> = items
            .iter()
            .filter_map(|item| match item {
                Unestablished::Declaration(place, _, candidates) => Some((
                    place.path.as_str(),
                    candidates
                        .iter()
                        .map(|candidate| candidate.id.as_str())
                        .collect(),
                )),
                Unestablished::Entry(..) => None,
            })
            .collect();
        assert_eq!(
            named,
            [
                ("src/app.ts", vec![ids["'Save'"].as_str()]),
                ("src/other.ts", vec![other.as_str()])
            ]
        );
    }

    #[test]
    fn an_id_the_plan_continues_is_not_a_candidate() {
        let (dir, config, ids) = project();
        // Save gains a semicolon, a line goes in below it, and the greeting
        // is rewritten: one replacement meets Save's end and replaces the
        // greeting. Save continues, so its ID is no candidate for the new
        // greeting, though the replacement falls on both.
        edit(dir.path(), "'Save'\n", "'Save';\n  // The greeting.\n");
        edit(dir.path(), "intent('Welcome')", "intent(\"Hello\")");
        let Err(IdentityFailure::Unresolved(items, _)) = update(&config) else {
            panic!("the update stops");
        };
        assert_eq!(
            candidates_at(&items, 8, 32),
            [candidate(&ids["'Welcome'"], "'Welcome'")]
        );
    }

    #[test]
    fn a_line_moved_in_its_unit_stops_the_update() {
        let (dir, config, ids) = project();
        edit(dir.path(), "  save.textContent = 'Save'\n", "");
        edit(
            dir.path(),
            "  draft.textContent = 'Draft'\n",
            "  draft.textContent = 'Draft'\n  save.textContent = 'Save'\n",
        );
        let Err(IdentityFailure::Unresolved(items, _)) = update(&config) else {
            panic!("the update stops");
        };
        let moved = gap_reason(BasisGap::Moved).to_owned();
        assert!(items.contains(&Unestablished::Declaration(
            place(9, 22, "'Save'"),
            moved.clone(),
            vec![Candidate {
                id: ids["'Save'"].clone(),
                text: "'Save'".to_owned(),
                same: true,
                removed: Some(former("src/app.ts:6:22")),
            }],
        )));
        assert!(items.contains(&Unestablished::Entry(ids["'Save'"].clone(), moved)));
    }

    #[test]
    fn a_line_moved_to_another_unit_stops_the_update() {
        let (dir, config, ids) = project();
        edit(dir.path(), "  save.textContent = 'Save'\n", "");
        std::fs::write(
            dir.path().join("src/more.ts"),
            "export function more(): void {\n  const save = document.querySelector('#save')!\n  save.textContent = 'Save'\n}\n",
        )
        .unwrap();
        let Err(IdentityFailure::Unresolved(items, _)) = update(&config) else {
            panic!("the update stops");
        };
        let moved = gap_reason(BasisGap::Moved).to_owned();
        assert!(items.contains(&Unestablished::Declaration(
            Place {
                path: "src/more.ts".to_owned(),
                ..place(3, 22, "'Save'")
            },
            moved.clone(),
            vec![Candidate {
                id: ids["'Save'"].clone(),
                text: "'Save'".to_owned(),
                same: true,
                removed: Some(former("src/app.ts:6:22")),
            }],
        )));
        assert!(items.contains(&Unestablished::Entry(ids["'Save'"].clone(), moved)));
    }

    #[test]
    fn a_message_whose_line_is_commented_out_is_retired() {
        let (dir, config, ids) = project();
        edit(dir.path(), "  save.textContent", "  // save.textContent");
        let Ok(UpdateReport::Updated(changes)) = update(&config) else {
            panic!("the update retires it");
        };
        assert_eq!(retired(&changes), [ids["'Save'"].as_str()]);
        assert_eq!(changes.kept, 2);
    }

    /// What an update in a development session did.
    fn develop(config: &ProjectConfig) -> Result<UpdateReport, IdentityFailure> {
        update_in_development(config).map(|outcome| outcome.report)
    }

    #[cfg(unix)]
    #[test]
    fn a_development_session_that_is_overtaken_leaves_the_registry_as_it_is() {
        let (dir, config, _) = project();
        edit(dir.path(), "'Save'", "'Save it'");
        let kept = std::fs::read(dir.path().join(STATE_DIR).join("current.json")).unwrap();
        // The lock another command writes under, which is on the directory.
        let held = std::fs::File::open(dir.path().join(STATE_DIR)).unwrap();
        held.lock().unwrap();
        assert!(matches!(
            develop(&config),
            Err(IdentityFailure::Unsaved(StateFailure::Overtaken))
        ));
        assert_eq!(
            std::fs::read(dir.path().join(STATE_DIR).join("current.json")).unwrap(),
            kept
        );
        drop(held);
        assert!(matches!(develop(&config), Ok(UpdateReport::Updated(_))));
    }

    /// What an update in a development session does that another command
    /// overtakes by `overtake`, after it read what is kept.
    #[cfg(unix)]
    fn develop_overtaken(
        dir: &Path,
        config: &ProjectConfig,
        overtake: impl FnOnce(),
    ) -> Result<UpdateReport, IdentityFailure> {
        let held = std::fs::File::open(dir.join(STATE_DIR)).unwrap();
        held.lock().unwrap();
        std::thread::scope(|scope| {
            let developed = scope.spawn(|| develop(config));
            std::thread::sleep(std::time::Duration::from_millis(500));
            overtake();
            drop(held);
            developed.join().unwrap()
        })
    }

    /// Copy what is in `from` over what is in `to`.
    #[cfg(unix)]
    fn copy_over(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap().map(Result::unwrap) {
            let there = to.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy_over(&entry.path(), &there);
            } else {
                std::fs::copy(entry.path(), there).unwrap();
            }
        }
    }

    /// The registry of a copy of the project at `root`, updated there.
    #[cfg(unix)]
    fn updated_elsewhere(root: &Path) -> (tempfile::TempDir, PathBuf) {
        let other = tempfile::tempdir().unwrap();
        copy_over(root, other.path());
        let config = other.path().join("intlify.config.json");
        let config = crate::config::read_config(&config, None).unwrap();
        assert!(matches!(develop(&config), Ok(UpdateReport::Updated(_))));
        let registry = other.path().join(STATE_DIR);
        (other, registry)
    }

    #[cfg(unix)]
    #[test]
    fn a_development_session_has_nothing_to_say_where_another_made_the_update() {
        let (dir, config, _) = project();
        // Another unit, before the first, comes with the same save.
        std::fs::write(dir.path().join("src/a.ts"), "export const a = 1\n").unwrap();
        edit(dir.path(), "'Save'", "'Save it'");
        let (_other, registry) = updated_elsewhere(dir.path());
        let overtake = || copy_over(&registry, &dir.path().join(STATE_DIR));
        assert_eq!(
            develop_overtaken(dir.path(), &config, overtake),
            Ok(UpdateReport::Unchanged)
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_development_session_that_another_overtakes_with_earlier_sources_says_so() {
        let (dir, config, _) = project();
        edit(dir.path(), "'Save'", "'Save it'");
        let (_other, registry) = updated_elsewhere(dir.path());
        edit(dir.path(), "'Save it'", "'Save all'");
        let overtake = || copy_over(&registry, &dir.path().join(STATE_DIR));
        assert!(matches!(
            develop_overtaken(dir.path(), &config, overtake),
            Err(IdentityFailure::Unsaved(StateFailure::Overtaken))
        ));
    }

    #[test]
    fn a_development_session_keeps_the_ids_of_messages_commented_out() {
        let (dir, config, ids) = project();
        // Another unit, before theirs, changes at the same save.
        std::fs::write(dir.path().join("src/a.ts"), "export const a = 1\n").unwrap();
        edit(dir.path(), "  draft.textContent", "  // draft.textContent");
        edit(dir.path(), "  save.textContent", "  // save.textContent");
        // In the order they are written, each where its text is now.
        assert_eq!(
            develop(&config),
            Err(IdentityFailure::CommentedOut(vec![
                (place(6, 25, "'Save'"), ids["'Save'"].clone()),
                (place(9, 26, "'Draft'"), ids["'Draft'"].clone()),
            ]))
        );
        edit(dir.path(), "  // draft.textContent", "  draft.textContent");
        edit(dir.path(), "  // save.textContent", "  save.textContent");
        assert_eq!(develop(&config), Ok(UpdateReport::Unchanged));
    }

    #[test]
    fn a_message_commented_out_keeps_its_id_though_a_class_takes_its_text() {
        let (dir, config, ids) = project();
        // The edit reads as one that carried the text to the class.
        edit(
            dir.path(),
            "  save.textContent = 'Save'\n",
            "  // save.textContent = 'Save'\n  save.className = 'Save'\n",
        );
        assert_eq!(
            develop(&config),
            Err(IdentityFailure::CommentedOut(vec![(
                place(6, 25, "'Save'"),
                ids["'Save'"].clone()
            )]))
        );
    }

    #[test]
    fn a_message_between_the_marks_of_a_comment_on_its_line_keeps_its_id() {
        let (dir, config, ids) = project();
        let line = "save.textContent = 'Save'";
        edit(dir.path(), line, &format!("/* {line} */"));
        assert_eq!(
            develop(&config),
            Err(IdentityFailure::CommentedOut(vec![(
                place(6, 25, "'Save'"),
                ids["'Save'"].clone()
            )]))
        );
        edit(dir.path(), &format!("/* {line} */"), line);
        assert_eq!(develop(&config), Ok(UpdateReport::Unchanged));
    }

    #[test]
    fn a_message_of_several_lines_commented_out_line_by_line_keeps_its_id() {
        let line = |mark: &str| {
            format!(
                "import {{ intent, mf2 }} from 'intlify'\nexport function render(app: HTMLElement, name: string): void {{\n  {mark}app.append(\n  {mark}  intent(\n  {mark}    mf2`Hello,\n  {mark}    {{$name}}`,\n  {mark}    {{ name }}\n  {mark}  )\n  {mark})\n}}\n"
            )
        };
        let (dir, config) = project_from(&line(""));
        std::fs::write(dir.path().join("src/app.ts"), line("// ")).unwrap();
        let Err(IdentityFailure::CommentedOut(messages)) = develop(&config) else {
            panic!("the session updates nothing");
        };
        let places: Vec<(usize, usize)> = messages
            .iter()
            .map(|(place, _)| (place.line, place.column))
            .collect();
        assert_eq!(places, [(5, 10)]);
        std::fs::write(dir.path().join("src/app.ts"), line("")).unwrap();
        assert_eq!(develop(&config), Ok(UpdateReport::Unchanged));
    }

    #[test]
    fn messages_commented_out_are_named_in_the_order_they_are_written() {
        let (dir, config) = project_of(9);
        let path = dir.path().join("src/app.ts");
        let source = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, source.replace("export const", "// export const")).unwrap();
        let Err(IdentityFailure::CommentedOut(messages)) = develop(&config) else {
            panic!("the session updates nothing");
        };
        let lines: Vec<usize> = messages.iter().map(|(place, _)| place.line).collect();
        assert_eq!(lines, (2..=10).collect::<Vec<usize>>());
    }

    #[test]
    fn a_comment_that_was_there_with_the_same_text_keeps_no_id() {
        let (dir, config, ids) = project();
        edit(
            dir.path(),
            "export function render",
            "// It shows 'Save'.\nexport function render",
        );
        update(&config).unwrap();
        edit(
            dir.path(),
            "  save.textContent = 'Save'\n",
            "  console.log(save)\n",
        );
        let Ok(UpdateReport::Updated(changes)) = develop(&config) else {
            panic!("the session retires it");
        };
        assert_eq!(retired(&changes), [ids["'Save'"].as_str()]);
    }

    #[test]
    fn a_development_session_retires_a_message_whose_text_is_gone_or_kept() {
        let (dir, config, ids) = project();
        edit(dir.path(), "  save.textContent = 'Save'\n", "");
        // The other two are there still, but `noIntent()` and an annotation
        // keep them.
        edit(
            dir.path(),
            "  draft.textContent = 'Draft'\n",
            "  draft.textContent = noIntent(\n 'Draft', 'A mark')\n",
        );
        edit(
            dir.path(),
            "  heading.textContent = intent('Welcome')\n",
            "  /* @intlify { \"noIntent\": \"A name\" } */\n  const name = [ 'Welcome' ]\n  console.log(name)\n",
        );
        edit(dir.path(), "{ intent }", "{ noIntent }");
        let Ok(UpdateReport::Updated(changes)) = develop(&config) else {
            panic!("the session retires each");
        };
        let gone: BTreeSet<&str> = retired(&changes).into_iter().collect();
        assert_eq!(gone, ids.values().map(String::as_str).collect());
        assert_eq!(changes.kept, 0);
    }

    #[test]
    fn a_development_session_retires_a_message_whose_text_was_carried_out_of_it() {
        let shown = |before, after| on_lines(&["Saved"], before, after);
        let (dir, config) = project_from(&shown("app.textContent =", ""));
        // Nothing the edit writes touches the text.
        std::fs::write(
            dir.path().join("src/app.ts"),
            shown("app.append(noIntent(", ", 'A mark'))"),
        )
        .unwrap();
        let Ok(UpdateReport::Updated(changes)) = develop(&config) else {
            panic!("the session retires it");
        };
        assert_eq!((changes.kept, changes.retired.len()), (1, 1));
    }

    /// The bytes that name the kept state, which each published update
    /// replaces.
    fn kept_pointer(dir: &Path) -> Vec<u8> {
        std::fs::read(dir.join(STATE_DIR).join("current.json")).unwrap()
    }

    /// The message with `id`, whose text is left at `place` alone.
    fn undeclared(place: Place, id: &str) -> Undeclared {
        Undeclared {
            id: id.to_owned(),
            place,
            others: Vec::new(),
        }
    }

    #[test]
    fn a_message_whose_import_is_misspelt_keeps_its_id() {
        let (dir, config) = project_of(2);
        let kept = kept_pointer(dir.path());
        edit(dir.path(), "from 'intlify'", "from 'intlif'");
        let Err(IdentityFailure::Undeclared(messages)) = update(&config) else {
            panic!("the update stops");
        };
        let places: Vec<&Place> = messages.iter().map(|message| &message.place).collect();
        assert_eq!(places, [&place(2, 32, "'M0'"), &place(3, 32, "'M1'")]);
        assert_eq!(kept_pointer(dir.path()), kept);
        edit(dir.path(), "from 'intlif'", "from 'intlify'");
        assert_eq!(update(&config), Ok(UpdateReport::Unchanged));
    }

    #[test]
    fn a_message_whose_property_is_misspelt_keeps_its_id() {
        let (dir, config, ids) = project();
        edit(dir.path(), "  save.textContent", "  save.textContents");
        assert_eq!(
            update(&config),
            Err(IdentityFailure::Undeclared(vec![undeclared(
                place(6, 23, "'Save'"),
                &ids["'Save'"]
            )]))
        );
    }

    #[test]
    fn a_message_whose_property_is_misspelt_keeps_its_id_though_a_class_takes_its_text() {
        let (dir, config, ids) = project();
        edit(
            dir.path(),
            "  save.textContent = 'Save'\n",
            "  save.textContents = 'Save'\n  save.className = 'Save'\n",
        );
        assert_eq!(
            update(&config),
            Err(IdentityFailure::Undeclared(vec![undeclared(
                place(6, 23, "'Save'"),
                &ids["'Save'"]
            )]))
        );
    }

    #[test]
    fn a_development_session_keeps_the_id_of_a_message_that_is_misspelt() {
        let (dir, config, ids) = project();
        edit(dir.path(), "  save.textContent", "  save.textContents");
        // A message that is commented out waits until this is mended.
        edit(dir.path(), "  draft.textContent", "  // draft.textContent");
        assert_eq!(
            develop(&config),
            Err(IdentityFailure::Undeclared(vec![undeclared(
                place(6, 23, "'Save'"),
                &ids["'Save'"]
            )]))
        );
    }

    #[test]
    fn a_message_in_lines_written_anew_keeps_its_id_while_nothing_decides_about_it() {
        let (dir, config, ids) = project();
        // One line became three, so none of it is where it was.
        edit(
            dir.path(),
            "  save.textContent = 'Save'\n",
            "  if (heading) {\n    toast(\"Save\")\n  }\n",
        );
        assert_eq!(
            update(&config),
            Err(IdentityFailure::Undeclared(vec![undeclared(
                place(7, 11, "'Save'"),
                &ids["'Save'"]
            )]))
        );
    }

    #[test]
    fn what_is_left_of_a_message_is_looked_for_beside_the_messages_of_its_file_alone() {
        let (dir, config, ids) = project();
        std::fs::write(dir.path().join("src/long.ts"), message_at(70, 800)).unwrap();
        update(&config).unwrap();
        edit(
            dir.path(),
            "  save.textContent = 'Save'\n",
            "  if (heading) {\n    toast(\"Save\")\n  }\n",
        );
        assert_eq!(
            update(&config),
            Err(IdentityFailure::Undeclared(vec![undeclared(
                place(7, 11, "'Save'"),
                &ids["'Save'"]
            )]))
        );
    }

    /// The place and the text of each message `update` says is declared no
    /// more.
    fn undeclared_in(config: &ProjectConfig) -> Vec<(String, String)> {
        match update(config) {
            Err(IdentityFailure::Undeclared(messages)) => messages
                .into_iter()
                .map(|message| {
                    assert_eq!(message.others, []);
                    (message.place.location(), message.place.text)
                })
                .collect(),
            other => panic!("the update stops: {other:?}"),
        }
    }

    #[test]
    fn what_is_left_of_a_message_is_told_in_its_own_file() {
        let source = "import { intent } from 'intlify'\nadd(intent('Save'))\n";
        let (dir, config) = project_from(source);
        let other = dir.path().join("src/other.ts");
        std::fs::write(&other, format!("// The other\n{source}")).unwrap();
        update(&config).unwrap();
        for path in [dir.path().join("src/app.ts"), other] {
            let source = std::fs::read_to_string(&path).unwrap();
            std::fs::write(path, source.replace("'intlify'", "'intlif'")).unwrap();
        }
        let save = "'Save'".to_owned();
        assert_eq!(
            undeclared_in(&config),
            [
                ("src/app.ts:2:12".to_owned(), save.clone()),
                ("src/other.ts:3:12".to_owned(), save),
            ]
        );
    }

    #[test]
    fn messages_that_are_broken_are_named_though_another_file_says_the_same() {
        let source = "import { intent } from 'intlify'\nadd(intent('Save'))\nadd(intent('Save'))\n";
        let (dir, config) = project_from(source);
        std::fs::write(
            dir.path().join("src/app.ts"),
            source.replace("(intent", "(intnt"),
        )
        .unwrap();
        std::fs::write(
            dir.path().join("src/other.ts"),
            "import { intent } from 'intlify'\nadd(intent('Save'))\n",
        )
        .unwrap();
        let save = "'Save'".to_owned();
        assert_eq!(
            undeclared_in(&config),
            [
                ("src/app.ts:2:11".to_owned(), save.clone()),
                ("src/app.ts:3:11".to_owned(), save),
            ]
        );
    }

    #[test]
    fn what_was_there_is_what_its_own_file_said() {
        let source = "import { intent } from 'intlify'\nadd(intent('Close'))\n";
        let (dir, config) = project_from(source);
        let other = dir.path().join("src/other.ts");
        std::fs::write(
            &other,
            "import { intent } from 'intlify'\ntoast('Save')\nadd(intent('Save'))\n",
        )
        .unwrap();
        update(&config).unwrap();
        std::fs::write(
            &other,
            "import { intent } from 'intlify'\nif (ready) {\n  toast('Save')\n}\n",
        )
        .unwrap();
        let Ok(UpdateReport::Updated(changes)) = update(&config) else {
            panic!("the update retires it");
        };
        assert_eq!(changes.retired.len(), 1);
    }

    #[test]
    fn what_decided_about_a_string_is_told_in_its_own_file() {
        // An annotation kept a string of the other file where this one has a
        // string that nothing decides about.
        let kept = format!("{ANNOTATION}const saved = 'Save'\n");
        let toast = "toast('Save')\n";
        let blank = "\n".repeat(kept.find("'Save'").unwrap() - toast.find('\'').unwrap());
        let source = |message: &str| format!("{IMPORTS}{blank}{toast}{message}");
        let other = |kept: &str| format!("{IMPORTS}{kept}add(intent('Open'))\n");
        let (dir, config) = project_from(&source("add(intent('Save'))\n"));
        let path = dir.path().join("src/other.ts");
        std::fs::write(&path, other(&kept)).unwrap();
        update(&config).unwrap();
        std::fs::write(path, other("")).unwrap();
        std::fs::write(dir.path().join("src/app.ts"), source("")).unwrap();
        let Ok(UpdateReport::Updated(changes)) = update(&config) else {
            panic!("the update retires it");
        };
        assert_eq!(changes.retired.len(), 1);
    }

    #[test]
    fn an_annotation_is_one_of_its_own_file() {
        // The other file gets one more that gives the same reason, while the
        // text of the message comes under the one there was in this file.
        let sizes = |sizes: &str| format!("{IMPORTS}{ANNOTATION}const sizes = [{sizes}]\n");
        let (dir, config) = project_from(&format!("{}add(intent('Small'))\n", sizes("'Large'")));
        let write = |name: &str, source: String| {
            std::fs::write(dir.path().join("src").join(name), source).unwrap();
        };
        write("app.ts", sizes("'Large', 'Small'"));
        write("other.ts", sizes("'Medium'"));
        assert_eq!(
            undeclared_in(&config),
            [("src/app.ts:3:25".to_owned(), "'Small'".to_owned())]
        );
    }

    #[test]
    fn what_was_there_is_looked_for_beside_the_messages_of_its_file_alone() {
        let (dir, config, ids) = project();
        edit(
            dir.path(),
            "  draft.textContent = 'Draft'\n",
            "  draft.textContent = 'Draft'\n  toast('Save')\n",
        );
        let source = std::fs::read_to_string(dir.path().join("src/app.ts")).unwrap();
        let start = source.find("  toast('Save')").unwrap();
        std::fs::write(dir.path().join("src/long.ts"), message_at(start, 800)).unwrap();
        update(&config).unwrap();
        // The edit writes both lines again, and the text once.
        edit(dir.path(), "  save.textContent = 'Save'\n", "");
        edit(
            dir.path(),
            "  toast('Save')\n",
            "  if (draft) {\n    toast('Save')\n  }\n",
        );
        let Ok(UpdateReport::Updated(changes)) = update(&config) else {
            panic!("the update retires it");
        };
        assert_eq!(retired(&changes), [ids["'Save'"].as_str()]);
    }

    #[test]
    fn a_message_is_told_from_one_that_goes_on_with_its_text() {
        // The text is written in the message above it too, and its own
        // `intent` is misspelt.
        let head = "import { intent } from 'intlify'\n";
        let (dir, config) = project_from(&format!(
            "{head}a.add(intent('Open'))\nb.add(intent('Save'))\n"
        ));
        let path = dir.path().join("src/app.ts");
        let after = format!("{head}a.add(intent('Save'))\nb.add(intnt('Save'))\n");
        std::fs::write(path, after).unwrap();
        assert_eq!(
            undeclared_in(&config),
            [("src/app.ts:3:13".to_owned(), "'Save'".to_owned())]
        );
    }

    #[test]
    fn a_message_is_told_from_one_with_the_same_text_that_moved() {
        // The first is moved below the second, whose `intent` is misspelt.
        let head = "import { intent } from 'intlify'\n";
        let moved = "add({ event: 'Save', label: intent('Save') })\n";
        let (dir, config) = project_from(&format!(
            "{head}{moved}row(name + intent('Save'))\ndone()\n"
        ));
        let path = dir.path().join("src/app.ts");
        let after = format!("{head}row(name + intnt('Save'))\ndone()\n{moved}");
        std::fs::write(path, after).unwrap();
        assert_eq!(
            undeclared_in(&config),
            [("src/app.ts:2:18".to_owned(), "'Save'".to_owned())]
        );
    }

    #[test]
    fn a_string_that_says_the_same_beside_a_message_does_not_keep_its_id() {
        let (dir, config, ids) = project();
        edit(
            dir.path(),
            "  draft.textContent = 'Draft'\n",
            "  draft.textContent = 'Draft'\n  toast('Save')\n",
        );
        update(&config).unwrap();
        edit(dir.path(), "  save.textContent = 'Save'\n", "");
        let Ok(UpdateReport::Updated(changes)) = update(&config) else {
            panic!("the update retires it");
        };
        assert_eq!(retired(&changes), [ids["'Save'"].as_str()]);
    }

    #[test]
    fn a_project_asked_about_no_string_keeps_the_id_of_a_message_that_is_misspelt() {
        let (dir, config, ids) = project();
        let config = ProjectConfig {
            text_check: false,
            ..config
        };
        edit(dir.path(), "  save.textContent", "  save.textContents");
        assert_eq!(
            update(&config),
            Err(IdentityFailure::Undeclared(vec![undeclared(
                place(6, 23, "'Save'"),
                &ids["'Save'"]
            )]))
        );
    }

    #[test]
    fn a_message_that_reads_as_a_name_keeps_its_id_though_no_warning_asks_about_it() {
        for text_check in [true, false] {
            for run in [update, develop] {
                let (dir, config) = project_from(
                    "const save = document.querySelector('#save')!\nsave.textContent = 'save'\n",
                );
                let config = ProjectConfig {
                    text_check,
                    ..config
                };
                edit(dir.path(), "save.textContent", "save.textContents");
                let Err(IdentityFailure::Undeclared(messages)) = run(&config) else {
                    panic!("the update stops");
                };
                let places: Vec<&Place> = messages.iter().map(|message| &message.place).collect();
                assert_eq!(places, [&place(2, 21, "'save'")]);
            }
        }
    }

    /// A value no one can translate as it is, which has a message in it, beside
    /// another message and a string nothing decides about.
    const IN_A_VALUE: &str = "\
        import { intent, noIntent } from 'intlify'\n\
        export function show(name: string, ok: boolean): void {\n\
        \x20 const line = document.querySelector('#line')!\n\
        \x20 line.textContent = name + ': ' + (ok ? intent('Approved') : name)\n\
        \x20 line.title = intent('A line')\n\
        }\n\
        export const label = 'Save all'\n";

    /// Put off each place of the project that can be.
    fn put_all_off(config: &ProjectConfig) {
        crate::defer::defer(config, &crate::scope::WHOLE, &[]).unwrap();
    }

    /// A project of one unit, `source`, which has each place put off that can
    /// be, and whose registry is current, with the ID of each message by its
    /// text.
    fn deferring(source: &str) -> (tempfile::TempDir, ProjectConfig, BTreeMap<String, String>) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("intlify.config.json"), CONFIG).unwrap();
        std::fs::create_dir_all(dir.path().join("src")).unwrap();
        std::fs::write(dir.path().join("src/app.ts"), source).unwrap();
        let config =
            crate::config::read_config(&dir.path().join("intlify.config.json"), None).unwrap();
        init(&config).unwrap();
        put_all_off(&config);
        let UpdateReport::Updated(changes) = update(&config).unwrap() else {
            panic!("the first update allocates");
        };
        let ids = changes.allocated.into_iter();
        (
            dir,
            config,
            ids.map(|(id, place)| (place.text, id)).collect(),
        )
    }

    /// The record of what the project at `dir` puts off, as it is written.
    fn deferred_in(dir: &Path) -> String {
        std::fs::read_to_string(dir.join(crate::deferred::RECORD)).unwrap()
    }

    #[test]
    fn a_message_in_what_is_put_off_keeps_its_id_while_its_import_is_misspelt() {
        let (dir, config, _) = deferring(IN_A_VALUE);
        let kept = kept_pointer(dir.path());
        edit(dir.path(), "from 'intlify'", "from 'intlif'");
        // Its text is a part of the value now, which is another one so.
        assert!(matches!(update(&config), Err(IdentityFailure::Blocked(..))));
        put_all_off(&config);
        let Err(IdentityFailure::Undeclared(messages)) = update(&config) else {
            panic!("the update stops");
        };
        let places: Vec<&Place> = messages.iter().map(|message| &message.place).collect();
        assert_eq!(
            places,
            [&place(4, 49, "'Approved'"), &place(5, 23, "'A line'")]
        );
        assert_eq!(kept_pointer(dir.path()), kept);
        edit(dir.path(), "from 'intlif'", "from 'intlify'");
        assert_eq!(update(&config), Ok(UpdateReport::Unchanged));
    }

    /// A project that shows a message as `statement` does, and puts off each
    /// place that can be.
    fn showing(statement: &str) -> (tempfile::TempDir, ProjectConfig, BTreeMap<String, String>) {
        deferring(&format!(
            "import {{ intent, noIntent }} from 'intlify'\n\
             export function show(at: Element, name: string, ok: boolean): void {{\n\
             \x20 const line = document.querySelector('#line')!\n\
             \x20 {statement}\n\
             }}\n"
        ))
    }

    /// The ways to show a message where its text is reported once it is a string
    /// again.
    const SHOWING: [&str; 12] = [
        "line.innerHTML = `<b>${ok ? intent('Approved') : name}</b>`",
        "line.innerHTML = `<b title=\"${ok ? intent('Approved') : name}\"></b>`",
        "line.innerHTML = '<b>' + intent('Approved') + '</b>'",
        "line.innerHTML = intent('Approved')",
        "line.insertAdjacentHTML('beforeend', `<p>Is ${intent('Approved')}</p>`)",
        "line.textContent = name + ': ' + intent('Approved')",
        "line.title = `${name}: ${intent('Approved')}`",
        "line.append(intent('Approved'))",
        "line.append(name + ': ', intent('Approved'))",
        "document.title = ok ? intent('Approved') : name",
        "at.textContent = intent('Approved')",
        "alert(intent('Approved'))",
    ];

    #[test]
    fn a_message_that_is_a_string_again_is_told_of_wherever_that_is_put_off() {
        for statement in SHOWING {
            let (dir, config, ids) = showing(statement);
            edit(dir.path(), "intent('Approved')", "'Approved'");
            assert!(
                matches!(update(&config), Err(IdentityFailure::Blocked(..))),
                "{statement}"
            );
            put_all_off(&config);
            let at = statement.find("intent('Approved')").unwrap() + 3;
            assert_eq!(
                update(&config),
                Err(IdentityFailure::Undeclared(vec![undeclared(
                    place(4, at, "'Approved'"),
                    &ids["'Approved'"]
                )])),
                "{statement}"
            );
        }
    }

    #[test]
    fn a_message_that_is_a_string_again_is_told_of_where_that_alone_is_put_off() {
        let save = "export const save = (): string => intent('Save all')\n";
        let (dir, config, ids) = deferring(&format!("{IMPORTS}{save}"));
        edit(dir.path(), "intent('Save all')", "'Save all'");
        put_all_off(&config);
        assert_eq!(
            update(&config),
            Err(IdentityFailure::Undeclared(vec![undeclared(
                place(2, 35, "'Save all'"),
                &ids["'Save all'"]
            )]))
        );
    }

    #[test]
    fn a_text_there_is_more_of_than_is_put_off_says_so_at_the_first_of_them() {
        // One that stops an update, and one that does not.
        let labels = "export const LABELS = ['Save', 'Save', 'Open', intent('Close')]\n";
        let title = "document.title = name()\n";
        let (dir, config, _) = deferring(&format!("{IMPORTS}{labels}{title}"));
        edit(dir.path(), "'Open'", "'Open', 'Save'");
        edit(dir.path(), title, &title.repeat(2));
        let Err(IdentityFailure::Blocked(stopping, warned, _)) = update(&config) else {
            panic!("a value that is not put off stops the update");
        };
        let about = |at: &Place, explained: &Option<Explained>| {
            let about = explained.as_ref().unwrap().about.clone();
            (at.line, at.column, about)
        };
        let of = |there, put_off| Some(About::Deferred { there, put_off });
        let warned = warned.iter().map(|one| about(&one.place, &one.explained));
        assert_eq!(
            warned.collect::<Vec<_>>(),
            [(2, 24, of(3, 2)), (2, 32, None), (2, 48, None)]
        );
        let stopping = stopping.iter().map(|one| about(&one.place, &one.explained));
        assert_eq!(
            stopping.collect::<Vec<_>>(),
            [(3, 18, of(2, 1)), (4, 18, None)]
        );
    }

    #[test]
    fn a_message_is_gone_wherever_its_text_is_kept_as_written_in_what_is_put_off() {
        for statement in SHOWING {
            let (dir, config, ids) = showing(statement);
            edit(
                dir.path(),
                "intent('Approved')",
                "noIntent('Approved', 'A state of the server')",
            );
            put_all_off(&config);
            let Ok(UpdateReport::Updated(changes)) = update(&config) else {
                panic!("{statement}: {:?}", update(&config));
            };
            assert_eq!(
                retired(&changes),
                [ids["'Approved'"].as_str()],
                "{statement}"
            );
        }
    }

    #[test]
    fn a_message_in_what_is_put_off_is_retired_once_its_author_keeps_it_as_written() {
        const STATE: &str = "/* @intlify { \"noIntent\": \"A state of the server\" } */";
        for (written, above) in [
            ("noIntent('Approved', 'A state of the server')", ""),
            ("'Approved'", STATE),
        ] {
            let (dir, config, ids) = deferring(IN_A_VALUE);
            edit(dir.path(), "intent('Approved')", written);
            edit(
                dir.path(),
                "  line.textContent",
                &format!("  {above}\n  line.textContent"),
            );
            put_all_off(&config);
            let Ok(UpdateReport::Updated(changes)) = update(&config) else {
                panic!("{written}: {:?}", update(&config));
            };
            assert_eq!(retired(&changes), [ids["'Approved'"].as_str()], "{written}");
            assert_eq!(changes.kept, 1, "{written}");
        }
    }

    #[test]
    fn a_string_an_annotation_kept_before_tells_nothing_of_a_message_in_what_is_put_off() {
        // Its reason was there before, for another string of the value.
        let source = IN_A_VALUE
            .replace(
                "  line.textContent",
                "  /* @intlify { \"noIntent\": \"What the server says\" } */\n  line.textContent",
            )
            .replace(": name)", ": 'Sent back')");
        let (dir, config, ids) = deferring(&source);
        edit(dir.path(), "intent('Approved')", "'Approved'");
        put_all_off(&config);
        assert_eq!(
            update(&config),
            Err(IdentityFailure::Undeclared(vec![undeclared(
                place(5, 42, "'Approved'"),
                &ids["'Approved'"]
            )]))
        );
    }

    #[test]
    fn a_development_session_takes_nothing_out_of_the_record_of_what_is_put_off() {
        let (dir, config, _) = deferring(IN_A_VALUE);
        let record = deferred_in(dir.path());
        edit(dir.path(), "export const label = 'Save all'\n", "");
        let outcome = update_in_development(&config).unwrap();
        assert_eq!(outcome.removed, None);
        assert_eq!(deferred_in(dir.path()), record);
        // An update its author runs does.
        let outcome = super::update(&config).unwrap();
        assert_eq!(
            outcome.removed,
            Some(vec![Unfound {
                path: "src/app.ts".to_owned(),
                kind: "text-undecided".to_owned(),
                text: "'Save all'".to_owned(),
                count: 1,
            }])
        );
        assert_eq!(outcome.deferred.places, 1);
        assert_ne!(deferred_in(dir.path()), record);
    }

    #[test]
    fn an_update_leaves_the_record_that_another_command_wrote_meanwhile() {
        let (dir, config, _) = deferring(IN_A_VALUE);
        edit(dir.path(), "export const label = 'Save all'\n", "");
        let read = || crate::project::deferral(&config).unwrap().0;
        let deferral = read();
        assert_eq!(deferral.gone.len(), 1);
        let settle = |deferral: Deferral| settle_record(&config, UpdateMode::Manual, deferral);
        // As `intlify defer` may, once the update read the record.
        std::fs::write(dir.path().join("index.html"), "<h1>Inbox</h1>\n").unwrap();
        put_all_off(&config);
        let record = deferred_in(dir.path());
        assert_eq!(settle(deferral), Ok(None));
        assert_eq!(deferred_in(dir.path()), record);
        // The next one takes it out.
        assert_eq!(settle(read()).unwrap().unwrap().len(), 1);
        assert!(!deferred_in(dir.path()).contains("Save all"));
    }

    #[test]
    fn a_record_that_cannot_be_read_is_told_of_with_what_to_do() {
        let (dir, config, _) = deferring(IN_A_VALUE);
        let record = dir.path().join(crate::deferred::RECORD);
        let held = deferred_in(dir.path());
        std::fs::write(&record, format!("<<<<<<< ours\n{held}")).unwrap();
        let failure = update(&config).unwrap_err();
        assert_eq!(
            failure.to_string(),
            format!(
                "which places are deferred cannot be read: line 1 of {} is a mark that a merge left; take out each mark the merge left, and keep the lines between them",
                slashed(&record)
            )
        );
        std::fs::remove_file(&record).unwrap();
        std::fs::create_dir(&record).unwrap();
        assert_eq!(
            update(&config).unwrap_err().to_string(),
            format!(
                "which places are deferred cannot be read: {} is not a regular file",
                slashed(&record)
            )
        );
    }

    #[test]
    fn what_is_put_off_stays_so_though_its_project_is_asked_about_no_string_now() {
        let (dir, config, _) = deferring(IN_A_VALUE);
        let record = deferred_in(dir.path());
        let silent = ProjectConfig {
            text_check: false,
            ..config.clone()
        };
        edit(dir.path(), "'A line'", "'One line'");
        for config in [&silent, &config] {
            let outcome = super::update(config).unwrap();
            assert_eq!((outcome.removed, outcome.deferred.places), (None, 2));
            assert!(outcome.warnings.is_empty(), "{:?}", outcome.warnings);
            assert_eq!(deferred_in(dir.path()), record);
        }
        // What is gone is taken out all the same.
        edit(dir.path(), "export const label = 'Save all'\n", "");
        let outcome = super::update(&silent).unwrap();
        assert_eq!(outcome.removed.map(|removed| removed.len()), Some(1));
    }

    #[test]
    fn an_update_that_stops_leaves_the_record_of_what_is_put_off_as_it_is() {
        let (dir, config, _) = deferring(IN_A_VALUE);
        let record = deferred_in(dir.path());
        edit(
            dir.path(),
            "export const label = 'Save all'\n",
            "export const label = 'Save it'\nexport const broken = intent('{$x')\n",
        );
        for run in [update, develop] {
            assert!(matches!(run(&config), Err(IdentityFailure::Blocked(..))));
            assert_eq!(deferred_in(dir.path()), record);
        }
    }

    const IMPORTS: &str = "import { intent, noIntent } from 'intlify'\n";
    const ANNOTATION: &str = "/* @intlify { \"noIntent\": \"Values for the server\" } */\n";

    /// What an update does once `after` is written for the code `before`, both
    /// below the imports.
    fn update_after(before: &str, after: &str) -> Result<UpdateReport, IdentityFailure> {
        let (dir, config) = project_from(&format!("{IMPORTS}{before}"));
        let path = dir.path().join("src/app.ts");
        std::fs::write(path, format!("{IMPORTS}{after}")).unwrap();
        update(&config)
    }

    /// The places of the text of the one message that is declared no more once
    /// `after` is written for the code `before`.
    fn left_after(before: &str, after: &str) -> Vec<String> {
        let result = update_after(before, after);
        let Err(IdentityFailure::Undeclared(messages)) = result else {
            panic!("the update stops: {after} {result:?}");
        };
        let [message] = &messages[..] else {
            panic!("one message is named: {after} {messages:?}");
        };
        let places = std::iter::once(&message.place).chain(&message.others);
        places.map(Place::location).collect()
    }

    /// Whether the ID of the one message that is declared no more is retired
    /// once `after` is written for the code `before`.
    fn is_retired_after(before: &str, after: &str) -> bool {
        matches!(update_after(before, after), Ok(UpdateReport::Updated(changes)) if changes.retired.len() == 1)
    }

    #[test]
    fn a_message_put_in_markup_keeps_its_id_while_its_text_is_a_string_there() {
        // A warning names the text in the markup, and not the string.
        assert_eq!(
            left_after(
                "keep('<b>' + intent('Archive') + '</b>')\n",
                "keep('<b>' + 'Archive' + '</b>')\n",
            ),
            ["src/app.ts:2:14"]
        );
        assert_eq!(
            left_after(
                "keep(`<b>${intent('Archive')}</b>`)\n",
                "keep(`<b>${'Archive'}</b>`)\n",
            ),
            ["src/app.ts:2:12"]
        );
    }

    #[test]
    fn an_annotation_that_was_there_decides_about_no_message_that_was_under_it() {
        let option = |label: &str| format!("list.append(new Option({label}, 'small'))\n");
        let message = option("intent('Small')");
        let is_there = format!("{ANNOTATION}{message}");
        for (before, after, left) in [
            (
                is_there.clone(),
                format!("{ANNOTATION}{}", option("'Small'")),
                "src/app.ts:3:24",
            ),
            (
                is_there.clone(),
                format!("{ANNOTATION}{}", option("intnt('Small')")),
                "src/app.ts:3:30",
            ),
            // It moved with what is under it.
            (
                is_there,
                format!("if (list) {{\n  {ANNOTATION}  {}}}\n", option("'Small'")),
                "src/app.ts:4:26",
            ),
            // Another string under it says the same.
            (
                format!("{ANNOTATION}list.append(new Option(intent('Small'), 'Small'))\n"),
                format!("{ANNOTATION}list.append(new Option('Small', 'Small'))\n"),
                "src/app.ts:3:24",
            ),
            // That one is written in other words, each on a line of its own.
            (
                format!("{ANNOTATION}add(\n  'Small',\n  intent('Small'),\n)\n"),
                format!("{ANNOTATION}add(\n  'small',\n  'Small',\n)\n"),
                "src/app.ts:5:3",
            ),
            // It kept no other string that is asked about.
            (
                format!("{ANNOTATION}list.append(new Option(intent('Small'), '#'))\n"),
                format!("{ANNOTATION}list.append(new Option('Small', '#'))\n"),
                "src/app.ts:3:24",
            ),
            (
                format!("{ANNOTATION}add({{ ['size']: intent('Small') }})\n"),
                format!("{ANNOTATION}add({{ ['size']: 'Small' }})\n"),
                "src/app.ts:3:17",
            ),
            // The text is under one that has nothing to do with the message.
            (
                format!("{message}{ANNOTATION}const sizes = ['Large']\n"),
                format!("{ANNOTATION}const sizes = ['Large', 'Small']\n"),
                "src/app.ts:3:25",
            ),
        ] {
            assert_eq!(left_after(&before, &after), [left], "{after}");
        }
    }

    #[test]
    fn an_annotation_that_was_there_is_told_from_one_more_that_says_the_same() {
        let option =
            |label: &str| format!("{ANNOTATION}list.append(new Option({label}, 'small'))\n");
        let before = option("intent('Small')");
        let is_gone = option("'Small'");
        let sizes = format!("{ANNOTATION}sizes.push('large')\n");
        for (after, left) in [
            (format!("{sizes}{is_gone}"), "src/app.ts:5:24"),
            (format!("{is_gone}{sizes}"), "src/app.ts:3:24"),
            (format!("{sizes}{is_gone}{sizes}"), "src/app.ts:5:24"),
            (
                format!("if (list) {{\n{sizes}{is_gone}}}\n"),
                "src/app.ts:6:24",
            ),
        ] {
            assert_eq!(left_after(&before, &after), [left], "{after}");
        }
    }

    #[test]
    fn an_annotation_that_was_there_is_the_same_whatever_is_written_above_it() {
        // One that says the same comes above it, before code that starts as
        // the code below the one there is.
        let command = |id: &str, label: &str| {
            format!("{ANNOTATION}add({{\n  id: '{id}',\n  label: {label}\n}})\n")
        };
        let before = format!("{}add({{}})\n", command("copy", "intent('Copy')"));
        let cut = command("cut", "intent('Cut')");
        for (label, column) in [("'Copy'", 10), ("intnt('Copy')", 16)] {
            let copy = command("copy", label);
            for (after, line) in [
                (format!("{cut}{copy}add({{}})\n"), 10),
                (format!("{copy}{cut}add({{}})\n"), 5),
                (format!("{cut}{copy}add({{ more: true }})\n"), 10),
            ] {
                assert_eq!(
                    left_after(&before, &after),
                    [format!("src/app.ts:{line}:{column}")],
                    "{after}"
                );
            }
        }
    }

    #[test]
    fn an_annotation_that_falls_on_a_message_decides_about_none() {
        // What it was above is gone, and it is above what is left of a message
        // that was below that.
        let sizes = format!("{ANNOTATION}const sizes = ['Small']\n");
        for label in ["'Small'", "intnt('Small')"] {
            let option = |label: &str| format!("list.append(new Option({label}))\n");
            let before = format!("{sizes}{}", option("intent('Small')"));
            let after = format!("{ANNOTATION}{}", option(label));
            let column = option(label).find('\'').unwrap() + 1;
            assert_eq!(
                left_after(&before, &after),
                [format!("src/app.ts:3:{column}")],
                "{after}"
            );
        }
    }

    #[test]
    fn a_message_under_an_annotation_is_told_from_a_string_that_looks_the_same() {
        // `noIntent()` keeps the string now, and what is left of the message
        // looks as the string did.
        let rows = |one: &str, other: &str| {
            format!("{ANNOTATION}const rows = [\n  row({one}),\n  row({other}),\n]\n")
        };
        assert_eq!(
            left_after(
                &rows("'Small'", "intent('Small')"),
                &rows("noIntent('Small', 'A name')", "'Small'")
            ),
            ["src/app.ts:5:7"]
        );
    }

    #[test]
    fn a_message_whose_import_is_misspelt_keeps_its_id_under_an_annotation() {
        let source =
            format!("{IMPORTS}{ANNOTATION}list.append(new Option(intent('Small'), 'small'))\n");
        let (dir, mut config) = project_from(&source);
        edit(dir.path(), "{ intent,", "{ intnt,");
        // It is so whether or not the strings are asked about.
        for text_check in [true, false] {
            config.text_check = text_check;
            assert_eq!(
                undeclared_in(&config),
                [("src/app.ts:3:31".to_owned(), "'Small'".to_owned())]
            );
        }
    }

    #[test]
    fn an_annotation_whose_reason_is_new_decides_about_a_message_that_is_none_now() {
        let is_there = "list.append(new Option(intent('Small'), noIntent('small', 'A value')))\n";
        let kept = format!("{ANNOTATION}list.append(new Option('Small', 'small'))\n");
        let of_its_own = kept.replace("Values", "Names and values");
        let sizes = format!("{ANNOTATION}const sizes = ['large']\n");
        for (before, after) in [
            (is_there.to_owned(), kept.clone()),
            (format!("{sizes}{is_there}"), format!("{sizes}{of_its_own}")),
            // It is another reason of the one that was above the message.
            (kept.replace("'Small'", "intent('Small')"), of_its_own),
        ] {
            assert!(is_retired_after(&before, &after), "{after}");
        }
        // One gave the reason before, there or elsewhere.
        for (before, after, left) in [
            (
                format!("{is_there}{sizes}"),
                format!("{kept}{sizes}"),
                "src/app.ts:3:24",
            ),
            (
                format!("{sizes}{is_there}"),
                format!("{sizes}{kept}"),
                "src/app.ts:5:24",
            ),
            (format!("{sizes}{is_there}"), kept, "src/app.ts:3:24"),
        ] {
            assert_eq!(left_after(&before, &after), [left], "{after}");
        }
    }

    #[test]
    fn a_reason_that_an_annotation_of_another_file_gave_is_new_to_the_file() {
        // An update keeps the source of a file that holds a message.
        let sizes = format!("{IMPORTS}{ANNOTATION}toast(intent('Large'), ['large'])\n");
        let (dir, config) = project_from(&format!("{IMPORTS}toast(intent('Small'))\n"));
        let write = |file: &str, code: &str| {
            std::fs::write(dir.path().join(file), code).unwrap();
            update(&config)
        };
        write("src/sizes.ts", &sizes).unwrap();
        let kept = format!("{IMPORTS}{ANNOTATION}toast('Small')\n");
        let Ok(UpdateReport::Updated(changes)) = write("src/app.ts", &kept) else {
            panic!("the annotation decides");
        };
        assert_eq!(changes.retired.len(), 1);
    }

    #[test]
    fn an_annotation_that_comes_beside_one_with_its_reason_makes_none_of_them_new() {
        // The message was in a function of its own, so under none.
        let save = |given: &str| format!("{ANNOTATION}on('save', {given})\n");
        let before = save("() => toast(intent('Saved'))");
        let open = format!("{ANNOTATION}on('open', open)\n");
        for (after, left) in [
            (save("toaster('Saved')"), "src/app.ts:3:20"),
            (
                format!("{}{open}", save("toaster('Saved')")),
                "src/app.ts:3:20",
            ),
            (
                format!("{open}{}", save("toaster('Saved')")),
                "src/app.ts:5:20",
            ),
        ] {
            assert_eq!(left_after(&before, &after), [left], "{after}");
        }
    }

    #[test]
    fn an_annotation_keeps_what_the_edit_left_under_it_and_nothing_it_wrote_there() {
        let far = "add(0)\nadd(1)\nadd(2)\n";
        let message = "list.append(new Option(intent('Small')))\n";
        let of = |sizes: &str| format!("{ANNOTATION}{sizes}\n{far}");
        let before = format!("{}{message}", of("const SIZES = ['Small', 'Large']"));
        for sizes in [
            "const SIZES = ['Small', 'Large']",
            "export const SIZES = ['Small', 'Large']",
            "const SIZES = ['Small', 'Medium', 'Large'] as const",
            "const SIZES = ['Tiny', 'Small', 'Large']",
            "const SIZES = ['Small']",
            "const SIZES = ['Small'].map(sized)",
            "const NAMES = ['Small', 'Large']",
            "const NAMES = ['Large', 'Small']",
        ] {
            assert!(is_retired_after(&before, &of(sizes)), "{sizes}");
        }
        // It was the last one, and another comes right after it.
        assert!(is_retired_after(
            &format!("{}{message}", of("const SIZES = ['Small']")),
            &of("const SIZES = ['Small', 'Large']")
        ));
        // The text of the message may have come there in place of the string.
        for (sizes, column) in [
            ("const SIZES = [{ value: 1, label: 'Small' }, 'Large']", 35),
            ("const SIZES = [['s', 'Small'], ['l', 'Large']]", 22),
            ("const SIZES = ['Small', 'Large', 'Small']", 34),
            ("const SIZES = ['Large', { size: 'Small' }]", 33),
        ] {
            assert_eq!(
                left_after(&before, &of(sizes)),
                [format!("src/app.ts:3:{column}")],
                "{sizes}"
            );
        }
        // It is not kept now.
        assert_eq!(
            left_after(&before, &format!("const NAMES = ['Small', 'Large']\n{far}")),
            ["src/app.ts:2:16"]
        );
    }

    #[test]
    fn a_string_is_the_message_where_the_name_of_the_other_one_is_there_still() {
        let list = |item: &str| format!("{ANNOTATION}const SIZES = [{item}]\n");
        let before = list("h('option', { value: 'Small' }, intent('Small'))");
        // The value says something else now.
        let after = list("{ value: 'small', label: 'Small' }");
        assert_eq!(left_after(&before, &after), ["src/app.ts:3:41"]);
        // What was given it is given to something else.
        let before = list("\n  option(intent('Small'), 'Small'),\n");
        let after = list("\n  h('option', { value: 'small' }, 'Small'),\n");
        assert_eq!(left_after(&before, &after), ["src/app.ts:4:35"]);
        // Its name is another one.
        let before = list("h('option', { value: 'Small' }), intent('Small')");
        assert!(is_retired_after(&before, &list("{ id: 'Small' }")));
    }

    #[test]
    fn a_message_is_named_though_one_that_says_the_same_moved_above_it() {
        // An update tells the messages by their lines, and takes the one that
        // goes on for the one that is broken.
        let message = "'Name', intent('Name')";
        let broken = "'name', 'Name'";
        let of = |name: &str, call: &str, given: &str| {
            format!("export function {name}(view) {{\n{ANNOTATION}  view.{call}({given})\n}}\n\n")
        };
        let members = of("memberTable", "sorted", message);
        let before = format!("{}{members}", of("fileTable", "column", message));
        let after = format!("{members}{}", of("fileTable", "column", broken));
        assert_eq!(left_after(&before, &after), ["src/app.ts:9:23"]);
        let of = |name: &str, first: &str, other: &str| {
            format!("{ANNOTATION}export const {name} = [\n  [{first}],\n  ['{other}', intent('{other}')],\n]\n\n")
        };
        let members = of("MEMBERS", message, "Role");
        let before = format!("{}{members}", of("FILES", message, "Size"));
        let after = format!("{members}{}", of("FILES", broken, "Size"));
        assert_eq!(left_after(&before, &after), ["src/app.ts:10:12"]);
    }

    #[test]
    fn a_string_that_moved_under_its_annotation_is_the_one_that_was_there() {
        // It is elsewhere in the list, or its call is below the other one.
        let list = |name: &str, items: &str| format!("{ANNOTATION}const {name} = [{items}]\n");
        let before = |items: &str| format!("{}show(intent('Small'))\n", list("SIZES", items));
        let sizes = before("'Small', 'Large', 'Huge'");
        let moved = "'Large', 'Huge', 'Small'";
        assert!(is_retired_after(&sizes, &list("SIZES", moved)));
        // It may be the message where the list is another.
        assert_eq!(
            left_after(&sizes, &list("NAMES", moved)),
            ["src/app.ts:3:33"]
        );
        let sizes = before("\n  add('Small', 1),\n  add('Large', 2),\n");
        for name in ["SIZES", "NAMES"] {
            let moved = list(name, "\n  add('Large', 2),\n  add('Small', 3),\n");
            assert!(is_retired_after(&sizes, &moved), "{name}");
        }
        // The list is below the rest now, and says something else besides.
        let (rest, message) = ("f(1)\n".repeat(20), "show(intent('Small'))\n");
        let list = |other: &str| format!("{ANNOTATION}sizes = ['Small', '{other}']\n");
        let before = format!("{}{message}{rest}", list("Large"));
        assert!(is_retired_after(
            &before,
            &format!("{rest}{}", list("Huge"))
        ));
        // It is in another function too.
        let of = |name: &str, other: &str| format!("function {name}() {{\n{}}}\n", list(other));
        let before = format!("{}{message}{rest}", of("small", "Large"));
        let after = format!("{rest}{}", of("sized", "Huge"));
        assert!(is_retired_after(&before, &after));
    }

    #[test]
    fn a_string_that_is_kept_anew_leaves_the_others_as_they_were() {
        // One is given to what the message was, and was there before.
        let shown = format!("{ANNOTATION}show('Small')\n");
        let before = format!("{ANNOTATION}track('Small')\nshow(intent('Small'))\n{shown}");
        let track = ANNOTATION.replace("Values", "Names of sizes") + "track('Small', 1)\n";
        assert!(is_retired_after(&before, &format!("{track}{shown}")));
    }

    #[test]
    fn a_string_that_another_call_is_around_now_is_the_one_that_was_there() {
        // The message beside it is gone, and it is on a line the edit wrote.
        let rows = |given: &str| format!("const rows = {given}\n");
        let was = rows("[{ id: 'Small', label: intent('Small') }]");
        for given in ["new Set([{ id: 'Small' }])", "sorted([{ id: 'Small' }])"] {
            for annotation in ["", ANNOTATION] {
                let [was, is] = [&was, &rows(given)].map(|rows| format!("{annotation}{rows}"));
                assert!(is_retired_after(&was, &is), "{is}");
            }
        }
        // It is given to what the message was.
        for (given, column) in [
            ("new Set([{ label: 'Small' }])", 32),
            ("sorted([{ label: 'Small' }])", 31),
        ] {
            assert_eq!(
                left_after(&was, &rows(given)),
                [format!("src/app.ts:2:{column}")],
                "{given}"
            );
        }
        // So was the string that was there, in another call.
        let was = rows("[add({ label: 'Small' }), track({ label: intent('Small') })]");
        assert_eq!(
            left_after(&was, &rows("[send({ label: 'Small' })]")),
            ["src/app.ts:2:29"]
        );
    }

    #[test]
    fn a_message_whose_function_is_imported_from_the_runtime_keeps_its_id() {
        let source = |import: &str| format!("{import}export const save = () => intent('Save')\n");
        let (dir, config) = project_from(&source("import { intent } from 'intlify'\n"));
        for import in [
            "import { intent } from 'intlify/runtime'\n",
            "import { createLocalizer, intent } from 'intlify/runtime'\n",
            "const { intent } = await import('intlify/runtime')\n",
        ] {
            std::fs::write(dir.path().join("src/app.ts"), source(import)).unwrap();
            assert_eq!(
                undeclared_in(&config),
                [("src/app.ts:2:34".to_owned(), "'Save'".to_owned())],
                "{import}"
            );
        }
    }

    #[test]
    fn a_message_whose_attribute_is_misspelt_keeps_its_id() {
        let source = |name: &str| {
            format!("document.querySelector('button')!.setAttribute('{name}', 'Close the menu')\n")
        };
        let (dir, config) = project_from(&source("aria-label"));
        std::fs::write(dir.path().join("src/app.ts"), source("aria-labl")).unwrap();
        assert_eq!(
            undeclared_in(&config),
            [("src/app.ts:1:61".to_owned(), "'Close the menu'".to_owned())]
        );
    }

    #[test]
    fn a_string_that_was_decided_about_is_none_that_is_not_now() {
        let option = |given: &str| format!("add(new Option({given}))\n");
        let before = option("intent('Small'), noIntent('Small', 'The value')");
        for (after, left) in [
            (option("'Small'"), "src/app.ts:2:16"),
            (option("'', 'Small'"), "src/app.ts:2:20"),
            (
                option("'Small', noIntent('Small', 'The value')"),
                "src/app.ts:2:16",
            ),
        ] {
            assert_eq!(left_after(&before, &after), [left], "{after}");
        }
        for after in [
            "'', noIntent('Small', 'The value')",
            "noIntent('Small', 'Its name')",
        ] {
            assert!(is_retired_after(&before, &option(after)), "{after}");
        }
        // An annotation decided about it, and is there or is gone.
        let sizes = "const sizes = ['Small']\n";
        let is_there = format!("{ANNOTATION}{sizes}");
        let before = format!("{is_there}{}", option("intent('Small')"));
        assert!(is_retired_after(&before, &is_there));
        assert_eq!(left_after(&before, sizes), ["src/app.ts:2:16"]);
        // It did not have to while `noIntent()` did.
        let add = |given: &str| format!("{ANNOTATION}add({{ {given} }})\n");
        assert_eq!(
            left_after(
                &add("label: intent('Small'), event: noIntent('Small', 'Its name')"),
                &add("label: '', event: 'Small'")
            ),
            ["src/app.ts:3:25"]
        );
    }

    #[test]
    fn a_string_that_no_edit_touched_is_what_it_was_whatever_function_it_is_in() {
        for code in [
            "done.then(() => {\nLINE  state.value = 'Saved'\n})\n",
            "[1].forEach(function () {\nLINE  state.value = 'Saved'\n})\n",
            "done.then(() => {\nLINE  return 'Saved'\n})\n",
            "setTimeout(() => {\nLINE  track('Saved')\n}, 10)\n",
        ] {
            let [before, after] =
                ["  toast(intent('Saved'))\n", ""].map(|line| code.replace("LINE", line));
            assert!(is_retired_after(&before, &after), "{after}");
        }
    }

    #[test]
    fn a_text_given_to_what_shows_none_is_decided_about_by_its_place() {
        for (before, after) in [
            (
                "throw new Error(intent('Not saved'))\n",
                "throw new Error('Not saved')\n",
            ),
            (
                "alert(intent('Not saved'))\n",
                "console.warn('Not saved')\n",
            ),
            ("el.title = intent('small')\n", "el.className = 'small'\n"),
        ] {
            assert!(is_retired_after(before, after), "{after}");
        }
    }

    #[test]
    fn each_string_that_may_be_left_of_a_message_is_named() {
        let title = "el.title = intent('Active')\n";
        let calls = |name: &str| -> String {
            let calls = (1..=3).map(|n| format!("{name}('Active', {n})\nadd({n})\n"));
            calls.collect()
        };
        // Each is given to something else than before, and is in its place.
        let before = format!("add(0)\n{title}add(0)\n{}", calls("track"));
        let after = format!("add(0)\nadd(0)\n{}", calls("log"));
        assert!(is_retired_after(&before, &after));
        // One that is where the message was is what is left of it.
        let there = after.replacen("add(0)\n", "add(0)\nel.titl = 'Active'\n", 1);
        assert_eq!(left_after(&before, &there), ["src/app.ts:3:11"]);
        // Of several there, each may be.
        let block = "if (el) {\n  track('Active')\n  log('Active')\n}\n";
        assert_eq!(
            left_after(title, block),
            ["src/app.ts:3:9", "src/app.ts:4:7"]
        );
    }

    #[test]
    fn a_long_message_that_is_misspelt_is_named_by_its_start() {
        let long = format!("'{}'", "Save the page you are on. ".repeat(3));
        let source = |import: &str| {
            format!(
                "import {{ intent }} from '{import}'\nexport const save = () => intent({long})\n"
            )
        };
        let (dir, config) = project_from(&source("intlify"));
        std::fs::write(dir.path().join("src/app.ts"), source("intlif")).unwrap();
        let Err(IdentityFailure::Undeclared(messages)) = update(&config) else {
            panic!("the update stops");
        };
        let named = &messages[0].place;
        assert_eq!(*named, place(2, 34, &excerpt(&long)));
        assert!(named.text.len() < long.len());
    }

    #[test]
    fn a_string_of_another_unit_does_not_keep_the_id_of_a_message() {
        // It is where the text is that `noIntent()` keeps in this unit.
        let unit = |saved: &str| {
            format!(
                "import {{ intent, noIntent }} from 'intlify'\nexport const save = () => {saved}\n"
            )
        };
        let (dir, config) = project_from(&unit("intent('Save')"));
        let write = |name: &str, saved: &str| {
            std::fs::write(dir.path().join("src").join(name), unit(saved)).unwrap();
        };
        write("b.ts", "anything('Save')");
        write("app.ts", "noIntent('Save', 'A name')");
        let Ok(UpdateReport::Updated(changes)) = update(&config) else {
            panic!("the update retires it");
        };
        assert_eq!(changes.retired.len(), 1);
    }

    #[test]
    fn a_message_another_warning_names_does_not_keep_the_id_of_one_that_is_gone() {
        // Its markup is only formatted to text, which is warned of.
        let bold = |element: &str, quote: char| {
            format!("  document.querySelector('{element}')!.textContent = intent({quote}{{#b}}Save{{/b}}{quote})\n")
        };
        let source = |lines: &str| {
            format!("import {{ intent }} from 'intlify'\nexport function render(): void {{\n{lines}}}\n")
        };
        let two = bold("#one", '\'') + &bold("#two", '\'');
        let (dir, config) = project_from(&source(&two));
        std::fs::write(dir.path().join("src/app.ts"), source(&bold("#both", '"'))).unwrap();
        let items = stopped_at(&config);
        assert_eq!(named_by_each(&items), [2]);
        // The ID of one is kept, and that of the other goes.
        let Unestablished::Declaration(at, _, candidates) = &items[0] else {
            panic!("the declaration stops");
        };
        let choice = keep(&at.location(), &candidates[0].id);
        let outcome = super::confirm(&config, &[choice]).unwrap();
        assert_eq!(outcome.warnings[0].reason, "markup-not-assembled");
        let UpdateReport::Updated(changes) = outcome.report else {
            panic!("the update retires one");
        };
        assert_eq!((changes.continued.len(), changes.retired.len()), (1, 1));
    }

    #[test]
    fn an_update_that_left_messages_undeclared_says_where_they_are_and_what_to_do() {
        let mut messages: Vec<Undeclared> = (1..=SHOWN + 1)
            .map(|line| undeclared(place(line, 5, "'Save'"), &format!("id-{line}")))
            .collect();
        let one = IdentityFailure::Undeclared(messages[..1].to_vec()).to_string();
        assert_eq!(
            one,
            "1 message(s) are declared no more, but their text is still there, so nothing was updated:\n  src/app.ts:1:5  'Save'\n    id-1\nMend what broke each, such as a misspelt import or property, so that it is declared as it was, and it keeps its ID and translations. To go on without it, keep its text as written wherever it is named here, with `noIntent()` or an annotation whose reason is new to the file, or remove it."
        );
        // The others that may be it come with the first.
        messages[0].others = vec![place(8, 5, "'Save'"), place(9, 7, "'Save'")];
        let several = IdentityFailure::Undeclared(messages[..1].to_vec()).to_string();
        assert!(
            several.contains("    id-1\n    or at src/app.ts:8:5 and src/app.ts:9:7\nMend "),
            "{several}"
        );
        let many = IdentityFailure::Undeclared(messages.clone());
        assert!(
            many.report(&[])
                .contains(&format!("    id-{SHOWN}\n  and 1 more; to see them all, run:\n    intlify registry update --json\nMend ")),
            "{many}"
        );
        let options = ["--config", "web.json"].map(str::to_owned);
        assert!(
            many.report(&options)
                .contains("run:\n    intlify registry update --config web.json --json\nMend "),
            "{many}"
        );
        messages.truncate(SHOWN);
        let all = IdentityFailure::Undeclared(messages).to_string();
        assert!(all.contains(&format!("    id-{SHOWN}\nMend ")), "{all}");
    }

    #[test]
    fn an_update_stopped_at_a_choice_names_the_messages_commented_out() {
        let (dir, config, ids) = project();
        edit(dir.path(), "  save.textContent", "  // save.textContent");
        edit(dir.path(), "'Draft'", "\"The draft\"");
        for result in [update(&config), develop(&config)] {
            let Err(IdentityFailure::Unresolved(items, commented)) = result else {
                panic!("the update stops at the draft");
            };
            assert_eq!(named_by_each(&items), [1]);
            assert_eq!(commented, [(place(6, 25, "'Save'"), ids["'Save'"].clone())]);
        }
    }

    #[test]
    fn a_message_that_is_misspelt_is_named_before_any_choice() {
        let (dir, config, ids) = project();
        edit(dir.path(), "  save.textContent", "  save.textContents");
        edit(dir.path(), "'Draft'", "\"The draft\"");
        assert_eq!(
            update(&config),
            Err(IdentityFailure::Undeclared(vec![undeclared(
                place(6, 23, "'Save'"),
                &ids["'Save'"]
            )]))
        );
    }

    #[test]
    fn a_message_that_is_misspelt_beside_a_new_one_is_named_before_any_choice() {
        let (dir, config, ids) = project();
        // The new one is where the message was, and could take its ID.
        edit(
            dir.path(),
            "  save.textContent = 'Save'\n",
            "  save.textContents = 'Save'\n  save.append(intent('Keep a copy'))\n",
        );
        for result in [update(&config), develop(&config)] {
            assert_eq!(
                result,
                Err(IdentityFailure::Undeclared(vec![undeclared(
                    place(6, 23, "'Save'"),
                    &ids["'Save'"]
                )]))
            );
        }
        edit(dir.path(), "save.textContents", "save.textContent");
        let Ok(UpdateReport::Updated(changes)) = update(&config) else {
            panic!("the new one alone has a new ID");
        };
        assert_eq!((changes.kept, changes.allocated.len()), (3, 1));
    }

    #[test]
    fn a_message_commented_out_above_a_new_one_is_named_with_the_choice() {
        let (dir, config, ids) = project();
        edit(
            dir.path(),
            "  save.textContent = 'Save'\n",
            "  // save.textContent = 'Save'\n  save.append(intent('Keep a copy'))\n",
        );
        for result in [update(&config), develop(&config)] {
            let Err(IdentityFailure::Unresolved(items, commented)) = result else {
                panic!("the update stops at the new one");
            };
            assert_eq!(offered_to_each(&items), [("'Keep a copy'", vec!["'Save'"])]);
            assert_eq!(commented, [(place(6, 25, "'Save'"), ids["'Save'"].clone())]);
        }
    }

    #[test]
    fn a_message_commented_out_above_its_text_written_anew_is_not_named() {
        let (dir, config, ids) = project();
        edit(
            dir.path(),
            "  save.textContent = 'Save'\n",
            "  // save.textContent = 'Save'\n  save.append(intent('Save'))\n",
        );
        let Err(IdentityFailure::Unresolved(items, commented)) = update(&config) else {
            panic!("the update stops at the new one");
        };
        let [offered] = candidates_at(&items, 7, 22) else {
            panic!("one candidate: {items:?}");
        };
        assert_eq!(offered, &own(&ids["'Save'"], "'Save'"));
        assert_eq!(commented, []);
    }

    #[test]
    fn of_two_messages_with_one_text_the_one_commented_out_is_named() {
        let lines = [
            "import { intent } from 'intlify'",
            "add(intent('Cancel'), intent('Open'))",
            "const more = () => {",
            "  add(intent('Cancel'))",
            "}",
        ];
        let (dir, config) = project_from(&lines.join("\n"));
        let last = declared_last(&config);
        let after = [
            lines[0],
            "add(intent('Open'))",
            lines[2],
            "  // add(intent('Cancel'))",
            lines[4],
        ];
        std::fs::write(dir.path().join("src/app.ts"), after.join("\n")).unwrap();
        let Err(IdentityFailure::Unresolved(_, commented)) = update(&config) else {
            panic!("the update stops at the other");
        };
        assert_eq!(commented, [(place(4, 17, "'Cancel'"), last)]);
    }

    #[test]
    fn a_message_that_moved_is_not_named_for_a_comment_that_says_the_same() {
        // The edit shows that 'Save' is new where it is, so it may have moved.
        let (dir, config) = project_from(&functions(&[("save", "Save")]));
        let after = functions(&[
            ("later", "Try again later"),
            ("print", "Print"),
            ("save", "Save"),
        ]);
        let path = dir.path().join("src/app.ts");
        std::fs::write(path, after + "// It says 'Save'.\n").unwrap();
        let Err(IdentityFailure::Unresolved(items, commented)) = update(&config) else {
            panic!("the update stops at it");
        };
        assert_eq!(candidates_at(&items, 8, 34).len(), 1);
        assert_eq!(commented, []);
    }

    #[test]
    fn a_message_that_may_have_moved_is_asked_about_though_its_text_is_where_it_was() {
        let (dir, config, ids) = project();
        edit(
            dir.path(),
            "heading.textContent = intent('Welcome')",
            "heading.textContents = 'Welcome'",
        );
        edit(
            dir.path(),
            "  draft.textContent = 'Draft'\n",
            "  draft.textContent = 'Draft'\n  draft.append(intent('Welcome'))\n",
        );
        let Err(IdentityFailure::Unresolved(items, commented)) = update(&config) else {
            panic!("the update stops at the new one");
        };
        let Unestablished::Declaration(new, _, candidates) = &items[0] else {
            panic!("the new one stops: {items:?}");
        };
        assert_eq!(new.text, "'Welcome'");
        let offered: Vec<&str> = candidates.iter().map(|one| one.id.as_str()).collect();
        assert_eq!(offered, [ids["'Welcome'"].as_str()]);
        assert_eq!(commented, []);
    }

    #[test]
    fn messages_commented_out_are_said_with_the_places() {
        let commented = |count: usize| -> Vec<(Place, String)> {
            (1..=count)
                .map(|line| (place(line, 5, "'Save'"), format!("id-{line}")))
                .collect()
        };
        assert_eq!(uncomment_first(&commented(0), NAMED_PLACES), None);
        assert_eq!(
            uncomment_first(&commented(1), NAMED_PLACES).unwrap(),
            "1 message is commented out, at src/app.ts:1:5: if it is to come back, uncomment it first, which keeps its ID and its translations."
        );
        assert_eq!(
            uncomment_first(&commented(5), NAMED_PLACES).unwrap(),
            "5 messages are commented out, at src/app.ts:1:5, src/app.ts:2:5, src/app.ts:3:5, and 2 more places: if they are to come back, uncomment them first, which keeps their IDs and their translations."
        );
        let items = [stopped(place(3, 7, "'a'"), vec![])];
        let report = unresolved_report(&items, &commented(1), Form::WHOLE, &[], &[]);
        assert!(
            report.contains("\n1 message is commented out, at src/app.ts:1:5: if it is to come back, uncomment it first, which keeps its ID and its translations.\nTo give each declaration a new ID, run:\n"),
            "{report}"
        );
        // A report with room for fewer items names fewer of them.
        for (items, named) in [(5, 3), (3, 3), (2, 2), (1, 1), (0, 1)] {
            let form = Form {
                items,
                ..Form::WHOLE
            };
            let stopping = [stopped(place(30, 7, "'a'"), vec![])];
            let report = unresolved_report(&stopping, &commented(5), form, &[], &[]);
            let line = report
                .lines()
                .find(|line| line.contains(" commented out, "));
            let line = line.unwrap();
            assert_eq!(line.matches("src/app.ts:").count(), named, "{line}");
            assert!(
                line.contains(&format!(" {} more places: ", 5 - named)),
                "{line}"
            );
        }
    }

    #[test]
    fn a_retired_id_is_told_with_where_its_message_was() {
        let (dir, config, ids) = project();
        // What comes before it changed as well.
        edit(
            dir.path(),
            "  save.textContent = 'Save'\n  heading.textContent = intent('Welcome')\n",
            "",
        );
        let Ok(UpdateReport::Updated(changes)) = update(&config) else {
            panic!("the update retires both");
        };
        assert_eq!(
            changes.retired,
            [
                retired_at(&ids["'Save'"], &place(6, 22, "'Save'")),
                retired_at(&ids["'Welcome'"], &place(7, 32, "'Welcome'")),
            ]
        );
    }

    #[test]
    fn a_retired_message_is_told_by_the_name_its_file_has() {
        let (dir, config) = project_from("");
        let file = dir.path().join("src/cafe\u{301}.ts");
        std::fs::write(&file, lines_of(2)).unwrap();
        update(&config).unwrap();
        let retired = || {
            let Ok(UpdateReport::Updated(changes)) = update(&config) else {
                panic!("the update retires one");
            };
            let [retired] = &changes.retired[..] else {
                panic!("{:?}", changes.retired);
            };
            retired.was.clone()
        };
        std::fs::write(&file, lines_of(1)).unwrap();
        assert_eq!(retired(), former("src/cafe\u{301}.ts:3:32"));
        // A file that is gone has the name the registry knows it by.
        std::fs::remove_file(&file).unwrap();
        let gone = Former {
            is_read: false,
            ..former("src/caf\u{e9}.ts:2:32")
        };
        assert_eq!(retired(), gone);
    }

    #[test]
    fn every_id_an_update_retires_is_told_with_its_message() {
        let (dir, config) = project_of(SHOWN + 2);
        std::fs::write(dir.path().join("src/app.ts"), lines_of(1)).unwrap();
        let Ok(UpdateReport::Updated(changes)) = update(&config) else {
            panic!("the update retires all but the first");
        };
        let told: Vec<String> = changes
            .retired
            .iter()
            .enumerate()
            .map(|(index, one)| {
                let (id, line, message) = (&one.id, index + 3, index + 1);
                format!("retired    {id}  was at src/app.ts:{line}:32  'M{message}'")
            })
            .collect();
        assert_eq!(told.len(), SHOWN + 1);
        assert_eq!(changes.retirements(), told);
        // A development session says it as well.
        assert_eq!(
            changes.in_short(),
            format!(
                "0 continued, 0 allocated, 6 retired\n  {}",
                told.join("\n  ")
            )
        );
    }

    /// What an update did that retired `count` IDs, each in a file with a name
    /// of `length` letters.
    fn retiring(count: usize, length: usize) -> Changes {
        let gone = (0..count).map(|n| {
            let place = Place {
                path: format!("src/{}{n}.ts", "a".repeat(length)),
                line: 1,
                column: 9,
                text: "'Save'".to_owned(),
            };
            crate::test_support::retired_at(&format!("{n:032x}"), &place)
        });
        Changes {
            retired: gone.collect(),
            ..Changes::default()
        }
    }

    #[test]
    fn the_retired_ids_past_the_first_are_counted_down_to_the_last_one() {
        let told = retiring(3, 1);
        let lines = told.retirements();
        let text = |rows| {
            told.retired_text(Form {
                rows,
                ..Form::WHOLE
            })
        };
        for shown in 0..3 {
            let mut first = text::indented(&lines[..shown]);
            let _ = write!(first, "  and {} more, in src/a", 3 - shown);
            assert!(text(shown).starts_with(&first), "{}", text(shown));
        }
        assert_eq!(text(3), text::indented(&lines));
        // The files of the others are as many as a report has room for.
        let form = Form {
            rows: 1,
            items: 1,
            ..Form::WHOLE
        };
        let text = told.retired_text(form);
        assert!(
            text.contains("  and 2 more, in src/a1.ts and 1 more file; until the next update, "),
            "{text}"
        );
    }

    #[test]
    fn a_development_session_says_as_many_retired_ids_as_there_is_room_for() {
        // With long paths these are fewer than a few, as are the files of the
        // others, but the first is there however long it is.
        for (length, shown, files) in [
            (1, 40, 0),
            (60, 25, 5),
            (300, 6, 5),
            (500, 4, 3),
            (900, 2, 2),
            (1_500, 1, 1),
            (ASIDE, 1, 0),
        ] {
            let said = retiring(40, length).in_short();
            let case = format!("{length}: {}, {said}", said.len());
            assert_eq!(said.len() <= ASIDE, length < ASIDE, "{case}");
            assert_eq!(said.matches("\n  retired ").count(), shown, "{case}");
            let others = said.lines().find(|line| line.starts_with("  and "));
            let named = others.map_or(0, |others| others.matches(".ts").count());
            assert_eq!(named, files, "{case}");
        }
    }

    /// `count` declarations that stopped an update, each with as many IDs as
    /// a text names, of messages of `letters` letters of three bytes in files
    /// whose paths take `length` bytes.
    fn crowded(count: usize, letters: usize, length: usize) -> Vec<Unestablished> {
        let text = format!("'{}'", "\u{8a33}".repeat(letters));
        let path = |n: usize| format!("src/{n:0width$}.ts", width = length - "src/.ts".len());
        let former = |n: usize, at: usize| Candidate {
            id: format!("{:032x}", n * CANDIDATES_SHOWN + at),
            text: text.clone(),
            same: false,
            removed: Some(former(&format!("{}:{}:20", path(n), at + 1))),
        };
        let candidates = |n| (0..CANDIDATES_SHOWN).map(move |at| former(n, at));
        let declaration = |n: usize| {
            let at = Place {
                path: path(n),
                ..place(3, 20, "'New'")
            };
            let reason = gap_reason(BasisGap::EditAtBoundary).to_owned();
            Unestablished::Declaration(at, reason, candidates(n).collect())
        };
        (0..count).map(declaration).collect()
    }

    /// The commands `said` tells a reader to run.
    fn commands_of(said: &str) -> Vec<&str> {
        let lines = said.lines().map(str::trim_start);
        lines.filter(|line| line.starts_with("intlify ")).collect()
    }

    #[test]
    fn what_needs_an_id_chosen_is_said_in_brief_past_the_bound_of_a_command() {
        for (letters, length, shown, named) in [
            (20, 16, 5, CANDIDATES_SHOWN),
            (60, 16, 5, CANDIDATES_IN_BRIEF),
            (60, 120, 5, CANDIDATES_IN_BRIEF),
            (60, 300, 2, CANDIDATES_IN_BRIEF),
            (60, 500, 1, CANDIDATES_IN_BRIEF),
        ] {
            let failure = IdentityFailure::Unresolved(crowded(5, letters, length), Vec::new());
            let said = failure.report(&[]);
            let case = format!("{letters} {length}: {}", said.len());
            assert!((ASIDE..=FAILED).contains(&said.len()), "{case}");
            assert_eq!(said.matches("\n  src/").count(), shown, "{case}");
            assert_eq!(
                said.matches("\n    the update removed ").count(),
                shown * named,
                "{case}"
            );
        }
    }

    #[test]
    fn a_production_build_names_fewer_that_need_an_id_chosen_than_a_command() {
        for (length, shown) in [(16, 5), (60, 4), (160, 2), (300, 1), (400, 0)] {
            let failure = IdentityFailure::Unresolved(crowded(5, 60, length), Vec::new());
            let said = failure.report_in(Mode::Production, &[]);
            let case = format!("{length}: {}", said.len());
            assert!((ASIDE..=STOPPED).contains(&said.len()), "{case}");
            assert_eq!(said.matches("\n  src/").count(), shown, "{case}");
        }
    }

    #[test]
    fn what_needs_an_id_chosen_is_said_in_brief_where_there_is_no_room_for_all() {
        let options = ["--profile", "web"].map(str::to_owned);
        for (count, letters, length, shown, named, fits) in [
            (1, 1, 16, 1, CANDIDATES_SHOWN, true),
            (5, 1, 16, 5, CANDIDATES_IN_BRIEF, true),
            (5, 20, 24, 4, CANDIDATES_IN_BRIEF, true),
            (5, 60, 24, 2, CANDIDATES_IN_BRIEF, true),
            // The commands take the room, and then more than that.
            (5, 60, 160, 0, 0, true),
            (5, 60, 330, 1, CANDIDATES_IN_BRIEF, false),
            (50, 1, 16, 1, CANDIDATES_IN_BRIEF, false),
        ] {
            let failure = IdentityFailure::Unresolved(crowded(count, letters, length), Vec::new());
            let said = failure.report_in(Mode::Development, &options);
            let case = format!("{count} {letters} {length}: {}", said.len());
            assert_eq!(said.len() <= ASIDE, fits, "{case}");
            assert!(
                said.starts_with(&format!(
                    "{count} declaration(s) need an ID chosen, so nothing was updated"
                )),
                "{case}"
            );
            assert_eq!(said.matches("\n  src/").count(), shown, "{case}");
            assert_eq!(
                said.matches("\n    the update removed ").count(),
                shown * named,
                "{case}"
            );
            let all = "`intlify registry update --profile web --json` names";
            let others = match (shown, count - shown) {
                (_, 0) => None,
                (0, _) => Some(format!("; {all} each\n")),
                (_, others) => Some(format!("\n  and {others} more, which {all}\n")),
            };
            assert!(others.is_none_or(|others| said.contains(&others)), "{case}");
            // A command is there as a whole, whatever else is not.
            let whole = failure.text(Form::WHOLE, &options, &[]);
            assert_eq!(commands_of(&said), commands_of(&whole), "{case}");
            assert_eq!(commands_of(&said).len(), 2, "{case}");
        }
    }

    #[test]
    fn what_a_dev_server_was_to_retire_is_said_in_brief_where_there_is_no_room_for_all() {
        let far = |n: usize, length: usize| Place {
            path: format!("src/{n:0length$}.ts"),
            ..place(3, 20, "'Save'")
        };
        let undeclared = |length: usize| {
            let message = |n: usize| Undeclared {
                id: format!("{n:032x}"),
                place: far(n, length),
                others: vec![far(n + 7, length); 2],
            };
            IdentityFailure::Undeclared((0..7).map(message).collect())
        };
        let commented_out = |length: usize| {
            let message = |n: usize| (far(n, 3 * length), format!("{n:032x}"));
            IdentityFailure::CommentedOut((0..7).map(message).collect())
        };
        // The update stops at those that are declared no more and lists each in
        // its document; it retires those that are commented out.
        let listing = "run:\n    intlify registry update --json\n";
        for (failure, headline, all, ends) in [
            (
                &undeclared as &dyn Fn(usize) -> IdentityFailure,
                "7 message(s) are declared no more, but their text is still there, so nothing was updated",
                Some(listing),
                ", or remove it.",
            ),
            (
                &commented_out,
                "7 message(s) are commented out, so nothing was updated",
                None,
                "\n  intlify registry update",
            ),
        ] {
            for (length, shown) in [(1, 5), (150, 5), (300, 3), (1_000, 1), (1_300, 0)] {
                let failure = failure(length);
                let said = failure.report_in(Mode::Development, &[]);
                assert!(said.len() <= ASIDE, "{length}: {}", said.len());
                assert_eq!(said.matches("\n  src/").count(), shown, "{length}: {said}");
                let more = |more: usize| match all {
                    Some(all) => format!("\n  and {more} more; to see them all, {all}"),
                    None => format!("\n  and {more} more\n"),
                };
                let (after, others) = match (shown, all) {
                    (0, None) => (".\n", String::new()),
                    (0, Some(all)) => (":\n", format!("\n  To see them all, {all}")),
                    _ => (":\n", more(7 - shown)),
                };
                assert!(said.starts_with(&format!("{headline}{after}")), "{said}");
                assert!(said.contains(&others) && said.ends_with(ends), "{said}");
                // The first few are there where they are asked for as a whole.
                let whole = failure.to_string();
                assert_eq!(whole.matches("\n  src/").count(), SHOWN);
                assert!(whole.contains(&more(2)), "{whole}");
            }
        }
    }

    #[test]
    fn a_failure_on_a_dev_server_names_its_commands_with_the_options() {
        let failure = IdentityFailure::Uninitialized("registry".into());
        let options = ["--profile", "web"].map(str::to_owned);
        let said = failure.report_in(Mode::Development, &options);
        assert!(
            said.contains("`intlify registry init --profile web`"),
            "{said}"
        );
    }

    #[test]
    fn a_development_session_says_as_many_of_very_many_retired_ids_as_fit() {
        let (dir, config) = project_of(200);
        std::fs::write(dir.path().join("src/app.ts"), "export {}\n").unwrap();
        let Ok(UpdateReport::Updated(changes)) = update(&config) else {
            panic!("the update retires each");
        };
        let said = changes.in_short();
        assert!(said.starts_with("0 continued, 0 allocated, 200 retired\n  retired "));
        let shown = said.matches("\n  retired ").count();
        assert_eq!(
            said.lines().last().unwrap(),
            format!(
                "  and {} more, in src/app.ts; until the next update, {LAST_UPDATE} holds each as a \"retire\" decision",
                200 - shown
            )
        );
        // There is no room for another.
        let line = changes.retirements()[0].len() + 4;
        assert!(
            (ASIDE - line..=ASIDE).contains(&said.len()),
            "{}",
            said.len()
        );
    }

    #[test]
    fn an_update_that_retires_nothing_is_told_by_its_counts_alone() {
        let (dir, config) = project_of(1);
        std::fs::write(dir.path().join("src/app.ts"), lines_of(2)).unwrap();
        let Ok(UpdateReport::Updated(changes)) = update(&config) else {
            panic!("the update gives the new one an ID");
        };
        assert_eq!(changes.in_short(), "0 continued, 1 allocated, 0 retired");
    }

    #[test]
    fn a_message_of_a_file_that_is_gone_is_told_with_that() {
        let (dir, config) = project_from("");
        let path = dir.path().join("src/user/store.ts");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, lines_of(1)).unwrap();
        update(&config).unwrap();
        std::fs::remove_file(&path).unwrap();
        // Moved to another file, it may have left the one that is gone.
        std::fs::write(dir.path().join("src/app.ts"), lines_of(1)).unwrap();
        let told = stopped_at(&config)[0].told(&[], CANDIDATES_SHOWN);
        assert!(
            told.ends_with(" from src/user/store.ts:2:32, in a file no longer read: 'M0'"),
            "{told}"
        );
        std::fs::write(dir.path().join("src/app.ts"), "").unwrap();
        let Ok(UpdateReport::Updated(changes)) = update(&config) else {
            panic!("the update retires it");
        };
        assert!(
            changes.retirements()[0]
                .ends_with("  was at src/user/store.ts:2:32, in a file no longer read  'M0'"),
            "{changes:?}"
        );
    }

    #[test]
    fn a_session_that_left_messages_says_where_they_are_and_how_to_go_on() {
        let messages: Vec<(Place, String)> = (1..=SHOWN + 2)
            .map(|line| (place(line, 5, "'Save'"), format!("id-{line}")))
            .collect();
        let options = ["--config".to_owned(), "web.json".to_owned()];
        let one = IdentityFailure::CommentedOut(messages[..1].to_vec());
        assert_eq!(
            one.report(&options),
            "1 message(s) are commented out, so nothing was updated:\n  src/app.ts:1:5  'Save'\n    id-1\nUncommented, they keep their IDs and translations. To retire the IDs and go on, run:\n  intlify registry update --config web.json"
        );
        assert!(one.to_string().ends_with("\n  intlify registry update"));
        // As many as are shown, and one that says how many are not.
        let shown = IdentityFailure::CommentedOut(messages[..SHOWN].to_vec()).to_string();
        assert!(!shown.contains(" more\n"), "{shown}");
        let many = IdentityFailure::CommentedOut(messages).to_string();
        assert!(
            many.contains(&format!("    id-{SHOWN}\n  and 2 more\nUncommented, ")),
            "{many}"
        );
    }

    #[test]
    fn two_messages_that_changed_places_are_each_offered_their_own_id() {
        // The last has no comma after it, so both lines changed.
        let table = |first: &str, last: &str| {
            format!("import {{ intent }} from 'intlify'\nexport const labels = {{\n  {first},\n  {last}\n}}\n")
        };
        let [mute, print] = ["mute: intent('Mute')", "print: intent('Print')"];
        let (dir, config) = project_from(&table(mute, print));
        std::fs::write(dir.path().join("src/app.ts"), table(print, mute)).unwrap();
        let items = stopped_at(&config);
        assert_eq!(
            offered_to_each(&items),
            [
                ("'Print'", vec!["'Print'", "'Mute'"]),
                ("'Mute'", vec!["'Mute'", "'Print'"]),
            ]
        );
        assert_eq!(
            removed_from(&candidates_at(&items, 3, 17)[0]),
            Some("src/app.ts:4:17")
        );
        // The command gives each its own back.
        let own: Vec<Choice> = [(3, 17), (4, 16)]
            .iter()
            .map(|(line, column)| {
                let id = &candidates_at(&items, *line, *column)[0].id;
                keep(&format!("src/app.ts:{line}:{column}"), id)
            })
            .collect();
        let options: Vec<String> = own.iter().flat_map(Choice::options).collect();
        assert_eq!(commands_for(&items)[0], options.join(" "));
        let Ok(UpdateReport::Updated(changes)) = confirm(&config, &own) else {
            panic!("the update continues both");
        };
        assert_eq!(changes.continued.len(), 2);
    }

    /// A module with a function for each of `texts`, and lines between them
    /// that are the same whatever the texts are.
    fn functions(texts: &[(&str, &str)]) -> String {
        let mut module = "import { intent } from 'intlify'\n".to_owned();
        for (index, (name, text)) in texts.iter().enumerate() {
            let _ = writeln!(
                module,
                "export const {name} = () => intent('{text}')\nexport const a{index} = {index}\nexport const b{index} = {index}"
            );
        }
        module
    }

    /// What the update of a module that says `before` stops at once it says
    /// `after`.
    fn stopped_between(before: &str, after: &str) -> Vec<Unestablished> {
        let (dir, config) = project_from(before);
        std::fs::write(dir.path().join("src/app.ts"), after).unwrap();
        stopped_at(&config)
    }

    #[test]
    fn a_message_whose_place_another_took_is_offered_its_own_id() {
        // The edit shows that 'Save' is new where it is, as 'Print' is.
        let items = stopped_between(
            &functions(&[("save", "Save")]),
            &functions(&[
                ("later", "Try again later"),
                ("print", "Print"),
                ("save", "Save"),
            ]),
        );
        assert_eq!(
            offered_to_each(&items),
            [
                ("'Try again later'", vec!["'Save'"]),
                ("'Save'", vec!["'Save'"]),
            ]
        );
        let [offered] = candidates_at(&items, 8, 34) else {
            panic!("one candidate: {items:?}");
        };
        assert!(offered.same);
        assert_eq!(removed_from(offered), Some("src/app.ts:2:34"));
        assert_eq!(
            commands_for(&items)[0],
            format!(
                "--allocate src/app.ts:2:35 --continue src/app.ts:8:34 --from {}",
                offered.id
            )
        );
    }

    #[test]
    fn a_message_rewritten_where_another_was_is_offered_the_id_left_by_that() {
        let items = stopped_between(
            &functions(&[("save", "Save"), ("close", "Close the window")]),
            &functions(&[("close", "Close this window"), ("save", "Save")]),
        );
        assert_eq!(
            offered_to_each(&items),
            [
                ("'Close this window'", vec!["'Close the window'", "'Save'"]),
                ("'Save'", vec!["'Save'", "'Close the window'"]),
            ]
        );
        let ids = [(2, 35), (5, 34)].map(|(line, at)| &candidates_at(&items, line, at)[0].id);
        assert_eq!(
            commands_for(&items)[0],
            format!(
                "--continue src/app.ts:2:35 --from {} --continue src/app.ts:5:34 --from {}",
                ids[0], ids[1]
            )
        );
    }

    #[test]
    fn a_message_rewritten_in_a_ring_of_moves_is_offered_the_id_left_by_all() {
        let items = stopped_between(
            &functions(&[
                ("save", "Save"),
                ("close", "Close"),
                ("open", "Open a file"),
            ]),
            &functions(&[
                ("close", "Close"),
                ("open", "Open the file"),
                ("save", "Save"),
            ]),
        );
        // Those that have their own are offered no more than where they are.
        assert_eq!(
            offered_to_each(&items),
            [
                ("'Close'", vec!["'Close'", "'Save'"]),
                ("'Open the file'", vec!["'Open a file'", "'Close'"]),
                ("'Save'", vec!["'Save'", "'Open a file'"]),
            ]
        );
    }

    #[test]
    fn an_update_stops_at_a_declaration_it_does_not_settle() {
        assert!(is_stopped(&DeclarationClass::Unresolved(BasisGap::Moved)));
        assert!(is_stopped(&DeclarationClass::Conflict(
            Conflict::CompetingClaim
        )));
        assert!(!is_stopped(&DeclarationClass::New));
    }

    #[test]
    fn a_declaration_is_without_an_id_until_an_update_settles_it() {
        let owner = OwnerIdentity::new(OwnerKind::Application, "storefront").unwrap();
        let id = MessageIntentId::retained(owner, &"a".repeat(32)).unwrap();
        for class in [
            DeclarationClass::New,
            DeclarationClass::Unresolved(BasisGap::Moved),
            DeclarationClass::Conflict(Conflict::CompetingClaim),
        ] {
            assert!(is_without_id(&class), "{class:?}");
        }
        for class in [
            DeclarationClass::Retained(id.clone()),
            DeclarationClass::Continued(id.clone()),
            DeclarationClass::Explicit(id),
        ] {
            assert!(!is_without_id(&class), "{class:?}");
        }
    }

    #[test]
    fn a_message_that_moved_and_is_written_in_another_way_is_offered_its_own_id() {
        // Nothing is where it was, so the update knows it by its meaning.
        let close = "export const one = 1\nexport const close = () => intent('Close')\n";
        let saved = |text: &str| format!("export const saved = () => intent('{text}')\n");
        let items = stopped_between(
            &format!(
                "import {{ intent }} from 'intlify'\n{}{close}",
                saved("It\\'s saved")
            ),
            &format!(
                "import {{ intent }} from 'intlify'\n{close}export const two = 2\n{}",
                saved("It\\u0027s saved")
            ),
        );
        let [offered] = candidates_at(&items, 5, 35) else {
            panic!("one candidate: {items:?}");
        };
        assert_eq!(offered.text, "'It\\'s saved'");
        assert!(offered.same);
        assert_eq!(removed_from(offered), Some("src/app.ts:2:35"));
    }

    #[test]
    fn a_message_in_other_quotes_beside_a_new_one_is_offered_its_own_id() {
        // A formatter has the quotes of a text with one in it so.
        let items = stopped_between(
            "import { intent } from 'intlify'\nadd(intent('Don\\'t save'))\n",
            "import { intent } from 'intlify'\nadd(intent(\"Don't save\"))\nadd(intent('Close'))\n",
        );
        let [offered] = candidates_at(&items, 2, 12) else {
            panic!("one candidate: {items:?}");
        };
        assert!(offered.same);
        assert_eq!(
            commands_for(&items)[0],
            format!(
                "--continue src/app.ts:2:12 --from {} --allocate src/app.ts:3:12",
                offered.id
            )
        );
    }

    #[test]
    fn of_messages_that_mean_the_same_each_is_offered_the_one_with_its_text() {
        let (dir, config) = project_from(
            "import { intent, mf2 } from 'intlify'\nadd(intent('Save'))\nadd(intent(mf2`Save`))\n",
        );
        let path = dir.path().join("src/app.ts");
        let source = std::fs::read_to_string(&path).unwrap();
        std::fs::write(dir.path().join("src/other.ts"), source).unwrap();
        std::fs::write(path, "add()\n").unwrap();
        let items = stopped_at(&config);
        assert_eq!(
            offered_to_each(&items),
            [("'Save'", vec!["'Save'"]), ("mf2`Save`", vec!["mf2`Save`"]),]
        );
        assert!(!commands_for(&items)[0].contains("<ID>"));
    }

    #[test]
    fn a_message_given_the_tag_beside_a_new_one_is_offered_its_own_id() {
        let items = stopped_between(
            "import { intent, mf2 } from 'intlify'\nadd(intent('Save'))\n",
            "import { intent, mf2 } from 'intlify'\nadd(intent(mf2`Save`))\nadd(intent('Close'))\n",
        );
        assert_eq!(
            offered_to_each(&items),
            [("mf2`Save`", vec!["'Save'"]), ("'Close'", vec!["'Save'"]),]
        );
        let [offered] = candidates_at(&items, 2, 12) else {
            panic!("one candidate: {items:?}");
        };
        assert!(offered.same);
        assert_eq!(
            commands_for(&items)[0],
            format!(
                "--continue src/app.ts:2:12 --from {} --allocate src/app.ts:3:12",
                offered.id
            )
        );
    }

    #[test]
    fn a_message_declared_with_the_tag_somewhere_else_is_asked_about_at_once() {
        // As `message-repeated` says to, with the call written over lines.
        let items = stopped_between(
            "import { intent, mf2 } from 'intlify'\nadd([intent('Save'), intent('Close')])\n",
            "import { intent, mf2 } from 'intlify'\nconst save = mf2`Save`\nadd([\n  intent(save),\n  intent('Close'),\n])\n",
        );
        let own = |line, column| match candidates_at(&items, line, column) {
            [first, ..] if first.same => first.id.clone(),
            offered => panic!("its own first: {offered:?}"),
        };
        assert_eq!(
            commands_for(&items)[0],
            format!(
                "--continue src/app.ts:2:14 --from {} --continue src/app.ts:5:10 --from {}",
                own(2, 14),
                own(5, 10)
            )
        );
    }

    #[test]
    fn a_message_with_the_tag_is_not_offered_the_id_of_one_written_as_before() {
        let items = stopped_between(
            "import { intent, mf2 } from 'intlify'\nadd(intent('Save'))\n",
            "import { intent, mf2 } from 'intlify'\nadd(intent(\"Save\"))\nadd(intent(mf2`Save`))\n",
        );
        let [offered] = candidates_at(&items, 2, 12) else {
            panic!("one candidate: {items:?}");
        };
        assert!(offered.same);
        assert_eq!(
            commands_for(&items)[0],
            format!(
                "--continue src/app.ts:2:12 --from {} --allocate src/app.ts:3:12",
                offered.id
            )
        );
    }

    /// The source of a function that has `lines`.
    fn function_of(lines: &[&str]) -> String {
        let head = "import { intent } from 'intlify'\nexport function show() {";
        let found = "const a = document.querySelector('#a')!";
        format!("{head}\n  {found}\n  {}\n}}\n", lines.join("\n  "))
    }

    /// What an update stops at once `src/app.ts` and `src/other.ts`, of these
    /// lines, have the ones after them.
    fn stopped_between_two(before: [&[&str]; 2], after: [&[&str]; 2]) -> Vec<Unestablished> {
        let (dir, config) = project_from(&function_of(before[0]));
        let other = dir.path().join("src/other.ts");
        std::fs::write(&other, function_of(before[1])).unwrap();
        update(&config).unwrap();
        std::fs::write(dir.path().join("src/app.ts"), function_of(after[0])).unwrap();
        std::fs::write(other, function_of(after[1])).unwrap();
        stopped_at(&config)
    }

    #[test]
    fn a_new_message_is_asked_about_though_one_that_stopped_says_the_same() {
        // Both 'Save' changed files, one of them to where the other was.
        let element = ["a.textContent = 'Save'", "b()"];
        let items = stopped_between_two(
            [&element, &["c(intent('Save'))", "d(intent('Open'))"]],
            [&["c(intent('Open'))", "d(intent('Save'))"], &element],
        );
        assert_eq!(
            offered_to_each(&items),
            [
                ("'Open'", vec!["'Open'", "'Save'"]),
                ("'Save'", vec!["'Save'"]),
                ("'Save'", vec!["'Save'"]),
            ]
        );
        let command = &commands_for(&items)[0];
        assert_eq!(command.matches("--continue").count(), 3, "{command}");
        assert!(!command.contains("<ID>"), "{command}");
    }

    #[test]
    fn a_message_is_offered_the_id_whose_meaning_the_update_removed() {
        // Of the two that said 'Save', the update removed one, and the edit
        // replaced the other by two messages.
        let items = stopped_between_two(
            [&["a(intent('Save'))", "b()"], &["d(intent('Save'))"]],
            [
                &["b()", "c(intent('Save'))"],
                &["d(intent('Close'), intent('Open'))"],
            ],
        );
        assert_eq!(
            offered_to_each(&items),
            [
                ("'Save'", vec!["'Save'"]),
                ("'Close'", vec!["'Save'"]),
                ("'Open'", vec!["'Save'"])
            ]
        );
        let Unestablished::Declaration(_, _, candidates) = &items[0] else {
            panic!("the first is a declaration");
        };
        let removed = candidates.iter().map(removed_from);
        assert_eq!(removed.collect::<Vec<_>>(), [Some("src/app.ts:4:12")]);
        let command = &commands_for(&items)[0];
        assert!(
            !command.starts_with("--continue src/app.ts:5:12 --from <ID>"),
            "{command}"
        );
    }

    #[test]
    fn two_messages_that_say_the_same_are_offered_the_ids_of_both() {
        // The edit shows that one of them went, and that the other was where
        // 'Open' is now.
        let both = ["a(intent('Save'))", "b(intent(\"Save\"))"];
        let items = stopped_between_two(
            [&both, &["c(intent('Open'))"]],
            [
                &["d()", "c(intent('Open'))"],
                &[both[0], both[1], "e(intent('Restore'))"],
            ],
        );
        assert_eq!(
            offered_to_each(&items),
            [
                ("'Open'", vec!["'Open'", "\"Save\""]),
                ("'Save'", vec!["'Save'", "\"Save\"", "'Open'"]),
                ("\"Save\"", vec!["'Save'", "\"Save\"", "'Open'"]),
                ("'Restore'", vec!["'Open'"]),
            ]
        );
        let command = &commands_for(&items)[0];
        assert_eq!(command.matches("--from <ID>").count(), 2, "{command}");
        assert!(
            command.ends_with("--allocate src/other.ts:6:12"),
            "{command}"
        );
    }

    #[test]
    fn what_a_text_says_is_told_in_any_quotes() {
        for (text, says) in [
            ("'Save'", "Save"),
            ("`Save`", "Save"),
            ("'Don\\'t save'", "Don't save"),
            ("\"Don't save\"", "Don't save"),
            ("'\"Save\" it'", "\"Save\" it"),
            ("\"\\\"Save\\\" it\"", "\"Save\" it"),
            ("'a\\nb'", "a\\nb"),
            ("mf2`Save`", "Save"),
        ] {
            assert_eq!(Said::by(text).words, says, "{text}");
        }
    }

    #[test]
    fn a_text_is_told_to_have_the_tag() {
        assert!(Said::by("mf2`Save`").is_tagged);
        for text in ["'Save'", "`Save`", "'mf2`Save`'"] {
            assert!(!Said::by(text).is_tagged, "{text}");
        }
    }

    #[test]
    fn messages_that_start_the_same_are_told_apart_by_all_they_say() {
        // They differ past what a report shows of them.
        let row = |name: &str| {
            format!("  {name}: intent(mf2`.input {{$count :number}}\\n.match $count\\none {{{{one {name}}}}}\\n* {{{{many {name}}}}}`, {{ count }})")
        };
        let table = |rows: [&str; 2]| {
            format!(
                "import {{ intent, mf2 }} from 'intlify'\nexport const texts = (count: number) => ({{\n{},\n{}\n}})\n",
                row(rows[0]),
                row(rows[1])
            )
        };
        let items = stopped_between(&table(["files", "items"]), &table(["items", "files"]));
        let places = [(3, 17), (4, 17)];
        for (line, column) in places {
            let offered = candidates_at(&items, line, column);
            assert_eq!(offered.len(), 2);
            assert_eq!(offered[0].text, offered[1].text);
            assert_eq!([offered[0].same, offered[1].same], [true, false]);
            assert!(offered[0].removed.is_some() && offered[1].removed.is_none());
        }
    }

    #[test]
    fn a_new_message_that_says_what_a_stopped_one_does_is_not_asked_about() {
        let lines = |save: &str, more: &str| {
            format!(
                "import {{ intent }} from 'intlify'\nexport function render(): void {{\n  const one = document.querySelector('#one')!\n  one.textContent = {save}\n}}\n{more}export const other = () => intent('Other')\n"
            )
        };
        let items = stopped_between(
            &lines("'Save'", ""),
            &lines(
                "intent('Save')",
                "export const more = () => intent('Save')\n",
            ),
        );
        assert_eq!(offered_to_each(&items), [("'Save'", vec!["'Save'"])]);
        assert_eq!(candidates_at(&items, 4, 28).len(), 1);
    }

    /// What stops once each of `count` messages moved to another unit and a
    /// new one took the place of them all.
    fn moved_out(count: usize) -> Vec<Unestablished> {
        let (dir, config) = project_of(count);
        let write = |unit: &str, text: &str| {
            std::fs::write(dir.path().join("src").join(unit), text).unwrap();
        };
        write("other.ts", &lines_of(count));
        write(
            "app.ts",
            "import { intent } from 'intlify'\nexport const all = () => intent('All')\n",
        );
        stopped_at(&config)
    }

    #[test]
    fn messages_that_moved_as_many_as_one_confirmation_settles_are_offered_their_ids() {
        let count = CONFIRMATIONS - 1;
        let items = moved_out(count);
        assert_eq!(
            named_by_each(&items),
            [&[count][..], &vec![1; count]].concat()
        );
    }

    #[test]
    fn messages_that_moved_more_than_one_confirmation_settles_ask_for_a_part_of_the_change() {
        let items = moved_out(CONFIRMATIONS);
        assert_eq!(named_by_each(&items), [0; CONFIRMATIONS + 1]);
        assert!(matches!(
            settlement(&items, &[], &[]).unwrap()[..],
            [Settle::TooMany { count, .. }] if count == CONFIRMATIONS + 1
        ));
    }

    #[test]
    fn a_message_offered_the_id_of_its_own_text_is_offered_no_other_of_that_text() {
        let lines = |save: &str| {
            format!(
                "import {{ intent }} from 'intlify'\nexport function render(): void {{\n  const one = document.querySelector('#one')!\n  const two = document.querySelector('#two')!\n  one.textContent = {save}\n  two.textContent = {save}\n}}\nexport const other = () => intent('Other')\n"
            )
        };
        let (dir, config) = project_from(&lines("'Save'"));
        std::fs::write(dir.path().join("src/app.ts"), lines("intent('Save')")).unwrap();
        assert_eq!(named_by_each(&stopped_at(&config)), [1, 1]);
    }

    #[test]
    fn a_text_declared_in_another_way_where_it_was_offers_its_id() {
        // Nothing the edit writes touches the text, whose declaration was a
        // literal at a sink and is an `intent()` message now.
        let lines = |before: &str, after: &str| {
            format!(
                "import {{ intent }} from 'intlify'\nexport function render(): void {{\n  const app = document.querySelector('#app')!\n  {before}\n'Saved'\n  {after}\n}}\nexport const other = () => intent('Other')\n"
            )
        };
        let (dir, config) = project_from(&lines("app.textContent =", ""));
        std::fs::write(
            dir.path().join("src/app.ts"),
            lines("app.append(intent(", "))"),
        )
        .unwrap();
        let items = stopped_at(&config);
        let [offered] = candidates_at(&items, 5, 1) else {
            panic!("one candidate: {items:?}");
        };
        assert_eq!(offered, &own(&offered.id, "'Saved'"));
        let Ok(UpdateReport::Updated(changes)) =
            confirm(&config, &[keep("src/app.ts:5:1", &offered.id)])
        else {
            panic!("the update continues it");
        };
        assert_eq!(
            changes.continued,
            [(offered.id.clone(), place(5, 1, "'Saved'"))]
        );
    }

    /// The text of each stopped declaration, with those of the IDs offered to
    /// it.
    fn offered_to_each(items: &[Unestablished]) -> Vec<(&str, Vec<&str>)> {
        items
            .iter()
            .filter_map(|item| match item {
                Unestablished::Declaration(place, _, candidates) => Some((
                    place.text.as_str(),
                    candidates.iter().map(|one| one.text.as_str()).collect(),
                )),
                Unestablished::Entry(..) => None,
            })
            .collect()
    }

    /// A module that shows `texts`, each on a line of its own between `before`
    /// and `after`.
    fn on_lines(texts: &[&str], before: &str, after: &str) -> String {
        let mut shown = String::new();
        for text in texts {
            let _ = write!(shown, "  {before}\n'{text}'\n  {after}\n");
        }
        format!(
            "import {{ intent, noIntent }} from 'intlify'\nexport function render(): void {{\n  const app = document.querySelector('#app')!\n{shown}}}\nexport const other = () => intent('Other')\n"
        )
    }

    #[test]
    fn texts_declared_in_another_way_are_each_offered_their_own_id() {
        let texts = ["Saved", "Closed"];
        let (dir, config) = project_from(&on_lines(&texts, "app.textContent =", ""));
        std::fs::write(
            dir.path().join("src/app.ts"),
            on_lines(&texts, "app.append(intent(", "))"),
        )
        .unwrap();
        assert_eq!(
            offered_to_each(&stopped_at(&config)),
            [("'Saved'", vec!["'Saved'"]), ("'Closed'", vec!["'Closed'"])]
        );
    }

    #[test]
    fn a_text_at_the_same_place_in_another_file_is_not_offered() {
        let (dir, config) = project_from(&on_lines(&["Saved"], "app.textContent =", ""));
        let write = |unit: &str, text: &str, before: &str, after: &str| {
            std::fs::write(dir.path().join(unit), on_lines(&[text], before, after)).unwrap();
        };
        write("src/other.ts", "Moved", "app.textContent =", "");
        update(&config).unwrap();
        write("src/app.ts", "Saved", "app.append(intent(", "))");
        write("src/other.ts", "Moved", "app.append(intent(", "))");
        assert_eq!(
            offered_to_each(&stopped_at(&config)),
            [("'Saved'", vec!["'Saved'"]), ("'Moved'", vec!["'Moved'"])]
        );
    }

    #[test]
    fn a_message_split_into_two_new_ones_is_retired() {
        let (dir, config, ids) = project();
        edit(
            dir.path(),
            "  heading.textContent = intent('Welcome')\n",
            "  heading.append(intent('Well'), intent('come'))\n",
        );
        assert_eq!(named_by_each(&stopped_at(&config)), [1, 1]);
        let Ok(UpdateReport::Updated(changes)) = confirm(
            &config,
            &[allocate("src/app.ts:7:25"), allocate("src/app.ts:7:41")],
        ) else {
            panic!("the update retires it");
        };
        assert_eq!(changes.allocated.len(), 2);
        assert_eq!(retired(&changes), [ids["'Welcome'"].as_str()]);
    }

    #[test]
    fn an_allocation_gives_a_stopped_declaration_a_new_id_and_retires_the_replaced_one() {
        let (dir, config, ids) = project();
        edit(dir.path(), "'Save'\n", "intent('Save')\n");
        let Ok(UpdateReport::Updated(changes)) = confirm(&config, &[allocate("src/app.ts:6:29")])
        else {
            panic!("the allocation updates");
        };
        let [(new, at)] = changes.allocated.as_slice() else {
            panic!("one allocation: {changes:?}");
        };
        assert_ne!(new, &ids["'Save'"]);
        assert_eq!(at, &place(6, 29, "'Save'"));
        assert_eq!(retired(&changes), [ids["'Save'"].as_str()]);
        assert_eq!(changes.continued, []);
        assert!(kept_update(dir.path()).contains("\"Allocated by hand: 'Save'\""));
        assert_eq!(update(&config), Ok(UpdateReport::Unchanged));
    }

    #[test]
    fn an_allocation_after_an_edit_across_an_end_retires_the_replaced_id() {
        let (dir, config, ids) = project();
        edit(dir.path(), "'Welcome'", "'Welcome {$name}', { name }");
        let Ok(UpdateReport::Updated(changes)) = confirm(&config, &[allocate("src/app.ts:7:32")])
        else {
            panic!("the allocation updates");
        };
        assert_eq!(changes.allocated.len(), 1);
        assert_eq!(retired(&changes), [ids["'Welcome'"].as_str()]);
    }

    #[test]
    fn an_allocation_for_a_declaration_that_keeps_its_id_is_refused_and_left_out() {
        let (_dir, config, _ids) = project();
        let choice = allocate("src/app.ts:6:22");
        let Err(failure) = confirm(&config, std::slice::from_ref(&choice)) else {
            panic!("the choice is refused");
        };
        let report = failure.report_with(&[], &[choice]);
        assert!(
            report.contains("The choice for src/app.ts:6:22 was not taken"),
            "{report}"
        );
        assert!(report.contains("To update without it, run:\n  intlify registry update\n"));
    }

    #[test]
    fn a_rewritten_message_names_both_the_replaced_id_and_the_one_removed_with_its_meaning() {
        let (dir, config, ids) = project();
        // Save's line goes, and Draft's literal becomes "Save" at its place:
        // the new "Save" may be Save moved, whose text it has, or Draft
        // rewritten.
        edit(dir.path(), "  save.textContent = 'Save'\n", "");
        edit(dir.path(), "'Draft'", "\"Save\"");
        let Err(IdentityFailure::Unresolved(items, _)) = update(&config) else {
            panic!("the update stops");
        };
        assert_eq!(
            candidates_at(&items, 8, 23),
            [
                Candidate {
                    id: ids["'Save'"].clone(),
                    text: "'Save'".to_owned(),
                    same: true,
                    removed: Some(former("src/app.ts:6:22")),
                },
                candidate(&ids["'Draft'"], "'Draft'"),
            ]
        );
    }

    #[test]
    fn a_declaration_a_wide_replacement_leaves_as_it_was_counts_kept() {
        let (dir, config, _) = project();
        edit(dir.path(), "'Save'\n", "'Save' // old\n");
        update(&config).unwrap();
        // One replacement runs from the receiver to the comment, over the
        // unchanged literal.
        edit(
            dir.path(),
            "  save.textContent = 'Save' // old\n",
            "  save .textContent = 'Save' // new\n",
        );
        let Ok(UpdateReport::Updated(changes)) = update(&config) else {
            panic!("the edit updates");
        };
        assert_eq!(changes.kept, 3);
        assert_eq!(changes.continued, []);
    }

    #[test]
    fn each_allocation_draws_its_own_id() {
        let (dir, config, _) = project();
        edit(dir.path(), "'Save'\n", "intent('Save')\n");
        edit(dir.path(), "'Draft'\n", "intent('Draft')\n");
        let Ok(UpdateReport::Updated(changes)) = confirm(
            &config,
            &[allocate("src/app.ts:6:29"), allocate("src/app.ts:9:30")],
        ) else {
            panic!("the allocations update");
        };
        let [(first, _), (second, _)] = changes.allocated.as_slice() else {
            panic!("two allocations: {changes:?}");
        };
        assert_ne!(first, second);
        assert_eq!(changes.retired.len(), 2);
    }

    #[test]
    fn allocating_a_rewritten_message_beside_a_continued_one_retires_the_rewritten_id() {
        let (dir, config, ids) = project();
        // As in `an_id_the_plan_continues_is_not_a_candidate`: one
        // replacement meets Save's end and replaces the greeting.
        edit(dir.path(), "'Save'\n", "'Save';\n  // The greeting.\n");
        edit(dir.path(), "intent('Welcome')", "intent(\"Hello\")");
        let Ok(UpdateReport::Updated(changes)) = confirm(&config, &[allocate("src/app.ts:8:32")])
        else {
            panic!("the allocation updates");
        };
        assert_eq!(changes.kept, 2);
        assert_eq!(changes.continued, []);
        assert_eq!(changes.allocated.len(), 1);
        assert_eq!(retired(&changes), [ids["'Welcome'"].as_str()]);
    }

    /// Where the one declaration is that an update stops at to be told its ID.
    fn asked(config: &ProjectConfig) -> String {
        let places = stopped_at(config)
            .into_iter()
            .filter_map(|item| match item {
                Unestablished::Declaration(place, ..) => Some(place.location()),
                Unestablished::Entry(..) => None,
            });
        let places: Vec<String> = places.collect();
        assert_eq!(places.len(), 1, "{places:?}");
        places.concat()
    }

    /// Rows of a table under an annotation, where each says a text twice.
    fn table(texts: &[&str]) -> String {
        let row = |text: &&str| format!("  {{ label: intent('{text}'), key: '{text}' }},\n");
        let rows: String = texts.iter().map(row).collect();
        format!("{IMPORTS}{ANNOTATION}const rows = [\n{rows}]\n")
    }

    #[test]
    fn an_allocation_retires_the_replaced_id_though_a_string_says_the_same() {
        // Two rows change places, and nothing decides about a string that comes.
        for more in ["", "log('Print')\nlog('Close')\n"] {
            let (dir, config) = project_from(&table(&["Open", "Print", "Close", "Quit"]));
            let moved = table(&["Open", "Close", "Print", "Quit"]) + more;
            std::fs::write(dir.path().join("src/app.ts"), moved).unwrap();
            let choice = allocate(&asked(&config));
            let Ok(UpdateReport::Updated(changes)) = confirm(&config, &[choice]) else {
                panic!("the allocation updates: {more}");
            };
            assert_eq!((changes.allocated.len(), changes.retired.len()), (1, 1));
        }
    }

    #[test]
    fn an_allocation_retires_the_replaced_id_though_a_string_there_was_may_be_it() {
        // The string has gone to the function the message was in, as it reads.
        let of = |open: &str, close: &str| {
            format!(
                "{IMPORTS}function open() {{\n  {open}\n}}\nfunction close() {{\n  {close}\n}}\n"
            )
        };
        let (dir, config) = project_from(&of("add(intent('Print'), 1)", "add('Print')"));
        let moved = of("add('Print')", "row(intent('Print'))");
        std::fs::write(dir.path().join("src/app.ts"), moved).unwrap();
        let choice = allocate(&asked(&config));
        let Ok(UpdateReport::Updated(changes)) = confirm(&config, &[choice]) else {
            panic!("the allocation updates");
        };
        assert_eq!((changes.allocated.len(), changes.retired.len()), (1, 1));
    }

    #[test]
    fn an_allocation_retires_no_id_whose_text_is_where_it_was() {
        // The label is a string now, and a message elsewhere says the same.
        let (dir, config) = project_from(&table(&["Open", "Print", "Close"]));
        let moved = table(&["Open", "Print", "Close"])
            .replace("intent('Print')", "'Print'")
            .replace(ANNOTATION, &format!("add(intent('Print'))\n{ANNOTATION}"));
        std::fs::write(dir.path().join("src/app.ts"), moved).unwrap();
        let choice = allocate(&asked(&config));
        let Err(IdentityFailure::Undeclared(messages)) = confirm(&config, &[choice]) else {
            panic!("the allocation stops");
        };
        let [message] = &messages[..] else {
            panic!("one message: {messages:?}");
        };
        assert_eq!(message.place.location(), "src/app.ts:6:12");
        assert_eq!(message.others, []);
    }

    #[test]
    fn a_choice_does_not_retire_the_id_of_a_message_it_is_not_about() {
        let (dir, config) = project_from(&table(&["Open", "Print", "Close", "Quit"]));
        // Two rows change places, and the last one gives its text to others.
        let moved = table(&["Open", "Close", "Print", "Quit"]);
        let moved = moved.replace("{ label: intent('Quit'), key: 'Quit' }", "...ends, 'Quit'");
        std::fs::write(dir.path().join("src/app.ts"), moved).unwrap();
        let undeclared = |failure: IdentityFailure| {
            let IdentityFailure::Undeclared(messages) = failure else {
                panic!("a message is undeclared: {failure:?}");
            };
            let places = messages.into_iter().map(|message| message.place.location());
            places.collect::<Vec<String>>()
        };
        assert_eq!(
            undeclared(update(&config).unwrap_err()),
            ["src/app.ts:7:12"]
        );
        let choice = allocate("src/app.ts:6:19");
        assert_eq!(
            undeclared(confirm(&config, &[choice]).unwrap_err()),
            ["src/app.ts:7:12"]
        );
    }

    #[test]
    fn a_choice_leaves_another_message_with_the_same_text_as_the_update_does() {
        // One is written with `intent()` now, and the choice is about that. The
        // other one has a description, and is gone. Nothing tells which of the
        // two the string is, or it is written to what the first one was, or
        // that is one of two strings.
        let function = |name: &str, body: &str| format!("function {name}() {{\n{body}}}\n");
        let open = |body: &str| {
            let page = "  const el = document.querySelector('#open')!\n";
            function("open", &format!("{page}{body}"))
        };
        let close = "  /* @intlify { \"description\": \"A key\" } */\n  add(intent('Print'))\n";
        let before = open("  el.title = 'Print'\n") + &function("close", close);
        let other = |body: &str| function("other", body) + &open("  el.title = intent('Print')\n");
        for (after, close, place) in [
            (other("  log('Print')\n"), "", "src/app.ts:7:21"),
            (
                open("  it.title = 'Print'\n  el.title = intent('Print')\n"),
                "",
                "src/app.ts:5:21",
            ),
            (
                other("  it.title = 'Print'\n"),
                "  add('Print')\n",
                "src/app.ts:7:21",
            ),
        ] {
            let (dir, config) = project_from(&format!("{IMPORTS}{before}"));
            let after = format!("{IMPORTS}{after}{}", function("close", close));
            std::fs::write(dir.path().join("src/app.ts"), &after).unwrap();
            let stopped = update(&config);
            assert!(
                matches!(&stopped, Err(IdentityFailure::Undeclared(messages)) if messages.len() == 1),
                "{after}"
            );
            assert_eq!(confirm(&config, &[allocate(place)]), stopped, "{after}");
        }
    }

    #[test]
    fn a_message_that_broke_is_told_of_though_another_with_its_text_is_new() {
        // The new one is given to what the broken one was, and by its lines it has
        // the ID of a third one, or none.
        let of = |name: &str, lines: &[&str]| {
            format!("function {name}(view) {{\n  {}\n}}\n", lines.join("\n  "))
        };
        let badge = "const badge = document.querySelector('#badge')!";
        let [is_right, is_misspelt] = ["badge.title = 'Print'", "badge.titl = 'Print'"];
        let [string, message] = ["view.title = 'Print'", "view.title = intent('Print')"];
        let show = "show(intent('Print'))";
        for (before, after, left) in [
            // It was a string, and the third one is gone, or says something else.
            (
                of("toolbar", &[string, badge, is_right]) + &of("footer", &[show]),
                of("toolbar", &[message, badge, is_misspelt]) + &of("footer", &[]),
                "src/app.ts:5:16",
            ),
            (
                of("toolbar", &[string, badge, is_right]) + &of("footer", &[show]),
                of("toolbar", &[message, badge, is_misspelt])
                    + &of("footer", &["show(intent('Print now'))"]),
                "src/app.ts:5:16",
            ),
            // There was none where it is.
            (
                of("toolbar", &[badge, is_right]) + &of("footer", &[show]),
                of("toolbar", &[message, badge, is_misspelt]) + &of("footer", &[]),
                "src/app.ts:5:16",
            ),
            // The edit of lines takes it for the third one, whether the string is
            // the nearest to the broken one or not.
            (
                of("menu", &[message]) + &of("footer", &[string]) + &of("toolbar", &[show]),
                of("menu", &[string]) + &of("footer", &[message]),
                "src/app.ts:3:16",
            ),
            (
                of("toolbar", &[badge, is_right, string]) + &of("footer", &[message]),
                of("toolbar", &[badge, is_misspelt, message]),
                "src/app.ts:4:16",
            ),
        ] {
            assert_eq!(left_after(&before, &after), [left], "{after}");
        }
    }

    #[test]
    fn a_message_that_broke_is_told_of_though_a_choice_keeps_the_one_beside_it() {
        let tabs = |first: &str, more: &str| {
            format!("function tabs() {{\n  log({first}, () => track(intent('Print')))\n{more}}}\n")
        };
        let before = tabs("intent('Print')", "  return 'Print'\n");
        let (dir, config) = project_from(&format!("{IMPORTS}{before}"));
        let beside = declared_last(&config);
        let more = "  add({ label: 'Print' })\n  return intent('Print')\n";
        let after = format!("{IMPORTS}{}", tabs("intnt('Print')", more));
        std::fs::write(dir.path().join("src/app.ts"), after).unwrap();
        let choices = [
            keep("src/app.ts:3:42", &beside),
            allocate("src/app.ts:5:17"),
        ];
        let result = confirm(&config, &choices);
        let Err(IdentityFailure::Undeclared(messages)) = result else {
            panic!("the update stops: {result:?}");
        };
        let places: Vec<String> = messages.iter().map(|one| one.place.location()).collect();
        assert_eq!(places, ["src/app.ts:3:13"]);
    }

    #[test]
    fn a_choice_that_moves_a_message_tells_of_another_as_the_update_does() {
        // It went to where the other one was, and that may be the string there.
        let function = |name: &str, body: &str| format!("function {name}(view) {{\n{body}}}\n");
        let string = "  add('Print', 1)\n";
        let before = function("toolbar", &format!("{string}  add(intent('Print'))\n"))
            + &function("footer", "  show(intent('Print'))\n");
        let (dir, config) = project_from(&format!("{IMPORTS}{before}"));
        let moved = declared_last(&config);
        let after = function("toolbar", &format!("  open(intent('Print'))\n{string}"))
            + &function("footer", "");
        std::fs::write(dir.path().join("src/app.ts"), format!("{IMPORTS}{after}")).unwrap();
        let stopped = update(&config);
        let Err(IdentityFailure::Undeclared(messages)) = &stopped else {
            panic!("the update stops: {stopped:?}");
        };
        let places: Vec<String> = messages.iter().map(|one| one.place.location()).collect();
        assert_eq!(places, ["src/app.ts:4:7"]);
        let chosen = confirm(&config, &[keep("src/app.ts:3:15", &moved)]);
        assert_eq!(chosen, stopped);
    }

    #[test]
    fn a_choice_gives_up_no_message_that_is_gone_instead_of_the_one_it_is_about() {
        // The functions are in another order, so by its lines the last one has the
        // ID of the one that broke, and the ID that the choice gives up is its own.
        let function = |name: &str, line: &str| format!("function {name}() {{\n  {line}\n}}\n");
        let row = "menu.row(intent('Print'), 1)";
        let before = ["footer", "open", "close"].map(|name| function(name, row));
        let (dir, config) = project_from(&format!("{IMPORTS}{}", before.concat()));
        let after = [
            function("close", &row.replace("intent", "intnt")),
            function("open", row),
            function("footer", row),
            function("page", "return intent('Print')"),
        ];
        let after = format!("{IMPORTS}{}", after.concat());
        std::fs::write(dir.path().join("src/app.ts"), after).unwrap();
        let result = confirm(&config, &[allocate("src/app.ts:12:17")]);
        let Err(IdentityFailure::Undeclared(messages)) = result else {
            panic!("the update stops: {result:?}");
        };
        let places: Vec<String> = messages.iter().map(|one| one.place.location()).collect();
        assert_eq!(places, ["src/app.ts:3:18"]);
    }

    #[test]
    fn a_comment_is_told_of_one_message_where_the_id_of_another_is_given_up() {
        let function = |name: &str, body: &str| format!("function {name}() {{\n{body}}}\n");
        let page = |name: &str, body: &str| {
            let element = format!("  const el = document.querySelector('#{name}')!\n");
            function(name, &format!("{element}{body}"))
        };
        let pages = |open: &str, close: &str, save: &str| {
            let (open, save) = (page("open", open), page("save", save));
            format!("{IMPORTS}{open}{}{save}", function("close", close))
        };
        let close = "  /* @intlify { \"description\": \"A key\" } */\n  add(intent('Print'))\n";
        let before = pages("  el.title = 'Print'\n", close, "  el.title = 'Save'\n");
        let open = "  // el.title = 'Print'\n  el.title = intent('Print')\n";
        let commented = |result| {
            let Err(IdentityFailure::Unresolved(_, commented)) = result else {
                panic!("a choice is left");
            };
            let places = commented.iter();
            let places = places.map(|(place, _): &(Place, String)| (place.line, place.column));
            places.collect::<Vec<_>>()
        };
        // The one that is given up is gone, or is in a comment of its own.
        for (close, of_others, of_each) in [
            ("", vec![(4, 17)], vec![(4, 17)]),
            (
                "  // add(intent('Print'))\n",
                vec![(8, 17)],
                vec![(4, 17), (8, 17)],
            ),
        ] {
            let (dir, config) = project_from(&before);
            let after = pages(open, close, "  el.title = intent('Save')\n");
            std::fs::write(dir.path().join("src/app.ts"), after).unwrap();
            assert_eq!(commented(update(&config)), of_others, "{close}");
            let chosen = confirm(&config, &[allocate("src/app.ts:5:21")]);
            assert_eq!(commented(chosen), of_each, "{close}");
        }
    }

    #[test]
    fn a_restore_gives_a_retired_id_back_to_the_declaration() {
        let (dir, config, ids) = project();
        let save = ids["'Save'"].clone();
        edit(dir.path(), "  save.textContent = 'Save'\n", "");
        let Ok(UpdateReport::Updated(removed)) = update(&config) else {
            panic!("the removal updates");
        };
        assert_eq!(retired(&removed), [save.as_str()]);
        edit(
            dir.path(),
            "  heading.textContent",
            "  save.textContent = 'Save'\n  heading.textContent",
        );
        let Ok(UpdateReport::Updated(changes)) =
            confirm(&config, &[restore("src/app.ts:6:22", &save)])
        else {
            panic!("the restore updates");
        };
        assert_eq!(changes.restored, [(save, place(6, 22, "'Save'"))]);
        assert_eq!(changes.allocated, []);
        assert!(kept_update(dir.path()).contains("\"Restored by hand: 'Save'\""));
        assert_eq!(update(&config), Ok(UpdateReport::Unchanged));
    }

    #[test]
    fn an_active_id_is_not_restored() {
        let (_dir, config, ids) = project();
        let save = ids["'Save'"].clone();
        assert_eq!(
            confirm(&config, &[restore("src/app.ts:6:22", &save)]),
            Err(IdentityFailure::Choice(ChoiceFailure::Active(save)))
        );
    }

    #[test]
    fn an_allocation_and_another_choice_for_one_place_are_refused() {
        let (_dir, config, ids) = project();
        assert_eq!(
            confirm(
                &config,
                &[
                    allocate("src/app.ts:6:22"),
                    keep("src/app.ts:6:22", &ids["'Save'"])
                ]
            ),
            Err(IdentityFailure::Choice(ChoiceFailure::Repeated(
                "src/app.ts:6:22".to_owned()
            )))
        );
    }

    #[test]
    fn more_choices_than_one_update_confirms_are_refused_together() {
        let (_dir, config, _) = project();
        let choices = |count: usize| -> Vec<Choice> {
            (1..=count)
                .map(|line| allocate(&format!("src/none.ts:{line}:1")))
                .collect()
        };
        assert_eq!(
            confirm(&config, &choices(CONFIRMATIONS + 1)),
            Err(IdentityFailure::Choice(ChoiceFailure::TooMany(
                CONFIRMATIONS + 1
            )))
        );
        // As many as it confirms are each looked at.
        assert_eq!(
            confirm(&config, &choices(CONFIRMATIONS)),
            Err(IdentityFailure::Choice(ChoiceFailure::NoDeclaration(
                "src/none.ts:1:1".to_owned()
            )))
        );
    }

    #[test]
    fn several_choices_are_confirmed_and_published_together() {
        let (dir, config, ids) = project();
        edit(dir.path(), "'Save'\n", "intent('Save')\n");
        edit(dir.path(), "'Draft'\n", "intent('Draft')\n");
        let (save, draft) = (&ids["'Save'"], &ids["'Draft'"]);
        let Ok(UpdateReport::Updated(changes)) = confirm(
            &config,
            &[
                keep("src/app.ts:6:29", save),
                keep("src/app.ts:9:30", draft),
            ],
        ) else {
            panic!("the confirmation updates");
        };
        assert!(changes
            .continued
            .contains(&(save.clone(), place(6, 29, "'Save'"))));
        assert!(changes
            .continued
            .contains(&(draft.clone(), place(9, 30, "'Draft'"))));
    }

    #[test]
    fn an_empty_reason_is_no_reason() {
        let (dir, config, ids) = project();
        edit(dir.path(), "'Save'\n", "intent('Save')\n");
        let mut choice = keep("src/app.ts:6:29", &ids["'Save'"]);
        choice.reason = Some(String::new());
        confirm(&config, &[choice]).unwrap();
        assert!(kept_update(dir.path()).contains("\"Continued by hand: 'Save' → 'Save'\""));
    }

    #[test]
    fn a_choice_names_a_place_in_any_spelling_of_its_path() {
        let (dir, config) = project_from("");
        let file = dir.path().join("src/cafe\u{301}.ts");
        let greeting = |argument: &str| {
            format!("import {{ intent }} from 'intlify'\nexport const greet = (name: string) => intent({argument})\n")
        };
        std::fs::write(&file, greeting("'Welcome'")).unwrap();
        update(&config).unwrap();
        std::fs::write(&file, greeting("'Welcome {$name}', { name }")).unwrap();
        let Err(IdentityFailure::Unresolved(items, _)) = update(&config) else {
            panic!("the update stops at the message");
        };
        let Unestablished::Declaration(at, _, _) = &items[0] else {
            panic!("the declaration stops: {items:?}");
        };
        assert_eq!(at.location(), "src/cafe\u{301}.ts:2:47");
        let written = "src/caf\u{e9}.ts:2:47";
        assert_eq!(
            confirm(&config, &[allocate(&at.location()), allocate(written)]),
            Err(IdentityFailure::Choice(ChoiceFailure::Repeated(
                written.to_owned()
            )))
        );
        let Ok(UpdateReport::Updated(changes)) = confirm(&config, &[allocate(written)]) else {
            panic!("the allocation updates");
        };
        assert_eq!(changes.allocated.len(), 1);
    }

    #[test]
    fn a_choice_naming_no_declaration_is_refused() {
        let (_dir, config, ids) = project();
        assert_eq!(
            confirm(&config, &[keep("src/app.ts:9:1", &ids["'Save'"])]),
            Err(IdentityFailure::Choice(ChoiceFailure::NoDeclaration(
                "src/app.ts:9:1".to_owned()
            )))
        );
    }

    #[test]
    fn a_choice_naming_an_id_the_registry_does_not_keep_is_refused() {
        let (_dir, config, _ids) = project();
        let id = "f".repeat(32);
        assert_eq!(
            confirm(&config, &[keep("src/app.ts:6:22", &id)]),
            Err(IdentityFailure::Choice(ChoiceFailure::NoEntry(id)))
        );
    }

    #[test]
    fn a_retired_id_is_not_continued() {
        let (dir, config, ids) = project();
        edit(dir.path(), "  save.textContent = 'Save'\n", "");
        update(&config).unwrap();
        let save = ids["'Save'"].clone();
        assert_eq!(
            confirm(&config, &[keep("src/app.ts:6:32", &save)]),
            Err(IdentityFailure::Choice(ChoiceFailure::Retired(save)))
        );
    }

    #[test]
    fn a_place_named_twice_is_refused() {
        let (_dir, config, ids) = project();
        let choices = [
            keep("src/app.ts:6:22", &ids["'Save'"]),
            keep("src/app.ts:6:22", &ids["'Welcome'"]),
        ];
        assert_eq!(
            confirm(&config, &choices),
            Err(IdentityFailure::Choice(ChoiceFailure::Repeated(
                "src/app.ts:6:22".to_owned()
            )))
        );
    }

    #[test]
    fn an_id_named_twice_is_refused() {
        let (_dir, config, ids) = project();
        let save = ids["'Save'"].clone();
        let choices = [
            keep("src/app.ts:6:22", &save),
            keep("src/app.ts:7:32", &save),
        ];
        assert_eq!(
            confirm(&config, &choices),
            Err(IdentityFailure::Choice(ChoiceFailure::Repeated(save)))
        );
    }

    #[test]
    fn a_registry_made_under_other_members_says_how_to_recover() {
        let hint = |members: &str, commands: &str| {
            format!(
                "; give each profile the {members} the registry was made with; only when they did not change, remove the .intlify/registry directory beside the configuration file, then run {commands}, which give every message a new ID, so no translation in .intlify/store applies any more"
            )
        };
        let context = IdentityFailure::Inventory(AdmissionFailure::BasisMismatch);
        let owner = IdentityFailure::Restore(RestoreFailure::OtherBinding);
        let (context_members, owner_members) = (
            "`projectId` and `defaultSourceLocale`",
            "`projectId` and `selectionScope`",
        );
        let shown = context.to_string();
        assert!(
            shown.starts_with(
                "the kept inventory is not admitted: it was read under another analysis context"
            ),
            "{shown}"
        );
        // Shown alone, the failure cannot name the configuration.
        let unnamed = "`intlify registry init` and `intlify registry update` for the same configuration and profile";
        assert!(shown.ends_with(&hint(context_members, unnamed)), "{shown}");
        let shown = owner.to_string();
        assert!(shown.starts_with("the kept registry does not fit this project: the kept registry belongs to another owner or scope"), "{shown}");
        assert!(shown.ends_with(&hint(owner_members, unnamed)), "{shown}");
        // Reported for a command, the commands name its options, quoted.
        let options = [
            "--config".to_owned(),
            "my app/intlify.config.json".to_owned(),
            "--profile".to_owned(),
            "web".to_owned(),
        ];
        let named = "`intlify registry init --config \"my app/intlify.config.json\" --profile web` and `intlify registry update --config \"my app/intlify.config.json\" --profile web`";
        for (failure, members) in [(&context, context_members), (&owner, owner_members)] {
            let report = failure.report(&options);
            assert!(report.ends_with(&hint(members, named)), "{report}");
            let report = failure.report(&[]);
            assert!(
                report.ends_with(&hint(
                    members,
                    "`intlify registry init` and `intlify registry update`"
                )),
                "{report}"
            );
        }
        for other in [
            IdentityFailure::Inventory(AdmissionFailure::Shape),
            IdentityFailure::Restore(RestoreFailure::Step),
        ] {
            assert!(
                !other.to_string().contains("the registry was made with"),
                "{other}"
            );
            assert!(
                !other
                    .report(&options)
                    .contains("the registry was made with"),
                "{other}"
            );
        }
    }

    #[test]
    fn a_registry_that_is_not_as_intlify_wrote_it_is_put_back() {
        let options = ["--config".to_owned(), "my app.json".to_owned()];
        let recover = |given: &str, same: &str| {
            format!(
                "; put all of .intlify but any .intlify/deferred back as it was before a merge, an editor, or a formatter broke it, such as from version control, which loses the IDs and translations made since, and those of the other side of a merge, then run `intlify registry update{given}`; only when no copy from before is left, remove the .intlify/registry directory beside the configuration file, then run `intlify registry init{given}` and `intlify registry update{given}`{same}, which give every message a new ID, so no translation in .intlify/store applies any more"
            )
        };
        for damaged in [
            IdentityFailure::State(StateFailure::Unreadable(
                PathBuf::from("inventory.json"),
                "an artifact that is not JSON",
            )),
            IdentityFailure::State(StateFailure::TooLarge(PathBuf::from("update.json"), 1)),
            IdentityFailure::Registry(IdentityAdmissionFailure::Limit(IdentityLimitKind::Entries)),
            IdentityFailure::Update(IdentityAdmissionFailure::Limit(
                IdentityLimitKind::Decisions,
            )),
            IdentityFailure::Inventory(AdmissionFailure::Shape),
            IdentityFailure::RetainedSources(RetainedSourceFailure::Duplicate),
            IdentityFailure::Restore(RestoreFailure::Step),
        ] {
            let shown = damaged.to_string();
            assert!(
                shown.ends_with(&recover("", " for the same configuration and profile")),
                "{shown}"
            );
            let report = damaged.report(&options);
            assert!(
                report.ends_with(&recover(" --config \"my app.json\"", "")),
                "{report}"
            );
        }
        for other in [
            IdentityFailure::State(StateFailure::Io(
                PathBuf::from(STATE_DIR),
                io::ErrorKind::PermissionDenied,
            )),
            IdentityFailure::State(StateFailure::Exists),
            IdentityFailure::State(StateFailure::Outdated(PathBuf::from("current.json"))),
            IdentityFailure::State(StateFailure::Overtaken),
            IdentityFailure::Unsaved(StateFailure::TooLarge(PathBuf::from("update.json"), 1)),
            IdentityFailure::Inventory(AdmissionFailure::BasisMismatch),
            IdentityFailure::Inventory(AdmissionFailure::OwnerMismatch),
            IdentityFailure::Inventory(AdmissionFailure::Unsupported),
            IdentityFailure::Restore(RestoreFailure::OtherBinding),
            IdentityFailure::TooMuchChanged(None),
        ] {
            assert!(!other.is_damaged(), "{other}");
            assert!(
                !other.report(&options).contains("no copy from before"),
                "{other}"
            );
        }
    }

    #[test]
    fn a_registry_another_command_kept_changing_is_read_again() {
        let failure = IdentityFailure::State(StateFailure::Overtaken);
        assert!(
            failure.report(&[]).ends_with("; run the command again"),
            "{}",
            failure.report(&[])
        );
    }

    #[test]
    fn a_registry_an_earlier_version_wrote_is_told_to_be_made_anew() {
        let failure = IdentityFailure::State(StateFailure::Outdated(PathBuf::from("current.json")));
        assert_eq!(
            failure.report(&["--cwd".to_owned(), "web".to_owned()]),
            "the kept registry cannot be read: current.json has the form an earlier version of Intlify wrote, which is read no more; remove the .intlify/registry directory beside the configuration file, then run `intlify registry init --cwd web` and `intlify registry update --cwd web`, which give every message a new ID, so no translation in .intlify/store applies any more"
        );
    }

    #[test]
    fn an_update_that_could_not_be_written_says_that_nothing_changed() {
        let path = PathBuf::from("pending");
        for (failure, said) in [
            (
                StateFailure::Io(path.clone(), io::ErrorKind::PermissionDenied),
                "the identity registry could not be written, so it is as it was: pending: permission denied",
            ),
            (
                StateFailure::Overtaken,
                "another command updated the identity registry meanwhile, so nothing was written; once that is done, run `intlify registry update`, or save a source file again",
            ),
        ] {
            assert_eq!(IdentityFailure::Unsaved(failure).to_string(), said);
        }
    }

    #[test]
    fn a_project_without_its_registry_is_told_to_put_it_back() {
        let missing = IdentityFailure::Uninitialized(PathBuf::from("web/.intlify/registry"));
        assert_eq!(
            missing.to_string(),
            "no identity registry is kept in web/.intlify/registry; if the project had one, put .intlify back, such as from version control, so that each message keeps its ID and its translations; if it never had one, run `intlify registry init` first"
        );
        assert!(missing
            .report(&["--cwd".to_owned(), "web".to_owned()])
            .ends_with("; if it never had one, run `intlify registry init --cwd web` first"));
    }

    #[test]
    fn a_suggested_command_quotes_each_word_that_needs_it() {
        let report = reported(
            &[stopped(place(3, 7, "'a'"), vec![candidate("0a1b", "'a'")])],
            &[
                "--config".to_owned(),
                "/tmp/my project/intlify.config.json".to_owned(),
            ],
            &[],
        );
        assert!(
            report.contains(
                "  intlify registry confirm --config \"/tmp/my project/intlify.config.json\" --continue src/app.ts:3:7 --from 0a1b\n"
            ),
            "{report}"
        );
    }
}
