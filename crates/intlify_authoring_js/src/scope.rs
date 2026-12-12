// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The whole run over one scope, for a caller with nothing to do between the
//! steps.

use intlify_authoring::{AuthoringContext, Completeness};

use crate::analysis::analyze_unit;
use crate::failure::ProducerFailure;
use crate::inventory::{assemble_inventory, AssembledInventory};
use crate::limits::JsAuthoringLimits;
use crate::profile::JsAuthoringProfile;
use crate::unit::{admit_units, SourceUnit, UnitMember};
use crate::workspace::JsAnalysisWorkspace;

/// Read one scope: admit its units, analyze each in unit order with one
/// workspace, and assemble what they hold into one inventory.
///
/// The arguments mean what they mean to [`admit_units`] and
/// [`assemble_inventory`], and the first step that fails stops the run with
/// its failure. Nothing cancels the run; a caller that cancels, or that does
/// its own work between the steps, runs the steps itself.
pub fn analyze_scope(
    context: &dyn AuthoringContext,
    profile: &JsAuthoringProfile,
    scope: &str,
    completeness: Completeness,
    membership: &[UnitMember],
    units: &[SourceUnit<'_>],
    limits: &JsAuthoringLimits,
) -> Result<AssembledInventory, ProducerFailure> {
    let admitted = admit_units(context, profile, completeness, membership, units, limits)?;
    let mut workspace = JsAnalysisWorkspace::new();
    let analyses = admitted
        .iter()
        .map(|unit| analyze_unit(context, profile, unit, limits, &mut workspace, &|| false))
        .collect::<Result<Vec<_>, _>>()?;
    assemble_inventory(
        context,
        profile,
        scope,
        completeness,
        membership,
        &analyses,
        limits,
    )
}

#[cfg(test)]
mod tests {
    use intlify_authoring::{AuthoringFailure, LimitKind};

    use super::*;
    use crate::grammar::Grammar;
    use crate::limits::tests::generous;
    use crate::limits::JsLimitKind;
    use crate::test_support::{context, profile, snapshot, PRELUDE};

    const SCOPE: &str = "storefront-web";

    fn members(units: &[&str]) -> Vec<UnitMember> {
        units
            .iter()
            .map(|unit| UnitMember::new(unit, "1").expect("checked member"))
            .collect()
    }

    fn supplied<'b>(units: &[(&str, &'b str)]) -> Vec<SourceUnit<'b>> {
        units
            .iter()
            .map(|(unit, text)| {
                SourceUnit::new(
                    snapshot(unit, Grammar::JsModule, text.as_bytes()),
                    text.as_bytes(),
                )
            })
            .collect()
    }

    fn run(
        completeness: Completeness,
        membership: &[UnitMember],
        units: &[SourceUnit<'_>],
        limits: &JsAuthoringLimits,
    ) -> Result<AssembledInventory, ProducerFailure> {
        analyze_scope(
            &context(),
            &profile(),
            SCOPE,
            completeness,
            membership,
            units,
            limits,
        )
    }

    /// The same run, one step at a time.
    fn by_steps(
        completeness: Completeness,
        membership: &[UnitMember],
        units: &[SourceUnit<'_>],
    ) -> AssembledInventory {
        let (context, profile, limits) = (context(), profile(), generous());
        let admitted = admit_units(&context, &profile, completeness, membership, units, &limits)
            .expect("admitted units");
        let mut workspace = JsAnalysisWorkspace::new();
        let analyses: Vec<_> = admitted
            .iter()
            .map(|unit| {
                analyze_unit(&context, &profile, unit, &limits, &mut workspace, &|| false)
                    .expect("the analysis runs")
            })
            .collect();
        assemble_inventory(
            &context,
            &profile,
            SCOPE,
            completeness,
            membership,
            &analyses,
            &limits,
        )
        .expect("assembled")
    }

    fn text(source: &str) -> String {
        format!("{PRELUDE}{source}\n")
    }

    #[test]
    fn a_scope_reads_as_its_steps_do() {
        let (a, b) = (text("intent('A')"), text("intent('B')"));
        // Supplied out of unit order.
        let units = supplied(&[("b", &b), ("a", &a)]);
        let membership = members(&["a", "b"]);
        assert_eq!(
            run(Completeness::Complete, &membership, &units, &generous()),
            Ok(by_steps(Completeness::Complete, &membership, &units))
        );
    }

    #[test]
    fn a_partial_scope_stays_partial() {
        let a = text("intent('A')");
        let units = supplied(&[("a", &a)]);
        let membership = members(&["a", "b"]);
        let assembled =
            run(Completeness::Partial, &membership, &units, &generous()).expect("assembled");
        assert_eq!(
            assembled,
            by_steps(Completeness::Partial, &membership, &units)
        );
        assert_eq!(
            assembled.inspection_inventory().body().completeness(),
            Completeness::Partial
        );
    }

    #[test]
    fn a_refused_admission_stops_the_run() {
        let a = text("intent('A')");
        assert_eq!(
            run(
                Completeness::Complete,
                &members(&["a", "b"]),
                &supplied(&[("a", &a)]),
                &generous()
            ),
            Err(ProducerFailure::MissingMember {
                unit: crate::test_support::token("b")
            })
        );
    }

    #[test]
    fn a_failed_analysis_stops_the_run() {
        let a = text("intent('A')");
        let mut limits = generous();
        limits.ast_nodes = 1;
        assert_eq!(
            run(
                Completeness::Complete,
                &members(&["a"]),
                &supplied(&[("a", &a)]),
                &limits
            ),
            Err(ProducerFailure::Limit(JsLimitKind::AstNodes))
        );
    }

    #[test]
    fn a_refused_assembly_stops_the_run() {
        // Each unit declares one message, within the bound on its own; the
        // scope declares two.
        let (a, b) = (text("intent('A')"), text("intent('B')"));
        let mut limits = generous();
        limits.authoring.declarations = 1;
        assert_eq!(
            run(
                Completeness::Complete,
                &members(&["a", "b"]),
                &supplied(&[("a", &a), ("b", &b)]),
                &limits
            ),
            Err(ProducerFailure::Authoring(AuthoringFailure::Limit(
                LimitKind::Declarations
            )))
        );
    }
}
