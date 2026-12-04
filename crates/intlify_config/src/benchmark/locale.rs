// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Owner-local observations for the finite canonicalization slice. Symbolic
//! pins and fixture-content checksums are not production artifact identities.

use serde::{Deserialize, Serialize};

use crate::locale::fixtures::FixtureProvider;
use crate::locale::{Canonicalizer, VersionedIdentity};

use super::observation::{Digest, Frame};
use super::quantity::Quantity;

pub(super) type Core = Canonicalizer<FixtureProvider>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct VersionedPin {
    identity: String,
    revision: String,
}

impl VersionedPin {
    pub(super) fn of<Id: AsRef<str>>(reference: &VersionedIdentity<Id>) -> Self {
        Self {
            identity: reference.identity.as_ref().into(),
            revision: reference.revision.as_ref().into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DatasetPin {
    identity: String,
    declared_semantic_pin: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct InputFacts {
    scope: String,
    specification: VersionedPin,
    dataset: DatasetPin,
    provider: VersionedPin,
    provider_schema: VersionedPin,
    declared_artifact_pin: String,
    fixture_contents_observation: Digest,
    identifier_byte_limit: Quantity,
    identifier_byte_unit: String,
    provider_reuse: String,
    canonical_value_storage: String,
}

impl InputFacts {
    pub(super) fn observe(core: &Core) -> Self {
        let binding = core.binding();
        let rows = core.fixture_rows();
        let mut frame = Frame::new("finite-locale-provider-content");
        frame.uint(u64::try_from(rows.len()).expect("fixed finite provider table length"));
        for (input, canonical) in rows {
            frame.text(input);
            if let Some(canonical) = canonical {
                frame.uint(1);
                frame.text(canonical);
            } else {
                frame.uint(0);
            }
        }
        Self {
            scope: "finite-test-owned-provider-not-production-data".into(),
            specification: VersionedPin::of(&binding.pins.specification),
            dataset: DatasetPin {
                identity: binding.pins.dataset.identity.into(),
                declared_semantic_pin: binding.pins.dataset.semantic_digest.into(),
            },
            provider: VersionedPin::of(&binding.admission.provider),
            provider_schema: VersionedPin::of(&binding.admission.provider_schema),
            declared_artifact_pin: binding.admission.artifact.into(),
            fixture_contents_observation: frame.finish(),
            identifier_byte_limit: Quantity::new(core.max_identifier_bytes().get()),
            identifier_byte_unit: "utf8-octet".into(),
            provider_reuse: "resident-immutable-provider-reused-between-invocations".into(),
            canonical_value_storage: "result-shares-immutable-provider-storage".into(),
        }
    }
}
