// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Assembling one invocation's units into an `authoring-inventory`.
//!
//! An invocation runs in two layers. [`crate::analyze_unit`] reads one unit
//! and nothing else, so a caller may read units in any order and on any
//! workers it owns. [`crate::assemble_inventory`] then merges what they established
//! in one deterministic step: the result depends on which analyses it is
//! given, never on the order they arrive in or how they were scheduled. This
//! crate starts no thread in either layer.
//!
//! Assembly checks the analyses against the declared scope before it reads a
//! single fact. Each one has to be a member at the revision it read, read
//! under this context and this profile, and handed over once, and a complete
//! scope has to have every member read. A bound on the whole invocation is
//! applied here, where the whole invocation is first seen.
//!
//! The inventory is sealed whatever the outcome, because a blocked or partial
//! inventory is still a faithful record of what was read. What it may be used
//! for is a separate question, answered by type: only a checked result has a
//! checked inventory, and only a complete one is complete checked authoring
//! input.

use intlify_authoring::{
    AuthoringContext, AuthoringLimitKind, Completeness, Diagnostic, InventoryArtifact,
    InventoryBuilder, Outcome, UnitOutcome, UnitResult,
};

use super::failure::ProducerFailure;
use super::record::{
    Analyzed, CoveredStrings, KeptMarkup, KeptStrings, KeptText, UnaskedStrings, UnitRecord,
};
use super::unit::{
    bounded, check_invocation, is_member, missing_member, sorted_by_unit, sorted_members,
    UnitMember,
};
use crate::limits::JsAuthoringLimits;
use crate::profile::JsAuthoringProfile;

/// A checked inventory, and whether it covers its whole declared scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckedInventory<'r> {
    /// Every unit of a complete scope was checked. This is complete checked
    /// authoring input.
    Complete(&'r InventoryArtifact),
    /// Every unit of a partial scope was checked. These are checked facts
    /// about that part only. They never show that a declaration is absent
    /// from the project, so they support no retirement and no complete build.
    Partial(&'r InventoryArtifact),
}

impl<'r> CheckedInventory<'r> {
    /// Borrow the artifact, whichever scope it covers.
    #[must_use]
    pub const fn artifact(self) -> &'r InventoryArtifact {
        match self {
            Self::Complete(artifact) | Self::Partial(artifact) => artifact,
        }
    }

    /// Borrow the artifact only when it is complete checked input.
    #[must_use]
    pub const fn complete(self) -> Option<&'r InventoryArtifact> {
        match self {
            Self::Complete(artifact) => Some(artifact),
            Self::Partial(_) => None,
        }
    }
}

/// What assembling one invocation established.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssembledInventory {
    outcome: Outcome,
    artifact: InventoryArtifact,
    kept: Box<[KeptStrings]>,
    kept_texts: Box<[KeptText]>,
    kept_markup: Box<[KeptMarkup]>,
    unasked: Box<[UnaskedStrings]>,
    covered: Box<[CoveredStrings]>,
    diagnostics: Box<[Diagnostic]>,
    put_off: Box<[Diagnostic]>,
}

impl AssembledInventory {
    /// Return whether every unit was checked.
    #[must_use]
    pub const fn outcome(&self) -> Outcome {
        self.outcome
    }

