// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Design 017's representations of the resolver inputs that 015
//! Implementation Phase 3 admits besides configuration and canonicalization
//! data: each one's closed shape, its digests, and its reader. 015 owns the
//! checks over what a reader returns and every Finding, in `resolver`. Nothing
//! here acquires bytes; the caller hands them over.

use intlify_shared_json::token::{hex, Token};
use serde_json::{Map, Value};

use crate::references::{valid_semantic_digest, SEMANTIC_DIGEST_PATTERN};

pub(crate) mod collection;
pub(crate) mod content;
pub(crate) mod envelope;
pub(crate) mod verification;
pub(crate) mod vocabulary;

#[cfg(any(test, feature = "vectors"))]
pub mod vectors;

intlify_shared_json::shared_string_type!(
    pub(crate) SemanticDigest,
    valid_semantic_digest,
    SEMANTIC_DIGEST_PATTERN,
    "invalid semantic digest"
);

impl SemanticDigest {
    /// Present a complete SHA-256 result in its `sha256:` spelling.
    pub(crate) fn from_hash(bytes: [u8; 32]) -> Self {
        Self(format!("sha256:{}", hex(bytes)))
    }
}

/// An in-memory length as the `u64` the limits are written in.
pub(crate) fn count(length: usize) -> u64 {
    u64::try_from(length).expect("an in-memory length fits u64")
}

/// Whether `object` has exactly `members`, in any order.
pub(crate) fn exactly(object: &Map<String, Value>, members: &[&str]) -> bool {
    object.len() == members.len() && members.iter().all(|member| object.contains_key(*member))
}

/// The object `value` is when it has exactly `members`.
pub(crate) fn closed<'a>(value: &'a Value, members: &[&str]) -> Option<&'a Map<String, Value>> {
    value.as_object().filter(|object| exactly(object, members))
}

/// The token `value` spells, when it is a string in the token grammar.
pub(crate) fn token(value: &Value) -> Option<Token> {
    value.as_str().and_then(|text| Token::new(text).ok())
}

pub(crate) use intlify_shared_json::decode::depth;
