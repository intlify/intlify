// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Analysis of the captured units into one admitted inventory.
//!
//! The units are read by the JavaScript and TypeScript Producer under an
//! explicitly test-owned context: one surface class, the profile's source
//! locale, and the authoring intrinsics imported from the `intlify` package.
//! The inventory it seals is admitted back from its bytes, as a later reader
//! would admit it, so what the host plans from is exactly what is kept.

use std::fmt;

use intlify_authoring::test_context::{admit_inventory, TestContext};
use intlify_authoring::{
    AdmissionFailure, AdmittedInventory, AnalysisWorkspace, AuthoringLimits, Completeness,
    Diagnostic, SourceBytes, SurfaceVocabulary,
};
use intlify_authoring_js::{
    admit_units, analyze_unit, assemble_inventory, DomGlobal, Intrinsic, IntrinsicBinding,
    JsAnalysisWorkspace, JsAuthoringLimits, JsAuthoringProfile, ProducerFailure, SourceUnit,
    UnitMember,
};

use crate::config::ProjectConfig;
use crate::sources::CapturedUnit;

/// The package whose root entry exports the authoring intrinsics.
pub const INTRINSICS_MODULE: &str = "intlify";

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
            Self::Producer(failure) => write!(f, "the sources cannot be analyzed: {failure:?}"),
            Self::Blocked(diagnostics) => write!(
                f,
                "the sources have {} blocking diagnostic(s)",
                diagnostics.len()
            ),
            Self::Admission(failure) => {
                write!(f, "the inventory was not admitted back: {failure:?}")
            }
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

/// The profile that recognizes the intrinsics imported from the package and
/// text assigned to receivers found through `document`.
pub fn profile() -> JsAuthoringProfile {
    JsAuthoringProfile::new()
        .with_bindings([
            IntrinsicBinding::new(INTRINSICS_MODULE, "intent", Intrinsic::Intent),
            IntrinsicBinding::new(INTRINSICS_MODULE, "mf2", Intrinsic::Mf2),
            IntrinsicBinding::new(INTRINSICS_MODULE, "noIntent", Intrinsic::NoIntent),
        ])
        .expect("three intrinsics from one module are a consistent set")
        .with_dom_globals([DomGlobal::Document])
}

/// The bounds analysis works within.
pub fn limits() -> JsAuthoringLimits {
    JsAuthoringLimits {
        units: 256,
        unit_bytes: 1024 * 1024,
        total_bytes: 16 * 1024 * 1024,
        ast_nodes: 1 << 20,
        input_segments: 1 << 16,
        references: 1 << 14,
        exclusions: 1 << 14,
        parameter_bindings: 256,
        alias_chain: 16,
        tracked_origins: 1024,
        proof_steps: 1 << 22,
        annotation_bytes: 16 * 1024,
        authoring: authoring_limits(),
    }
    .validate()
    .expect("satisfiable bounds")
}

fn authoring_limits() -> AuthoringLimits {
    AuthoringLimits {
        declarations: 1 << 14,
        message_text_bytes: 64 * 1024,
        emitted_mf2_bytes: 128 * 1024,
        extraction_segments: 1 << 16,
        parameter_names: 64,
        parameter_name_bytes: 256,
        metadata_value_bytes: 16 * 1024,
        vocabulary_members: 256,
        projection_nodes: 1 << 16,
        projection_depth: 64,
        diagnostics: 1 << 12,
    }
}

/// Analyze every unit of the complete scope into one admitted inventory.
pub fn analyze(
    config: &ProjectConfig,
    context: &TestContext,
    units: &[CapturedUnit],
) -> Result<Analysis, AnalysisFailure> {
    let profile = profile();
    let limits = limits();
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
    let admitted = admit_units(
        context,
        &profile,
        Completeness::Complete,
        &membership,
        &supplied,
        &limits,
    )
    .map_err(AnalysisFailure::Producer)?;
    let mut workspace = JsAnalysisWorkspace::new();
    let analyses = admitted
        .iter()
        .map(|unit| analyze_unit(context, &profile, unit, &limits, &mut workspace))
        .collect::<Result<Vec<_>, _>>()
        .map_err(AnalysisFailure::Producer)?;
    let assembled = assemble_inventory(
        context,
        &profile,
        config.scope.as_str(),
        Completeness::Complete,
        &membership,
        &analyses,
        &limits,
    )
    .map_err(AnalysisFailure::Producer)?;
    let diagnostics = assembled.diagnostics().to_vec();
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