    /// Return the inventory, when every unit was checked.
    ///
    /// A blocked result returns `None` rather than the inventory it did seal,
    /// so that inventory cannot be consumed as though the scope had been
    /// covered.
    #[must_use]
    pub fn checked_inventory(&self) -> Option<CheckedInventory<'_>> {
        if self.outcome != Outcome::Checked {
            return None;
        }
        Some(match self.artifact.body().completeness() {
            Completeness::Complete => CheckedInventory::Complete(&self.artifact),
            Completeness::Partial => CheckedInventory::Partial(&self.artifact),
        })
    }

    /// Borrow the inventory whatever the outcome.
    ///
    /// It records every unit and the facts each established, and supports
    /// inspection only. A blocked unit's facts are not complete authoring
    /// input.
    #[must_use]
    pub const fn inspection_inventory(&self) -> &InventoryArtifact {
        &self.artifact
    }

    /// Borrow what each annotation of every unit keeps as written, in unit
    /// order.
    #[must_use]
    pub fn kept(&self) -> &[KeptStrings] {
        &self.kept
    }

    /// Borrow the text of each string every unit keeps as written, by an
    /// annotation or in `noIntent()`, in unit order.
    #[must_use]
    pub fn kept_texts(&self) -> &[KeptText] {
        &self.kept_texts
    }

    /// Borrow the texts of each unit's markup that an element marked
    /// `translate="no"` keeps, in unit order: none of a unit without any.
    #[must_use]
    pub fn kept_markup(&self) -> &[KeptMarkup] {
        &self.kept_markup
    }

    /// Borrow the strings of each unit that nothing decides about and that are
    /// not asked about, in unit order: none of a unit without any.
    #[must_use]
    pub fn unasked(&self) -> &[UnaskedStrings] {
        &self.unasked
    }

    /// Borrow the strings of each unit that nothing decides about and that are
    /// in a value the unit reports, in unit order: none of a unit without any.
    #[must_use]
    pub fn covered(&self) -> &[CoveredStrings] {
        &self.covered
    }

    /// Borrow every unit's diagnostics, in reporting order, but for those its
    /// caller puts off.
    #[must_use]
    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }

    /// Borrow every unit's diagnostics that its caller puts off, in reporting
    /// order. They block nothing.
    #[must_use]
    pub fn put_off(&self) -> &[Diagnostic] {
        &self.put_off
    }
}

