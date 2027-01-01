// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Analysis of the captured units into one admitted inventory.
//!
//! The units are read by the JavaScript and TypeScript Producer under an
//! explicitly test-owned context: one surface class, the profile's source
//! locale, and the authoring intrinsics imported from the `intlify` package.
//! The inventory it seals is admitted back from its bytes, as a later reader
//! would admit it, so what the host plans from is exactly what is kept.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use intlify_authoring::test_context::{admit_inventory, TestContext};
use intlify_authoring::{
    AdmissionFailure, AdmittedInventory, AnalysisWorkspace, AuthoringInventory, ByteRange,
    Completeness, Detail, Diagnostic, Location, Occurrence, SourceBytes, SourceSnapshot,
    SurfaceVocabulary,
};
use intlify_authoring_js::{
    analyze_linked_scope, detail, AssembledInventory, DomGlobal, Intrinsic, IntrinsicBinding,
    JsAuthoringLimits, JsAuthoringProfile, KeptMarkup, KeptStrings, KeptText, ProducerFailure,
    ScopeUnits, SourceUnit, UnaskedStrings, UnitMember,
};
use intlify_execution::{source_kinds, Kind};

use crate::config::ProjectConfig;
use crate::describe;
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
    /// What each annotation keeps as written.
    pub kept: Vec<KeptStrings>,
    /// The text of each string an annotation or `noIntent()` keeps.
    pub kept_texts: Vec<KeptText>,
    /// The texts of markup that an element marked `translate="no"` keeps.
    pub kept_markup: Vec<KeptMarkup>,
    /// The strings nothing decides about that are not asked about; none where
    /// the configuration has none asked about.
    pub unasked: Vec<UnaskedStrings>,
}

/// Why the units cannot be analyzed into an inventory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AnalysisFailure {
    /// The context cannot be built from the configuration.
    Context,
    /// The Producer stopped before establishing facts.
    Producer(ProducerFailure),
    /// Some unit was not checked; the diagnostics say why.
    Blocked(Vec<Diagnostic>),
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
            Self::Blocked(diagnostics) => write!(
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

/// Read every unit of the complete scope within `limits`.
fn assemble(
    config: &ProjectConfig,
    context: &TestContext,
    units: &[CapturedUnit],
    limits: &JsAuthoringLimits,
) -> Result<AssembledInventory, AnalysisFailure> {
    let profile = profile().with_text_check(config.text_check);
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
        limits,
        &resolve,
        &|_| BTreeSet::new(),
    )
    .map_err(AnalysisFailure::Producer)
}

/// Analyze every unit of the complete scope into one admitted inventory.
pub fn analyze(
    config: &ProjectConfig,
    context: &TestContext,
    units: &[CapturedUnit],
) -> Result<Analysis, AnalysisFailure> {
    let assembled = assemble(config, context, units, &analysis_limits())?;
    let diagnostics = without_dates(
        assembled.diagnostics(),
        assembled.inspection_inventory().body(),
    );
    let kept = assembled.kept().to_vec();
    let kept_texts = assembled.kept_texts().to_vec();
    let kept_markup = assembled.kept_markup().to_vec();
    let unasked = assembled.unasked().to_vec();
    let Some(checked) = assembled.checked_inventory() else {
        return Err(AnalysisFailure::Blocked(diagnostics));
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
        kept,
        kept_texts,
        kept_markup,
        unasked,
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
    /// not, as it reads as a name, or is markup, each text in which is.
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
        let asking = ProjectConfig {
            text_check: true,
            ..config.clone()
        };
        // Each takes a byte at least.
        let mut limits = analysis_limits();
        limits.undecided_strings = limits.total_bytes;
        limits.authoring.diagnostics = limits.total_bytes;
        let assembled = assemble(&asking, context, units, &limits)?;
        Ok(Self {
            undecided: undecided_of(assembled.diagnostics(), assembled.unasked()),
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
        if !config.text_check || analysis.diagnostics.iter().any(has_more) {
            return Self::of(config, context, units);
        }
        Ok(Self {
            undecided: undecided_of(&analysis.diagnostics, &analysis.unasked),
            kept: analysis.kept.clone(),
        })
    }

    /// Whether there are none.
    pub(crate) const fn is_empty(&self) -> bool {
        self.undecided.is_empty() && self.kept.is_empty()
    }
}

/// Where each string is that nothing decides about: those `diagnostics` ask
/// about, and those of `unasked`.
fn undecided_of(
    diagnostics: &[Diagnostic],
    unasked: &[UnaskedStrings],
) -> Vec<(SourceSnapshot, ByteRange)> {
    let asked = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.detail() == Some(detail::text_undecided()))
        .filter_map(|diagnostic| {
            let at = diagnostic.location();
            Some((at.source().clone(), at.range()?))
        });
    let unasked = unasked.iter().flat_map(|unit| {
        let strings = unit.strings().iter().chain(unit.markup());
        strings.map(|range| (unit.source().clone(), *range))
    });
    asked.chain(unasked).collect()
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
        let analysis = analyze(&config, &context, &[unit("src/app.ts", source)]).unwrap();
        let declarations = analysis.inventory.inventory().declarations();
        assert_eq!(declarations.len(), 2);
        assert!(serde_json::from_slice::<serde_json::Value>(&analysis.artifact).is_ok());
    }

    #[test]
    fn intrinsics_from_another_module_are_not_recognized() {
        let config = config();
        let context = context_for(&config).unwrap();
        let source = "import { intent } from '@intlify/core'\nconst x = intent('Save')\n";
        let analysis = analyze(&config, &context, &[unit("src/app.ts", source)]).unwrap();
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
        let diagnostics = match analyze(&config, &context, &captured) {
            Ok(analysis) => analysis.diagnostics,
            Err(AnalysisFailure::Blocked(diagnostics)) => diagnostics,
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
            let analysis = analyze(&config, &context, &units).unwrap();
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
            let analysis = analyze(&config, &context, &units).unwrap();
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
            let analysis = analyze(&config, &context, &units).unwrap();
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
    fn a_unit_that_does_not_parse_blocks_the_inventory() {
        let config = config();
        let context = context_for(&config).unwrap();
        let result = analyze(&config, &context, &[unit("src/app.ts", "const = ;\n")]);
        assert!(
            matches!(result, Err(AnalysisFailure::Blocked(diagnostics)) if !diagnostics.is_empty())
        );
    }
}
