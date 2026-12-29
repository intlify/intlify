// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Steps 3 to 7 of 016's procedure: what the inputs establish for every
//! current declaration and for every entry whose declaration is gone.
//!
//! The steps run in 016's order. Explicit decisions bound to this base and
//! inventory come first. An active entry that still holds its exact
//! declaration keeps it. An entry whose declaration is gone continues only
//! where exactly one account carries it onto exactly one current
//! declaration that nothing else claims, intact or by the place rule, and is
//! gone only where the evidence shows that. A declaration left over is new
//! only where the evidence shows that and no old declaration a replacement
//! here met is left without a continuation. One update that removes a
//! declaration and adds one that means the same shows neither. Everything
//! else is reported with the reason it is not shown; the planner never picks
//! an identity to fill a gap.
//!
//! Step 4, what the base keeps without any choice, is a part of its own:
//! read-only compilation resolves declarations by that step alone.

use std::collections::BTreeSet;

use intlify_authoring::{
    AuthoringArtifactReference, AuthoringInventory, Completeness, IntentProjection,
    MessageIntentId, Occurrence, SourceSnapshot, UnitName,
};

use super::diagnostic::{conflict, update_required};
use super::explicit::ExplicitDecision;
use super::outcome::{Conflict, DeclarationClass, EntryClass};
use crate::continuity::{
    fate, inserted, meeting, projection_of, replaced_target, same_meaning, texts_meeting, BasisGap,
    Claims, Evidence, Falls, RangeFate, ReplayGap,
};
use crate::registry::{
    check_base_state, AdmittedRegistry, EntryState, IdentityDecision, RegistryEntry, SourceEdit,
    TransitionFailure,
};
use crate::workspace::IdentityWorkspace;

/// Find a declaration of the inventory, exactly.
pub(crate) fn position(current: &AuthoringInventory, occurrence: &Occurrence) -> Option<usize> {
    let declarations = current.declarations();
    // The canonical order leaves out a snapshot's declared length, so the
    // neighbour a search finds has to be compared in full.
    declarations
        .binary_search_by(|facts| facts.occurrence().canonical_cmp(occurrence))
        .ok()
        .filter(|index| declarations[*index].occurrence() == occurrence)
}

/// One entry an edit carries onto the current declaration at a position.
pub(crate) type Carried<'a> = (&'a RegistryEntry, &'a SourceEdit, usize);

/// Step 4: the associations the base keeps without any choice.
///
/// An active entry that still holds its exact declaration keeps it. One
/// whose declaration is gone continues only where exactly one account
/// carries it onto exactly one current declaration that nothing else
/// claims.
pub(crate) struct Associations<'a> {
    pub(crate) base: &'a AdmittedRegistry,
    pub(crate) current: &'a AuthoringInventory,
    pub(crate) evidence: &'a Evidence<'a>,
    pub(crate) claims: &'a Claims,
    /// The inventory the base was planned from, which holds what each
    /// active entry's declaration meant; absent for a genesis.
    pub(crate) prior: Option<&'a AuthoringInventory>,
}

impl<'a> Associations<'a> {
    /// Unchanged associations: an active entry that still holds its exact
    /// declaration keeps it, unless an explicit decision moves it.
    ///
    /// Returns the active entries whose declarations are gone.
    pub(crate) fn retained(
        &self,
        moved: &BTreeSet<&MessageIntentId>,
        workspace: &mut IdentityWorkspace,
    ) -> Vec<&'a RegistryEntry> {
        let mut gone = Vec::new();
        for entry in self.base.snapshot().entries() {
            if entry.state() != EntryState::Active || moved.contains(entry.intent_id()) {
                continue;
            }
            match position(self.current, entry.declaration()) {
                Some(index) => {
                    // An explicit decision competing for it was refused above.
                    if workspace.classes[index].is_none() {
                        workspace.classes[index] =
                            Some(DeclarationClass::Retained(entry.intent_id().clone()));
                    }
                }
                None => gone.push(entry),
            }
        }
        gone
    }

    /// Read the one account of where an entry's declaration went.
    pub(crate) fn account(&self, entry: &'a RegistryEntry) -> Account<'a> {
        let declaration = entry.declaration();
        let source = declaration.source();
        // A partial view that leaves the unit out cannot tell.
        if self.current.completeness() == Completeness::Partial && !self.covers(source.unit()) {
            return Account::Unseen;
        }
        let edits = self.evidence.from(source);
        let held = self.evidence.holds(source);
        match (edits.as_slice(), held) {
            // No edit and a vanished unit: the unit's membership decides.
            ([], false) => Account::Gone(None),
            // The unit did not change, yet the declaration is not declared.
            ([], true) => Account::Unshown(BasisGap::AbsenceUnproven),
            ([(_, Err(gap))], false) => Account::Unshown(match gap {
                ReplayGap::SourceUnavailable => BasisGap::SourceUnavailable,
                ReplayGap::Mismatch => BasisGap::ReplayMismatch,
            }),
            ([(edit, Ok(()))], false) => match (edit.after(), fate(edit, declaration.range())) {
                (None, _) => Account::Gone(Some(*edit)),
                (Some(after), RangeFate::Touched) => {
                    self.held(edit, after, declaration, BasisGap::EditAtBoundary)
                }
                (Some(after), RangeFate::Moved(range)) => {
                    let itself = Occurrence::new(after.clone(), range, declaration.role())
                        .ok()
                        .and_then(|itself| position(self.current, &itself));
                    match itself {
                        Some(index) => Account::Carried(edit, index),
                        // Its bytes declare it no more, so it may only have
                        // become what is declared on them.
                        None => Account::Replaced(
                            edit,
                            meeting(self.current, after, range),
                            BasisGap::MappedElsewhere,
                        ),
                    }
                }
                // Text at an end could be the declaration's, so only the one
                // on its unchanged bytes that means the same continues it.
                (Some(after), RangeFate::Bordered(range)) => {
                    match Occurrence::new(after.clone(), range, declaration.role())
                        .ok()
                        .and_then(|target| position(self.current, &target))
                        .filter(|index| self.means_the_same(declaration, *index))
                    {
                        Some(index) => Account::Carried(edit, index),
                        None => self.held(edit, after, declaration, BasisGap::EditAtBoundary),
                    }
                }
                (Some(after), RangeFate::Replaced { replaced, text }) => match replaced_target(
                    self.base,
                    self.current,
                    declaration,
                    after,
                    replaced,
                    text,
                ) {
                    Some(index) if self.means_the_same(declaration, index) => {
                        Account::Carried(edit, index)
                    }
                    _ => self.held(edit, after, declaration, BasisGap::DeclarationReplaced),
                },
            },
            // Two accounts of one snapshot: a copy or a conflict.
            _ => Account::Unshown(BasisGap::Ambiguous),
        }
    }

    /// The account of a declaration the edit's replacements meet but do not
    /// carry: the current declarations their text holds or meets, any of
    /// which it may have become, reported with `gap` while one is open. With
    /// none, it is gone.
    fn held(
        &self,
        edit: &'a SourceEdit,
        after: &SourceSnapshot,
        declaration: &Occurrence,
        gap: BasisGap,
    ) -> Account<'a> {
        let mut held: Vec<usize> = texts_meeting(edit, declaration.range())
            .into_iter()
            .flat_map(|text| meeting(self.current, after, text))
            .collect();
        held.sort_unstable();
        held.dedup();
        Account::Replaced(edit, held, gap)
    }

    /// Return whether an old declaration and the current declaration at a
    /// position mean the same.
    fn means_the_same(&self, declaration: &Occurrence, index: usize) -> bool {
        let to = self.current.declarations()[index].occurrence();
        same_meaning(self.prior, declaration, self.current, to)
    }

    /// Return whether the inventory covers a unit.
    fn covers(&self, unit: &UnitName) -> bool {
        self.current
            .units()
            .binary_search_by(|covered| covered.source().unit().cmp(unit))
            .is_ok()
    }

    /// Continued associations: an entry continues only onto a declaration
    /// nothing else claims. No other entry stays there or is carried there,
    /// and no explicit decision gave it an identity.
    ///
    /// Returns the entries that continue; every other one is reported as a
    /// competing claim on its declaration.
    pub(crate) fn compete(
        &self,
        proposed: Vec<Carried<'a>>,
        workspace: &mut IdentityWorkspace,
    ) -> Vec<Carried<'a>> {
        let mut continued = Vec::new();
        for (entry, edit, index) in proposed {
            let target = self.current.declarations()[index].occurrence();
            let rivals: Vec<&MessageIntentId> = self
                .claims
                .on(target)
                .filter(|id| *id != entry.intent_id())
                .collect();
            if rivals.is_empty() && workspace.classes[index].is_none() {
                workspace.classes[index] =
                    Some(DeclarationClass::Continued(entry.intent_id().clone()));
                workspace.entries.push((
                    entry.intent_id().clone(),
                    EntryClass::Continued(target.clone()),
                ));
                continued.push((entry, edit, index));
                continue;
            }
            workspace.entries.push((
                entry.intent_id().clone(),
                EntryClass::Conflict(Conflict::CompetingClaim),
            ));
            workspace.classes[index] = Some(DeclarationClass::Conflict(Conflict::CompetingClaim));
            let related = self
                .claims
                .on(target)
                .filter_map(|id| self.base.snapshot().entry(id))
                .map(|claimant| claimant.declaration().clone())
                .collect();
            workspace
                .diagnostics
                .push(conflict(target.clone(), Conflict::CompetingClaim, related));
        }
        continued
    }
}

/// One reconciliation's view of the base, the inventory and the evidence:
/// step 4's associations, and what the choices and proofs of the other
/// steps add to them.
pub(super) struct Planner<'p> {
    pub(super) associations: Associations<'p>,
    /// The old declarations each current declaration meets a replacement
    /// of.
    pub(super) falls: &'p Falls,
    pub(super) inventory: AuthoringArtifactReference,
    pub(super) membership: &'p [UnitName],
    /// Whether newness and absence may be shown without a choice.
    pub(super) automatic: Result<(), BasisGap>,
}

