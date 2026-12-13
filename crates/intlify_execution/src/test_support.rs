// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Analyzing MF2 the way a source declaration or a candidate is analyzed,
//! for tests that need a message's projection and parameter names.

use intlify_authoring::{
    analyze_message, AnalysisWorkspace, AuthoringLimits, ByteRange, IntegrityDigest, MessageInput,
    MessageProjection, Occurrence, OccurrenceRole, OwnerIdentity, OwnerKind, SourceSnapshot,
    VersionedIdentity,
};
use intlify_shared_json::encoding::digest_bytes;

/// The projection of `mf2` and its canonical parameter names.
///
/// # Panics
///
/// Panics when `mf2` is not valid MF2.
pub(crate) fn analyzed(mf2: &str) -> (MessageProjection, Vec<String>) {
    let owner = OwnerIdentity::new(OwnerKind::Application, "execution-test").unwrap();
    let digest = IntegrityDigest::from_hash(digest_bytes(mf2.as_bytes()));
    let snapshot = SourceSnapshot::new(
        owner,
        "execution.test",
        &digest.as_str()[7..23],
        VersionedIdentity::literal("intlify-execution-test", "0"),
        mf2.len() as u64,
        digest.as_str(),
    )
    .unwrap();
    let occurrence = Occurrence::new(
        snapshot,
        ByteRange::new(0, mf2.len() as u64).unwrap(),
        OccurrenceRole::Mf2Declaration,
    )
    .unwrap();
    let analysis = analyze_message(
        MessageInput::Mf2(mf2),
        &occurrence,
        &limits(),
        &mut AnalysisWorkspace::new(),
    )
    .unwrap();
    let facts = analysis
        .facts()
        .filter(|_| !analysis.is_blocked())
        .unwrap_or_else(|| panic!("{mf2:?} is not valid: {:?}", analysis.diagnostics()));
    (facts.message().clone(), facts.parameters().to_vec())
}

fn limits() -> AuthoringLimits {
    AuthoringLimits {
        declarations: 1,
        message_text_bytes: 64 * 1024,
        emitted_mf2_bytes: 128 * 1024,
        extraction_segments: 4096,
        parameter_names: 64,
        parameter_name_bytes: 256,
        metadata_value_bytes: 16 * 1024,
        vocabulary_members: 256,
        projection_nodes: 1 << 16,
        projection_depth: 64,
        diagnostics: 256,
    }
}
