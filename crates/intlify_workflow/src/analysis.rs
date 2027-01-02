// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Analysis of the captured units into one admitted inventory.
//!
//! The units are read by the JavaScript and TypeScript Producer under an
//! explicitly test-owned context: one surface class, the profile's source
//! locale, and the authoring intrinsics imported from the `intlify` package.
//! The inventory it seals is admitted back from its bytes, as a later reader
//! would admit it, so what the host plans from is exactly what is kept.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use intlify_authoring::test_context::{admit_inventory, TestContext};
use intlify_authoring::{
    AdmissionFailure, AdmittedInventory, AnalysisWorkspace, AuthoringInventory, ByteRange,
    Completeness, Detail, Diagnostic, Location, Occurrence, SourceBytes, SourceSnapshot,
    SurfaceVocabulary,
};
use intlify_authoring_js::{
    analyze_linked_scope, detail, AssembledInventory, CoveredStrings, DomGlobal, Intrinsic,
    IntrinsicBinding, JsAuthoringLimits, JsAuthoringProfile, KeptMarkup, KeptStrings, KeptText,
    ProducerFailure, PutOff, Reported, ScopeUnits, SourceUnit, UnaskedStrings, UnitMember,
};
use intlify_execution::{source_kinds, Kind};

use crate::config::ProjectConfig;
use crate::deferred::{self, asks_about_a_string, Answer, Deferrable, Parts, Record, Span};
use crate::describe;
use crate::identity::About;
use crate::imports::resolve_unit;
use crate::limits::{analysis_limits, authoring_limits};
use crate::sources::CapturedUnit;

/// The package whose root entry exports the authoring intrinsics.
pub const INTRINSICS_MODULE: &str = "intlify";

/// The package entry that exports the intrinsic assembling a message into
/// DOM nodes.
pub const DOM_INTRINSICS_MODULE: &str = "intlify/dom";

/// The module an application makes its Localizer with. What its functions
/// take, such as a locale and a time zone, is no text a reader sees.
pub const RUNTIME_MODULE: &str = "intlify/runtime";

/// The detail of the warning of a value the code formats itself, before a
/// message gets it.
const VALUE_PREFORMATTED: &str = "value-preformatted";

/// The one surface class every declaration falls under.
pub const SURFACE_CLASS: &str = "ui";

/// What analyzing the units established.
#[derive(Debug, Clone)]
pub struct Analysis {
    /// The inventory, admitted.
    pub inventory: AdmittedInventory,
    /// The inventory's sealed bytes.
    pub artifact: Vec<u8>,
    /// Diagnostics that did not block the analysis.
    pub diagnostics: Vec<Diagnostic>,
    /// What the author of the units put off.
    pub(crate) aside: Aside,
    /// What each annotation keeps as written.
    pub kept: Vec<KeptStrings>,
    /// The text of each string an annotation or `noIntent()` keeps.
    pub kept_texts: Vec<KeptText>,
    /// The texts of markup that an element marked `translate="no"` keeps.
    pub kept_markup: Vec<KeptMarkup>,
    /// The strings nothing decides about that are not asked about; none where
    /// the configuration has none asked about.
    pub unasked: Vec<UnaskedStrings>,
    /// The strings nothing decides about that are in a value that is told of.
    pub(crate) covered: Vec<CoveredStrings>,
}

/// What the author of some units put off, as an analysis of them finds it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Aside {
    /// The diagnostics that are put off.
    pub(crate) diagnostics: Vec<Diagnostic>,
    /// The places of each unit that the record names and that could be read.
    pub(crate) found: BTreeMap<String, Vec<Deferrable>>,
    /// What is said of a place of a text that its unit has more of than are put
    /// off.
    pub(crate) too_many: BTreeMap<Named, About>,
    /// Each string that is not put off and that is behind a place that is.
    behind: BTreeSet<Named>,
    /// Where each message and each `noIntent()` is in each of those units.
    pub(crate) forms: BTreeMap<String, Vec<ByteRange>>,
}

/// What a diagnostic is told from another by: the name of its unit, where it is
/// there, and its code.
type Named = (String, ByteRange, String);

/// What `diagnostic` is told from another by, if it is of a place.
fn named(diagnostic: &Diagnostic) -> Option<Named> {
    let at = diagnostic.location();
    let unit = at.source().unit().as_str().to_owned();
    Some((unit, at.range()?, code_of(diagnostic).to_owned()))
}

impl Aside {
    /// What a reader is told of the place of `diagnostic` besides its text, where
    /// its unit has more of that than are put off.
    pub(crate) fn about(&self, diagnostic: &Diagnostic) -> Option<About> {
        if self.too_many.is_empty() {
            return None;
        }
        self.too_many.get(&named(diagnostic)?).cloned()
    }

    /// Whether nothing would tell of the place of `diagnostic` if that did not,
    /// as the one it is behind is put off.
    fn tells_alone(&self, diagnostic: &Diagnostic) -> bool {
        named(diagnostic).is_some_and(|named| self.behind.contains(&named))
    }