impl<'p> Planner<'p> {
    /// Step 3: keep the explicit decisions that fit this base and inventory,
    /// and report the rest as conflicts.
    ///
    /// Returns the decisions that fit and the IDs whose entries they move.
    pub(super) fn explicit(
        &self,
        decisions: &'p [ExplicitDecision],
        workspace: &mut IdentityWorkspace,
    ) -> (Vec<&'p IdentityDecision>, BTreeSet<&'p MessageIntentId>) {
        let current = self.associations.current;
        let mut alone: Vec<&'p IdentityDecision> = Vec::new();
        for explicit in decisions {
            let decision = explicit.decision();
            // Every explicit action gives a declaration an identity.
            let to = decision.to().expect("an explicit decision has a target");
            match self
                .fit(explicit)
                .and_then(|()| position(current, to).ok_or(Conflict::BaseMismatch))
            {
                Ok(_) => alone.push(decision),
                Err(kind) => self.refuse(decision, kind, workspace),
            }
        }

        // One decision per ID and one per declaration: two explicit
        // decisions that agree on either compete.
        let competing = |candidate: &IdentityDecision| {
            alone
                .iter()
                .filter(|other| {
                    other.intent_id() == candidate.intent_id() || other.to() == candidate.to()
                })
                .count()
                > 1
        };
        let (fitting, competing): (Vec<&IdentityDecision>, Vec<&IdentityDecision>) = alone
            .iter()
            .copied()
            .partition(|decision| !competing(decision));
        for decision in competing {
            self.refuse(decision, Conflict::CompetingClaim, workspace);
        }

        // An entry an explicit decision continues or restores leaves its
        // declaration. A declaration an entry keeps is not free for
        // another identity.
        let moved: BTreeSet<&MessageIntentId> = fitting
            .iter()
            .filter(|decision| !matches!(decision, IdentityDecision::Allocate(_)))
            .map(|decision| decision.intent_id())
            .collect();
        let mut accepted = Vec::new();
        for decision in fitting {
            let to = decision.to().expect("an explicit decision has a target");
            // An entry the same decision moves, or another one does, frees
            // the declaration it held.
            let taken = self
                .associations
                .base
                .active_entry(to)
                .is_some_and(|holder| !moved.contains(holder.intent_id()));
            if taken {
                self.refuse(decision, Conflict::CompetingClaim, workspace);
                continue;
            }
            let index = position(current, to).expect("checked above");
            workspace.classes[index] =
                Some(DeclarationClass::Explicit(decision.intent_id().clone()));
            accepted.push(decision);
        }
        let moved = accepted
            .iter()
            .filter(|decision| !matches!(decision, IdentityDecision::Allocate(_)))
            .map(|decision| decision.intent_id())
            .collect();
        (accepted, moved)
    }

    /// Check one explicit decision against the inputs it names and the base
    /// entry it acts on.
    fn fit(&self, explicit: &ExplicitDecision) -> Result<(), Conflict> {
        let base = self.associations.base;
        let snapshot = base.snapshot();
        let decision = explicit.decision();
        if explicit.base() != &base.reference() || explicit.inventory() != &self.inventory {
            return Err(Conflict::BaseMismatch);
        }
        if decision.intent_id().owner() != snapshot.owner() {
            return Err(Conflict::ForeignOwner);
        }
        check_base_state(decision, snapshot, self.associations.current).map_err(|failure| {
            match failure {
                TransitionFailure::AlreadyAllocated => Conflict::Collision,
                TransitionFailure::NotActive
                    if snapshot
                        .entry(decision.intent_id())
                        .is_some_and(|entry| entry.state() == EntryState::Retired) =>
                {
                    Conflict::RetiredReuse
                }
                _ => Conflict::BaseMismatch,
            }
        })
    }

    /// Report one explicit decision that cannot be applied.
    fn refuse(
        &self,
        decision: &IdentityDecision,
        kind: Conflict,
        workspace: &mut IdentityWorkspace,
    ) {
        let to = decision.to().expect("an explicit decision has a target");
        if let Some(index) = position(self.associations.current, to) {
            workspace.classes[index] = Some(DeclarationClass::Conflict(kind));
        }
        workspace.diagnostics.push(conflict(
            to.clone(),
            kind,
            decision.from().cloned().into_iter().collect(),
        ));
    }

    /// Steps 4 and 7 for the entries whose declarations are gone: carried
    /// onto exactly one current declaration, shown to be gone, kept unseen
    /// by a partial inventory, or not shown.
    pub(super) fn carried(
        &self,
        gone: Vec<&'p RegistryEntry>,
        workspace: &mut IdentityWorkspace,
    ) -> (Vec<Carried<'p>>, Vec<&'p RegistryEntry>) {
        let mut proposed = Vec::new();
        let mut replaced = Vec::new();
        let mut absent = Vec::new();
        for entry in gone {
            let class = match self.associations.account(entry) {
                Account::Carried(edit, index) => {
                    proposed.push((entry, edit, index));
                    continue;
                }
                Account::Replaced(edit, held, gap) => {
                    replaced.push((entry, edit, held, gap));
                    continue;
                }
                Account::Unseen => EntryClass::Kept,
                Account::Gone(edit) => self.absence(entry, edit),
                Account::Unshown(gap) => EntryClass::Unresolved(gap),
            };
            settle(entry, class, vec![], &mut absent, workspace);
        }
        let continued = self.associations.compete(proposed, workspace);
        // A declaration the text holds may be what the entry became, unless
        // another entry's continuation or an explicit decision gives it its
        // identity. With none left, the entry is nowhere else.
        let current = self.associations.current;
        for (entry, edit, held, gap) in replaced {
            let open: Vec<Occurrence> = held
                .iter()
                .filter(|index| {
                    !matches!(
                        workspace.classes[**index],
                        Some(DeclarationClass::Continued(_) | DeclarationClass::Explicit(_))
                    )
                })
                .map(|index| current.declarations()[*index].occurrence().clone())
                .collect();
            let class = if open.is_empty() {
                self.absence(entry, Some(edit))
            } else {
                EntryClass::Unresolved(gap)
            };
            settle(entry, class, open, &mut absent, workspace);
        }
        (continued, absent)
    }

    /// Step 7: whether an entry the account says is gone is shown to be.
    fn absence(&self, entry: &RegistryEntry, edit: Option<&SourceEdit>) -> EntryClass {
        if self.associations.current.completeness() == Completeness::Partial {
            return EntryClass::Kept;
        }
        if let Err(gap) = self.automatic {
            return EntryClass::Unresolved(gap);
        }
        let member = self
            .membership
            .contains(entry.declaration().source().unit());
        // Without an edit only the unit's departure shows it is gone, and a
        // removal has to agree with the membership.
        let removal = edit.is_none_or(|edit| edit.after().is_none());
        if removal && member {
            return EntryClass::Unresolved(BasisGap::AbsenceUnproven);
        }
        EntryClass::Absent
    }

    /// Step 5: whether each declaration nothing else gave an identity is
    /// shown to be new.
    ///
    /// `settled` holds the entries continued or moved by a decision: an old
    /// declaration a replacement here met is a contender for this one only
    /// while nothing settled it.
    pub(super) fn remaining(
        &self,
        settled: &BTreeSet<&MessageIntentId>,
        workspace: &mut IdentityWorkspace,
    ) {
        let Associations {
            base,
            current,
            claims,
            ..
        } = self.associations;
        let snapshot = base.snapshot();
        for (index, facts) in current.declarations().iter().enumerate() {
            if workspace.classes[index].is_some() {
                continue;
            }
            let declaration = facts.occurrence();
            let claimants: Vec<&RegistryEntry> = claims
                .on(declaration)
                .filter_map(|id| snapshot.entry(id))
                .collect();
            let contenders: Vec<&RegistryEntry> = self
                .falls
                .on(index)
                .filter(|id| !settled.contains(id))
                .filter(|id| claimants.iter().all(|claimant| claimant.intent_id() != *id))
                .filter_map(|id| snapshot.entry(id))
                .collect();
            let class = if let Err(gap) = self.automatic {
                DeclarationClass::Unresolved(gap)
            } else if snapshot.entries().is_empty() {
                // A base with no history has nothing to continue.
                DeclarationClass::New
            } else if claimants.is_empty() && contenders.is_empty() && self.inserted(declaration) {
                DeclarationClass::New
            } else {
                DeclarationClass::Unresolved(BasisGap::NewUnproven)
            };
            let related: Vec<Occurrence> = claimants
                .iter()
                .chain(&contenders)
                .map(|claimant| claimant.declaration().clone())
                .collect();
            if let DeclarationClass::Unresolved(gap) = class {
                workspace
                    .diagnostics
                    .push(update_required(declaration.clone(), gap, related));
            }
            workspace.classes[index] = Some(class);
        }
    }

    /// Steps 5 and 7 together: one update that removes a declaration and
    /// adds one that means the same shows neither new nor gone, as the
    /// message may have moved. The declarations it adds are those no decision
    /// gives an identity: new ones, and ones replacement evidence already
    /// keeps from being shown new, which keep that reason too. Each gone
    /// entry and added declaration of such a pair is reported naming the
    /// other side of its group.
    ///
    /// Returns the entries that stay gone.
    pub(super) fn moves(
        &self,
        absent: Vec<&'p RegistryEntry>,
        workspace: &mut IdentityWorkspace,
    ) -> Vec<&'p RegistryEntry> {
        let current = self.associations.current;
        let Some(prior) = self.associations.prior else {
            return absent;
        };
        // One group per meaning, built once, so no pair is looked for twice.
        let mut groups: Vec<(&IntentProjection, Vec<&'p RegistryEntry>, Vec<usize>)> = Vec::new();
        let mut gone = Vec::with_capacity(absent.len());
        for entry in absent {
            let Some(projection) = projection_of(prior, entry.declaration()) else {
                gone.push(entry);
                continue;
            };
            match groups.iter_mut().find(|(known, ..)| *known == projection) {
                Some((_, entries, _)) => entries.push(entry),
                None => groups.push((projection, vec![entry], Vec::new())),
            }
        }
        for (index, facts) in current.declarations().iter().enumerate() {
            let open = matches!(
                workspace.classes[index],
                Some(DeclarationClass::New | DeclarationClass::Unresolved(BasisGap::NewUnproven))
            );
            if !open {
                continue;
            }
            if let Some((_, _, added)) = groups
                .iter_mut()
                .find(|(known, ..)| *known == facts.projection())
            {
                added.push(index);
            }
        }
        for (_, entries, added) in groups {
            if added.is_empty() {
                gone.extend(entries);
                continue;
            }
            let removed: Vec<Occurrence> = entries
                .iter()
                .map(|entry| entry.declaration().clone())
                .collect();
            let arrived: Vec<Occurrence> = added
                .iter()
                .map(|index| current.declarations()[*index].occurrence().clone())
                .collect();
            for entry in &entries {
                if let Some((_, class)) = workspace
                    .entries
                    .iter_mut()
                    .find(|(id, _)| id == entry.intent_id())
                {
                    *class = EntryClass::Unresolved(BasisGap::Moved);
                }
                workspace.diagnostics.push(update_required(
                    entry.declaration().clone(),
                    BasisGap::Moved,
                    arrived.clone(),
                ));
            }
            for (index, declaration) in added.iter().zip(arrived) {
                if workspace.classes[*index] == Some(DeclarationClass::New) {
                    workspace.classes[*index] = Some(DeclarationClass::Unresolved(BasisGap::Moved));
                }
                workspace.diagnostics.push(update_required(
                    declaration,
                    BasisGap::Moved,
                    removed.clone(),
                ));
            }
        }
        gone
    }

