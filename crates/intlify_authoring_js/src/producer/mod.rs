// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The steps of an invocation that never read host syntax.
//!
//! Nothing here imports the host parser or walks its tree. Admission works on
//! snapshots and bytes, reports address byte ranges, the hand-over takes the
//! candidates the recognizers found, and assembly takes each unit's record.

pub(crate) mod annotation;
pub(crate) mod assembly;
pub(crate) mod candidate;
pub(crate) mod failure;
pub(crate) mod hand_over;
pub(crate) mod record;
pub(crate) mod report;
pub(crate) mod unit;