    /// Which of the diagnostics `reported` of a unit, the one of `text`, the
    /// author put off, as `record` has it.
    fn judged(&mut self, record: &Record, reported: &Reported<'_>, text: &str) -> BTreeSet<usize> {
        let unit = reported.source().unit().as_str();
        let (places, found): (Vec<usize>, Vec<Deferrable>) =
            deferrable(reported, text).into_iter().unzip();
        let mut put_off = BTreeSet::new();
        let answers = record.answers(unit, &found);
        for ((at, place), answer) in places.into_iter().zip(&found).zip(&answers) {
            if *answer == Answer::PutOff {
                put_off.insert(at);
                continue;
            }
            let Some(named) = named(&reported.diagnostics()[at]) else {
                continue;
            };
            let is_put_off = |before: usize| answers[before] == Answer::PutOff;
            if place.behind.is_some_and(is_put_off) {
                self.behind.insert(named.clone());
            }
            if let Some(about) = answer.about() {
                self.too_many.insert(named, about);
            }
        }
        self.found.insert(unit.to_owned(), found);
        self.forms
            .insert(unit.to_owned(), reported.forms().to_vec());
        put_off
    }
}

/// The code a reader is told of `diagnostic` by: its detail when it has one,
/// and its origin's otherwise.
pub(crate) fn code_of(diagnostic: &Diagnostic) -> &str {
    let detail = diagnostic.detail().map(Detail::as_str);
    detail.unwrap_or_else(|| diagnostic.origin().code())
}

/// The places of a unit whose author may put them off, among the diagnostics
/// `reported` of it, by where each is there. `text` is that of the unit.
fn deferrable(reported: &Reported<'_>, text: &str) -> Vec<(usize, Deferrable)> {
    let span = |range: ByteRange| {
        let at = |at: u64| usize::try_from(at).expect("a unit is in memory");
        (at(range.start()), at(range.end()))
    };
    let told: Vec<(&str, Option<Span>)> = reported
        .diagnostics()
        .iter()
        .map(|diagnostic| (code_of(diagnostic), diagnostic.location().range().map(span)))
        .collect();
    let spans = |ranges: &[ByteRange]| ranges.iter().copied().map(span).collect();
    let parts = Parts {
        settled: spans(reported.settled()),
        covered: spans(reported.covered()),
        shown: spans(reported.shown()),
        comments: spans(reported.comments()),
    };
    deferred::of_source(text, &told, &parts)
}

/// Why the units cannot be analyzed into an inventory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AnalysisFailure {
    /// The context cannot be built from the configuration.
    Context,
    /// The Producer stopped before establishing facts.
    Producer(ProducerFailure),
    /// Some unit was not checked; the diagnostics say why. What the author put
    /// off comes with them.
    Blocked(Vec<Diagnostic>, Box<Aside>),
    /// The sealed inventory was not admitted back.
    Admission(AdmissionFailure),
}

impl fmt::Display for AnalysisFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Context => f.write_str("the configuration cannot give an analysis context"),
            Self::Producer(failure) => write!(
                f,
                "the sources cannot be analyzed: {}",
                describe::producer(failure)
            ),
            Self::Blocked(diagnostics, _) => write!(
                f,
                "the sources have {} blocking diagnostic(s)",
                diagnostics.len()
            ),
            Self::Admission(failure) => write!(
                f,
                "the inventory was not admitted back: {}",
                describe::admission(failure)
            ),
        }
    }
}

/// Build the test-owned context the configuration describes.
pub fn context_for(config: &ProjectConfig) -> Result<TestContext, AnalysisFailure> {
    TestContext::builder(
        config.owner.clone(),
        SurfaceVocabulary::new([SURFACE_CLASS]).map_err(|_| AnalysisFailure::Context)?,
    )
    .authoring_profile(JsAuthoringProfile::new().identity().clone())
    .usage_profile(JsAuthoringProfile::usage_profile())
    .default_source_locale(&config.default_source_locale)
    .default_surface_class(SURFACE_CLASS)
    .build()
    .map_err(|_| AnalysisFailure::Context)
}

/// The profile that recognizes the intrinsics imported from the package's
/// two entries and text assigned to receivers found through `document`.
pub fn profile() -> JsAuthoringProfile {
    JsAuthoringProfile::new()
        .with_bindings([
            IntrinsicBinding::new(INTRINSICS_MODULE, "intent", Intrinsic::Intent),
            IntrinsicBinding::new(INTRINSICS_MODULE, "mf2", Intrinsic::Mf2),
            IntrinsicBinding::new(INTRINSICS_MODULE, "noIntent", Intrinsic::NoIntent),
            IntrinsicBinding::new(DOM_INTRINSICS_MODULE, "intentNodes", Intrinsic::IntentNodes),
        ])
        .expect("four intrinsics from two modules are a consistent set")
        .with_dom_globals([DomGlobal::Document])
        .with_silent_modules([RUNTIME_MODULE])
}

/// Which strings that nothing decides about are asked about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Asks {
    /// None.
    None,
    /// Each, but for the last of very many in one unit, which one warning is of
    /// together.
    Most,
    /// Each, however many there are, to find each place that is, or may be, put
    /// off: one that a warning is of with others would be found gone.
    Every,
}

