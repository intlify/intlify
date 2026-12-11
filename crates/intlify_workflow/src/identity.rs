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
//! why. No explicit decision is taken here.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use intlify_authoring::test_context::TestContext;
use intlify_authoring::{
    AdmissionFailure, AuthoringContext, ByteRange, Occurrence, SourceBytes, SourceSnapshot, Token,
};
use intlify_authoring_identity::{
    admit_registry, admit_update, BasisGap, DeclarationClass, EntryClass, EntryState,
    IdentityLimits, RetainedSources, SourceEdit,
};
use intlify_local_host::host::{
    create_state, derive_edit, read_state, write_state, Acquisition, DeriveFailure, HostFailure,
    HostLimits, HostSetup, MemoryHost, OsRandomness, Preparation, PrepareInputs, RestoreFailure,
    RestoredGeneration, StateFailure, StateLimits, StateRead, StoredSource, StoredState,
    StoredStep,
};
use intlify_local_host::test_authority::TestAuthority;
use intlify_local_host::{Action, AuthorityLimits, Principal, UpdateMode};

use crate::analysis::{self, AnalysisFailure};
use crate::config::ProjectConfig;
use crate::sources::{capture_sources, CaptureFailure, CaptureLimits, CapturedUnit};

/// Where the registry state is kept, below the project root.
pub const STATE_DIR: &str = ".intlify/registry";

/// The host's identity for the project's registry destination.
const BINDING: &str = "intlify-local-registry";

/// The one principal the local host establishes.
const PRINCIPAL: &str = "local-developer";

/// The most lines one derived edit may change.
const MAX_CHANGED_LINES: usize = 4096;

pub(crate) const CAPTURE_LIMITS: CaptureLimits = CaptureLimits {
    units: 256,
    unit_bytes: 1024 * 1024,
    total_bytes: 16 * 1024 * 1024,
};

pub(crate) const STATE_LIMITS: StateLimits = StateLimits {
    file_bytes: 64 * 1024 * 1024,
    sources: 256,
};

/// Where a declaration is, for a reader.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    /// The file below the project root.
    pub path: String,
    /// The line, from 1.
    pub line: usize,
    /// The column in characters, from 1.
    pub column: usize,
    /// The declaration's source text, shortened.
    pub text: String,
}

impl Place {
    /// The place without its text, as `path:line:column`.
    #[must_use]
    pub fn location(&self) -> String {
        format!("{}:{}:{}", self.path, self.line, self.column)
    }
}

impl fmt::Display for Place {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}  {}", self.location(), self.text)
    }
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
    /// Declarations that keep their ID unchanged.
    pub kept: usize,
    /// Declarations an edit carried their ID to, with the ID.
    pub continued: Vec<(String, Place)>,
    /// New declarations, with the ID allocated to each.
    pub allocated: Vec<(String, Place)>,
    /// IDs whose declaration is gone.
    pub retired: Vec<String>,
}

/// One identity the evidence does not establish.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unestablished {
    /// A current declaration whose identity is not shown.
    Declaration(Place, String),
    /// An ID whose declaration's fate is not shown.
    Entry(String, String),
}

impl fmt::Display for Unestablished {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Declaration(place, reason) => write!(f, "{place}\n    {reason}"),
            Self::Entry(id, reason) => write!(f, "{id}\n    {reason}"),
        }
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
    /// A kept artifact is not admitted.
    Unadmissible(String),
    /// The kept state does not fit the project.
    Restore(RestoreFailure),
    /// The sources cannot be captured.
    Capture(CaptureFailure),
    /// The sources cannot be analyzed.
    Analysis(AnalysisFailure),
    /// An edit cannot be derived for a unit.
    Derive(String, DeriveFailure),
    /// The host refused an operation.
    Host(HostFailure),
    /// Some identity is not established; nothing was written.
    Unresolved(Vec<Unestablished>),
}

