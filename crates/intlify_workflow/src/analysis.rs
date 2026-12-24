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
    AdmissionFailure, AdmittedInventory, AnalysisWorkspace, Completeness, Diagnostic, SourceBytes,
    SurfaceVocabulary,
};
use intlify_authoring_js::{
    analyze_linked_scope, DomGlobal, Intrinsic, IntrinsicBinding, JsAuthoringProfile, KeptStrings,
    ProducerFailure, ScopeUnits, SourceUnit, UnitMember,
};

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

/// Analyze every unit of the complete scope into one admitted inventory.
pub fn analyze(
    config: &ProjectConfig,
    context: &TestContext,
    units: &[CapturedUnit],
) -> Result<Analysis, AnalysisFailure> {
    let profile = profile().with_text_check(config.text_check);
    let limits = analysis_limits();
    let membership: Vec<UnitMember> = units
        .iter()
        .map(|unit| {
            UnitMember::new(
                unit.snapshot.unit().as_str(),
                unit.snapshot.revision().as_str(),
            )
            .expect("a snapshot's unit and revision are tokens")
        })
        .collect();
    let supplied: Vec<SourceUnit<'_>> = units
        .iter()
        .map(|unit| SourceUnit::new(unit.snapshot.clone(), &unit.bytes))
        .collect();
    // The imports between units are resolved here, by their paths, and the
    // analysis asks by the units' identities.
    let paths: BTreeSet<String> = units.iter().map(|unit| unit.path.clone()).collect();
    let path_of: BTreeMap<&str, &str> = units
        .iter()
        .map(|unit| (unit.snapshot.unit().as_str(), unit.path.as_str()))
        .collect();
    let identity_of: BTreeMap<&str, &str> = path_of
        .iter()
        .map(|(identity, path)| (*path, *identity))
        .collect();
    let resolve = |importer: &str, specifier: &str| {
        let target = resolve_unit(path_of.get(importer)?, specifier, &paths)?;
        identity_of
            .get(target.as_str())
            .map(|identity| (*identity).to_owned())
    };
    let assembled = analyze_linked_scope(
        context,
        &profile,
        &ScopeUnits {
            scope: config.scope.as_str(),
            completeness: Completeness::Complete,
            membership: &membership,
            units: &supplied,
        },
        &limits,
        &resolve,
    )
    .map_err(AnalysisFailure::Producer)?;
    let diagnostics = assembled.diagnostics().to_vec();
    let kept = assembled.kept().to_vec();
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
    })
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
