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
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::{self, Write as _};
use std::fs;
use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};

use intlify_authoring::explanation::Explanation;
use intlify_authoring::test_context::TestContext;
use intlify_authoring::{
    AdmissionFailure, AdmittedInventory, AuthoringContext, AuthoringInventory, ByteRange,
    DeclarationFacts, Diagnostic, MessageIntentId, Occurrence, SourceSnapshot, Token,
};
use intlify_authoring_identity::{
    admit_update, detail, AdmittedRegistry, AllocationBasis, BasisGap, Classification,
    ContinuationBasis, ContinuityFailure, DeclarationClass, EntryClass, EntryState, ExplicitBasis,
    ExplicitDecision, IdentityAdmissionFailure, IdentityDecision, IdentityLimitKind,
    ReconcileFailure, RegistryEntry, RetainedSourceFailure, RetainedSources, SnapshotFailure,
    SourceEdit, Unresolved, UpdateFailure,
};
use intlify_local_host::host::{
    create_state, read_state, write_state, Acquisition, DeriveFailure, HostFailure, HostSetup,
    MemoryHost, OsRandomness, Preparation, PrepareInputs, RestoreFailure, StateFailure, StateRead,
    StoredSource, StoredState, StoredStep,
};
use intlify_local_host::test_authority::TestAuthority;
use intlify_local_host::{Action, Principal, UpdateMode};

use crate::analysis::{self, AnalysisFailure};
use crate::command::DEFAULT_CONFIG;
use crate::config::ProjectConfig;
use crate::describe;
use crate::limits::{host_limits, identity_limits, CONFIRMATIONS, STATE_LIMITS};
use crate::place::{on_one_line, Lines, Place, Places};
use crate::project::{
    capture_and_analyze, edits_from_kept, read_kept, restored, state_dir, warned_and_noted,
    STATE_DIR,
};
use crate::replaced::{meets, Replaced};
use crate::report::slashed;
use crate::sources::{CaptureFailure, CapturedUnit};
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
    pub retired: Vec<String>,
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
    /// Where the update removed its declaration, as `path:line:column`, when
    /// the message may have moved; none when the edit replaced it at the
    /// stopped declaration's place.
    pub removed: Option<String>,
}

impl Unestablished {
    /// What a report says of it, each line after the first indented; the
    /// command it names is given `options`.
    pub(crate) fn told(&self, options: &[String]) -> String {
        match self {
            Self::Declaration(place, reason, candidates) => {
                let mut told = format!("{place}\n    {reason}");
                let shown = candidates.len().min(CANDIDATES_SHOWN);
                for candidate in &candidates[..shown] {
                    let _ = match &candidate.removed {
                        None => write!(
                            told,
                            "\n    the edit replaced {} here: {}",
                            candidate.id, candidate.text
                        ),
                        Some(location) => write!(
                            told,
                            "\n    the update removed {} from {location}: {}",
                            candidate.id, candidate.text
                        ),
                    };
                }
                let more = candidates.len() - shown;
                if more > 0 {
                    let _ = write!(
                        told,
                        "\n    and {more} more, which `{} --json` names",
                        intlify_line("registry update", options)
                    );
                }
                told
            }
            Self::Entry(id, reason) => format!("{id}\n    {reason}"),
        }
    }
}

/// How many of a declaration's candidates a text names.
const CANDIDATES_SHOWN: usize = 8;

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
            Self::NoDeclaration(place) => write!(f, "no declaration is at {place}"),
            Self::NoEntry(id) => write!(f, "the registry keeps no ID {id}"),
            Self::Retired(id) => write!(f, "{id} is retired; give it back with --restore"),
            Self::Active(id) => write!(f, "{id} is active; keep it with --continue"),
            Self::Repeated(what) => write!(f, "{what} is named by two choices"),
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
const NAMED_PLACES: usize = 3;

/// What a diagnostic is about besides its place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum About {
    /// A parameter, as `$name`, the bound it exhausted, a member of the
    /// configuration, or some of the places that keep a text.
    Name(String),
    /// Other places, each as `path:line:column`, after what is said of them.
    Places(&'static str, Vec<String>),
}

impl About {
    /// All of it, as a document holds it: each of the places.
    #[must_use]
    pub fn whole(&self) -> String {
        match self {
            Self::Name(name) => name.clone(),
            Self::Places(said, places) => format!("{said} {}", listing(places)),
        }
    }
}

impl fmt::Display for About {
    /// As a line for a reader holds it: some of the places, and how many
    /// more there are.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Places(said, places) if places.len() > NAMED_PLACES => {
                let (named, rest) = places.split_at(NAMED_PLACES);
                let more = crate::text::count(rest.len(), "more place", "more places");
                write!(f, "{said} {}", listing(&[named, &[more]].concat()))
            }
            whole => f.write_str(&whole.whole()),
        }
    }
}

/// `items` as a sentence names them.
fn listing(items: &[String]) -> String {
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
        ![
            crate::reason::FALLBACK_UNUSED,
            crate::notes::TEXT_KEPT_ELSEWHERE.code,
            crate::notes::MESSAGE_REPEATED.code,
        ]
        .contains(&self.reason.as_str())
    }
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

