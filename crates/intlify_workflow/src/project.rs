// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Reading a project's kept identity state and its current sources.
//!
//! Updating the registry and preparing a build read the same inputs in the
//! same order: the state kept in `.intlify/registry`, the analysis context,
//! the generation the state restores, the captured and analyzed sources,
//! and the edits since the sources kept with the registry. Each step here
//! fails with the identity failure that says why, and each caller reports it
//! in its own terms.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use intlify_authoring::explanation;
use intlify_authoring::test_context::TestContext;
use intlify_authoring::{
    Diagnostic, DiagnosticOrigin, Severity, SourceBytes, SourceSnapshot, UnitName,
};
use intlify_authoring_identity::{admit_registry, admit_update, SourceEdit};
use intlify_local_host::host::{
    derive_edit, read_state, DeriveFailure, RestoreFailure, RestoredGeneration, StateRead,
    StoredSource, StoredState,
};

use crate::analysis::{self, code_of, Analysis, AnalysisFailure, Aside};
use crate::config::ProjectConfig;
use crate::deferred::{Deferral, Found, Record};
use crate::html::{told_of_others, told_of_page, Told, PAGE};
use crate::identity::{About, Blocking, Explained, IdentityFailure, Warning};
use crate::limits::{identity_limits, CAPTURE_LIMITS, STATE_LIMITS};
use crate::names;
use crate::place::{Place, Places};
use crate::sources::{capture_sources, CapturedUnit};
use crate::units::refused_in;

/// Where the registry state is kept, below the project root.
pub const STATE_DIR: &str = ".intlify/registry";

/// The file there that holds what the last update decided of each ID.
pub(crate) const LAST_UPDATE: &str = ".intlify/registry/artifacts/update.json";

/// The most lines one derived edit may change.
const MAX_CHANGED_LINES: usize = 4096;

/// The directory the registry state of a project rooted at `root` is kept in.
pub fn state_dir(root: &Path) -> PathBuf {
    root.join(STATE_DIR)
}

/// The state kept for the project whose registry is kept in `dir`.
pub(crate) fn read_kept(dir: &Path) -> Result<StoredState, IdentityFailure> {
    match read_state(dir, &STATE_LIMITS).map_err(IdentityFailure::State)? {
        StateRead::Absent => Err(IdentityFailure::Uninitialized(dir.to_path_buf())),
        StateRead::Present(kept) => Ok(kept),
    }
}

/// A project as one reading of it finds it, where nothing stops that.
pub(crate) struct Survey {
    /// Its sources.
    pub(crate) units: Vec<CapturedUnit>,
    pub(crate) analysis: Analysis,
    /// The warnings of its page, and then those of each other page that the
    /// record of what is put off names.
    pages: [Vec<Warning>; 2],
    /// What its author put off.
    pub(crate) deferral: Deferral,
}

/// Capture the project's sources and analyze them under `context`, as
/// [`surveyed`] does with what its author put off.
pub(crate) fn capture_and_analyze(
    config: &ProjectConfig,
    context: &TestContext,
) -> Result<Survey, IdentityFailure> {
    let units = capture(config)?;
    let record = Record::read(&config.root).map_err(IdentityFailure::Deferral)?;
    surveyed(config, context, units, record)
}