impl Asks {
    /// The limits of an analysis that asks about them.
    fn limits(self) -> JsAuthoringLimits {
        let mut limits = analysis_limits();
        if self == Self::Every {
            // Each takes a byte at least.
            limits.undecided_strings = limits.total_bytes;
            limits.authoring.diagnostics = limits.total_bytes;
        }
        limits
    }
}

/// Read every unit of the complete scope. What `put_off` names of a unit blocks
/// it no more.
fn assemble(
    config: &ProjectConfig,
    context: &TestContext,
    units: &[CapturedUnit],
    asks: Asks,
    put_off: &PutOff<'_>,
) -> Result<AssembledInventory, AnalysisFailure> {
    let profile = profile().with_text_check(asks != Asks::None);
    let membership: Vec<UnitMember> = units
        .iter()
        .map(|unit| {
            UnitMember::new(
                unit.snapshot.unit().as_str(),
                unit.snapshot.revision().as_str(),
            )
            .expect("a snapshot has a unit and a revision")
        })
        .collect();
    let supplied: Vec<SourceUnit<'_>> = units
        .iter()
        .map(|unit| SourceUnit::new(unit.snapshot.clone(), &unit.bytes))
        .collect();
    // The imports between units are resolved here, by the units' names, which
    // are their paths.
    let names: BTreeSet<String> = units
        .iter()
        .map(|unit| unit.snapshot.unit().as_str().to_owned())
        .collect();
    let resolve = |importer: &str, specifier: &str| resolve_unit(importer, specifier, &names);
    analyze_linked_scope(
        context,
        &profile,
        &ScopeUnits {
            scope: config.scope.as_str(),
            completeness: Completeness::Complete,
            membership: &membership,
            units: &supplied,
        },
        &asks.limits(),
        &resolve,
        put_off,
    )
    .map_err(AnalysisFailure::Producer)
}

/// The text of each of `units` by its name.
fn texts(units: &[CapturedUnit]) -> BTreeMap<&str, &str> {
    let texts = units.iter().filter_map(|unit| {
        let text = std::str::from_utf8(&unit.bytes).ok()?;
        Some((unit.snapshot.unit().as_str(), text))
    });
    texts.collect()
}

/// The places of `units` whose author may put them off, whether they stop
/// anything or not, and whether the configuration has them asked about or not,
/// by the name of the unit. None of a unit that cannot be read.
pub(crate) fn places_to_put_off(
    config: &ProjectConfig,
    context: &TestContext,
    units: &[CapturedUnit],
) -> Result<BTreeMap<String, Vec<Deferrable>>, AnalysisFailure> {
    let texts = texts(units);
    let found = RefCell::new(BTreeMap::new());
    let look = |reported: &Reported<'_>| {
        let unit = reported.source().unit().as_str();
        if let Some(text) = texts.get(unit) {
            let places = deferrable(reported, text).into_iter();
            let places = places.map(|(_, place)| place).collect();
            found.borrow_mut().insert(unit.to_owned(), places);
        }
        BTreeSet::new()
    };
    assemble(config, context, units, Asks::Every, &look)?;
    Ok(found.into_inner())
}

/// Analyze every unit of the complete scope into one admitted inventory, but
/// for the places whose author put them off, as `record` has it. Whether the
/// configuration has strings asked about changes nothing of those.
pub fn analyze(
    config: &ProjectConfig,
    context: &TestContext,
    units: &[CapturedUnit],
    record: &Record,
) -> Result<Analysis, AnalysisFailure> {
    let texts = texts(units);
    let aside = RefCell::new(Aside::default());
    let judge = |reported: &Reported<'_>| {
        let unit = reported.source().unit().as_str();
        match texts.get(unit) {
            Some(text) if record.holds(unit) => aside.borrow_mut().judged(record, reported, text),
            _ => BTreeSet::new(),
        }
    };
    let asks = if *record != Record::default() {
        Asks::Every
    } else if config.text_check {
        Asks::Most
    } else {
        Asks::None
    };
    let assembled = assemble(config, context, units, asks, &judge)?;
    let mut aside = aside.into_inner();
    aside.diagnostics = assembled.put_off().to_vec();
    let mut diagnostics = without_dates(
        assembled.diagnostics(),
        assembled.inspection_inventory().body(),
    );
    if !config.text_check {
        diagnostics.retain(|diagnostic| {
            !asks_about_a_string(code_of(diagnostic)) || aside.tells_alone(diagnostic)
        });
    }
    let kept = assembled.kept().to_vec();
    let kept_texts = assembled.kept_texts().to_vec();
    let kept_markup = assembled.kept_markup().to_vec();
    let unasked = if config.text_check {
        assembled.unasked().to_vec()
    } else {
        Vec::new()
    };
    let covered = assembled.covered().to_vec();
    let Some(checked) = assembled.checked_inventory() else {
        return Err(AnalysisFailure::Blocked(diagnostics, Box::new(aside)));
    };
    let artifact = serde_json::to_vec(checked.artifact()).expect("an inventory serializes");
    let sources: Vec<SourceBytes<'_>> = units
        .iter()
        .map(|unit| SourceBytes {
            unit: unit.snapshot.unit().as_str(),
            bytes: &unit.bytes,
        })
        .collect();
    let inventory = admit_inventory(
        &artifact,
        context,
        &sources,
        &authoring_limits(),
        &mut AnalysisWorkspace::new(),
    )
    .map_err(AnalysisFailure::Admission)?;
    Ok(Analysis {
        inventory,
        artifact,
        diagnostics,
        aside,
        kept,
        kept_texts,
        kept_markup,
        unasked,
        covered,
    })
}