/// One kind of diagnostic, for a reader.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kind {
    /// Its code, what it means and how to fix it, each on a line of its
    /// own; or a sentence, for a diagnostic reported as one rather than a
    /// code.
    pub said: String,
    /// Each place it is reported at.
    pub places: Vec<Told>,
}

/// One place a diagnostic is reported at, for a reader.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Told {
    /// The place, with what the diagnostic is about, when it is about more,
    /// and the text there.
    pub shown: String,
    /// The same without the line and the column, so that a reader who was
    /// told of it is not told again when an edit elsewhere in the file moves
    /// it.
    pub subject: String,
}

impl fmt::Display for Kind {
    /// What it says once, then each place on a line of its own, indented by
    /// two spaces.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.said)?;
        for place in &self.places {
            write!(f, "\n  {}", place.shown)?;
        }
        Ok(())
    }
}

/// Each kind of diagnostic of `items`, for a reader, in the order of their
/// first place, each with its places in the order given.
pub fn kinds<'a, T: Reported + 'a>(items: impl IntoIterator<Item = &'a T>) -> Vec<Kind> {
    type Said<'k> = (&'k str, Option<(&'k str, &'k str)>);
    let mut kinds: Vec<Kind> = Vec::new();
    let mut seen: HashMap<Said<'a>, usize> = HashMap::new();
    for item in items {
        let explained = item.explained();
        let (reason, means) = (
            item.reason(),
            explained.map(|explained| (explained.meaning.as_str(), explained.fix.as_str())),
        );
        let place = item.place();
        let line = |at: &str| {
            let line = match explained.and_then(|explained| explained.about.as_ref()) {
                Some(about) => format!("{at}  ({about})  {}", place.text),
                None => format!("{at}  {}", place.text),
            };
            line.trim_end().to_owned()
        };
        let told = Told {
            shown: line(&place.location()),
            subject: line(&place.path),
        };
        let index = *seen.entry((reason, means)).or_insert(kinds.len());
        if index == kinds.len() {
            kinds.push(Kind {
                said: match means {
                    Some((meaning, fix)) => format!("{reason}: {meaning}\nfix: {fix}"),
                    None => reason.to_owned(),
                },
                places: Vec::new(),
            });
        }
        kinds[index].places.push(told);
    }
    kinds
}

/// [`kinds`], each as the text a reader sees.
pub(crate) fn grouped<'a, T: Reported + 'a>(items: impl IntoIterator<Item = &'a T>) -> Vec<String> {
    kinds(items).iter().map(ToString::to_string).collect()
}

/// Each line of each of `groups`, indented by two spaces, after a line
/// break.
fn listed(f: &mut impl fmt::Write, groups: &[String]) -> fmt::Result {
    for line in groups.iter().flat_map(|group| group.lines()) {
        write!(f, "\n  {line}")?;
    }
    Ok(())
}

/// After why something stopped, the project's `warnings`, when it has any.
pub(crate) fn also_warned(f: &mut impl fmt::Write, warnings: &[Warning]) -> fmt::Result {
    if warnings.is_empty() {
        return Ok(());
    }
    write!(
        f,
        "\nwarning: the project also has {} warning(s):",
        warnings.len()
    )?;
    listed(f, &grouped(warnings))
}

/// Why an operation did not complete.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdentityFailure {
    /// No registry is kept yet.
    Uninitialized(PathBuf),
    /// A registry is already kept.
    AlreadyInitialized(PathBuf),
    /// The registry's directory is there but holds no registry: another
    /// init may be making one in it, or it was left behind.
    Occupied(PathBuf),
    /// The kept state cannot be read.
    State(StateFailure),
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
    /// run names everything to fix.
    Blocked(Vec<Blocking>, Vec<Warning>),
    /// An edit cannot be derived for a unit.
    Derive(String, DeriveFailure),
    /// The edits since the last update are more than one update may record,
    /// the most of them in the unit, when one is known; nothing was written.
    TooMuchChanged(Option<MostChanged>),
    /// The host refused an operation.
    Host(HostFailure),
    /// A named choice does not fit; nothing was written.
    Choice(ChoiceFailure),
    /// Some identity is not established; nothing was written.
    Unresolved(Vec<Unestablished>),
}

/// The unit the most of what an update would record is in.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MostChanged {
    /// The path of the unit.
    pub unit: String,
    /// How many places changed in it.
    pub places: usize,
}

impl fmt::Display for MostChanged {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "the most of it in {}, where {}",
            on_one_line(&self.unit),
            text::count(self.places, "place changed", "places changed")
        )
    }
}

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