impl fmt::Display for IdentityFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Uninitialized(dir) => write!(
                f,
                "no identity registry is kept in {}; run `intlify identity init` first",
                dir.display()
            ),
            Self::AlreadyInitialized(dir) => write!(
                f,
                "an identity registry is already kept in {}; use `intlify identity update`",
                dir.display()
            ),
            Self::State(failure) => write!(f, "the kept registry cannot be read: {failure:?}"),
            Self::Unadmissible(what) => write!(f, "the kept registry is not admissible: {what}"),
            Self::Restore(failure) => {
                write!(
                    f,
                    "the kept registry does not fit this project: {failure:?}"
                )
            }
            Self::Capture(failure) => write!(f, "{failure}"),
            Self::Analysis(failure) => write!(f, "{failure}"),
            Self::Derive(unit, failure) => {
                write!(f, "no edit can be derived for {unit}: {failure:?}")
            }
            Self::Host(failure) => write!(f, "the registry host refused: {failure:?}"),
            Self::Unresolved(items) => {
                writeln!(
                    f,
                    "{} identity association(s) are not established, so nothing was updated:",
                    items.len()
                )?;
                for item in items {
                    writeln!(f, "  {item}")?;
                }
                write!(
                    f,
                    "Undo the edit, or remove the declaration, update, and add it again (it gets a new ID)."
                )
            }
        }
    }
}

/// The directory the registry state of a project rooted at `root` is kept in.
pub fn state_dir(root: &Path) -> PathBuf {
    root.join(STATE_DIR)
}

/// Create an empty registry for the project, where none is kept.
pub fn init(config: &ProjectConfig) -> Result<String, IdentityFailure> {
    let dir = state_dir(&config.root);
    match read_state(&dir, &STATE_LIMITS) {
        Ok(StateRead::Absent) => {}
        Ok(StateRead::Present(_)) => return Err(IdentityFailure::AlreadyInitialized(dir)),
        Err(failure) => return Err(IdentityFailure::State(failure)),
    }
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
        &dir,
        &StoredState {
            registry,
            step: None,
            sources: vec![],
        },
    )
    .map_err(|failure| match failure {
        StateFailure::Exists => IdentityFailure::AlreadyInitialized(dir.clone()),
        other => IdentityFailure::State(other),
    })?;
    Ok(dir.display().to_string())
}

/// Update the registry from the project's current sources, as an explicit
/// manual update.
pub fn update(config: &ProjectConfig) -> Result<UpdateReport, IdentityFailure> {
    update_in(config, UpdateMode::Manual)
}

/// Update the registry in an explicitly enabled development session: only
/// proven continuations, new declarations and retirements are published,
/// and a plan that needs an explicit decision is refused as manual work.
pub fn update_in_development(config: &ProjectConfig) -> Result<UpdateReport, IdentityFailure> {
    update_in(config, UpdateMode::Development)
}

fn update_in(config: &ProjectConfig, mode: UpdateMode) -> Result<UpdateReport, IdentityFailure> {
    let dir = state_dir(&config.root);
    let kept = match read_state(&dir, &STATE_LIMITS).map_err(IdentityFailure::State)? {
        StateRead::Absent => return Err(IdentityFailure::Uninitialized(dir)),
        StateRead::Present(kept) => kept,
    };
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

    let units = capture_sources(&config.root, &config.owner, &CAPTURE_LIMITS)
        .map_err(IdentityFailure::Capture)?;
    let analysis =
        analysis::analyze(config, &context, &units).map_err(IdentityFailure::Analysis)?;

    let (edits, retained) = edits_from_kept(&kept, &units)?;
    let retained = RetainedSources::new(retained).map_err(|failure| {
        IdentityFailure::Unadmissible(format!("retained sources: {failure:?}"))
    })?;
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
    let preparation = session
        .prepare(
            &analysis.inventory,
            &PrepareInputs {
                sources: &retained,
                edits: &edits,
                membership: &membership,
                explicit: &[],
                links: &[],
            },
        )
        .map_err(IdentityFailure::Host)?;
    let places = Places::new(&units);
    let prepared =
        match preparation {
            Preparation::Unchanged => return Ok(UpdateReport::Unchanged),
            Preparation::Unresolved(report) => {
                let classification = report.classification();
                let mut items: Vec<Unestablished> = classification
                    .declarations()
                    .iter()
                    .filter_map(|(occurrence, class)| match class {
                        DeclarationClass::Unresolved(gap) => Some(Unestablished::Declaration(
                            places.of(occurrence),
                            gap_reason(*gap).to_owned(),
                        )),
                        DeclarationClass::Conflict(conflict) => Some(Unestablished::Declaration(
                            places.of(occurrence),
                            format!("inputs conflict: {conflict:?}"),
                        )),
                        _ => None,
                    })
                    .collect();
                items.extend(classification.entries().iter().filter_map(
                    |(id, class)| match class {
                        EntryClass::Unresolved(gap) => Some(Unestablished::Entry(
                            id.value().as_str().to_owned(),
                            gap_reason(*gap).to_owned(),
                        )),
                        EntryClass::Conflict(conflict) => Some(Unestablished::Entry(
                            id.value().as_str().to_owned(),
                            format!("inputs conflict: {conflict:?}"),
                        )),
                        _ => None,
                    },
                ));
                return Err(IdentityFailure::Unresolved(items));
            }
            Preparation::Prepared(prepared) => prepared,
        };
    session
        .publish(&prepared, &[], mode)
        .map_err(IdentityFailure::Host)?;

    let plan = prepared.plan();
    let result = plan.result();
    let mut changes = Changes::default();
    for (occurrence, class) in plan.classification().declarations() {
        match class {
            DeclarationClass::Retained(_) => changes.kept += 1,
            DeclarationClass::Continued(id) => changes
                .continued
                .push((id.value().as_str().to_owned(), places.of(occurrence))),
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
                update: serde_json::to_vec(plan.update().artifact()).expect("an update serializes"),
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
    Ok(UpdateReport::Updated(changes))
}

/// The edits since the kept sources, and the bytes of every snapshot they
/// name.
pub(crate) type KeptEdits<'a> = (Vec<SourceEdit>, Vec<(SourceSnapshot, &'a [u8])>);

