// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Following a value to what the author wrote.
//!
//! The tree of a unit is read once, into what the unit says of its values:
//! its [`Facts`], which need neither the tree nor another unit. What the names
//! and the values of all units of a scope hold is then settled at one time,
//! [`traces`], so that how the units import from each other changes only which
//! facts belong together. The analysis of a unit asks for the answers by where
//! in its source a value or a name is.

mod facts;
mod gather;
mod traced;

pub(crate) use self::facts::Facts;
pub(crate) use self::gather::facts;
#[cfg(test)]
pub(crate) use self::gather::value_symbol;
pub(crate) use self::traced::{traces, Import, Traced, Traces};