impl fmt::Display for IdentityFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Uninitialized(dir) => f.write_str(&registry_missing(dir, &[])),
            Self::AlreadyInitialized(dir) => write!(
                f,
                "an identity registry is already kept in {}; use `intlify registry update`",
                dir.display()
            ),
            Self::Occupied(dir) => write!(
                f,
                "{} is there but holds no registry, so nothing was written: another `intlify init` or `intlify registry init` may be making one in it; otherwise remove it and run the command again",
                dir.display()
            ),
            Self::State(_)
            | Self::Registry(_)
            | Self::Update(_)
            | Self::Inventory(_)
            | Self::RetainedSources(_)
            | Self::Restore(_) => f.write_str(&self.kept_refused(None)),
            Self::Capture(failure) => write!(f, "{failure}"),
            Self::Analysis(failure) => write!(f, "{failure}"),
            Self::Blocked(items, warnings) => {
                write!(
                    f,
                    "the sources have {} blocking diagnostic(s):",
                    items.len()
                )?;
                listed(f, &grouped(items))?;
                also_warned(f, warnings)
            }
            Self::Derive(unit, failure) => write!(
                f,
                "no edit can be derived for {unit}: {}",
                describe::derive(*failure)
            ),
            Self::TooMuchChanged(most) => f.write_str(&too_much_changed(most.as_ref(), &[])),
            Self::Host(failure) => {
                write!(f, "the registry host refused: {}", describe::host(failure))
            }
            Self::Choice(failure) => write!(f, "{failure}, so nothing was updated"),
            Self::Unresolved(items) => f.write_str(&unresolved_report(items, &[], &[])),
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
                StateFailure::Unreadable(..) | StateFailure::TooLarge(_)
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
            Self::Inventory(AdmissionFailure::BasisMismatch) => {
                changed_since_init("`projectId` and `defaultSourceLocale`", options)
            }
            Self::Restore(RestoreFailure::OtherBinding) => {
                changed_since_init("`projectId` and `selectionScope`", options)
            }
            damaged if damaged.is_damaged() => format!(
                "put .intlify {BEFORE_IT_BROKE}, which loses {MADE_SINCE}, then run `{}`; only when {NO_COPY}, {}",
                intlify_line("registry update", options.unwrap_or_default()),
                made_anew(options)
            ),
            _ => return why,
        };
        format!("{why}; {recover}")
    }

    /// The failure without the warnings it carries besides what stopped the
    /// operation, for a reader who is told of them elsewhere.
    #[must_use]
    pub fn without_warnings(self) -> Self {
        match self {
            Self::Blocked(items, _) => Self::Blocked(items, Vec::new()),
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

    /// What to tell the developer after a confirmation of `choices`: as
    /// [`Self::report`], with the choices the update did not refuse named
    /// again in each command, and the refused ones left out.
    #[must_use]
    pub fn report_with(&self, options: &[String], choices: &[Choice]) -> String {
        match self {
            Self::Uninitialized(dir) => registry_missing(dir, options),
            Self::AlreadyInitialized(dir) => format!(
                "an identity registry is already kept in {}; use `{}`",
                dir.display(),
                intlify_line("registry update", options)
            ),
            Self::Unresolved(items) => unresolved_report(items, options, choices),
            Self::TooMuchChanged(most) => too_much_changed(most.as_ref(), options),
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

/// The report of an update that stopped: each identity not established,
/// and how to settle them. A suggested command is given `options` first,
/// then each of `choices` the update did not refuse.
fn unresolved_report(items: &[Unestablished], options: &[String], choices: &[Choice]) -> String {
    // A moved message is reported twice, by its declaration and by the ID it
    // left, so the count is of what needs a choice.
    let declarations = items
        .iter()
        .filter(|item| matches!(item, Unestablished::Declaration(..)))
        .count();
    let mut out = if declarations > 0 {
        format!("{declarations} declaration(s) need an ID chosen, so nothing was updated:\n")
    } else {
        format!(
            "{} ID(s) lost their declarations in a way the update cannot settle, so nothing was updated:\n",
            items.len()
        )
    };
    for item in items.iter().take(SHOWN) {
        let _ = writeln!(out, "  {}", item.told(options));
    }
    if items.len() > SHOWN {
        let _ = writeln!(
            out,
            "  and {} more, which `{} --json` names",
            items.len() - SHOWN,
            intlify_line("registry update", options)
        );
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
            Settle::Choose { command, ids } => writeln!(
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
            .any(|(place, _)| place.location() == choice.place)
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
                .all(|choice| choice.place != place.location())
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
            }
        }
        steps.push(if ids.is_empty() {
            Settle::Keep {
                command: keep,
                allocates: new > 0,
                of_several: each.iter().any(|candidates| candidates.len() > 1),
            }
        } else {
            Settle::Choose { command: keep, ids }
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

/// `word` as one shell word: as it is when that is safe, else quoted.
pub(crate) fn shell_word(word: &str) -> Cow<'_, str> {
    let plain = !word.is_empty()
        && word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_-./:@%+=,".contains(c));
    if plain {
        Cow::Borrowed(word)
    } else {
        Cow::Owned(format!("'{}'", word.replace('\'', r"'\''")))
    }
}

/// Create an empty registry for the project, where none is kept. Its
/// directory is made here, and only here, so no two runs write one
/// directory: a run that finds the directory there, made by another run or
/// left behind, writes nothing, and a run that stops after making it
/// removes it.
pub fn init(config: &ProjectConfig) -> Result<String, IdentityFailure> {
    let dir = state_dir(&config.root);
    claim(&dir)?;
    fill(config, &dir).inspect_err(|_| {
        let _ = fs::remove_dir_all(&dir);
    })?;
    Ok(dir.display().to_string())
}

/// Make the registry's directory `dir`, and the directory holding it when
/// that is missing. One that is there already is not this run's; the
/// failure says what it holds.
fn claim(dir: &Path) -> Result<(), IdentityFailure> {
    let failed = |at: &Path, error: io::Error| {
        IdentityFailure::State(StateFailure::Io(at.to_owned(), error.kind()))
    };
    if let Some(holder) = dir.parent() {
        fs::create_dir_all(holder).map_err(|error| failed(holder, error))?;
    }
    match fs::create_dir(dir) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            Err(match read_state(dir, &STATE_LIMITS) {
                Ok(StateRead::Present(_)) => IdentityFailure::AlreadyInitialized(dir.to_owned()),
                Ok(StateRead::Absent) => IdentityFailure::Occupied(dir.to_owned()),
                Err(failure) => IdentityFailure::State(failure),
            })
        }
        Err(error) => Err(failed(dir, error)),
    }
}

/// Write an empty registry into `dir`, the empty directory this run made
/// for it.
fn fill(config: &ProjectConfig, dir: &Path) -> Result<(), IdentityFailure> {
    let context = analysis::context_for(config).map_err(IdentityFailure::Analysis)?;
    let host = MemoryHost::new(setup(config, &context), OsRandomness)
        .map_err(|error| IdentityFailure::Restore(RestoreFailure::Destination(error)))?;
    host.enroll().map_err(IdentityFailure::Host)?;
    grant(&host)?;
    let principal = principal();
    host.open(&principal, Acquisition::default())
        .and_then(|session| session.initialize())
        .map_err(IdentityFailure::Host)?;
    let registry = current_registry(&host)?;
    create_state(
        dir,
        &StoredState {
            registry,
            step: None,
            sources: vec![],
        },
    )
    .map_err(|failure| match failure {
        StateFailure::Exists => IdentityFailure::AlreadyInitialized(dir.to_owned()),
        other => IdentityFailure::State(other),
    })
}

/// Update the registry from the project's current sources, as an explicit
/// manual update.
pub fn update(config: &ProjectConfig) -> Result<UpdateOutcome, IdentityFailure> {
    update_in(config, UpdateMode::Manual, &[])
}

/// Update the registry in an explicitly enabled development session: only
/// proven continuations, new declarations and retirements are published,
/// and a plan that needs an explicit decision is refused as manual work. A
/// refusal carries no warnings: the session tells of those by itself.
pub fn update_in_development(config: &ProjectConfig) -> Result<UpdateOutcome, IdentityFailure> {
    update_in(config, UpdateMode::Development, &[]).map_err(IdentityFailure::without_warnings)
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
    let dir = state_dir(&config.root);
    let kept = read_kept(&dir)?;
    let context = analysis::context_for(config).map_err(IdentityFailure::Analysis)?;
    let host = MemoryHost::restore(
        setup(config, &context),
        OsRandomness,
        restored(&context, &kept)?,
    )
    .map_err(IdentityFailure::Restore)?;
    if mode == UpdateMode::Development {
        host.start_development_session()
            .map_err(IdentityFailure::Host)?;
    }
    grant(&host)?;

    let (units, analysis) = capture_and_analyze(config, &context, &BTreeMap::new())?;
    let warnings = warned_and_noted(config, &units, &analysis);

    let (edits, retained) = edits_from_kept(&kept, &units)?;
    let retained = RetainedSources::new(retained).map_err(IdentityFailure::RetainedSources)?;
    let membership: Vec<Token> = units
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
    let preparation = session
        .prepare(
            &analysis.inventory,
            &PrepareInputs {
                sources: &retained,
                edits: &edits,
                membership: &membership,
                explicit: &explicit,
                links: &[],
            },
        )
        .map_err(|failure| unplanned(failure, most))?;
    let prepared = match preparation {
        Preparation::Unchanged => {
            return Ok(UpdateOutcome {
                report: UpdateReport::Unchanged,
                warnings,
            })
        }
        Preparation::Unresolved(report) => {
            return Err(IdentityFailure::Unresolved(unestablished(
                &report,
                &Stopped {
                    base,
                    edits: &edits,
                    kept: &kept,
                    places: &places,
                },
            )));
        }
        Preparation::Prepared(prepared) => prepared,
    };
    let plan = prepared.plan();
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
    for (id, class) in plan.classification().entries() {
        if matches!(class, EntryClass::Absent) {
            changes.retired.push(id.value().as_str().to_owned());
        }
    }

    write_state(
        &dir,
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
    )
    .map_err(IdentityFailure::State)?;
    Ok(UpdateOutcome {
        report: UpdateReport::Updated(changes),
        warnings,
    })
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
        if !named_places.insert(choice.place.as_str()) {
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
            .find(|occurrence| places.of(occurrence).location() == choice.place)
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

    /// Where a kept declaration was: in its unit's captured path while the
    /// unit is captured, else under the unit's name, and at line 0 when its
    /// bytes are not kept.
    fn place(&self, places: &Places<'_>, occurrence: &Occurrence) -> Place {
        let unit = occurrence.source().unit().as_str();
        let path = places.path(unit).unwrap_or(unit);
        self.lines(occurrence).map_or_else(
            || Place {
                path: path.to_owned(),
                line: 0,
                column: 0,
                text: String::new(),
            },
            |lines| lines.place(path, occurrence.range()),
        )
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
    let says = |declaration: &Occurrence| {
        let (source, range) = (declaration.source(), declaration.range());
        Said::by(stopped.places.text(source, range))
    };
    let left = stopped.left_open(classification);
    // What the messages did that are at none of the declarations it stopped at.
    let mut moved: BTreeSet<&str> = left
        .iter()
        .filter_map(|left| Some(&*left.said.as_ref()?.words))
        .collect();
    for (declaration, class) in classification.declarations() {
        if is_stopped(class) {
            moved.remove(&*says(declaration).words);
        }
    }
    let declarations: Vec<(&Occurrence, String)> = classification
        .declarations()
        .iter()
        .filter_map(|(declaration, class)| {
            let reason = match class {
                DeclarationClass::Unresolved(gap) => gap_reason(*gap).to_owned(),
                DeclarationClass::Conflict(conflict) => {
                    format!("inputs conflict: {}", describe::conflict(*conflict))
                }
                DeclarationClass::New if moved.contains(&*says(declaration).words) => {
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
            .map(|(declaration, _)| (*declaration, says(declaration)))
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

impl<'a> Stopped<'a> {
    /// The entries `classification` leaves open, in the order they were
    /// written, not in that of their IDs. It classifies active entries only.
    fn left_open(&self, classification: &Classification) -> Vec<Left<'a>> {
        let open: BTreeSet<&str> = classification
            .entries()
            .iter()
            .filter(|(_, class)| matches!(class, EntryClass::Unresolved(_)))
            .map(|(id, _)| id.value().as_str())
            .collect();
        let replaced: Vec<Replaced<'a>> = self.edits.iter().map(Replaced::by).collect();
        let kept = KeptPlaces::new(self.kept);
        let mut left: Vec<Left<'a>> = self
            .base
            .snapshot()
            .entries()
            .iter()
            .filter(|entry| open.contains(entry.intent_id().value().as_str()))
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
                    said: kept_bytes(self.kept, old)
                        .and_then(|bytes| std::str::from_utf8(bytes).ok())
                        .map(Said::by),
                    now,
                }
            })
            .collect();
        left.sort_by_key(|left| written_at(left.entry.declaration()));
        left
    }
}

/// An entry a stopped update left open.
struct Left<'a> {
    entry: &'a RegistryEntry,
    /// Where it was declared.
    was: Place,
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
                    text: left.was.text.clone(),
                    same: own.contains(&index),
                    removed: (!here.contains(&index)).then(|| left.was.location()),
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

/// The bytes of the kept declaration `old`, when its source is kept.
fn kept_bytes<'k>(kept: &'k StoredState, old: &Occurrence) -> Option<&'k [u8]> {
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
        let size = serde_json::to_vec(edit).map_or(0, |edit| edit.len());
        let changed = MostChanged {
            unit: places.path(after.unit().as_str())?.to_owned(),
            places: edit.replacements().len(),
        };
        (carried > 0).then_some((carried * size, changed))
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

fn setup<'a>(config: &'a ProjectConfig, context: &TestContext) -> HostSetup<'a> {
    HostSetup {
        binding: BINDING,
        owner: config.owner.clone(),
        scope: config.scope.as_str(),
        context: context.basis().clone(),
        limits: host_limits(),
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
    use intlify_authoring_identity::Conflict;

    use crate::project::STATE_DIR;
    use crate::test_support::CONFIG;

    use super::*;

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
            let about = About::Places("at", places);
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
    fn diagnostics_of_one_kind_are_listed_once_under_it_with_every_place() {
        let warning = |line, reason: &str, explained: Option<Explained>| Warning {
            place: place(line, 3, "'a'"),
            reason: reason.to_owned(),
            explained,
        };
        let mut about = Some(explained("It is extra."));
        if let Some(explained) = about.as_mut() {
            explained.about = Some(About::Name("$size".to_owned()));
        }
        let unit = Warning {
            place: Place {
                path: "src/b.ts".to_owned(),
                line: 0,
                column: 0,
                text: String::new(),
            },
            reason: "code-b".to_owned(),
            explained: Some(explained("It is b.")),
        };
        let groups = grouped(&[
            warning(9, "code-a", Some(explained("It is a."))),
            warning(2, "parameter-extra", about),
            warning(4, "code-a", Some(explained("It is a."))),
            // The same code with another meaning is another kind.
            warning(5, "code-a", Some(explained("It is a, for ja."))),
            warning(6, "a sentence", None),
            unit,
        ]);
        assert_eq!(
            groups,
            [
                "code-a: It is a.\nfix: Fix it.\n  src/app.ts:9:3  'a'\n  src/app.ts:4:3  'a'",
                "parameter-extra: It is extra.\nfix: Fix it.\n  src/app.ts:2:3  ($size)  'a'",
                "code-a: It is a, for ja.\nfix: Fix it.\n  src/app.ts:5:3  'a'",
                "a sentence\n  src/app.ts:6:3  'a'",
                "code-b: It is b.\nfix: Fix it.\n  src/b.ts:0:0",
            ]
        );
        assert!(grouped::<Warning>(&[]).is_empty());
    }

    #[test]
    fn a_place_is_the_same_subject_wherever_its_line_is() {
        let warning = |line, about: Option<&str>| Warning {
            place: place(line, 3, "'a'"),
            reason: "code-a".to_owned(),
            explained: Some(Explained {
                about: about.map(|name| About::Name(name.to_owned())),
                ..explained("It is a.")
            }),
        };
        let told = |shown: &str, subject: &str| Told {
            shown: shown.to_owned(),
            subject: subject.to_owned(),
        };
        assert_eq!(
            kinds(&[warning(9, None), warning(12, None), warning(2, Some("$x"))]),
            [Kind {
                said: "code-a: It is a.\nfix: Fix it.".to_owned(),
                places: vec![
                    told("src/app.ts:9:3  'a'", "src/app.ts  'a'"),
                    told("src/app.ts:12:3  'a'", "src/app.ts  'a'"),
                    told("src/app.ts:2:3  ($x)  'a'", "src/app.ts  ($x)  'a'"),
                ],
            }]
        );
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
        let unwarned = IdentityFailure::Blocked(vec![], vec![]);
        assert_eq!(
            unwarned.to_string(),
            "the sources have 0 blocking diagnostic(s):"
        );
    }

    #[test]
    fn every_unestablished_identity_names_its_place_and_reason() {
        let failure = IdentityFailure::Unresolved(vec![
            Unestablished::Declaration(
                place(3, 7, "'Hi'"),
                gap_reason(BasisGap::NewUnproven).to_owned(),
                vec![],
            ),
            Unestablished::Entry(
                "0123".to_owned(),
                gap_reason(BasisGap::EditAtBoundary).to_owned(),
            ),
        ]);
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
            item.told(&[]),
            concat!(
                "src/app.ts:3:7  intent('Hi {$name}', { name })\n",
                "    the edit meets or crosses an end of the declaration, so whether it is the same one is not shown\n",
                "    the edit replaced 0a1b here: intent('Hi')"
            )
        );
    }

    #[test]
    fn without_a_candidate_the_report_offers_a_new_id() {
        let report = unresolved_report(&[stopped(place(3, 7, "'Hi'"), vec![])], &[], &[]);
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
        let report = unresolved_report(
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
                removed: Some("src/app.ts:6:22".to_owned()),
            }],
        );
        assert!(item
            .told(&[])
            .ends_with("\n    the update removed 0a1b from src/app.ts:6:22: 'Save'"));
    }

    #[test]
    fn one_candidate_for_each_declaration_gives_the_command_to_run() {
        let report = unresolved_report(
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
        let report = unresolved_report(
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
            "  intlify registry confirm --config 'a b.json' --continue src/app.ts:3:7 --from <ID>",
            " --allocate src/app.ts:5:1 --continue src/app.ts:9:2 --from <ID>\n",
            "Keeping an ID keeps its translations: they still apply where the message did not change, and `intlify sync --config 'a b.json'` asks for the others again.\n",
            "To give each declaration a new ID instead, run:\n",
            "  intlify registry confirm --config 'a b.json' --allocate src/app.ts:3:7 --allocate src/app.ts:5:1 --allocate src/app.ts:9:2\n",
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
        let report = unresolved_report(&items, &[], &[]);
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
        let report = unresolved_report(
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
        let report = unresolved_report(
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
        let alone = unresolved_report(
            &[stopped(place(3, 7, "'a'"), vec![])],
            &["--profile".to_owned(), "web".to_owned()],
            &[choice("src/app.ts:3:7", ChoiceKind::Allocate)],
        );
        assert!(
            alone.contains("To update without it, run:\n  intlify registry update --profile web\n")
        );
        let others = unresolved_report(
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
    fn more_choices_than_one_update_confirms_ask_for_a_part_of_the_change_first() {
        let items: Vec<Unestablished> = (1..=CONFIRMATIONS + 1)
            .map(|line| stopped(place(line, 1, "'a'"), vec![]))
            .collect();
        let report = unresolved_report(&items, &["--profile".to_owned(), "app".to_owned()], &[]);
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
        let fits = unresolved_report(&items[1..], &[], &[]);
        assert!(fits.contains("To give each declaration a new ID, run:"));
    }

    #[test]
    fn a_stopped_update_shows_a_few_and_says_what_names_the_others() {
        let items: Vec<Unestablished> = (1..=SHOWN + 2)
            .map(|line| stopped(place(line, 1, "'a'"), vec![]))
            .collect();
        let options = ["--profile".to_owned(), "app".to_owned()];
        let report = unresolved_report(&items, &options, &[]);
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
        let few = unresolved_report(&items[2..], &options, &[]);
        assert!(!few.contains(" more, which"), "{few}");
    }

    #[test]
    fn a_candidate_two_declarations_share_asks_for_a_choice() {
        let report = unresolved_report(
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
        let report = unresolved_report(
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
        let failure = IdentityFailure::Unresolved(vec![stopped(
            place(3, 7, "'a'"),
            vec![candidate("0a1b", "'a'")],
        )]);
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
        let said = |unit: &str, places| {
            let unit = unit.to_owned();
            IdentityFailure::TooMuchChanged(Some(MostChanged { unit, places })).to_string()
        };
        let many = said("src/app.ts", 400);
        assert!(
            many.starts_with("too much changed since the last update for one update to record, the most of it in src/app.ts, where 400 places changed, so nothing was updated; "),
            "{many}"
        );
        let one = said("src/a\nb.ts", 1);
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
        let (units, analysis) = capture_and_analyze(config, &context, &BTreeMap::new()).unwrap();
        let (edits, _) = edits_from_kept(&kept, &units).unwrap();
        let base = restored(&context, &kept).unwrap().registry;
        let inventory = analysis.inventory.inventory();
        most_changed(&edits, &base, inventory, &Places::new(&units))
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
        let unit = unit.to_owned();
        MostChanged { unit, places }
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
        assert_eq!(shell_word("src/my app.ts:1:2"), "'src/my app.ts:1:2'");
        assert_eq!(shell_word("it's"), r"'it'\''s'");
        assert_eq!(shell_word(""), "''");
    }

    #[test]
    fn a_plain_word_is_left_as_it_is() {
        assert_eq!(shell_word("src/app-1.ts:3:7"), "src/app-1.ts:3:7");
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

    #[test]
    fn init_makes_the_registry_directory_or_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("intlify.config.json"), CONFIG).unwrap();
        let config =
            crate::config::read_config(&dir.path().join("intlify.config.json"), None).unwrap();
        let registry = dir.path().join(STATE_DIR);
        // A directory that is there, empty, is another run's or left behind.
        std::fs::create_dir_all(&registry).unwrap();
        let failure = init(&config).unwrap_err();
        assert!(
            matches!(&failure, IdentityFailure::Occupied(at) if at == &registry),
            "{failure:?}"
        );
        assert_eq!(std::fs::read_dir(&registry).unwrap().count(), 0);
        // A registry that is there stays as it is.
        std::fs::remove_dir(&registry).unwrap();
        init(&config).unwrap();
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
            matches!(&failure, IdentityFailure::State(StateFailure::Io(at, _)) if at == &dir.path().join(".intlify")),
            "{failure:?}"
        );
        assert!(dir.path().join(".intlify").is_file());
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
        let unit = "src/app.ts".to_owned();
        IdentityFailure::TooMuchChanged(Some(MostChanged { unit, places }))
    }

    #[test]
    fn an_update_that_could_not_be_read_again_is_not_written() {
        // Each of 330 messages records each of 330 changed lines.
        let (dir, config) = project_of(330);
        let pointer = dir.path().join(STATE_DIR).join("current.json");
        let kept = std::fs::read(&pointer).unwrap();
        let path = dir.path().join("src/app.ts");
        let source = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, source.replace("intent('", "intent( '")).unwrap();
        assert_eq!(update(&config), Err(all_in_the_app(330)));
        assert_eq!(std::fs::read(&pointer).unwrap(), kept);
        // A part of the edit at a time is taken.
        for lines in [150, 331] {
            let mixed: Vec<String> = source
                .lines()
                .enumerate()
                .map(|(at, line)| {
                    if at < lines {
                        line.replace("intent('", "intent( '")
                    } else {
                        line.to_owned()
                    }
                })
                .collect();
            std::fs::write(&path, mixed.join("\n")).unwrap();
            assert!(
                matches!(update(&config), Ok(UpdateReport::Updated(changes)) if changes.kept == 330),
                "{lines} lines"
            );
        }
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
            Err(IdentityFailure::Unresolved(items)) => items,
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
            .filter_map(|candidate| candidate.removed.as_deref())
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
        let named = |count: usize| {
            let candidates = (0..count).map(|index| candidate(&format!("id{index}"), "'a'"));
            stopped(place(3, 7, "'a'"), candidates.collect())
                .told(&["--profile".to_owned(), "web".to_owned()])
        };
        let all = named(CANDIDATES_SHOWN);
        assert_eq!(all.matches("the edit replaced").count(), CANDIDATES_SHOWN);
        assert!(!all.contains("more"));
        let some = named(CANDIDATES_SHOWN + 2);
        assert_eq!(some.matches("the edit replaced").count(), CANDIDATES_SHOWN);
        assert!(
            some.ends_with(
                "\n    and 2 more, which `intlify registry update --profile web --json` names"
            ),
            "{some}"
        );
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
        let (dir, config) = project_of(400);
        let path = dir.path().join("src/app.ts");
        let source = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, source.replace("intent('", "intent( '")).unwrap();
        assert_eq!(update(&config), Err(all_in_the_app(400)));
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
        let copy = dir.path().join(STATE_DIR).join("sources/src.main.ts");
        assert!(copy.exists());

        std::fs::write(&main, format!("{}export const ready = true\n", filler())).unwrap();
        assert_eq!(update(&config), Ok(UpdateReport::Unchanged));
        // The copy stays the evidence of the update that kept it.
        assert_eq!(
            std::fs::read_to_string(&copy).unwrap(),
            "export const ready = true\n"
        );
    }

    #[test]
    fn a_unit_with_declarations_changed_beyond_one_edit_leaves_them_to_a_choice() {
        let (dir, config, ids) = project();
        let path = dir.path().join("src/app.ts");
        std::fs::write(&path, format!("{}{APP}", filler())).unwrap();
        let Err(IdentityFailure::Unresolved(items)) = update(&config) else {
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
        let report = unresolved_report(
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
        let report = unresolved_report(
            &[
                stopped(at("src/my app.ts", 3, 7), vec![candidate("0a1b", "'a'")]),
                stopped(at("-my app.ts", 9, 2), vec![]),
            ],
            &[],
            &[],
        );
        assert!(
            report.contains(concat!(
                "  intlify registry confirm --continue 'src/my app.ts:3:7' --from 0a1b",
                " '--allocate=-my app.ts:9:2'\n"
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
        let Err(IdentityFailure::Unresolved(items)) = update(&config) else {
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
        let Err(IdentityFailure::Unresolved(items)) = update(&config) else {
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
        let Err(IdentityFailure::Unresolved(items)) =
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
        let Err(IdentityFailure::Unresolved(items)) = update(&config) else {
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
        let Err(IdentityFailure::Unresolved(items)) = update(&config) else {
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
        let Err(IdentityFailure::Unresolved(items)) = update(&config) else {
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
                removed: Some("src/app.ts:6:22".to_owned()),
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
        let Err(IdentityFailure::Unresolved(items)) = update(&config) else {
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
                removed: Some("src/app.ts:6:22".to_owned()),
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
        assert_eq!(changes.retired, [ids["'Save'"].clone()]);
        assert_eq!(changes.kept, 2);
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
            candidates_at(&items, 3, 17)[0].removed.as_deref(),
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
        assert_eq!(offered.removed.as_deref(), Some("src/app.ts:2:34"));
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
        assert_eq!(offered.removed.as_deref(), Some("src/app.ts:2:35"));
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
        let removed = candidates
            .iter()
            .map(|candidate| candidate.removed.as_deref());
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
        assert_eq!(changes.retired, [ids["'Welcome'"].clone()]);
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
        assert_eq!(changes.retired, [ids["'Save'"].clone()]);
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
        assert_eq!(changes.retired, [ids["'Welcome'"].clone()]);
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
        let Err(IdentityFailure::Unresolved(items)) = update(&config) else {
            panic!("the update stops");
        };
        assert_eq!(
            candidates_at(&items, 8, 23),
            [
                Candidate {
                    id: ids["'Save'"].clone(),
                    text: "'Save'".to_owned(),
                    same: true,
                    removed: Some("src/app.ts:6:22".to_owned()),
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
        assert_eq!(changes.retired, [ids["'Welcome'"].clone()]);
    }

    #[test]
    fn a_restore_gives_a_retired_id_back_to_the_declaration() {
        let (dir, config, ids) = project();
        let save = ids["'Save'"].clone();
        edit(dir.path(), "  save.textContent = 'Save'\n", "");
        let Ok(UpdateReport::Updated(removed)) = update(&config) else {
            panic!("the removal updates");
        };
        assert_eq!(removed.retired, std::slice::from_ref(&save));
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
        let named = "`intlify registry init --config 'my app/intlify.config.json' --profile web` and `intlify registry update --config 'my app/intlify.config.json' --profile web`";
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
                "; put .intlify back as it was before a merge, an editor, or a formatter broke it, such as from version control, which loses the IDs and translations made since, and those of the other side of a merge, then run `intlify registry update{given}`; only when no copy from before is left, remove the .intlify/registry directory beside the configuration file, then run `intlify registry init{given}` and `intlify registry update{given}`{same}, which give every message a new ID, so no translation in .intlify/store applies any more"
            )
        };
        for damaged in [
            IdentityFailure::State(StateFailure::Unreadable(
                PathBuf::from("inventory.json"),
                "an artifact that is not JSON",
            )),
            IdentityFailure::State(StateFailure::TooLarge(PathBuf::from("update.json"))),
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
                report.ends_with(&recover(" --config 'my app.json'", "")),
                "{report}"
            );
        }
        for other in [
            IdentityFailure::State(StateFailure::Io(
                PathBuf::from(STATE_DIR),
                io::ErrorKind::PermissionDenied,
            )),
            IdentityFailure::State(StateFailure::Exists),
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
        let report = unresolved_report(
            &[stopped(place(3, 7, "'a'"), vec![candidate("0a1b", "'a'")])],
            &[
                "--config".to_owned(),
                "/tmp/my project/intlify.config.json".to_owned(),
            ],
            &[],
        );
        assert!(
            report.contains(
                "  intlify registry confirm --config '/tmp/my project/intlify.config.json' --continue src/app.ts:3:7 --from 0a1b\n"
            ),
            "{report}"
        );
    }
}