/// The edit of each unit whose snapshot changed, was added or was removed
/// since `kept`, and the bytes of every snapshot they name.
pub(crate) fn edits_from_kept<'a>(
    kept: &'a StoredState,
    units: &'a [CapturedUnit],
) -> Result<KeptEdits<'a>, IdentityFailure> {
    let mut sides: BTreeMap<&Token, (Option<&StoredSource>, Option<&CapturedUnit>)> =
        BTreeMap::new();
    for source in &kept.sources {
        sides.entry(source.snapshot.unit()).or_default().0 = Some(source);
    }
    for unit in units {
        sides.entry(unit.snapshot.unit()).or_default().1 = Some(unit);
    }
    let mut edits = Vec::new();
    let mut retained: Vec<(SourceSnapshot, &[u8])> = Vec::new();
    for (unit, (before, after)) in &sides {
        let before = before.map(|source| (&source.snapshot, source.bytes.as_slice()));
        let after = after.map(|unit| (&unit.snapshot, unit.bytes.as_slice()));
        if let (Some(before), Some(after)) = (before, after) {
            if before.0 == after.0 {
                retained.push((after.0.clone(), after.1));
                continue;
            }
        }
        edits.push(
            derive_edit(before, after, MAX_CHANGED_LINES)
                .map_err(|failure| IdentityFailure::Derive(unit.as_str().to_owned(), failure))?,
        );
        retained.extend(before.map(|(snapshot, bytes)| (snapshot.clone(), bytes)));
        retained.extend(after.map(|(snapshot, bytes)| (snapshot.clone(), bytes)));
    }
    Ok((edits, retained))
}

/// Admit the kept artifacts into the generation to resume from.
pub(crate) fn restored(
    context: &TestContext,
    kept: &StoredState,
) -> Result<RestoredGeneration, IdentityFailure> {
    let registry = admit_registry(&kept.registry, &identity_limits())
        .map_err(|failure| IdentityFailure::Unadmissible(format!("registry: {failure:?}")))?;
    let step = match &kept.step {
        None => None,
        Some(step) => {
            let update = admit_update(&step.update, &identity_limits())
                .map_err(|failure| IdentityFailure::Unadmissible(format!("update: {failure:?}")))?;
            let sources: Vec<SourceBytes<'_>> = kept
                .sources
                .iter()
                .map(|source| SourceBytes {
                    unit: source.snapshot.unit().as_str(),
                    bytes: &source.bytes,
                })
                .collect();
            let inventory = analysis::admit_kept(context, &step.inventory, &sources).map_err(
                |failure: AdmissionFailure| {
                    IdentityFailure::Unadmissible(format!("inventory: {failure:?}"))
                },
            )?;
            Some((update, inventory))
        }
    };
    Ok(RestoredGeneration { registry, step })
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
        limits: HostLimits {
            identity: identity_limits(),
            authority: AuthorityLimits {
                principals: 1,
                sources: 256,
                anchors: 4,
                confirmations: 1,
            },
            generations: 4,
        },
    }
}

fn grant(host: &MemoryHost<OsRandomness>) -> Result<(), IdentityFailure> {
    host.set_grants(vec![(principal(), Action::ALL.to_vec())])
        .map_err(IdentityFailure::Host)
}

fn principal() -> Principal {
    TestAuthority::principal(PRINCIPAL).expect("the principal is a token")
}

