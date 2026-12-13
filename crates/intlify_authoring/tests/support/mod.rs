// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Inputs the integration tests share: the bounds, the owner, and one
//! occurrence to analyze messages at.

#![allow(dead_code, reason = "each test file uses its own subset")]

use intlify_authoring::{
    AuthoringLimits, ByteRange, Occurrence, OccurrenceRole, OwnerIdentity, OwnerKind,
    SourceSnapshot, VersionedIdentity,
};

/// Bounds generous enough for every fixture.
pub fn limits() -> AuthoringLimits {
    AuthoringLimits {
        declarations: 1024,
        message_text_bytes: 64 * 1024,
        emitted_mf2_bytes: 128 * 1024,
        extraction_segments: 4096,
        parameter_names: 64,
        parameter_name_bytes: 256,
        metadata_value_bytes: 4096,
        vocabulary_members: 256,
        projection_nodes: 4096,
        projection_depth: 32,
        diagnostics: 256,
    }
    .validate()
    .expect("satisfiable bounds")
}

/// The application the fixtures belong to.
pub fn owner() -> OwnerIdentity {
    OwnerIdentity::new(OwnerKind::Application, "storefront").expect("checked project id")
}

/// A user-interface literal at the start of a 4096-byte snapshot.
pub fn occurrence() -> Occurrence {
    let source = SourceSnapshot::new(
        OwnerIdentity::new(OwnerKind::Application, "storefront").expect("checked project id"),
        "checkout",
        "1",
        VersionedIdentity::literal("intlify-fixture-grammar", "0"),
        4096,
        &format!("sha256:{}", "0".repeat(64)),
    )
    .expect("checked snapshot");
    Occurrence::new(
        source,
        ByteRange::new(0, 16).expect("forward range"),
        OccurrenceRole::UiLiteral,
    )
    .expect("range inside the snapshot")
}