/// `diagnostics`, but for the warnings of a value the code formats that each
/// message it is given to reads as a date.
///
/// `:date`, `:time`, and `:datetime` take a string, such as `2026-12-24`, and
/// write it in the locale's own form, so whatever form the code gave it is
/// not what is shown. One they cannot read is a failure where it is shown.
fn without_dates(diagnostics: &[Diagnostic], inventory: &AuthoringInventory) -> Vec<Diagnostic> {
    let formatted = |diagnostic: &Diagnostic| {
        diagnostic.detail().map(Detail::as_str) == Some(VALUE_PREFORMATTED)
    };
    let dates = if diagnostics.iter().any(formatted) {
        dates_given(inventory)
    } else {
        BTreeSet::new()
    };
    diagnostics
        .iter()
        .filter(|diagnostic| {
            let is_date = match diagnostic.location() {
                Location::Region(region) => {
                    dates.contains(&(region.source().unit().as_str(), region.range()))
                }
                _ => false,
            };
            !(formatted(diagnostic) && is_date)
        })
        .cloned()
        .collect()
}

/// Where each value is, by its unit and range, that a use of `inventory`
/// gives as a parameter each of its messages reads as a date.
fn dates_given(inventory: &AuthoringInventory) -> BTreeSet<(&str, ByteRange)> {
    let dates: BTreeMap<&Occurrence, BTreeSet<&str>> = inventory
        .declarations()
        .iter()
        .map(|declaration| {
            let projection = declaration.projection();
            let kinds = source_kinds(&projection.message, &projection.parameters);
            let names = projection.parameters.iter().map(String::as_str);
            let dates = names
                .zip(kinds.unwrap_or_default())
                .filter(|(_, kind)| *kind == Kind::DateTime)
                .map(|(name, _)| name)
                .collect();
            (declaration.occurrence(), dates)
        })
        .collect();
    let mut given = BTreeSet::new();
    for reference in inventory.references() {
        for value in reference.parameters() {
            let is_date = |message: &Occurrence| {
                dates
                    .get(message)
                    .is_some_and(|dates| dates.contains(value.name()))
            };
            if reference.declarations().iter().all(is_date) {
                let expression = value.expression();
                given.insert((expression.source().unit().as_str(), expression.range()));
            }
        }
    }
    given
}

/// The strings of some units that are no messages, and that neither
/// `noIntent()` nor the place they are written in decides about.
#[derive(Debug, Default)]
pub(crate) struct Strings {
    /// Where each is that nothing decides about, whether it is asked about or
    /// not, as it reads as a name, or is markup, each text in which is, or is in
    /// a value that is told of.
    pub(crate) undecided: Vec<(SourceSnapshot, ByteRange)>,
    /// Those that each annotation keeps as written.
    pub(crate) kept: Vec<KeptStrings>,
}

impl Strings {
    /// Those of `units`.
    pub(crate) fn of(
        config: &ProjectConfig,
        context: &TestContext,
        units: &[CapturedUnit],
    ) -> Result<Self, AnalysisFailure> {
        let assembled = assemble(config, context, units, Asks::Every, &|_| BTreeSet::new())?;
        Ok(Self {
            undecided: undecided_of(
                assembled.diagnostics().iter(),
                assembled.unasked(),
                assembled.covered(),
            ),
            kept: assembled.kept().to_vec(),
        })
    }

    /// Those of `units`, which `analysis` is of. Where that did not ask about
    /// them, as `config` says, or named only the first of many, the units are
    /// read again to name every one.
    pub(crate) fn of_analyzed(
        config: &ProjectConfig,
        context: &TestContext,
        units: &[CapturedUnit],
        analysis: &Analysis,
    ) -> Result<Self, AnalysisFailure> {
        let has_more =
            |diagnostic: &Diagnostic| diagnostic.detail() == Some(detail::text_undecided_rest());
        // A string that is put off is asked about no more, and not decided about.
        let told = || {
            analysis
                .diagnostics
                .iter()
                .chain(&analysis.aside.diagnostics)
        };
        if !config.text_check || told().any(has_more) {
            return Self::of(config, context, units);
        }
        Ok(Self {
            undecided: undecided_of(told(), &analysis.unasked, &analysis.covered),
            kept: analysis.kept.clone(),
        })
    }

    /// Whether there are none.
    pub(crate) const fn is_empty(&self) -> bool {
        self.undecided.is_empty() && self.kept.is_empty()
    }
}