/// Analyze `units`, the project's sources, under `context`, but for what
/// `record` has as put off. What blocks the analysis comes with the warnings
/// about the sources and the page, so that one run names every text to fix.
pub(crate) fn surveyed(
    config: &ProjectConfig,
    context: &TestContext,
    units: Vec<CapturedUnit>,
    record: Record,
) -> Result<Survey, IdentityFailure> {
    let (analyzed, aside) = match analysis::analyze(config, context, &units, &record) {
        Ok(analysis) => {
            let aside = analysis.aside.clone();
            (Ok(analysis), aside)
        }
        Err(AnalysisFailure::Blocked(diagnostics, aside)) => (Err(diagnostics), *aside),
        Err(other) => return Err(IdentityFailure::Analysis(other)),
    };
    let places = located(&units, &aside.diagnostics, &aside).map(warning);
    let mut places: Vec<Warning> = places.collect();
    // Each unit there is, and then each page, whether it could be read or not.
    let named = units.iter().map(|unit| unit.snapshot.unit().as_str());
    let named = named.filter(|unit| record.holds(unit));
    let named = named.map(|unit| (unit.to_owned(), aside.found.get(unit).cloned()));
    let mut found: Found = named.collect();
    // One that another profile reads is there, whatever it holds now.
    for path in record.paths().filter(|path| config.only_others_read(path)) {
        if names::found(&config.root, path).is_file() {
            found.insert(path.to_owned(), None);
        }
    }
    let own = told_of_page(&config.root, &record);
    let own = own.into_iter().map(|page| (PAGE.to_owned(), page));
    let others = told_of_others(&config.root, &record);
    let pages = [own.collect(), others].map(|pages: Vec<(String, Told)>| {
        let warnings = pages.into_iter().map(|(path, page)| {
            places.extend(page.put_off);
            found.insert(path, page.found);
            page.warnings
        });
        warnings.flatten().collect::<Vec<Warning>>()
    });
    let deferral = Deferral::new(record, places, found);
    match analyzed {
        Ok(analysis) => Ok(Survey {
            units,
            analysis,
            pages,
            deferral,
        }),
        Err(diagnostics) => {
            let mut found = warnings(&units, &diagnostics, &aside);
            found.extend(pages.into_iter().flatten());
            Err(IdentityFailure::Blocked(
                blocking(&units, &diagnostics, &aside),
                found,
                Box::new(deferral),
            ))
        }
    }
}

/// What the author of the project put off, and how many diagnostics stop a
/// command besides.
pub(crate) fn deferral(config: &ProjectConfig) -> Result<(Deferral, usize), IdentityFailure> {
    let context = analysis::context_for(config).map_err(IdentityFailure::Analysis)?;
    match capture_and_analyze(config, &context) {
        Ok(survey) => Ok((survey.deferral, 0)),
        Err(IdentityFailure::Blocked(stopping, _, deferral)) => Ok((*deferral, stopping.len())),
        Err(other) => Err(other),
    }
}

/// The project's sources as they are now.
pub(crate) fn capture(config: &ProjectConfig) -> Result<Vec<CapturedUnit>, IdentityFailure> {
    let (owner, exclude) = (&config.owner, &config.exclude);
    capture_sources(&config.root, owner, &CAPTURE_LIMITS, exclude).map_err(IdentityFailure::Capture)
}

/// Each blocking diagnostic, at the place in the captured units it is about,
/// where `aside` is what their author put off.
fn blocking(units: &[CapturedUnit], diagnostics: &[Diagnostic], aside: &Aside) -> Vec<Blocking> {
    located(units, of(diagnostics, Severity::Error), aside)
        .map(|(place, reason, explained)| Blocking {
            place,
            reason,
            explained: Some(explained),
        })
        .collect()
}

/// Each warning, a diagnostic that does not stop the analysis, at the place
/// in the captured units it is about, where `aside` is what their author put
/// off.
fn warnings(units: &[CapturedUnit], diagnostics: &[Diagnostic], aside: &Aside) -> Vec<Warning> {
    located(units, of(diagnostics, Severity::Warning), aside)
        .map(warning)
        .collect()
}

/// Those of `diagnostics` that are of `severity`.
fn of(diagnostics: &[Diagnostic], severity: Severity) -> impl Iterator<Item = &Diagnostic> {
    let of = move |diagnostic: &&Diagnostic| diagnostic.severity() == severity;
    diagnostics.iter().filter(of)
}

/// What a diagnostic is told of by: its place, its code, and what that means.
type Said = (Place, String, Explained);

fn warning((place, reason, explained): Said) -> Warning {
    Warning {
        place,
        reason,
        explained: Some(explained),
    }
}

