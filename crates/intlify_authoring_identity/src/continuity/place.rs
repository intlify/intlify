// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Design 016's place rule, for an edit that replaces a declaration or only
//! meets its ends.
//!
//! Such an edit continues an ID only where exactly one prior declaration and
//! exactly one current declaration correspond at the same place across it,
//! and both mean the same. The edit gives the correspondence: one
//! replacement replaces the whole prior declaration and its text holds the
//! whole current one and meets no other, or replacements only meet the
//! prior declaration's ends and the current one lies on its unchanged bytes.
//! The meaning is each declaration's semantic projection, read from the
//! inventory the base was planned from and from the current inventory.
//! Without both projections nothing means the same, so the rule never
//! continues an ID on less.

use intlify_authoring::{
    AuthoringInventory, ByteRange, IntentProjection, Occurrence, SourceSnapshot,
};

use super::edit::meets;
use crate::reconcile::position;
use crate::registry::{AdmittedRegistry, EntryState};

/// The current declarations of one snapshot that meet a range of it, by
/// their position in the inventory.
pub(crate) fn meeting(
    current: &AuthoringInventory,
    snapshot: &SourceSnapshot,
    range: ByteRange,
) -> Vec<usize> {
    current
        .declarations()
        .iter()
        .enumerate()
        .filter(|(_, facts)| {
            facts.occurrence().source() == snapshot && meets(facts.occurrence().range(), range)
        })
        .map(|(index, _)| index)
        .collect()
}

/// The one current declaration a replacement corresponds to at a prior
/// declaration's place: the replacement replaced no other active base
/// declaration, and its text holds the whole of exactly one current
/// declaration of the after snapshot and meets no other.
pub(crate) fn replaced_target(
    base: &AdmittedRegistry,
    current: &AuthoringInventory,
    from: &Occurrence,
    after: &SourceSnapshot,
    replaced: ByteRange,
    text: ByteRange,
) -> Option<usize> {
    let others = base.snapshot().entries().iter().any(|entry| {
        let declaration = entry.declaration();
        entry.state() == EntryState::Active
            && declaration != from
            && declaration.source() == from.source()
            && meets(declaration.range(), replaced)
    });
    if others {
        return None;
    }
    let [index] = meeting(current, after, text)[..] else {
        return None;
    };
    let range = current.declarations()[index].occurrence().range();
    (text.start() <= range.start() && range.end() <= text.end()).then_some(index)
}

/// The projection of one exact declaration of an inventory.
pub(crate) fn projection_of<'i>(
    inventory: &'i AuthoringInventory,
    occurrence: &Occurrence,
) -> Option<&'i IntentProjection> {
    position(inventory, occurrence).map(|index| inventory.declarations()[index].projection())
}

/// Whether a prior declaration and a current one mean the same: both
/// projections are known and equal.
pub(crate) fn same_meaning(
    prior: Option<&AuthoringInventory>,
    from: &Occurrence,
    current: &AuthoringInventory,
    to: &Occurrence,
) -> bool {
    let Some(prior) = prior else {
        return false;
    };
    match (projection_of(prior, from), projection_of(current, to)) {
        (Some(old), Some(new)) => old == new,
        _ => false,
    }
}
