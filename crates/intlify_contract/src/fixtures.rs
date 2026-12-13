// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Builders for the artifacts of this contract, for the tests of this crate
//! and of the crates that link or export them.
//!
//! The `test-support` feature compiles this module; only development
//! dependencies turn it on. Every builder unwraps, because a fixture that
//! does not construct is a broken test.

use crate::{
    ArtifactNamespace, ArtifactVersion, CatalogKey, CatalogKeyDomain, CatalogScopeId,
    DeliveryUnitId, EntryReference, EntryStructuralPath, FingerprintAlgorithm, FingerprintDigest,
    InputFingerprint, LinkLimits, Locale, MessageDefinition, MessageDefinitionArtifact,
    MessagePayload, MessageReference, MessageReferenceArtifact, MessageSelector,
    PortablePathSegment, PortableRelativePath, ProducerId, ProducerIdentity, ProducerRevision,
    ReferenceArtifactIdentity, ReferenceArtifactSegment, SourceDocumentIdentity,
};

/// The producer `id` at `revision`.
#[must_use]
pub fn producer(id: &str, revision: &str) -> ProducerIdentity {
    ProducerIdentity::new(
        ProducerId::try_new(id).unwrap(),
        ProducerRevision::try_new(revision).unwrap(),
    )
}

/// One definition of `key` in `locale`, read from the entry at
/// `structural_path`.
#[must_use]
pub fn definition(
    scope: CatalogScopeId,
    domain: CatalogKeyDomain,
    key: CatalogKey,
    locale: &str,
    message: &str,
    structural_path: &str,
    occurrence: u32,
) -> MessageDefinition {
    MessageDefinition::try_new(
        scope,
        domain,
        key,
        Locale::try_new(locale).unwrap(),
        MessagePayload::try_new(message).unwrap(),
        EntryReference::new(
            EntryStructuralPath::try_new(structural_path).unwrap(),
            occurrence,
        ),
    )
    .unwrap()
}

/// A draft definition artifact of the project source at `source`, with no
/// logical aliases, an all-zero input fingerprint and the default limits.
#[must_use]
pub fn definition_artifact(
    producer: ProducerIdentity,
    source: &[&str],
    definitions: Vec<MessageDefinition>,
) -> MessageDefinitionArtifact {
    let path = PortableRelativePath::try_new(
        source
            .iter()
            .map(|segment| PortablePathSegment::try_new(*segment).unwrap())
            .collect(),
    )
    .unwrap();
    MessageDefinitionArtifact::try_new(
        ArtifactVersion::DRAFT_V0_1,
        producer,
        SourceDocumentIdentity::new(ArtifactNamespace::Project, path),
        Vec::new(),
        InputFingerprint::new(
            FingerprintAlgorithm::Blake3_256,
            FingerprintDigest::new([0; 32]),
        ),
        definitions,
        &LinkLimits::default(),
    )
    .unwrap()
}

/// One exact reference to `key`, without a reason or an origin.
#[must_use]
pub fn exact_reference(
    scope: CatalogScopeId,
    domain: CatalogKeyDomain,
    key: CatalogKey,
) -> MessageReference {
    MessageReference::try_new(scope, domain, MessageSelector::Exact(key), None, None).unwrap()
}

/// A draft reference artifact of the project identity `identity`, with the
/// default limits.
#[must_use]
pub fn reference_artifact(
    producer: ProducerIdentity,
    identity: &[&str],
    delivery_unit: DeliveryUnitId,
    references: Vec<MessageReference>,
) -> MessageReferenceArtifact {
    MessageReferenceArtifact::try_new(
        ArtifactVersion::DRAFT_V0_1,
        producer,
        ReferenceArtifactIdentity::try_new(
            ArtifactNamespace::Project,
            identity
                .iter()
                .map(|segment| ReferenceArtifactSegment::try_new(*segment).unwrap())
                .collect(),
        )
        .unwrap(),
        delivery_unit,
        references,
        &LinkLimits::default(),
    )
    .unwrap()
}