/// The warnings of a project that nothing stops: those of its sources, then
/// `refused`, what no build can make at their top levels, then those of its
/// page. A build and the dev server tell of each other page they serve.
pub(crate) fn warned(survey: &Survey, refused: Vec<Warning>) -> Vec<Warning> {
    let analysis = &survey.analysis;
    let mut found = warnings(&survey.units, &analysis.diagnostics, &analysis.aside);
    found.extend(refused);
    found.extend(survey.pages[0].iter().cloned());
    found
}

/// What no build can make at the top levels of the sources, `units`, analyzed
/// as `analysis`. Sources that do not fit what was analyzed of them have none:
/// a build says how, and nothing else is to be told of them before that.
pub(crate) fn refused(units: &[CapturedUnit], analysis: &Analysis) -> Vec<Warning> {
    refused_in(units, analysis.inventory.inventory()).unwrap_or_default()
}

/// What a command lists of such a project: what [`warned`] gives, and the
/// warnings of each other page that the record of what is put off names, then
/// the notes on what its places say of one text together. A build and the dev
/// server, whose logs hold what is left to settle, do not give those.
pub(crate) fn warned_and_noted(config: &ProjectConfig, survey: &Survey) -> Vec<Warning> {
    let (units, analysis) = (&survey.units, &survey.analysis);
    let mut found = warned(survey, refused(units, analysis));
    found.extend(survey.pages[1].iter().cloned());
    found.extend(crate::notes::of_project(
        units,
        analysis,
        crate::html::page_kept_texts(&config.root),
    ));
    found
}

/// What each of `diagnostics` is told of by, where `aside` is what their author
/// put off.
fn located<'a>(
    units: &'a [CapturedUnit],
    diagnostics: impl IntoIterator<Item = &'a Diagnostic> + 'a,
    aside: &'a Aside,
) -> impl Iterator<Item = Said> + 'a {
    let places = Places::new(units);
    diagnostics.into_iter().map(move |diagnostic| {
        let location = diagnostic.location();
        let mut explained = explained(diagnostic);
        if explained.about.is_none() {
            explained.about = aside.about(diagnostic);
        }
        (
            places.at(location.source(), location.range()),
            code_of(diagnostic).to_owned(),
            explained,
        )
    })
}

/// What `diagnostic` means and how to fix it: the explanation of its detail
/// by the producer that defines it or by the shared crate, else of its MF2
/// code in the parser's words, else of its reason family; and the parameter
/// or the bound it is about.
pub(crate) fn explained(diagnostic: &Diagnostic) -> Explained {
    let origin = diagnostic.origin();
    let (meaning, fix) = match diagnostic.detail().and_then(|detail| {
        intlify_authoring_js::explanation::of_detail(detail)
            .or_else(|| explanation::of_detail(detail))
    }) {
        Some(found) => (found.meaning.to_owned(), found.fix.to_owned()),
        None => match (explanation::of_mf2(origin), origin) {
            (Some((message, fix)), _) => (
                format!("The message is not valid MF2: {message}."),
                fix.to_owned(),
            ),
            (None, DiagnosticOrigin::Authoring(family)) => {
                let found = explanation::of_family(family);
                (found.meaning.to_owned(), found.fix.to_owned())
            }
            (None, _) => (
                "The message is not valid MF2.".to_owned(),
                explanation::MF2_SYNTAX_FIX.to_owned(),
            ),
        },
    };
    Explained {
        about: diagnostic
            .parameter()
            .map(|name| format!("${name}"))
            .or_else(|| diagnostic.limit().map(|limit| limit.as_str().to_owned()))
            .map(About::Name),
        meaning,
        fix,
    }
}

/// The edits since the kept sources, and the bytes of every snapshot they
/// name.
pub(crate) type KeptEdits<'a> = (Vec<SourceEdit>, Vec<(SourceSnapshot, &'a [u8])>);