/// Merge the records of one invocation's analyses into a sealed inventory.
///
/// This is [`crate::assemble_inventory`] for any analysis that keeps a
/// record.
pub(crate) fn assemble<A: Analyzed>(
    context: &dyn AuthoringContext,
    profile: &JsAuthoringProfile,
    scope: &str,
    completeness: Completeness,
    membership: &[UnitMember],
    analyses: &[A],
    limits: &JsAuthoringLimits,
) -> Result<AssembledInventory, ProducerFailure> {
    check_invocation(context, profile)?;
    bounded(membership.len(), analyses.len(), limits)?;
    let members = sorted_members(membership)?;
    let read: Vec<_> = sorted_by_unit(analyses, |analysis| analysis.record().source.unit())?
        .into_iter()
        .map(Analyzed::record)
        .collect();
    for record in &read {
        let source = &record.source;
        let unit = || source.unit().clone();
        if source.owner() != context.owner() {
            return Err(ProducerFailure::ForeignOwner { unit: unit() });
        }
        if !record.read_under(context.basis(), profile) {
            return Err(ProducerFailure::ForeignAnalysis { unit: unit() });
        }
        if !is_member(&members, source) {
            return Err(ProducerFailure::NotAMember { unit: unit() });
        }
    }
    missing_member(completeness, &members, &read, |record| record.source.unit())?;

    // Each unit stayed within these bounds on its own; the invocation is
    // bounded by them as a whole.
    let total = |count: fn(&UnitRecord) -> usize| -> u64 {
        read.iter().map(|record| count(record) as u64).sum()
    };
    let within = |kind, found, most| {
        if found > most {
            return Err(ProducerFailure::ScopeLimit { kind, found });
        }
        Ok(())
    };
    within(
        AuthoringLimitKind::Declarations,
        total(|record| record.facts.declarations().len()),
        limits.authoring.declarations,
    )?;
    within(
        AuthoringLimitKind::Diagnostics,
        total(|record| record.diagnostics.len()),
        limits.authoring.diagnostics,
    )?;

    let mut builder = InventoryBuilder::new(
        context.owner().clone(),
        scope,
        context.basis().clone(),
        completeness,
    )
    .map_err(|_| ProducerFailure::InvalidScope)?;
    let (mut diagnostics, mut put_off) = (Vec::new(), Vec::new());
    let (mut kept, mut kept_texts) = (Vec::new(), Vec::new());
    let (mut kept_markup, mut unasked, mut covered) = (Vec::new(), Vec::new(), Vec::new());
    for record in &read {
        builder.unit(UnitResult::new(record.source.clone(), record.outcome));
        let facts = &record.facts;
        builder.declarations(facts.declarations().iter().cloned());
        for reference in facts.references() {
            builder.reference(reference.clone());
        }
        for exclusion in facts.exclusions() {
            builder.exclusion(exclusion.clone());
        }
        kept.extend(record.kept.strings.iter().cloned());
        kept_texts.extend(record.kept.texts.iter().cloned());
        if !record.kept.translate.is_empty() {
            kept_markup.push(KeptMarkup {
                source: record.source.clone(),
                texts: record.kept.translate.clone(),
            });
        }
        if !record.unasked.is_empty() {
            unasked.push(UnaskedStrings {
                source: record.source.clone(),
                unasked: record.unasked.clone(),
            });
        }
        if !record.covered.is_empty() {
            covered.push(CoveredStrings {
                source: record.source.clone(),
                covered: record.covered.clone(),
            });
        }
        diagnostics.extend(record.diagnostics.iter().cloned());
        put_off.extend(record.put_off.iter().cloned());
    }
    let inventory = builder.finish().map_err(ProducerFailure::Inventory)?;
    let artifact = InventoryArtifact::seal(inventory).map_err(ProducerFailure::Sealing)?;
    diagnostics.sort_by(Diagnostic::reporting_cmp);
    put_off.sort_by(Diagnostic::reporting_cmp);
    let outcome = if read
        .iter()
        .all(|record| record.outcome == UnitOutcome::Checked)
    {
        Outcome::Checked
    } else {
        Outcome::Blocked
    };
    Ok(AssembledInventory {
        outcome,
        artifact,
        kept: kept.into_boxed_slice(),
        kept_texts: kept_texts.into_boxed_slice(),
        kept_markup: kept_markup.into_boxed_slice(),
        unasked: unasked.into_boxed_slice(),
        covered: covered.into_boxed_slice(),
        diagnostics: diagnostics.into_boxed_slice(),
        put_off: put_off.into_boxed_slice(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::limits::tests::generous;
    use crate::test_support::{context, profile};

    fn empty(completeness: Completeness) -> AssembledInventory {
        assemble::<UnitRecord>(
            &context(),
            &profile(),
            "empty",
            completeness,
            &[],
            &[],
            &generous(),
        )
        .expect("assembled")
    }

    #[test]
    fn an_empty_complete_scope_is_complete_checked_input() {
        // A scope that declares no unit is covered by reading none.
        let assembled = empty(Completeness::Complete);
        assert_eq!(assembled.outcome(), Outcome::Checked);
        assert!(assembled.diagnostics().is_empty());
        let artifact = assembled.inspection_inventory();
        assert!(artifact.body().units().is_empty());
        assert!(artifact.body().is_complete_checked());
        let checked = assembled.checked_inventory().expect("checked");
        assert_eq!(checked, CheckedInventory::Complete(artifact));
        assert_eq!(checked.artifact(), artifact);
        assert_eq!(checked.complete(), Some(artifact));
    }

    #[test]
    fn a_partial_checked_inventory_is_never_complete_input() {
        let assembled = empty(Completeness::Partial);
        let artifact = assembled.inspection_inventory();
        let checked = assembled.checked_inventory().expect("checked");
        assert_eq!(checked, CheckedInventory::Partial(artifact));
        assert_eq!(checked.artifact(), artifact);
        assert_eq!(checked.complete(), None);
        assert!(!artifact.body().is_complete_checked());
    }

    #[test]
    fn an_invocation_this_producer_cannot_run_is_refused_first() {
        // The same checks as admission, so analyses cannot be assembled under
        // a profile the context does not pin.
        let profile = profile().with_dom_globals([crate::profile::DomGlobal::Document]);
        let bare = intlify_authoring::test_context::TestContext::builder(
            crate::test_support::owner(),
            intlify_authoring::SurfaceVocabulary::new(["checkout"]).unwrap(),
        )
        .authoring_profile(profile.identity().clone())
        .build()
        .unwrap();
        assert_eq!(
            assemble::<UnitRecord>(
                &bare,
                &profile,
                "empty",
                Completeness::Complete,
                &[],
                &[],
                &generous(),
            ),
            Err(ProducerFailure::UsageProfileMismatch)
        );
    }
}