    /// Return whether an edit that ends at the declaration's own snapshot
    /// inserted all of its text.
    fn inserted(&self, declaration: &Occurrence) -> bool {
        self.associations
            .evidence
            .edits()
            .iter()
            .any(|(edit, replayed)| {
                replayed.is_ok()
                    && edit.after() == Some(declaration.source())
                    && inserted(edit, declaration.range())
            })
    }
}

/// Record one gone entry's class, and report it when it is not shown, with
/// the current declarations it may have become.
fn settle<'p>(
    entry: &'p RegistryEntry,
    class: EntryClass,
    related: Vec<Occurrence>,
    absent: &mut Vec<&'p RegistryEntry>,
    workspace: &mut IdentityWorkspace,
) {
    match &class {
        EntryClass::Absent => absent.push(entry),
        EntryClass::Unresolved(gap) => {
            workspace
                .diagnostics
                .push(update_required(entry.declaration().clone(), *gap, related));
        }
        _ => {}
    }
    workspace.entries.push((entry.intent_id().clone(), class));
}

/// What the evidence says became of one entry's declaration.
pub(crate) enum Account<'a> {
    /// One edit carries it onto the declaration at this position.
    Carried(&'a SourceEdit, usize),
    /// It may be gone: its unit left with no edit, or one edit removed the
    /// whole unit.
    Gone(Option<&'a SourceEdit>),
    /// One edit's replacements met it, carried it nowhere, and put text that
    /// holds or meets the current declarations at these positions, or the
    /// edit carried its bytes to where these are declared on them: it may
    /// have become any of them that takes no identity otherwise, and is gone
    /// where there is none, as where its line was removed or commented out.
    /// The gap says how the replacements met it, or that its bytes went
    /// elsewhere.
    Replaced(&'a SourceEdit, Vec<usize>, BasisGap),
    /// A partial inventory leaves its unit out, so nothing shows where it
    /// went.
    Unseen,
    /// Nothing shows where it went.
    Unshown(BasisGap),
}

#[cfg(test)]
mod tests {
    use intlify_authoring::{
        AdmittedInventory, ByteRange, Diagnostic, OccurrenceRole, OwnerIdentity, OwnerKind,
    };

    use super::*;
    use crate::continuity::{automatic, ContinuityInputs, PreviousUpdate, RetainedSources};
    use crate::registry::fixtures::{
        applied, declaration, genesis, id, inventory_of, inventory_with_role, owner, sealed,
        sources, Base, Chain, Unit,
    };
    use crate::registry::{
        AllocationBasis, ContinuationBasis, ExplicitBasis, IntentRegistryUpdate, Replacement,
    };

    const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    const C: &str = "cccccccccccccccccccccccccccccccc";

    /// What the planner found: each declaration's class, each gone entry's
    /// class, and each diagnostic's detail and related count, in reporting
    /// order.
    #[derive(Debug)]
    struct Found {
        classes: Vec<DeclarationClass>,
        entries: Vec<(MessageIntentId, EntryClass)>,
        details: Vec<(&'static str, usize)>,
    }

    struct Scene<'s> {
        base: &'s AdmittedRegistry,
        previous: Option<PreviousUpdate<'s>>,
        current: &'s AdmittedInventory,
        sources: &'s RetainedSources<'s>,
        edits: &'s [SourceEdit],
        membership: &'s [&'s str],
        explicit: &'s [ExplicitDecision],
    }

    /// Run steps 3 to 5 the way reconciliation runs them.
    fn found(scene: &Scene<'_>) -> Found {
        let membership: Vec<UnitName> = scene
            .membership
            .iter()
            .map(|unit| UnitName::new(unit).unwrap())
            .collect();
        let current = scene.current.inventory();
        let inputs = ContinuityInputs {
            sources: scene.sources,
            edits: scene.edits,
            membership: &membership,
            previous: scene.previous,
        };
        let evidence = Evidence::gather(&[], scene.edits, scene.sources, current);
        let claims = evidence.claims(scene.base);
        let falls = evidence.falls(scene.base);
        let planner = Planner {
            associations: Associations {
                base: scene.base,
                current,
                evidence: &evidence,
                claims: &claims,
                prior: scene
                    .previous
                    .map(|previous| previous.inventory.inventory()),
            },
            falls: &falls,
            inventory: scene.current.reference(),
            membership: &membership,
            automatic: automatic(scene.base, current, &inputs),
        };
        let mut workspace = IdentityWorkspace::new();
        workspace.classes.resize(current.declarations().len(), None);
        let (_, moved) = planner.explicit(scene.explicit, &mut workspace);
        let gone = planner.associations.retained(&moved, &mut workspace);
        let (continued, absent) = planner.carried(gone, &mut workspace);
        let settled: BTreeSet<&MessageIntentId> = moved
            .iter()
            .copied()
            .chain(continued.iter().map(|(entry, _, _)| entry.intent_id()))
            .collect();
        planner.remaining(&settled, &mut workspace);
        planner.moves(absent, &mut workspace);
        workspace.diagnostics.sort_by(Diagnostic::reporting_cmp);
        workspace
            .entries
            .sort_by(|left, right| left.0.cmp(&right.0));
        Found {
            classes: workspace.classes.into_iter().map(Option::unwrap).collect(),
            entries: workspace.entries,
            details: workspace
                .diagnostics
                .iter()
                .map(|diagnostic| {
                    (
                        diagnostic.detail().unwrap().as_str(),
                        diagnostic.related().len(),
                    )
                })
                .collect(),
        }
    }

    fn retained<'u>(units: &[&'u Unit]) -> RetainedSources<'u> {
        RetainedSources::new(
            units
                .iter()
                .map(|unit| (unit.snapshot(), unit.text.as_bytes())),
        )
        .unwrap()
    }

    /// An edit that leaves the bytes as they were, from one unit to another.
    fn renamed(before: &Unit, after: &Unit) -> SourceEdit {
        SourceEdit::new(Some(before.snapshot()), Some(after.snapshot()), vec![])
    }

    fn at(start: u64, end: u64) -> ByteRange {
        ByteRange::new(start, end).unwrap()
    }

    fn unshown(gap: BasisGap) -> EntryClass {
        EntryClass::Unresolved(gap)
    }

    fn reason() -> ExplicitBasis {
        ExplicitBasis::new("Chosen by hand.").unwrap()
    }

    #[test]
    fn an_entry_whose_declaration_is_still_there_keeps_it() {
        let app = Unit::new("app.js", "1", "intent('Save')\n");
        let base = Base::of(&[&app], &[A]);
        let found = found(&Scene {
            base: &base.registry,
            previous: Some(base.previous()),
            current: &base.inventory,
            sources: &retained(&[&app]),
            edits: &[],
            membership: &["app.js"],
            explicit: &[],
        });
        assert_eq!(found.classes, [DeclarationClass::Retained(id(A))]);
        assert!(found.entries.is_empty());
        assert!(found.details.is_empty());
    }

    #[test]
    fn one_edit_carries_an_entry_onto_one_declaration() {
        let first = Unit::new("app.js", "1", "intent('Save')\n");
        let base = Base::of(&[&first], &[A]);
        let second = Unit::new("app.js", "2", "// actions\nintent('Save')\n");
        let current = inventory_of(&[&second], Completeness::Complete);
        let edit = SourceEdit::new(
            Some(first.snapshot()),
            Some(second.snapshot()),
            vec![Replacement::new(at(0, 0), "// actions\n")],
        );
        let found = found(&Scene {
            base: &base.registry,
            previous: Some(base.previous()),
            current: &current,
            sources: &retained(&[&first, &second]),
            edits: &[edit],
            membership: &["app.js"],
            explicit: &[],
        });
        assert_eq!(found.classes, [DeclarationClass::Continued(id(A))]);
        assert_eq!(
            found.entries,
            [(
                id(A),
                EntryClass::Continued(declaration(&current, &second, 0))
            )]
        );
        assert!(found.details.is_empty());
    }

    #[test]
    fn what_no_edit_accounts_for_is_neither_continued_nor_new() {
        let first = Unit::new("app.js", "1", "intent('Save')\n");
        let base = Base::of(&[&first], &[A]);
        let second = Unit::new("app.js", "2", "intent('Store')\n");
        let current = inventory_of(&[&second], Completeness::Complete);
        let found = found(&Scene {
            base: &base.registry,
            previous: Some(base.previous()),
            current: &current,
            sources: &retained(&[&first, &second]),
            edits: &[],
            membership: &["app.js"],
            explicit: &[],
        });
        assert_eq!(
            found.classes,
            [DeclarationClass::Unresolved(BasisGap::NewUnproven)]
        );
        assert_eq!(found.entries, [(id(A), unshown(BasisGap::AbsenceUnproven))]);
        assert_eq!(
            found.details,
            [
                ("identity-continuity-missing", 0),
                ("identity-new-unproven", 0)
            ]
        );
    }

    #[test]
    fn an_edit_that_is_not_evidence_shows_nothing() {
        let first = Unit::new("app.js", "1", "intent('Save')\n");
        let base = Base::of(&[&first], &[A]);
        let check = |second: &Unit, edit: SourceEdit, sources: &RetainedSources<'_>| {
            let current = inventory_of(&[second], Completeness::Complete);
            found(&Scene {
                base: &base.registry,
                previous: Some(base.previous()),
                current: &current,
                sources,
                edits: &[edit],
                membership: &["app.js"],
                explicit: &[],
            })
            .entries
        };
        // The closing quote is rewritten with a letter before it: the edit
        // crosses the literal's end, and 'Saves' may be what it became.
        let crossed = Unit::new("app.js", "2", "intent('Saves')\n");
        let across = SourceEdit::new(
            Some(first.snapshot()),
            Some(crossed.snapshot()),
            vec![Replacement::new(at(12, 14), "s')")],
        );
        assert_eq!(
            check(&crossed, across.clone(), &retained(&[&first, &crossed])),
            [(id(A), unshown(BasisGap::EditAtBoundary))]
        );
        // Without the after bytes the edit cannot be replayed.
        assert_eq!(
            check(&crossed, across, &retained(&[&first])),
            [(id(A), unshown(BasisGap::SourceUnavailable))]
        );
        // A line break goes in right before the opening quote, and the unit
        // declares nothing there any more: the literal is gone as a
        // declaration, though its bytes stay.
        let broken = Unit::new("app.js", "2", "intent(\n'Save')\n");
        let touching = SourceEdit::new(
            Some(first.snapshot()),
            Some(broken.snapshot()),
            vec![Replacement::new(at(7, 7), "\n")],
        );
        assert_eq!(
            check(&broken, touching, &retained(&[&first, &broken])),
            [(id(A), EntryClass::Absent)]
        );
        // An edit whose replacement does not give the after bytes.
        let worded = Unit::new("app.js", "2", "intent('Saved')\n");
        let wrong = SourceEdit::new(
            Some(first.snapshot()),
            Some(worded.snapshot()),
            vec![Replacement::new(at(12, 12), "x")],
        );
        assert_eq!(
            check(&worded, wrong, &retained(&[&first, &worded])),
            [(id(A), unshown(BasisGap::ReplayMismatch))]
        );
    }

    #[test]
    fn a_range_carried_onto_no_declaration_is_carried_elsewhere() {
        // The bytes did not change, but the declaration is now read as a UI
        // literal: the carried range lands on no intent literal.
        let first = Unit::new("app.js", "1", "intent('Save')\n");
        let base = Base::of(&[&first], &[A]);
        let second = Unit::new("app.js", "2", "intent('Save')\n");
        let current = inventory_with_role(
            &[&second],
            Completeness::Complete,
            OccurrenceRole::UiLiteral,
        );
        let found = found(&Scene {
            base: &base.registry,
            previous: Some(base.previous()),
            current: &current,
            sources: &retained(&[&first, &second]),
            edits: &[renamed(&first, &second)],
            membership: &["app.js"],
            explicit: &[],
        });
        assert_eq!(found.entries, [(id(A), unshown(BasisGap::MappedElsewhere))]);
    }

    /// The choice that `to` of `current` is a new message, with `value` as its
    /// ID.
    fn chosen_new(
        base: &Base,
        current: &AdmittedInventory,
        to: Occurrence,
        value: &str,
    ) -> ExplicitDecision {
        ExplicitDecision::new(
            base.registry.reference(),
            current.reference(),
            IdentityDecision::allocation(id(value), to, AllocationBasis::Explicit(reason())),
        )
        .unwrap()
    }

    #[test]
    fn a_literal_written_as_two_is_gone_once_each_has_its_identity() {
        // The edit only changes the inside of the literal, so it carries it
        // to where two others are now.
        let first = Unit::new("app.js", "1", "intent('One. Two.')\n");
        let base = Base::of(&[&first], &[A]);
        let second = Unit::new("app.js", "2", "intent('One.'), intent('Two.')\n");
        let current = inventory_of(&[&second], Completeness::Complete);
        let after = |chosen: &[(usize, &str)]| {
            let explicit: Vec<ExplicitDecision> = chosen
                .iter()
                .map(|(index, value)| {
                    chosen_new(
                        &base,
                        &current,
                        declaration(&current, &second, *index),
                        value,
                    )
                })
                .collect();
            edited(
                &base,
                &first,
                &second,
                &[(12, 13, "'), intent('")],
                &explicit,
            )
        };
        let open = DeclarationClass::Unresolved(BasisGap::NewUnproven);
        let elsewhere = [(id(A), unshown(BasisGap::MappedElsewhere))];

        let untold = after(&[]);
        assert_eq!(untold.classes, [open.clone(), open.clone()]);
        assert_eq!(untold.entries, elsewhere);
        let half = after(&[(0, B)]);
        assert_eq!(half.classes, [DeclarationClass::Explicit(id(B)), open]);
        assert_eq!(half.entries, elsewhere);
        let told = after(&[(0, B), (1, C)]);
        assert_eq!(
            told.classes,
            [
                DeclarationClass::Explicit(id(B)),
                DeclarationClass::Explicit(id(C))
            ]
        );
        assert_eq!(told.entries, [(id(A), EntryClass::Absent)]);
        assert!(told.details.is_empty());
    }

    #[test]
    fn a_literal_of_another_role_is_gone_once_the_one_on_its_bytes_has_its_identity() {
        let first = Unit::new("app.js", "1", "intent('Save')\n");
        let base = Base::of(&[&first], &[A]);
        let second = Unit::new("app.js", "2", "intent('Save')\n");
        let current = inventory_with_role(
            &[&second],
            Completeness::Complete,
            OccurrenceRole::UiLiteral,
        );
        let to = declaration(&current, &second, 0);
        let found = found(&Scene {
            base: &base.registry,
            previous: Some(base.previous()),
            current: &current,
            sources: &retained(&[&first, &second]),
            edits: &[renamed(&first, &second)],
            membership: &["app.js"],
            explicit: &[chosen_new(&base, &current, to, B)],
        });
        assert_eq!(found.classes, [DeclarationClass::Explicit(id(B))]);
        assert_eq!(found.entries, [(id(A), EntryClass::Absent)]);
    }

    #[test]
    fn a_literal_whose_bytes_declare_nothing_any_more_is_gone() {
        // The text stays where it was, and is no message there.
        let first = Unit::new("app.js", "1", "intent('Save')\n");
        let base = Base::of(&[&first], &[A]);
        let second = Unit::new("app.js", "2", "log('Save')\n");
        let found = edited(&base, &first, &second, &[(0, 6, "log")], &[]);
        assert!(found.classes.is_empty());
        assert_eq!(found.entries, [(id(A), EntryClass::Absent)]);
        assert!(found.details.is_empty());
    }

    #[test]
    fn a_held_snapshot_whose_declaration_is_gone_is_unshown_or_ambiguous() {
        // The same bytes, read with another role: the base snapshot is still
        // the inventory's, yet the base declaration is not declared.
        let app = Unit::new("app.js", "1", "intent('Save')\n");
        let base = Base::of(&[&app], &[A]);
        let alone = inventory_with_role(&[&app], Completeness::Complete, OccurrenceRole::UiLiteral);
        let held = found(&Scene {
            base: &base.registry,
            previous: Some(base.previous()),
            current: &alone,
            sources: &retained(&[&app]),
            edits: &[],
            membership: &["app.js"],
            explicit: &[],
        });
        assert_eq!(held.entries, [(id(A), unshown(BasisGap::AbsenceUnproven))]);
        // A partial view that shows the unit shows the same, rather than
        // keeping the entry as unseen.
        let partial =
            inventory_with_role(&[&app], Completeness::Partial, OccurrenceRole::UiLiteral);
        let shown = found(&Scene {
            base: &base.registry,
            previous: Some(base.previous()),
            current: &partial,
            sources: &retained(&[&app]),
            edits: &[],
            membership: &["app.js"],
            explicit: &[],
        });
        assert_eq!(shown.entries, [(id(A), unshown(BasisGap::AbsenceUnproven))]);
        // An edit from the held snapshot as well is a second account.
        let copy = Unit::new("copy.js", "1", "intent('Save')\n");
        let both = inventory_with_role(
            &[&app, &copy],
            Completeness::Complete,
            OccurrenceRole::UiLiteral,
        );
        let ambiguous = found(&Scene {
            base: &base.registry,
            previous: Some(base.previous()),
            current: &both,
            sources: &retained(&[&app, &copy]),
            edits: &[renamed(&app, &copy)],
            membership: &["app.js", "copy.js"],
            explicit: &[],
        });
        assert_eq!(ambiguous.entries, [(id(A), unshown(BasisGap::Ambiguous))]);
    }

    #[test]
    fn an_entry_carried_onto_a_place_another_entry_keeps_competes() {
        // app.js was folded into common.js, which held the same text under
        // its own ID and did not change.
        let app = Unit::new("app.js", "1", "intent('Save')\n");
        let common = Unit::new("common.js", "1", "intent('Save')\n");
        let base = Base::of(&[&app, &common], &[A, B]);
        let current = inventory_of(&[&common], Completeness::Complete);
        let found = found(&Scene {
            base: &base.registry,
            previous: Some(base.previous()),
            current: &current,
            sources: &retained(&[&app, &common]),
            edits: &[renamed(&app, &common)],
            membership: &["common.js"],
            explicit: &[],
        });
        assert_eq!(
            found.classes,
            [DeclarationClass::Conflict(Conflict::CompetingClaim)]
        );
        assert_eq!(
            found.entries,
            [(id(A), EntryClass::Conflict(Conflict::CompetingClaim))]
        );
        assert_eq!(found.details, [("identity-competing-claim", 2)]);
    }

    #[test]
    fn an_entry_is_gone_only_where_the_evidence_shows_it() {
        let app = Unit::new("app.js", "1", "intent('Save')\n");
        let nav = Unit::new("nav.js", "1", "intent('Home')\n");
        let base = Base::of(&[&app, &nav], &[A, B]);
        let current = inventory_of(&[&app], Completeness::Complete);
        let sources = retained(&[&app, &nav]);
        let removal = [SourceEdit::new(
            Some(nav.snapshot()),
            None,
            vec![Replacement::new(at(0, nav.text.len() as u64), "")],
        )];
        let entries = |edits: &[SourceEdit], membership: &[&str]| {
            found(&Scene {
                base: &base.registry,
                previous: Some(base.previous()),
                current: &current,
                sources: &sources,
                edits,
                membership,
                explicit: &[],
            })
            .entries
        };
        // The unit left the scope, with or without an edit saying so.
        assert_eq!(entries(&[], &["app.js"]), [(id(B), EntryClass::Absent)]);
        assert_eq!(
            entries(&removal, &["app.js"]),
            [(id(B), EntryClass::Absent)]
        );
        // The host still counts the unit a member: nothing is automatic.
        assert_eq!(
            entries(&[], &["app.js", "nav.js"]),
            [(id(B), unshown(BasisGap::MembershipMismatch))]
        );
    }

    /// Run steps 3 to 7 over one app.js edit from `first` to `second`.
    fn edited(
        base: &Base,
        first: &Unit,
        second: &Unit,
        replacements: &[(u64, u64, &str)],
        explicit: &[ExplicitDecision],
    ) -> Found {
        let current = inventory_of(&[second], Completeness::Complete);
        let edit = SourceEdit::new(
            Some(first.snapshot()),
            Some(second.snapshot()),
            replacements
                .iter()
                .map(|(start, end, text)| Replacement::new(at(*start, *end), text))
                .collect(),
        );
        found(&Scene {
            base: &base.registry,
            previous: Some(base.previous()),
            current: &current,
            sources: &retained(&[first, second]),
            edits: &[edit],
            membership: &["app.js"],
            explicit,
        })
    }

    #[test]
    fn a_replacement_at_one_place_that_changes_the_meaning_shows_neither_gone_nor_new() {
        // 'Home' is replaced by 'Start' at the same place: a rewritten
        // message or a new one, which only an explicit decision settles.
        let first = Unit::new("app.js", "1", "intent('Home')\n");
        let base = Base::of(&[&first], &[A]);
        let second = Unit::new("app.js", "2", "intent('Start')\n");
        let found = edited(&base, &first, &second, &[(7, 13, "'Start'")], &[]);
        assert_eq!(
            found.classes,
            [DeclarationClass::Unresolved(BasisGap::NewUnproven)]
        );
        assert_eq!(
            found.entries,
            [(id(A), unshown(BasisGap::DeclarationReplaced))]
        );
        // Each names the other.
        assert_eq!(
            found.details,
            [
                ("identity-continuity-missing", 1),
                ("identity-new-unproven", 1)
            ]
        );
    }

    #[test]
    fn an_explicit_decision_for_what_a_replacement_holds_shows_the_replaced_one_gone() {
        let first = Unit::new("app.js", "1", "intent('Home')\n");
        let base = Base::of(&[&first], &[A]);
        let second = Unit::new("app.js", "2", "intent('Start')\n");
        let current = inventory_of(&[&second], Completeness::Complete);
        let allocated = ExplicitDecision::new(
            base.registry.reference(),
            current.reference(),
            IdentityDecision::allocation(
                id(B),
                declaration(&current, &second, 0),
                AllocationBasis::Explicit(reason()),
            ),
        )
        .unwrap();
        let found = edited(&base, &first, &second, &[(7, 13, "'Start'")], &[allocated]);
        assert_eq!(found.classes, [DeclarationClass::Explicit(id(B))]);
        assert_eq!(found.entries, [(id(A), EntryClass::Absent)]);
        assert!(found.details.is_empty());
    }

    #[test]
    fn a_replacement_at_one_place_that_keeps_the_meaning_continues() {
        // The literal is replaced whole by one that means the same, the way
        // a change of its quotes is.
        let first = Unit::new("app.js", "1", "intent('Home')\n");
        let base = Base::of(&[&first], &[A]);
        let second = Unit::new("app.js", "2", "intent('Home')\n");
        let found = edited(&base, &first, &second, &[(7, 13, "'Home'")], &[]);
        assert_eq!(found.classes, [DeclarationClass::Continued(id(A))]);
        assert!(found.details.is_empty());
    }

    #[test]
    fn a_literal_the_replacement_only_meets_is_not_at_its_place() {
        // The call around 'Home' is replaced by the text before a literal
        // that was no declaration: the new 'Home' only meets the
        // replacement's text, so it is not at the old one's place.
        let first = Unit::new("app.js", "1", "intent('Home'),'Home')\n");
        let base = Base::of(&[&first], &[A]);
        let second = Unit::new("app.js", "2", "intent('Home')\n");
        let found = edited(&base, &first, &second, &[(0, 15, "intent(")], &[]);
        assert_eq!(
            found.classes,
            [DeclarationClass::Unresolved(BasisGap::NewUnproven)]
        );
        assert_eq!(
            found.entries,
            [(id(A), unshown(BasisGap::DeclarationReplaced))]
        );
    }

    #[test]
    fn without_the_prior_inventory_a_declaration_met_at_an_end_does_not_continue() {
        let first = Unit::new("app.js", "1", "intent('Home')\n");
        let base = Base::of(&[&first], &[A]);
        let second = Unit::new("app.js", "2", "intent('Home' )\n");
        let current = inventory_of(&[&second], Completeness::Complete);
        let edit = SourceEdit::new(
            Some(first.snapshot()),
            Some(second.snapshot()),
            vec![Replacement::new(at(13, 13), " ")],
        );
        let found = found(&Scene {
            base: &base.registry,
            previous: None,
            current: &current,
            sources: &retained(&[&first, &second]),
            edits: &[edit],
            membership: &["app.js"],
            explicit: &[],
        });
        assert_eq!(found.entries, [(id(A), unshown(BasisGap::EditAtBoundary))]);
        // The old declaration is named once, though it both claims the place
        // and is met by the replacement, and the declaration it may have
        // become is named back.
        assert_eq!(
            found.details,
            [
                ("identity-edit-at-boundary", 1),
                ("identity-basis-unknown", 1)
            ]
        );
    }

    #[test]
    fn an_old_declaration_continued_by_choice_does_not_hold_back_text_beside_it() {
        // One replacement takes 'Home' and puts 'Start' and 'Home' back, so
        // it falls on both. Once 'Home' is continued by choice onto the
        // second, 'Start' cannot be what it became, and is new.
        let first = Unit::new("app.js", "1", "intent('Home')\n");
        let base = Base::of(&[&first], &[A]);
        let second = Unit::new("app.js", "2", "intent('Start')\nintent('Home')\n");
        let current = inventory_of(&[&second], Completeness::Complete);
        let chosen = ExplicitDecision::new(
            base.registry.reference(),
            current.reference(),
            IdentityDecision::continuation(
                id(A),
                declaration(&base.inventory, &first, 0),
                declaration(&current, &second, 1),
                ContinuationBasis::Explicit(reason()),
            ),
        )
        .unwrap();
        let found = edited(
            &base,
            &first,
            &second,
            &[(7, 13, "'Start')\nintent('Home'")],
            &[chosen],
        );
        assert_eq!(
            found.classes,
            [DeclarationClass::New, DeclarationClass::Explicit(id(A))]
        );
        assert!(found.details.is_empty());
    }

    #[test]
    fn a_replacement_holding_two_declarations_corresponds_to_neither() {
        // One replacement puts two messages where 'Home' was. Both mean
        // something else, so neither is shown new, and 'Home' is not gone.
        let first = Unit::new("app.js", "1", "intent('Home')\n");
        let base = Base::of(&[&first], &[A]);
        let second = Unit::new("app.js", "2", "intent('Home')intent('Next')\n");
        let found = edited(
            &base,
            &first,
            &second,
            &[(7, 13, "'Home')intent('Next'")],
            &[],
        );
        assert_eq!(
            found.classes,
            [
                DeclarationClass::Unresolved(BasisGap::NewUnproven),
                DeclarationClass::Unresolved(BasisGap::NewUnproven),
            ]
        );
        assert_eq!(
            found.entries,
            [(id(A), unshown(BasisGap::DeclarationReplaced))]
        );
    }

    #[test]
    fn a_replacement_over_two_declarations_holding_two_continues_neither() {
        // Both literals are taken by one replacement that puts the same two
        // back: neither corresponds to one place, though each means the same
        // as one of them.
        let first = Unit::new("app.js", "1", "intent('Save')intent('Home')\n");
        let base = Base::of(&[&first], &[A, B]);
        let second = Unit::new("app.js", "2", "intent('Save')intent('Home')\n");
        let found = edited(
            &base,
            &first,
            &second,
            &[(7, 27, "'Save')intent('Home'")],
            &[],
        );
        assert_eq!(
            found.classes,
            [
                DeclarationClass::Unresolved(BasisGap::NewUnproven),
                DeclarationClass::Unresolved(BasisGap::NewUnproven),
            ]
        );
        assert_eq!(
            found.entries,
            [
                (id(A), unshown(BasisGap::DeclarationReplaced)),
                (id(B), unshown(BasisGap::DeclarationReplaced)),
            ]
        );
    }

    #[test]
    fn a_declaration_another_entry_continues_is_not_what_a_replaced_one_became() {
        // The replacement starts at Save's end and takes Home: Save keeps
        // its bytes and its ID, so Home could only have become Start.
        let first = Unit::new("app.js", "1", "intent('Save')\nintent('Home')\n");
        let base = Base::of(&[&first], &[A, B]);
        let second = Unit::new("app.js", "2", "intent('Save')\n\nintent('Start')\n");
        let replacement = [(13, 28, ")\n\nintent('Start'")];
        let open = edited(&base, &first, &second, &replacement, &[]);
        assert_eq!(
            open.classes,
            [
                DeclarationClass::Continued(id(A)),
                DeclarationClass::Unresolved(BasisGap::NewUnproven),
            ]
        );
        assert!(open
            .entries
            .contains(&(id(B), unshown(BasisGap::DeclarationReplaced))));
        // Only Start is named as what Home may have become.
        assert_eq!(
            open.details,
            [
                ("identity-continuity-missing", 1),
                ("identity-new-unproven", 1)
            ]
        );

        let current = inventory_of(&[&second], Completeness::Complete);
        let allocated = ExplicitDecision::new(
            base.registry.reference(),
            current.reference(),
            IdentityDecision::allocation(
                id(C),
                declaration(&current, &second, 1),
                AllocationBasis::Explicit(reason()),
            ),
        )
        .unwrap();
        let settled = edited(&base, &first, &second, &replacement, &[allocated]);
        assert_eq!(
            settled.classes,
            [
                DeclarationClass::Continued(id(A)),
                DeclarationClass::Explicit(id(C)),
            ]
        );
        assert!(settled.entries.contains(&(id(B), EntryClass::Absent)));
        assert!(settled.details.is_empty());
    }

    #[test]
    fn a_declaration_only_met_at_an_end_continues_when_it_means_the_same() {
        // A space goes in right after the literal: its bytes are unchanged
        // where the edit carries them.
        let first = Unit::new("app.js", "1", "intent('Home')\n");
        let base = Base::of(&[&first], &[A]);
        let second = Unit::new("app.js", "2", "intent('Home' )\n");
        let found = edited(&base, &first, &second, &[(13, 13, " ")], &[]);
        assert_eq!(found.classes, [DeclarationClass::Continued(id(A))]);
    }

    #[test]
    fn text_inserted_beside_a_continued_declaration_is_new() {
        // A second message goes in right after 'Home'. 'Home' continues by
        // the place rule, so the insertion that met it holds nothing it
        // could have become.
        let first = Unit::new("app.js", "1", "intent('Home')\n");
        let base = Base::of(&[&first], &[A]);
        let second = Unit::new("app.js", "2", "intent('Home'), intent('Next')\n");
        let found = edited(&base, &first, &second, &[(13, 13, "), intent('Next'")], &[]);
        assert_eq!(
            found.classes,
            [DeclarationClass::Continued(id(A)), DeclarationClass::New]
        );
    }

    #[test]
    fn a_retired_entry_holds_back_nothing_beside_the_declaration_it_last_had() {
        // Save is removed and retired, then its text comes back at the very
        // bytes of revision 1 and takes a new ID: the retired entry's last
        // declaration and the new one's are the same occurrence. Text written
        // right after it, which keeps its ID, is new: a retired message is
        // not what anything became.
        let first = Unit::new("app.js", "1", "intent('Save')\n");
        let base = Base::of(&[&first], &[A]);
        let second = Unit::new("app.js", "2", "\n");
        let removed = inventory_of(&[&second], Completeness::Complete);
        let retire = sealed(
            IntentRegistryUpdate::new(
                owner(),
                base.registry.reference(),
                removed.reference(),
                vec![IdentityDecision::retirement(
                    id(A),
                    declaration(&base.inventory, &first, 0),
                )],
                vec![],
            )
            .unwrap(),
        );
        let without = applied(&base.registry, &retire, &removed);
        let back = Unit::new("app.js", "1", "intent('Save')\n");
        let returned = inventory_of(&[&back], Completeness::Complete);
        let allocate = sealed(
            IntentRegistryUpdate::new(
                owner(),
                without.reference(),
                returned.reference(),
                vec![IdentityDecision::allocation(
                    id(B),
                    declaration(&returned, &back, 0),
                    AllocationBasis::confirmed_new(),
                )],
                vec![],
            )
            .unwrap(),
        );
        let again = applied(&without, &allocate, &returned);
        let fourth = Unit::new("app.js", "4", "intent('Save'), intent('Next')\n");
        let current = inventory_of(&[&fourth], Completeness::Complete);
        let edit = SourceEdit::new(
            Some(back.snapshot()),
            Some(fourth.snapshot()),
            vec![Replacement::new(at(13, 13), "), intent('Next'")],
        );
        let found = found(&Scene {
            base: &again,
            previous: Some(PreviousUpdate {
                update: &allocate,
                inventory: &returned,
            }),
            current: &current,
            sources: &retained(&[&back, &fourth]),
            edits: &[edit],
            membership: &["app.js"],
            explicit: &[],
        });
        assert_eq!(
            found.classes,
            [DeclarationClass::Continued(id(B)), DeclarationClass::New]
        );
    }

    #[test]
    fn a_declaration_an_edit_crosses_is_gone_once_the_text_there_has_its_identity() {
        let first = Unit::new("app.js", "1", "intent('Home')\n");
        let base = Base::of(&[&first], &[A]);
        let second = Unit::new("app.js", "2", "intent('Homes')\n");
        let current = inventory_of(&[&second], Completeness::Complete);
        let allocated = ExplicitDecision::new(
            base.registry.reference(),
            current.reference(),
            IdentityDecision::allocation(
                id(B),
                declaration(&current, &second, 0),
                AllocationBasis::Explicit(reason()),
            ),
        )
        .unwrap();
        let found = edited(&base, &first, &second, &[(12, 14, "s')")], &[allocated]);
        assert_eq!(found.classes, [DeclarationClass::Explicit(id(B))]);
        assert_eq!(found.entries, [(id(A), EntryClass::Absent)]);
    }

    #[test]
    fn a_removed_message_may_have_moved_where_a_replacement_also_held_back_newness() {
        // a.js leaves with 'Home', and b.js's 'Start' is replaced by 'Home'
        // at its place: the new 'Home' may be 'Start' rewritten or a.js's
        // 'Home' moved, and both are named.
        let a = Unit::new("a.js", "1", "intent('Home')\n");
        let b = Unit::new("b.js", "1", "intent('Start')\n");
        let base = Base::of(&[&a, &b], &[A, B]);
        let changed = Unit::new("b.js", "2", "intent('Home')\n");
        let current = inventory_of(&[&changed], Completeness::Complete);
        let found = found(&Scene {
            base: &base.registry,
            previous: Some(base.previous()),
            current: &current,
            sources: &retained(&[&a, &b, &changed]),
            edits: &[
                SourceEdit::new(
                    Some(a.snapshot()),
                    None,
                    vec![Replacement::new(at(0, 15), "")],
                ),
                SourceEdit::new(
                    Some(b.snapshot()),
                    Some(changed.snapshot()),
                    vec![Replacement::new(at(7, 14), "'Home'")],
                ),
            ],
            membership: &["b.js"],
            explicit: &[],
        });
        assert_eq!(
            found.classes,
            [DeclarationClass::Unresolved(BasisGap::NewUnproven)]
        );
        assert_eq!(
            found.entries,
            [
                (id(A), unshown(BasisGap::Moved)),
                (id(B), unshown(BasisGap::DeclarationReplaced)),
            ]
        );
        let mut details = found.details;
        details.sort_unstable();
        assert_eq!(
            details,
            [
                ("identity-continuity-missing", 1),
                ("identity-message-moved", 1),
                ("identity-message-moved", 1),
                ("identity-new-unproven", 1),
            ]
        );
    }

    #[test]
    fn messages_that_mean_the_same_move_as_one_group_and_others_stay_apart() {
        // Two 'Home's and a 'Next' leave a.js, and one 'Home' arrives in b.js:
        // either 'Home' may be it, and 'Next' is simply gone.
        let a = Unit::new(
            "a.js",
            "1",
            "intent('Home')\nintent('Home')\nintent('Next')\n",
        );
        let base = Base::of(&[&a], &[A, B, C]);
        let emptied = Unit::new("a.js", "2", "");
        let b = Unit::new("b.js", "1", "intent('Home')\n");
        let current = inventory_of(&[&emptied, &b], Completeness::Complete);
        let found = found(&Scene {
            base: &base.registry,
            previous: Some(base.previous()),
            current: &current,
            sources: &retained(&[&a, &emptied, &b]),
            edits: &[
                SourceEdit::new(
                    Some(a.snapshot()),
                    Some(emptied.snapshot()),
                    vec![Replacement::new(at(0, 45), "")],
                ),
                SourceEdit::new(
                    None,
                    Some(b.snapshot()),
                    vec![Replacement::new(at(0, 0), &b.text)],
                ),
            ],
            membership: &["a.js", "b.js"],
            explicit: &[],
        });
        assert_eq!(
            found.classes,
            [DeclarationClass::Unresolved(BasisGap::Moved)]
        );
        assert_eq!(
            found.entries,
            [
                (id(A), unshown(BasisGap::Moved)),
                (id(B), unshown(BasisGap::Moved)),
                (id(C), EntryClass::Absent),
            ]
        );
        let mut details = found.details;
        details.sort_unstable();
        assert_eq!(
            details,
            [
                ("identity-message-moved", 1),
                ("identity-message-moved", 1),
                ("identity-message-moved", 2),
            ]
        );
    }

    #[test]
    fn a_message_moved_in_its_unit_is_neither_gone_nor_new() {
        // 'Save' moves below 'Home': its line goes, and the same message
        // comes back elsewhere in the same update.
        let first = Unit::new("app.js", "1", "intent('Save')\nintent('Home')\n");
        let base = Base::of(&[&first], &[A, B]);
        let second = Unit::new("app.js", "2", "intent('Home')\nintent('Save')\n");
        let found = edited(
            &base,
            &first,
            &second,
            &[(0, 15, ""), (30, 30, "intent('Save')\n")],
            &[],
        );
        assert_eq!(
            found.classes,
            [
                DeclarationClass::Continued(id(B)),
                DeclarationClass::Unresolved(BasisGap::Moved),
            ]
        );
        assert_eq!(
            found.entries,
            [
                (id(A), unshown(BasisGap::Moved)),
                (
                    id(B),
                    EntryClass::Continued(declaration(
                        &inventory_of(&[&second], Completeness::Complete),
                        &second,
                        0
                    ))
                ),
            ]
        );
        assert_eq!(
            found.details,
            [("identity-message-moved", 1), ("identity-message-moved", 1)]
        );
    }

    #[test]
    fn a_message_moved_to_another_unit_is_neither_gone_nor_new() {
        let first = Unit::new("app.js", "1", "intent('Save')\nintent('Home')\n");
        let base = Base::of(&[&first], &[A, B]);
        let second = Unit::new("app.js", "2", "intent('Save')\n");
        let nav = Unit::new("nav.js", "1", "intent('Home')\n");
        let current = inventory_of(&[&second, &nav], Completeness::Complete);
        let found = found(&Scene {
            base: &base.registry,
            previous: Some(base.previous()),
            current: &current,
            sources: &retained(&[&first, &second, &nav]),
            edits: &[
                SourceEdit::new(
                    Some(first.snapshot()),
                    Some(second.snapshot()),
                    vec![Replacement::new(at(15, 30), "")],
                ),
                SourceEdit::new(
                    None,
                    Some(nav.snapshot()),
                    vec![Replacement::new(at(0, 0), &nav.text)],
                ),
            ],
            membership: &["app.js", "nav.js"],
            explicit: &[],
        });
        assert_eq!(
            found.classes,
            [
                DeclarationClass::Continued(id(A)),
                DeclarationClass::Unresolved(BasisGap::Moved),
            ]
        );
        assert_eq!(found.entries[1], (id(B), unshown(BasisGap::Moved)));
    }

    #[test]
    fn a_message_removed_while_another_is_added_is_gone_and_the_other_new() {
        // 'Home' goes and 'Next' comes in elsewhere: they mean different
        // things, so nothing may have moved.
        let first = Unit::new("app.js", "1", "intent('Save')\nintent('Home')\n");
        let base = Base::of(&[&first], &[A, B]);
        let second = Unit::new("app.js", "2", "intent('Next')\nintent('Save')\n");
        let found = edited(
            &base,
            &first,
            &second,
            &[(0, 0, "intent('Next')\n"), (15, 30, "")],
            &[],
        );
        assert_eq!(
            found.classes,
            [DeclarationClass::New, DeclarationClass::Continued(id(A))]
        );
        assert_eq!(found.entries[1], (id(B), EntryClass::Absent));
    }

    #[test]
    fn a_partial_inventory_keeps_what_it_does_not_show() {
        let app = Unit::new("app.js", "1", "intent('Save')\n");
        let nav = Unit::new("nav.js", "1", "intent('Home')\n");
        let base = Base::of(&[&app, &nav], &[A, B]);
        let changed = Unit::new("app.js", "2", "intent('Store')\n");
        let partial = inventory_of(&[&changed], Completeness::Partial);
        let found = found(&Scene {
            base: &base.registry,
            previous: Some(base.previous()),
            current: &partial,
            sources: &retained(&[&app, &nav, &changed]),
            edits: &[],
            membership: &["app.js", "nav.js"],
            explicit: &[],
        });
        // nav.js is not in the view at all, and app.js's old declaration has
        // no account; neither is retired.
        assert_eq!(
            found.entries,
            [(id(A), EntryClass::Kept), (id(B), EntryClass::Kept)]
        );
    }

    #[test]
    fn a_declaration_is_new_only_where_the_evidence_shows_it() {
        // A genesis has no history: everything is new.
        let app = Unit::new("app.js", "1", "intent('Save')\nintent('Home')\n");
        let root = genesis("0123456789abcdef0123456789abcdef");
        let current = inventory_of(&[&app], Completeness::Complete);
        let fresh = found(&Scene {
            base: &root,
            previous: None,
            current: &current,
            sources: &retained(&[&app]),
            edits: &[],
            membership: &["app.js"],
            explicit: &[],
        });
        assert_eq!(
            fresh.classes,
            [DeclarationClass::New, DeclarationClass::New]
        );

        // With history, a copy carried from declarations still in place is
        // not new; text written from nothing in a new unit is.
        let base = Base::of(&[&app], &[A, B]);
        let copy = Unit::new("copy.js", "1", "intent('Save')\nintent('Home')\n");
        let other = Unit::new("other.js", "1", "intent('Next')\n");
        let current = inventory_of(&[&app, &copy, &other], Completeness::Complete);
        let created = SourceEdit::new(
            None,
            Some(other.snapshot()),
            vec![Replacement::new(at(0, 0), &other.text)],
        );
        let found = found(&Scene {
            base: &base.registry,
            previous: Some(base.previous()),
            current: &current,
            sources: &retained(&[&app, &copy, &other]),
            edits: &[renamed(&app, &copy), created],
            membership: &["app.js", "copy.js", "other.js"],
            explicit: &[],
        });
        assert_eq!(
            found.classes,
            [
                DeclarationClass::Retained(id(A)),
                DeclarationClass::Retained(id(B)),
                DeclarationClass::Unresolved(BasisGap::NewUnproven),
                DeclarationClass::Unresolved(BasisGap::NewUnproven),
                DeclarationClass::New,
            ]
        );
        assert_eq!(
            found.details,
            [("identity-new-unproven", 1), ("identity-new-unproven", 1)]
        );
        // Without the membership's agreement, nothing is new by itself.
        let unsure = Scene {
            base: &base.registry,
            previous: None,
            current: &current,
            sources: &retained(&[&app, &copy, &other]),
            edits: &[],
            membership: &["app.js", "copy.js", "other.js"],
            explicit: &[],
        };
        assert_eq!(
            found_classes(&unsure)[4],
            DeclarationClass::Unresolved(BasisGap::BasisUnknown)
        );
    }

    fn found_classes(scene: &Scene<'_>) -> Vec<DeclarationClass> {
        found(scene).classes
    }

    #[test]
    fn an_explicit_decision_is_taken_as_bound_and_fitting_or_refused() {
        let first = Unit::new("app.js", "1", "intent('Save')\n");
        let base = Base::of(&[&first], &[A]);
        let second = Unit::new("app.js", "2", "intent('Store')\n");
        let current = inventory_of(&[&second], Completeness::Complete);
        let to = declaration(&current, &second, 0);
        let from = declaration(&base.inventory, &first, 0);
        let moved = IdentityDecision::continuation(
            id(A),
            from,
            to.clone(),
            ContinuationBasis::Explicit(reason()),
        );
        let sources = retained(&[&first, &second]);
        let scene = |explicit: &[ExplicitDecision]| {
            found(&Scene {
                base: &base.registry,
                previous: Some(base.previous()),
                current: &current,
                sources: &sources,
                edits: &[],
                membership: &["app.js"],
                explicit,
            })
        };
        let bound = |decision| {
            ExplicitDecision::new(base.registry.reference(), current.reference(), decision).unwrap()
        };

        let accepted = scene(&[bound(moved.clone())]);
        assert_eq!(accepted.classes, [DeclarationClass::Explicit(id(A))]);
        assert!(accepted.details.is_empty());

        let refused = |explicit: ExplicitDecision| scene(&[explicit]).classes[0].clone();
        let conflict = DeclarationClass::Conflict;
        // Made for the inventory the base was produced from, not this one.
        let stale = ExplicitDecision::new(
            base.registry.reference(),
            base.inventory.reference(),
            moved.clone(),
        )
        .unwrap();
        assert_eq!(refused(stale), conflict(Conflict::BaseMismatch));
        let foreign = MessageIntentId::retained(
            OwnerIdentity::new(OwnerKind::Application, "elsewhere").unwrap(),
            B,
        )
        .unwrap();
        assert_eq!(
            refused(bound(IdentityDecision::allocation(
                foreign,
                to.clone(),
                AllocationBasis::Explicit(reason()),
            ))),
            conflict(Conflict::ForeignOwner)
        );
        assert_eq!(
            refused(bound(IdentityDecision::allocation(
                id(A),
                to.clone(),
                AllocationBasis::Explicit(reason()),
            ))),
            conflict(Conflict::Collision)
        );
        // A continuation from a declaration the entry does not hold.
        assert_eq!(
            refused(bound(IdentityDecision::continuation(
                id(A),
                to.clone(),
                to.clone(),
                ContinuationBasis::Explicit(reason()),
            ))),
            conflict(Conflict::BaseMismatch)
        );

        // Two choices for one declaration compete, whichever comes first,
        // and neither applies: A's old declaration is left unaccounted for.
        let other =
            IdentityDecision::allocation(id(B), to.clone(), AllocationBasis::Explicit(reason()));
        let twice = scene(&[bound(other.clone()), bound(moved.clone())]);
        assert_eq!(
            twice.details,
            [
                ("identity-continuity-missing", 0),
                ("identity-competing-claim", 0),
                ("identity-competing-claim", 1)
            ]
        );
        // An allocation is free to take a declaration the explicit move of
        // its entry left.
        let next = Unit::new("next.js", "1", "intent('Store')\n");
        let alongside = inventory_of(&[&first, &next], Completeness::Complete);
        let kept = declaration(&alongside, &first, 0);
        let elsewhere = declaration(&alongside, &next, 0);
        let bound_alongside = |decision| {
            ExplicitDecision::new(base.registry.reference(), alongside.reference(), decision)
                .unwrap()
        };
        let both_sources = retained(&[&first, &next]);
        let run = |explicit: &[ExplicitDecision]| {
            found(&Scene {
                base: &base.registry,
                previous: Some(base.previous()),
                current: &alongside,
                sources: &both_sources,
                edits: &[],
                membership: &["app.js", "next.js"],
                explicit,
            })
            .classes
        };
        let taken =
            IdentityDecision::allocation(id(C), kept.clone(), AllocationBasis::Explicit(reason()));
        assert_eq!(
            run(&[bound_alongside(taken.clone())])[0],
            conflict(Conflict::CompetingClaim),
            "a declaration its unchanged entry keeps"
        );
        let away = IdentityDecision::continuation(
            id(A),
            kept,
            elsewhere,
            ContinuationBasis::Explicit(reason()),
        );
        assert_eq!(
            run(&[bound_alongside(taken), bound_alongside(away)]),
            [
                DeclarationClass::Explicit(id(C)),
                DeclarationClass::Explicit(id(A))
            ],
            "once the entry is moved"
        );
    }

    #[test]
    fn a_retired_id_comes_back_only_by_restore() {
        // Registry 2 of the committed chain retired cancel; its line is back
        // in checkout revision 3.
        let chain = Chain::load();
        let base = chain.registry(2);
        let cancel = &base.snapshot().entries()[2];
        assert_eq!(cancel.state(), EntryState::Retired);
        let current = chain.inventory(3);
        let back = current.inventory().declarations()[2].occurrence().clone();
        let owned = sources();
        let sources = RetainedSources::new(
            owned
                .iter()
                .map(|(snapshot, text)| (snapshot.clone(), text.as_bytes())),
        )
        .unwrap();
        let class = |decision| {
            let explicit =
                [ExplicitDecision::new(base.reference(), current.reference(), decision).unwrap()];
            found(&Scene {
                base,
                previous: Some(PreviousUpdate {
                    update: chain.update(2),
                    inventory: chain.inventory(2),
                }),
                current,
                sources: &sources,
                edits: &[],
                membership: &["checkout", "nav"],
                explicit: &explicit,
            })
            .classes[2]
                .clone()
        };
        assert_eq!(
            class(IdentityDecision::continuation(
                cancel.intent_id().clone(),
                cancel.declaration().clone(),
                back.clone(),
                ContinuationBasis::Explicit(reason()),
            )),
            DeclarationClass::Conflict(Conflict::RetiredReuse)
        );
        assert_eq!(
            class(IdentityDecision::restoration(
                cancel.intent_id().clone(),
                cancel.declaration().clone(),
                back,
                reason(),
            )),
            DeclarationClass::Explicit(cancel.intent_id().clone())
        );
    }

    #[test]
    fn an_explicit_decision_that_names_no_declaration_or_twice_one_id_is_refused() {
        let first = Unit::new("app.js", "1", "intent('Save')\n");
        let base = Base::of(&[&first], &[A]);
        let second = Unit::new("app.js", "2", "intent('Store')\n");
        let next = Unit::new("next.js", "1", "intent('Next')\n");
        let current = inventory_of(&[&second, &next], Completeness::Complete);
        let sources = retained(&[&first, &second, &next]);
        let bound = |decision| {
            ExplicitDecision::new(base.registry.reference(), current.reference(), decision).unwrap()
        };
        let run = |explicit: &[ExplicitDecision]| {
            found(&Scene {
                base: &base.registry,
                previous: Some(base.previous()),
                current: &current,
                sources: &sources,
                edits: &[],
                membership: &["app.js", "next.js"],
                explicit,
            })
        };
        // A target that is not one of the inventory's declarations: the
        // decision was made for other source.
        let old_place = declaration(&base.inventory, &first, 0);
        let nowhere = run(&[bound(IdentityDecision::allocation(
            id(B),
            old_place,
            AllocationBasis::Explicit(reason()),
        ))]);
        assert!(nowhere.details.contains(&("identity-base-mismatch", 0)));
        assert!(!nowhere
            .classes
            .contains(&DeclarationClass::Conflict(Conflict::BaseMismatch)));
        // One ID given two declarations.
        let twice = run(&[
            bound(IdentityDecision::allocation(
                id(B),
                declaration(&current, &second, 0),
                AllocationBasis::Explicit(reason()),
            )),
            bound(IdentityDecision::allocation(
                id(B),
                declaration(&current, &next, 0),
                AllocationBasis::Explicit(reason()),
            )),
        ]);
        assert_eq!(
            twice.classes,
            [
                DeclarationClass::Conflict(Conflict::CompetingClaim),
                DeclarationClass::Conflict(Conflict::CompetingClaim)
            ]
        );
    }

    #[test]
    fn an_explicit_decision_competes_with_an_entry_carried_onto_its_declaration() {
        let first = Unit::new("app.js", "1", "intent('Save')\n");
        let base = Base::of(&[&first], &[A]);
        let second = Unit::new("app.js", "2", "// actions\nintent('Save')\n");
        let current = inventory_of(&[&second], Completeness::Complete);
        let edit = SourceEdit::new(
            Some(first.snapshot()),
            Some(second.snapshot()),
            vec![Replacement::new(at(0, 0), "// actions\n")],
        );
        let explicit = [ExplicitDecision::new(
            base.registry.reference(),
            current.reference(),
            IdentityDecision::allocation(
                id(B),
                declaration(&current, &second, 0),
                AllocationBasis::Explicit(reason()),
            ),
        )
        .unwrap()];
        let found = found(&Scene {
            base: &base.registry,
            previous: Some(base.previous()),
            current: &current,
            sources: &retained(&[&first, &second]),
            edits: &[edit],
            membership: &["app.js"],
            explicit: &explicit,
        });
        assert_eq!(
            found.classes,
            [DeclarationClass::Conflict(Conflict::CompetingClaim)]
        );
        assert_eq!(
            found.entries,
            [(id(A), EntryClass::Conflict(Conflict::CompetingClaim))]
        );
    }

    #[test]
    fn only_a_replaying_edit_into_the_declaration_s_own_unit_shows_it_new() {
        // Two new files with the same text, from a base with history.
        let app = Unit::new("app.js", "1", "intent('Save')\n");
        let base = Base::of(&[&app], &[A]);
        let left = Unit::new("left.js", "1", "intent('Next')\n");
        let right = Unit::new("right.js", "1", "intent('Next')\n");
        let current = inventory_of(&[&app, &left, &right], Completeness::Complete);
        let created = |unit: &Unit, text: &str| {
            SourceEdit::new(
                None,
                Some(unit.snapshot()),
                vec![Replacement::new(at(0, 0), text)],
            )
        };
        let sources = retained(&[&app, &left, &right]);
        let run = |edits: &[SourceEdit]| {
            found(&Scene {
                base: &base.registry,
                previous: Some(base.previous()),
                current: &current,
                sources: &sources,
                edits,
                membership: &["app.js", "left.js", "right.js"],
                explicit: &[],
            })
            .classes
        };
        let unproven = DeclarationClass::Unresolved(BasisGap::NewUnproven);
        // An account of left.js is no account of right.js.
        assert_eq!(
            run(&[created(&left, &left.text)]),
            [
                DeclarationClass::Retained(id(A)),
                DeclarationClass::New,
                unproven.clone()
            ]
        );
        // An account that does not replay shows nothing.
        assert_eq!(run(&[created(&left, "intent('Back')\n")])[1], unproven);
    }

    #[test]
    fn an_explicit_decision_may_keep_an_entry_where_it_is() {
        let app = Unit::new("app.js", "1", "intent('Save')\n");
        let base = Base::of(&[&app], &[A]);
        let here = declaration(&base.inventory, &app, 0);
        let explicit = [ExplicitDecision::new(
            base.registry.reference(),
            base.inventory.reference(),
            IdentityDecision::continuation(
                id(A),
                here.clone(),
                here,
                ContinuationBasis::Explicit(reason()),
            ),
        )
        .unwrap()];
        let found = found(&Scene {
            base: &base.registry,
            previous: Some(base.previous()),
            current: &base.inventory,
            sources: &retained(&[&app]),
            edits: &[],
            membership: &["app.js"],
            explicit: &explicit,
        });
        assert_eq!(found.classes, [DeclarationClass::Explicit(id(A))]);
    }

    #[test]
    fn an_entry_a_partial_view_does_not_cover_stays_even_if_an_edit_brings_it_in() {
        // nav.js is not in the view. An edit says it became app.js revision
        // 2, but whether nav.js is still there is not seen, so its entry is
        // kept and the declaration it would land on is not new either.
        let app = Unit::new("app.js", "1", "intent('Save')\n");
        let nav = Unit::new("nav.js", "1", "intent('Home')\n");
        let base = Base::of(&[&app, &nav], &[A, B]);
        let changed = Unit::new("app.js", "2", "intent('Home')\n");
        let partial = inventory_of(&[&changed], Completeness::Partial);
        let found = found(&Scene {
            base: &base.registry,
            previous: Some(base.previous()),
            current: &partial,
            sources: &retained(&[&app, &nav, &changed]),
            edits: &[renamed(&nav, &changed)],
            membership: &["app.js", "nav.js"],
            explicit: &[],
        });
        assert_eq!(
            found.entries,
            [(id(A), EntryClass::Kept), (id(B), EntryClass::Kept)]
        );
        assert_eq!(
            found.classes,
            [DeclarationClass::Unresolved(BasisGap::NewUnproven)]
        );
    }

    #[test]
    fn a_declaration_both_claimed_and_inserted_is_not_new() {
        // app.js did not change, and its entry is moved away by choice. The
        // host's edit says nav.js became app.js, written whole: the old
        // declaration's place is inserted text under it, and still the old
        // declaration's place.
        let app = Unit::new("app.js", "1", "intent('Save')\n");
        let nav = Unit::new("nav.js", "1", "intent('Home')\n");
        let base = Base::of(&[&app, &nav], &[A, B]);
        let next = Unit::new("next.js", "1", "intent('Next')\n");
        let current = inventory_of(&[&app, &next], Completeness::Complete);
        let written = SourceEdit::new(
            Some(nav.snapshot()),
            Some(app.snapshot()),
            vec![Replacement::new(at(0, nav.text.len() as u64), &app.text)],
        );
        let explicit = [ExplicitDecision::new(
            base.registry.reference(),
            current.reference(),
            IdentityDecision::continuation(
                id(A),
                declaration(&base.inventory, &app, 0),
                declaration(&current, &next, 0),
                ContinuationBasis::Explicit(reason()),
            ),
        )
        .unwrap()];
        let found = found(&Scene {
            base: &base.registry,
            previous: Some(base.previous()),
            current: &current,
            sources: &retained(&[&app, &nav, &next]),
            edits: &[written],
            membership: &["app.js", "next.js"],
            explicit: &explicit,
        });
        assert_eq!(
            found.classes[0],
            DeclarationClass::Unresolved(BasisGap::NewUnproven)
        );
    }

    #[test]
    fn an_entry_carried_onto_a_place_its_holder_was_moved_from_still_competes() {
        // home.js did not change; its entry is moved to next.js by choice.
        // An edit says old.js became home.js: old.js's entry would land on
        // home's place, which still holds home's text.
        let home = Unit::new("home.js", "1", "intent('Save')\n");
        let old = Unit::new("old.js", "1", "intent('Save')\n");
        let base = Base::of(&[&home, &old], &[A, B]);
        let next = Unit::new("next.js", "1", "intent('Next')\n");
        let current = inventory_of(&[&home, &next], Completeness::Complete);
        let explicit = [ExplicitDecision::new(
            base.registry.reference(),
            current.reference(),
            IdentityDecision::continuation(
                id(A),
                declaration(&base.inventory, &home, 0),
                declaration(&current, &next, 0),
                ContinuationBasis::Explicit(reason()),
            ),
        )
        .unwrap()];
        let found = found(&Scene {
            base: &base.registry,
            previous: Some(base.previous()),
            current: &current,
            sources: &retained(&[&home, &old, &next]),
            edits: &[renamed(&old, &home)],
            membership: &["home.js", "next.js"],
            explicit: &explicit,
        });
        // The planner leaves explicit moves for reconciliation to record.
        assert_eq!(
            found.entries,
            [(id(B), EntryClass::Conflict(Conflict::CompetingClaim))]
        );
        assert_eq!(
            found.classes[0],
            DeclarationClass::Conflict(Conflict::CompetingClaim)
        );
    }
}