pub(crate) fn identity_limits() -> IdentityLimits {
    IdentityLimits {
        entries: 1 << 14,
        decisions: 1 << 14,
        lineage_links: 256,
        lineage_members: 1024,
        source_edits: 256,
        replacements: 1 << 14,
        replacement_bytes: 16 * 1024 * 1024,
        history_steps: 64,
        candidates: 1 << 14,
        diagnostics: 1 << 12,
        targets: 1 << 14,
    }
}

/// Why the evidence does not establish an identity, for a reader.
fn gap_reason(gap: BasisGap) -> &'static str {
    match gap {
        BasisGap::EditAtBoundary => {
            "the edit touches an end of the declaration, so whether it is the same one is not shown"
        }
        BasisGap::DeclarationReplaced => "the edit replaces the whole declaration",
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

/// Turns occurrences into places, from the captured bytes.
pub(crate) struct Places<'a> {
    units: BTreeMap<&'a str, &'a CapturedUnit>,
}

impl<'a> Places<'a> {
    pub(crate) fn new(units: &'a [CapturedUnit]) -> Self {
        Self {
            units: units
                .iter()
                .map(|unit| (unit.snapshot.unit().as_str(), unit))
                .collect(),
        }
    }

    pub(crate) fn of(&self, occurrence: &Occurrence) -> Place {
        self.at(occurrence.source(), occurrence.range())
    }

    /// The place of `range` in the unit `source` names, when that unit is
    /// captured as it is; otherwise only the unit's name.
    pub(crate) fn at(&self, source: &SourceSnapshot, range: ByteRange) -> Place {
        let unit = source.unit().as_str();
        match self.units.get(unit) {
            Some(captured) if source == &captured.snapshot => {
                place_in(&captured.path, &captured.bytes, range)
            }
            _ => Place {
                path: unit.to_owned(),
                line: 0,
                column: 0,
                text: String::new(),
            },
        }
    }
}

fn place_in(path: &str, bytes: &[u8], range: ByteRange) -> Place {
    let text = String::from_utf8_lossy(bytes);
    let start = (range.start() as usize).min(text.len());
    let end = (range.end() as usize).min(text.len()).max(start);
    let before = &text[..start];
    let line = before.matches('\n').count() + 1;
    let column = before
        .rsplit_once('\n')
        .map_or(before, |(_, last)| last)
        .chars()
        .count()
        + 1;
    let mut excerpt: String = text[start..end].chars().take(48).collect();
    if text[start..end].chars().count() > 48 {
        excerpt.push('…');
    }
    Place {
        path: path.to_owned(),
        line,
        column,
        text: excerpt.replace('\n', "\\n"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn range(start: u64, end: u64) -> ByteRange {
        ByteRange::new(start, end).unwrap()
    }

    #[test]
    fn a_place_counts_lines_and_characters_from_one() {
        let text = "a\nsave.textContent = '保存'\n";
        let start = text.find('\'').unwrap() as u64;
        let place = place_in("src/app.ts", text.as_bytes(), range(start, start + 8));
        assert_eq!(
            place,
            Place {
                path: "src/app.ts".to_owned(),
                line: 2,
                column: 20,
                text: "'保存'".to_owned(),
            }
        );
        assert_eq!(place.to_string(), "src/app.ts:2:20  '保存'");
        assert_eq!(place_in("x", b"abc", range(0, 0)).column, 1);
    }

    #[test]
    fn a_long_declaration_is_shortened_on_one_line() {
        let text = format!("x = `{}\nmore`", "a".repeat(60));
        let place = place_in("src/app.ts", text.as_bytes(), range(4, text.len() as u64));
        assert_eq!(place.text.chars().count(), 49);
        assert!(place.text.ends_with('…'));
        assert!(!place.text.contains('\n'));
    }

    #[test]
    fn every_unestablished_identity_names_its_place_and_reason() {
        let failure = IdentityFailure::Unresolved(vec![
            Unestablished::Declaration(
                Place {
                    path: "src/app.ts".to_owned(),
                    line: 3,
                    column: 7,
                    text: "'Hi'".to_owned(),
                },
                gap_reason(BasisGap::NewUnproven).to_owned(),
            ),
            Unestablished::Entry(
                "0123".to_owned(),
                gap_reason(BasisGap::EditAtBoundary).to_owned(),
            ),
        ]);
        let text = failure.to_string();
        assert!(text.starts_with("2 identity association(s) are not established"));
        assert!(text.contains(
            "src/app.ts:3:7  'Hi'\n    the edit does not show that the declaration is new"
        ));
        assert!(text.contains("0123\n    the edit touches an end of the declaration"));
    }
}