/// Where each string is that nothing decides about: those `diagnostics` ask
/// about, those of `unasked`, and those that are `covered`.
fn undecided_of<'a>(
    diagnostics: impl Iterator<Item = &'a Diagnostic>,
    unasked: &[UnaskedStrings],
    covered: &[CoveredStrings],
) -> Vec<(SourceSnapshot, ByteRange)> {
    let asked = diagnostics
        .filter(|diagnostic| diagnostic.detail() == Some(detail::text_undecided()))
        .filter_map(|diagnostic| {
            let at = diagnostic.location();
            Some((at.source().clone(), at.range()?))
        });
    let unasked = unasked.iter().flat_map(|unit| {
        let strings = unit.strings().iter().chain(unit.markup());
        strings.map(|range| (unit.source().clone(), *range))
    });
    let covered = covered.iter().flat_map(|unit| {
        let strings = unit.strings();
        strings.map(|range| (unit.source().clone(), *range))
    });
    asked.chain(unasked).chain(covered).collect()
}

/// Admit an inventory kept earlier, against the bytes of its units.
pub fn admit_kept(
    context: &TestContext,
    artifact: &[u8],
    sources: &[SourceBytes<'_>],
) -> Result<AdmittedInventory, AdmissionFailure> {
    admit_inventory(
        artifact,
        context,
        sources,
        &authoring_limits(),
        &mut AnalysisWorkspace::new(),
    )
}

#[cfg(test)]
mod tests {
    use intlify_authoring::{OwnerIdentity, OwnerKind, Token};
    use intlify_authoring_js::Grammar;

    use super::*;
    use crate::sources::{snapshot_of, unit_of, UnitKind};

    fn config() -> ProjectConfig {
        ProjectConfig {
            root: std::path::PathBuf::from("."),
            profile: "web-app".to_owned(),
            owner: OwnerIdentity::new(OwnerKind::Application, "storefront").unwrap(),
            scope: Token::new("storefront.web").unwrap(),
            requested_locales: vec!["en".to_owned()],
            default_requested_locale: "en".to_owned(),
            default_source_locale: "en".to_owned(),
            coverage: vec![intlify_planning::Coverage::DirectRequired],
            exclude: crate::exclude::Exclude::default(),
            others_exclude: Vec::new(),
            text_check: true,
            warnings: Vec::new(),
        }
    }

    fn unit(path: &str, text: &str) -> CapturedUnit {
        let config = config();
        CapturedUnit {
            path: path.to_owned(),
            kind: UnitKind::Script(Grammar::TsModule),
            bytes: text.as_bytes().to_vec(),
            snapshot: snapshot_of(
                &config.owner,
                &unit_of(path).unwrap(),
                Grammar::TsModule,
                text.as_bytes(),
            ),
        }
    }

    #[test]
    fn intrinsics_from_the_package_and_text_for_document_receivers_are_declarations() {
        let config = config();
        let context = context_for(&config).unwrap();
        let source = "import { intent, noIntent } from 'intlify'\n\
            const save = document.querySelector('#save')!\n\
            save.textContent = 'Save'\n\
            save.title = intent('Save the draft')\n\
            save.dataset.brand = noIntent('Intlify', 'Product name')\n";
        let analysis = analyze(
            &config,
            &context,
            &[unit("src/app.ts", source)],
            &Record::default(),
        )
        .unwrap();
        let declarations = analysis.inventory.inventory().declarations();
        assert_eq!(declarations.len(), 2);
        assert!(serde_json::from_slice::<serde_json::Value>(&analysis.artifact).is_ok());
    }

    #[test]
    fn intrinsics_from_another_module_are_not_recognized() {
        let config = config();
        let context = context_for(&config).unwrap();
        let source = "import { intent } from '@intlify/core'\nconst x = intent('Save')\n";
        let analysis = analyze(
            &config,
            &context,
            &[unit("src/app.ts", source)],
            &Record::default(),
        )
        .unwrap();
        assert!(analysis.inventory.inventory().declarations().is_empty());
    }

    /// The values the analysis of `units`, each a path and its code, warns
    /// of as ones the code formats, whether it is blocked or not.
    fn preformatted(units: &[(&str, &str)]) -> Vec<String> {
        warned_with(VALUE_PREFORMATTED, units)
    }

    /// What the analysis of `units`, each a path and its code, warns of with
    /// `code`, whether it is blocked or not.
    fn warned_with(code: &str, units: &[(&str, &str)]) -> Vec<String> {
        let config = config();
        let context = context_for(&config).unwrap();
        let captured: Vec<CapturedUnit> = units
            .iter()
            .map(|(path, text)| unit(path, &format!("{IMPORTS}{text}\n")))
            .collect();
        let diagnostics = match analyze(&config, &context, &captured, &Record::default()) {
            Ok(analysis) => analysis.diagnostics,
            Err(AnalysisFailure::Blocked(diagnostics, _)) => diagnostics,
            Err(other) => panic!("{other}"),
        };
        diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.detail().map(Detail::as_str) == Some(code))
            .map(|diagnostic| {
                let location = diagnostic.location();
                let unit = location.source().unit();
                let text = &captured
                    .iter()
                    .find(|captured| captured.snapshot.unit() == unit)
                    .unwrap()
                    .bytes;
                let range = location.range().unwrap();
                let bytes =
                    usize::try_from(range.start()).unwrap()..usize::try_from(range.end()).unwrap();
                String::from_utf8(text[bytes].to_vec()).unwrap()
            })
            .collect()
    }

    const IMPORTS: &str = "import { intent, mf2 } from 'intlify'\n";

    #[test]
    fn a_string_a_message_reads_as_a_date_is_no_value_the_code_formats() {
        let day = "due.toLocaleDateString('sv-SE')";
        let was = "const was = mf2`Was due {$due :date}`\n";
        let is = "const is = mf2`Due {$due :date}`\n";
        let shown = "const shown = mf2`Due {$due}`\n";
        for message in [
            "'Due {$due :date length=long}'",
            "'At {$due :time}'",
            "'At {$due :datetime}'",
            "mf2`.input {$due :date} {{Due {$due}}}`",
            "late ? was : is",
        ] {
            let text = format!("{was}{is}const text = intent({message}, {{ due: {day} }})");
            assert_eq!(preformatted(&[("src/a.ts", &text)]), [""; 0], "{message}");
        }
        for message in [
            "'Due {$due}'",
            "'Due {$due :string}'",
            "'Due {$due :number}'",
            // One of the messages it may be given to shows it as it is.
            "late ? was : shown",
        ] {
            let text = format!("{was}{shown}const text = intent({message}, {{ due: {day} }})");
            assert_eq!(preformatted(&[("src/a.ts", &text)]), [day], "{message}");
        }
    }

    #[test]
    fn a_value_is_a_date_as_the_message_of_another_unit_reads_it() {
        let units = [
            (
                "src/a.ts",
                "import { due, total } from './messages'\nconst texts = [\n  intent(due, { due: day.toLocaleDateString('sv-SE') }),\n  intent(total, { total: sum.toFixed(2) }),\n]",
            ),
            (
                "src/messages.ts",
                "export const due = mf2`Due {$due :date}`\nexport const total = mf2`Total {$total}`",
            ),
        ];
        assert_eq!(preformatted(&units), ["sum.toFixed(2)"]);
    }

    #[test]
    fn a_value_beside_a_date_is_none_by_its_name_or_its_place_alone() {
        let day = "day.toLocaleDateString()";
        let both = format!(
            "const text = intent('{{$total}} due {{$due :date}}', {{ total: sum.toFixed(2), due: {day} }})"
        );
        assert_eq!(preformatted(&[("src/a.ts", &both)]), ["sum.toFixed(2)"]);
        // The same range of two units.
        let read = format!("const text = intent('Due {{$v :date}}', {{ v: {day} }})");
        let shown = format!("const text = intent('Price {{$v}} now', {{ v: {day} }})");
        assert_eq!(read.len(), shown.len());
        assert_eq!(
            preformatted(&[("src/a.ts", &read), ("src/b.ts", &shown)]),
            [day]
        );
    }

    #[test]
    fn a_string_written_for_a_date_is_still_asked_about() {
        let units = [(
            "src/a.ts",
            "const texts = [\n  intent('Due {$due :date}', { due: day.toLocaleDateString() }),\n  intent('Due {$due :date}', { due: 'Tomorrow' }),\n]",
        )];
        assert_eq!(warned_with("text-undecided", &units), ["'Tomorrow'"]);
        assert_eq!(preformatted(&units), [""; 0]);
    }

    #[test]
    fn a_value_is_a_date_beside_what_blocks_the_analysis() {
        let units = [(
            "src/a.ts",
            "document.title = 'Due ' + day\nconst texts = [\n  intent('Due {$due :date}', { due: day.toLocaleDateString('sv-SE') }),\n  intent('Total {$total}', { total: sum.toFixed(2) }),\n]",
        )];
        assert_eq!(preformatted(&units), ["sum.toFixed(2)"]);
    }

    #[test]
    fn what_another_warning_names_is_no_string_nothing_decides_about() {
        // A value the code formats, and markup that is never shown.
        let source = "import { intent } from 'intlify'\n\
            const kind = pick('Draft')\n\
            document.title = intent('Total {$total}', { total: sum.toFixed(2) })\n\
            document.body.textContent = intent('{#b}Save{/b}')\n";
        let units = [unit("src/app.ts", source)];
        for (text_check, warnings) in [(true, 3), (false, 2)] {
            let config = ProjectConfig {
                text_check,
                ..config()
            };
            let context = context_for(&config).unwrap();
            let analysis = analyze(&config, &context, &units, &Record::default()).unwrap();
            assert_eq!(analysis.diagnostics.len(), warnings);
            let found = Strings::of_analyzed(&config, &context, &units, &analysis).unwrap();
            let [(_, range)] = &found.undecided[..] else {
                panic!("one string is found: {found:?}");
            };
            let start = source.find("'Draft'").unwrap() as u64;
            assert_eq!((range.start(), range.end()), (start, start + 7));
        }
    }

    #[test]
    fn a_string_that_reads_as_a_name_is_one_nothing_decides_about_and_not_asked_about() {
        let source = "const kinds = [pick('draft'), pick('Draft')]\n";
        let units = [unit("src/a.ts", source), unit("src/b.ts", "const no = 1\n")];
        for (text_check, warnings, unasked) in [(true, 1, &["src/a.ts"][..]), (false, 0, &[])] {
            let config = ProjectConfig {
                text_check,
                ..config()
            };
            let context = context_for(&config).unwrap();
            let analysis = analyze(&config, &context, &units, &Record::default()).unwrap();
            assert_eq!(analysis.diagnostics.len(), warnings);
            let unasked_in = analysis
                .unasked
                .iter()
                .map(|unit| unit.source().unit().as_str());
            assert_eq!(unasked_in.collect::<Vec<_>>(), unasked);
            // What looks for the text of a message has both, whether the
            // configuration has strings asked about or not.
            let found = Strings::of_analyzed(&config, &context, &units, &analysis).unwrap();
            let mut starts: Vec<u64> = found
                .undecided
                .iter()
                .map(|(_, range)| range.start())
                .collect();
            starts.sort_unstable();
            let at = |string: &str| source.find(string).unwrap() as u64;
            assert_eq!(starts, [at("'draft'"), at("'Draft'")]);
        }
    }

    #[test]
    fn every_string_nothing_decides_about_is_found_however_many_there_are() {
        // More than the analysis names of one unit, and a unit with fewer.
        let (many, more) = ((1 << 16) + 1, 1001);
        let list = |count: usize| format!("const all = [{}]\n", "'Item', ".repeat(count));
        let units = [unit("src/a.ts", &list(many)), unit("src/b.ts", &list(more))];
        for text_check in [true, false] {
            let config = ProjectConfig {
                text_check,
                ..config()
            };
            let context = context_for(&config).unwrap();
            let analysis = analyze(&config, &context, &units, &Record::default()).unwrap();
            // Each is asked about, but for the last of the longer list.
            let asked = |code: &str| {
                let details = analysis.diagnostics.iter().map(Diagnostic::detail);
                let codes = details.map(|detail| detail.map(Detail::as_str));
                codes.filter(|found| *found == Some(code)).count()
            };
            let each = if text_check { many - 1 + more } else { 0 };
            assert_eq!(asked("text-undecided"), each);
            assert_eq!(asked("text-undecided-rest"), usize::from(text_check));
            let found = Strings::of_analyzed(&config, &context, &units, &analysis).unwrap();
            let found = found.undecided;
            let starts: BTreeSet<_> = found
                .iter()
                .map(|(source, range)| (source.unit().as_str().to_owned(), range.start()))
                .collect();
            assert_eq!((found.len(), starts.len()), (many + more, many + more));
        }
    }

    #[test]
    fn an_analysis_of_every_string_has_room_for_as_many_as_the_units_may_have_bytes() {
        let limits = Asks::Every.limits();
        let diagnostics = limits.authoring.diagnostics;
        assert!(limits.undecided_strings.min(diagnostics) >= limits.total_bytes);
    }

    #[test]
    fn what_is_put_off_stays_so_after_however_many_strings() {
        // As many as one warning is not of together, and one more.
        let many = 1 << 16;
        let after = |last: &str| format!("const all = [{}{last}]\n", "'Item', ".repeat(many));
        let before = "const all = ['Save all']\n";
        for (change, text, times) in [
            ((before, &*after("'Save all'")), "'Item'", many),
            ((&after("'Save all'"), &after("'Save all'")), "", 0),
            (
                (&after("'Save all'"), &after("'Save all', 'Open all'")),
                "'Open all'",
                1,
            ),
        ] {
            let told = told_after(true, change, |_| true);
            assert_eq!(told.len(), times, "{text}");
            let each = ("text-undecided".to_owned(), text.to_owned());
            assert!(told.iter().all(|told| *told == each), "{text}");
            // Nor is one gone where none is asked about.
            assert_eq!(told_after(false, change, |_| true), []);
        }
    }

    #[test]
    fn each_place_of_a_unit_the_record_names_is_found_however_many_there_are() {
        let (before, many) = ("const all = ['Save all']\n", 1 << 16);
        let after = format!("const all = [{}'Save all']\n", "'Item', ".repeat(many));
        for text_check in [true, false] {
            let config = ProjectConfig {
                text_check,
                ..config()
            };
            let context = context_for(&config).unwrap();
            let places = places_to_put_off(&config, &context, &[unit("src/a.ts", before)]).unwrap();
            let mut record = Record::default();
            record.add("src/a.ts", &places["src/a.ts"], |_| true);
            let units = [unit("src/a.ts", &after)];
            let found = analyze(&config, &context, &units, &record)
                .unwrap()
                .aside
                .found;
            assert_eq!(found["src/a.ts"].len(), many + 1, "{text_check}");
        }
    }

    #[test]
    fn what_is_put_off_has_no_string_listed_where_none_is_asked_about() {
        let source = "export const LABELS = ['Save', 'open']\n";
        let units = [unit("src/a.ts", source)];
        for text_check in [true, false] {
            let config = ProjectConfig {
                text_check,
                ..config()
            };
            let context = context_for(&config).unwrap();
            let mut record = Record::default();
            let places = places_to_put_off(&config, &context, &units).unwrap();
            record.add("src/a.ts", &places["src/a.ts"], |_| true);
            let analysis = analyze(&config, &context, &units, &record).unwrap();
            assert_eq!(analysis.aside.diagnostics.len(), 1, "{text_check}");
            assert_eq!(analysis.unasked.len(), usize::from(text_check));
        }
    }

    /// The diagnostics of `after`, one source, where the author put off each
    /// place of `before`, what it was, that `is_named` holds for, and the
    /// configuration asks about the strings or does not: the code of each, and
    /// what it is of.
    fn told_after(
        text_check: bool,
        (before, after): (&str, &str),
        is_named: impl Fn(&Deferrable) -> bool,
    ) -> Vec<(String, String)> {
        let config = ProjectConfig {
            text_check,
            ..config()
        };
        let context = context_for(&config).unwrap();
        let places = places_to_put_off(&config, &context, &[unit("src/a.ts", before)]).unwrap();
        let mut record = Record::default();
        record.add("src/a.ts", &places["src/a.ts"], is_named);
        let analysis = analyze(&config, &context, &[unit("src/a.ts", after)], &record);
        let told = match analysis {
            Ok(analysis) => analysis.diagnostics,
            Err(AnalysisFailure::Blocked(diagnostics, _)) => diagnostics,
            Err(other) => panic!("the sources are read: {other:?}"),
        };
        let told = told.iter().map(|diagnostic| {
            let (_, at, code) = named(diagnostic).unwrap();
            let [start, end] = [at.start(), at.end()].map(|at| usize::try_from(at).unwrap());
            (code, after[start..end].to_owned())
        });
        told.collect()
    }

    #[test]
    fn a_string_in_a_place_that_is_put_off_is_told_of_where_none_is_asked_about() {
        let of = |shown: &str| {
            format!(
                "const box = document.querySelector('#box')!\n\
                 box.innerHTML = {shown}\n\
                 toast('Elsewhere')\n"
            )
        };
        let before = of("wrap(name, 'Sent today')");
        for (shown, new) in [
            ("wrap(name, 'Sent today', 'Not sent')", "'Not sent'"),
            ("wrap(name, 'Sent this week')", "'Sent this week'"),
            ("wrap(name, 'Sent today', `Not ${sent}`)", "`Not ${sent}`"),
        ] {
            let change = (&*before, &*of(shown));
            // Elsewhere, a string is asked about where the configuration has it.
            let [asked, unasked] =
                [true, false].map(|text_check| told_after(text_check, change, |_| true));
            let texts = |told: &[(String, String)]| {
                let texts = told.iter().map(|(_, text)| text.clone());
                texts.collect::<Vec<String>>()
            };
            assert!(
                texts(&asked).contains(&new.to_owned()),
                "{shown}: {asked:?}"
            );
            assert_eq!(texts(&unasked), texts(&asked), "{shown}");
        }
        // Where the place is not put off, that is told of, and nothing in it.
        let told = told_after(false, (&before, &before), |_| false);
        assert_eq!(
            told,
            [(
                "text-unfollowed".to_owned(),
                "wrap(name, 'Sent today')".to_owned()
            )]
        );
        // So it is where only what is in it is put off.
        let strings = |place: &Deferrable| asks_about_a_string(&place.kind);
        assert_eq!(told_after(false, (&before, &before), strings), told);
        // And what no place is around is not told of.
        let change = (&*before, &*before.replace("'Elsewhere'", "'Anywhere'"));
        assert_eq!(told_after(false, change, |_| true), []);
    }

    #[test]
    fn a_string_beside_a_place_that_is_put_off_is_told_of_where_none_is_asked_about() {
        let of = |sink: &str, value: &str| {
            format!(
                "const box = document.querySelector('#box')!\n\
                 box.{sink} = {value}\n\
                 toast(ok ? 'Elsewhere' : name)\n"
            )
        };
        for (sink, before, after, new) in [
            // Of the branches of a value, the first that is no string is told of.
            (
                "textContent",
                "ok ? 'Sent today' : name",
                "ok ? 'Sent today' : name ?? 'Nobody'",
                "'Nobody'",
            ),
            (
                "title",
                "ok ? 'Sent' : name",
                "ok ? 'Not sent' : name",
                "'Not sent'",
            ),
            // So is the first value of those in markup.
            (
                "innerHTML",
                "`<p>${name}</p><p>${row(1)}</p>`",
                "`<p>${name}</p><p>${row(1, 'Sent today')}</p>`",
                "'Sent today'",
            ),
        ] {
            let change = (&*of(sink, before), &*of(sink, after));
            for text_check in [true, false] {
                let told = told_after(text_check, change, |_| true);
                let code = "text-undecided".to_owned();
                assert_eq!(told, [(code, new.to_owned())], "{sink}, {text_check}");
            }
            // Where the place is not put off, that is told of, and nothing else.
            let told = told_after(false, change, |_| false);
            let [(code, _)] = &told[..] else {
                panic!("one place is told of: {told:?}");
            };
            assert!(!asks_about_a_string(code), "{sink}: {told:?}");
        }
    }

    #[test]
    fn a_unit_that_does_not_parse_blocks_the_inventory() {
        let config = config();
        let context = context_for(&config).unwrap();
        let units = [unit("src/app.ts", "const = ;\n")];
        let result = analyze(&config, &context, &units, &Record::default());
        assert!(
            matches!(result, Err(AnalysisFailure::Blocked(diagnostics, _)) if !diagnostics.is_empty())
        );
    }
}
