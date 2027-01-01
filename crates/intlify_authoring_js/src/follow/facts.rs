// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! What a unit says of its values.
//!
//! It depends on the source of the unit, and on how that is read: by which
//! grammar, and with which names as intrinsics. No other unit changes it, and
//! it holds nothing of the tree it was read from.

use std::collections::BTreeMap;
use std::slice::from_ref;

/// The place of a value among those of its unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct ValueId(pub(super) u32);

/// The place of a name among those of its unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct NameId(pub(super) u32);

/// What one unit says of its values.
#[derive(Debug, Default)]
pub(crate) struct Facts {
    /// Each value that may be followed, after those it is made of.
    pub(super) values: Vec<Value>,
    /// Where each name is declared first.
    pub(super) names: Vec<u32>,
    /// The values that names are given where they are declared.
    pub(super) given: Vec<(NameId, ValueId)>,
    /// The names declared at the top level of the unit, which is where the
    /// names that units share are.
    pub(super) top: BTreeMap<String, NameId>,
}

/// One value that an expression, or a function, gives.
#[derive(Debug)]
pub(super) struct Value {
    /// Where it is written, without what changes nothing at run time around
    /// it.
    pub(super) at: (u32, u32),
    pub(super) is: Is,
}

/// What a value is made of.
#[derive(Debug)]
pub(super) enum Is {
    /// Text that somebody decided about: a call of `intent()` or
    /// `noIntent()`.
    Decided,
    /// What a name holds.
    Name(NameId),
    /// What a direct call of a name gives.
    Call(NameId),
    /// What an object holds at a name.
    Member { of: ValueId, name: String },
    /// One of two values.
    Either([ValueId; 2]),
    /// An object literal, with what it holds at each of its names. Where it
    /// has one twice, the last of them counts.
    Object(Vec<(String, ValueId)>),
    /// A function that gives one of these values each time it returns.
    Function(Vec<ValueId>),
}

impl Is {
    /// The values this one is made of.
    pub(super) fn parts(&self) -> impl Iterator<Item = ValueId> + '_ {
        let (values, members): (&[ValueId], &[(String, ValueId)]) = match self {
            Self::Decided | Self::Name(_) | Self::Call(_) => (&[], &[]),
            Self::Member { of, .. } => (from_ref(of), &[]),
            Self::Either(values) => (values, &[]),
            Self::Object(members) => (&[], members),
            Self::Function(returned) => (returned, &[]),
        };
        let members = members.iter().map(|(_, value)| *value);
        values.iter().copied().chain(members)
    }

    /// The name this one is read through.
    pub(super) const fn name(&self) -> Option<NameId> {
        match self {
            Self::Name(name) | Self::Call(name) => Some(*name),
            _ => None,
        }
    }
}