/// The edit of each unit whose snapshot changed, was added or was removed
/// since `kept`, but for one too large to derive, and the bytes of every
/// snapshot they name.
pub(crate) fn edits_from_kept<'a>(
    kept: &'a StoredState,
    units: &'a [CapturedUnit],
) -> Result<KeptEdits<'a>, IdentityFailure> {
    let mut sides: BTreeMap<&UnitName, (Option<&StoredSource>, Option<&CapturedUnit>)> =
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
        match derive_edit(before, after, MAX_CHANGED_LINES) {
            Ok(edit) => edits.push(edit),
            // Deriving an edit acquires evidence; it proves nothing. One too
            // large to derive is evidence missing, which leaves what it
            // would have carried unresolved and changes nothing for a unit
            // without a declaration.
            Err(DeriveFailure::TooManyChanges) => {}
            Err(failure) => {
                return Err(IdentityFailure::Derive(unit.as_str().to_owned(), failure));
            }
        }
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
    let registry =
        admit_registry(&kept.registry, &identity_limits()).map_err(IdentityFailure::Registry)?;
    let step = match &kept.step {
        None => None,
        Some(step) => {
            let update =
                admit_update(&step.update, &identity_limits()).map_err(IdentityFailure::Update)?;
            let sources: Vec<SourceBytes<'_>> = kept
                .sources
                .iter()
                .map(|source| SourceBytes {
                    unit: source.snapshot.unit().as_str(),
                    bytes: &source.bytes,
                })
                .collect();
            let inventory = analysis::admit_kept(context, &step.inventory, &sources)
                .map_err(IdentityFailure::Inventory)?;
            Some((update, inventory))
        }
    };
    Ok(RestoredGeneration { registry, step })
}

