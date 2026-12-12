// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Design 016's continuity, newness and absence, checked against evidence.
//!
//! An Intent ID continues across an edit or a move only when the edit is
//! verified and carries exactly one old declaration onto exactly one current
//! one: intact, or, by the place rule, replaced or only met at its ends by
//! one that means the same. A declaration is new only when the base has no
//! history, or the edit shows its text was inserted and no old declaration
//! the same replacement met is left without a continuation. A declaration
//! is gone only when a complete inventory agrees with the host's membership
//! and an edit or a removed unit shows it went, without text that may hold
//! what it became. One update that both removes a declaration and adds one
//! that means the same shows neither: the message may have moved. Anything
//! short of that stays unresolved: missing evidence is never read as proof
//! of the opposite.

mod bases;
mod edit;
mod evidence;
mod inputs;
mod place;
mod sources;

pub use bases::{verify_bases, BasisGap, BasisReport, BasisVerdict, ContinuityFailure};
pub(crate) use edit::{carried_by, texts_meeting};
pub use edit::{
    fate, inserted, is_edit_replay_profile, replay, RangeFate, ReplayGap, EDIT_REPLAY_PROFILE,
    EDIT_REPLAY_REVISION,
};
pub(crate) use evidence::{Claims, Evidence, Falls};
pub(crate) use inputs::{automatic, check_previous, check_supplied};
pub use inputs::{ContinuityInputs, EditSetFailure, PreviousUpdate};
pub(crate) use place::{meeting, projection_of, replaced_target, same_meaning};
pub use sources::{RetainedSourceFailure, RetainedSources};