/// Check that `generation` is this project's: its registry is the owner's
/// and the scope's the configuration makes, as a host checks when it
/// resumes from one. A build compiles without a host, so it checks this
/// first, and a changed configuration is reported as an identity update
/// reports it, with how to recover.
pub(crate) fn fits(
    config: &ProjectConfig,
    generation: &RestoredGeneration,
) -> Result<(), IdentityFailure> {
    let snapshot = generation.registry.snapshot();
    if snapshot.owner() != &config.owner || snapshot.scope().as_str() != config.scope.as_str() {
        return Err(IdentityFailure::Restore(RestoreFailure::OtherBinding));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;

    use intlify_authoring::{
        detail, ByteRange, Detail, DiagnosticOrigin, Location, ReasonFamily, Region, Stage,
    };

    use super::*;
    use crate::config::read_config;
    use crate::identity::{init, update};
    use crate::test_support::CONFIG;

    const APP: &str = "import { intent } from 'intlify'\nexport const save = intent('Save')\n";
    const EDITED: &str =
        "import { intent } from 'intlify'\nexport const save = intent('Save now')\n";

    /// A project with one unit and no kept state.
    fn project() -> (tempfile::TempDir, ProjectConfig) {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("intlify.config.json"), CONFIG).unwrap();
        fs::create_dir_all(dir.path().join("src")).unwrap();
        fs::write(dir.path().join("src/app.ts"), APP).unwrap();
        let config = read_config(&dir.path().join("intlify.config.json"), None).unwrap();
        (dir, config)
    }

    #[test]
    fn the_state_is_kept_below_the_project_root() {
        assert_eq!(
            state_dir(Path::new("/project")),
            Path::new("/project/.intlify/registry")
        );
    }

    #[test]
    fn a_project_without_kept_state_is_uninitialized() {
        let (_dir, config) = project();
        let state = state_dir(&config.root);
        assert_eq!(
            read_kept(&state),
            Err(IdentityFailure::Uninitialized(state.clone()))
        );
    }

    #[test]
    fn an_initialized_project_keeps_a_registry_and_no_step() {
        let (_dir, config) = project();
        init(&config).unwrap();
        let kept = read_kept(&state_dir(&config.root)).unwrap();
        assert!(kept.step.is_none());
        assert!(kept.sources.is_empty());
        let context = analysis::context_for(&config).unwrap();
        assert!(restored(&context, &kept).unwrap().step.is_none());
    }

    #[test]
    fn only_a_blocking_diagnostic_is_listed_by_its_detail_or_its_code() {
        let (_dir, config) = project();
        let context = analysis::context_for(&config).unwrap();
        let units = capture_and_analyze(&config, &context).unwrap().units;
        let at = |origin, severity| {
            Diagnostic::new(
                Stage::MessageAnalysis,
                origin,
                severity,
                Location::Unit(units[0].snapshot.clone()),
            )
        };
        let diagnostics = [
            at(
                DiagnosticOrigin::Authoring(ReasonFamily::AuthoringParameterMismatch),
                Severity::Error,
            )
            .with_detail(detail::parameter_missing()),
            at(
                DiagnosticOrigin::Mf2Syntax("ambiguous-message-mode"),
                Severity::Warning,
            ),
            at(
                DiagnosticOrigin::Mf2Syntax("unclosed-expression"),
                Severity::Error,
            ),
        ];
        let reasons = blocking(&units, &diagnostics, &Aside::default())
            .into_iter()
            .map(|item| item.reason)
            .collect::<Vec<_>>();
        assert_eq!(reasons, ["parameter-missing", "unclosed-expression"]);
    }

    #[test]
    fn what_blocks_the_analysis_comes_with_the_warnings_of_the_sources_and_the_page() {
        let (dir, config) = project();
        fs::write(
            dir.path().join("src/app.ts"),
            concat!(
                "import { intent } from 'intlify'\n",
                "export function render(name: string): void {\n",
                "  const heading = document.querySelector('#heading')!\n",
                "  heading.textContent = 'Hello, ' + name\n",
                "  heading.title = intent('Read the {#b}docs{/b}')\n",
                "}\n",
            ),
        )
        .unwrap();
        fs::write(
            dir.path().join(crate::html::PAGE),
            "<title>Inbox</title>\n<p translate=\"no\">Acme</p>\n",
        )
        .unwrap();
        let context = analysis::context_for(&config).unwrap();
        let Err(IdentityFailure::Blocked(items, warnings, _)) =
            capture_and_analyze(&config, &context)
        else {
            panic!("the value written to the heading blocks the analysis");
        };
        assert_eq!(
            items.iter().map(|item| &item.reason).collect::<Vec<_>>(),
            ["sink-value-dynamic"]
        );
        // The text of the page is among them, though no analysis reads it.
        assert_eq!(
            warnings
                .iter()
                .map(|warning| (warning.reason.as_str(), warning.place.location()))
                .collect::<Vec<_>>(),
            [
                ("markup-not-assembled", "src/app.ts:5:26".to_owned()),
                ("page-text", "index.html:1:8".to_owned()),
            ]
        );
    }

    #[test]
    fn a_diagnostic_is_explained_by_whoever_defines_its_reason() {
        let (_dir, config) = project();
        let context = analysis::context_for(&config).unwrap();
        let units = capture_and_analyze(&config, &context).unwrap().units;
        let at = |origin| {
            Diagnostic::new(
                Stage::MessageAnalysis,
                origin,
                Severity::Error,
                Location::Unit(units[0].snapshot.clone()),
            )
        };
        let mismatch = DiagnosticOrigin::Authoring(ReasonFamily::AuthoringParameterMismatch);
        let said = |diagnostic: Diagnostic| {
            let explained = explained(&diagnostic);
            (
                explained.about.map(|about| about.whole()),
                explained.meaning,
                explained.fix,
            )
        };
        // A detail of the shared crate, about one parameter.
        let shared = explanation::of_detail(detail::parameter_missing()).unwrap();
        assert_eq!(
            said(
                at(mismatch)
                    .with_detail(detail::parameter_missing())
                    .with_parameter("name")
            ),
            (
                Some("$name".to_owned()),
                shared.meaning.to_owned(),
                shared.fix.to_owned()
            )
        );
        // A detail the host producer defines.
        let host = Detail::literal("sink-value-dynamic");
        let found = intlify_authoring_js::explanation::of_detail(host).unwrap();
        assert_eq!(
            said(
                at(DiagnosticOrigin::Authoring(
                    ReasonFamily::AuthoringSourceDynamic
                ))
                .with_detail(host)
            ),
            (None, found.meaning.to_owned(), found.fix.to_owned())
        );
        // A bound, named after the code.
        let limited = at(DiagnosticOrigin::Authoring(
            ReasonFamily::AuthoringResourceLimit,
        ))
        .with_limit(intlify_authoring::AuthoringLimitKind::ParameterNames);
        let family = explanation::of_family(ReasonFamily::AuthoringResourceLimit);
        assert_eq!(
            said(limited),
            (
                Some("parameter-names".to_owned()),
                family.meaning.to_owned(),
                family.fix.to_owned()
            )
        );
        // MF2, in the parser's words.
        assert_eq!(
            said(at(DiagnosticOrigin::Mf2Syntax("unclosed-expression"))),
            (
                None,
                "The message is not valid MF2: unclosed placeholder expression.".to_owned(),
                explanation::MF2_SYNTAX_FIX.to_owned()
            )
        );
        let (_, meaning, fix) = said(at(DiagnosticOrigin::Mf2Semantic("duplicate-declaration")));
        assert!(
            meaning.starts_with("The message is not valid MF2: "),
            "{meaning}"
        );
        assert_eq!(fix, explanation::MF2_SEMANTIC_FIX);
        // A code the parser does not define.
        assert_eq!(
            said(at(DiagnosticOrigin::Mf2Syntax("no-such-code"))),
            (
                None,
                "The message is not valid MF2.".to_owned(),
                explanation::MF2_SYNTAX_FIX.to_owned()
            )
        );
    }

    #[test]
    fn only_a_warning_is_listed_as_one_at_its_place() {
        let (_dir, config) = project();
        let context = analysis::context_for(&config).unwrap();
        let units = capture_and_analyze(&config, &context).unwrap().units;
        let source = units[0].snapshot.clone();
        let at = |severity, location| {
            Diagnostic::new(
                Stage::HostDiscovery,
                DiagnosticOrigin::Authoring(ReasonFamily::AuthoringFormUnsupported),
                severity,
                location,
            )
        };
        let save = Region::new(source.clone(), ByteRange::new(60, 66).unwrap()).unwrap();
        let diagnostics = [
            at(Severity::Error, Location::Unit(source.clone()))
                .with_detail(detail::parameter_missing()),
            at(Severity::Warning, Location::Region(save)),
            at(Severity::Information, Location::Unit(source.clone())),
            at(Severity::Warning, Location::Unit(source)).with_detail(detail::parameter_extra()),
        ];
        let found = warnings(&units, &diagnostics, &Aside::default())
            .into_iter()
            .map(|item| (item.place.location(), item.reason))
            .collect::<Vec<_>>();
        assert_eq!(
            found,
            [
                (
                    "src/app.ts:2:28".to_owned(),
                    "authoring-form-unsupported".to_owned()
                ),
                // A whole unit is named by the unit at line 0.
                ("src/app.ts:0:0".to_owned(), "parameter-extra".to_owned()),
            ]
        );
    }

    #[test]
    fn an_unchanged_unit_is_retained_and_a_changed_one_is_an_edit() {
        let (_dir, config) = project();
        init(&config).unwrap();
        update(&config).unwrap();
        let kept = read_kept(&state_dir(&config.root)).unwrap();
        let context = analysis::context_for(&config).unwrap();
        assert!(restored(&context, &kept).unwrap().step.is_some());

        let units = capture_and_analyze(&config, &context).unwrap().units;
        let (edits, retained) = edits_from_kept(&kept, &units).unwrap();
        assert!(edits.is_empty());
        assert_eq!(retained.len(), 1);

        std::fs::write(config.root.join("src/app.ts"), EDITED).unwrap();
        let units = capture_and_analyze(&config, &context).unwrap().units;
        let (edits, retained) = edits_from_kept(&kept, &units).unwrap();
        assert_eq!(edits.len(), 1);
        // The kept snapshot and the captured one, which the edit joins.
        assert_eq!(retained.len(), 2);
    }
}
