// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Builders the CLI's unit tests share: a temporary root that removes itself,
//! a link policy, and an exported artifact.

use std::ops::Deref;
use std::path::Path;

use intlify_contract::{LinkLimits, Locale};
use intlify_export::{
    ExportArtifact, ExportArtifactFormatVersion, ExportArtifactKind, ExportArtifactMetadata,
    ExportArtifactPath, ExportArtifactPayload, ExportMediaType,
};
use intlify_linker::{DynamicReferenceMode, LinkPolicy, LocaleFallback, PlacementPolicy};
use tempfile::{Builder, TempDir};

/// A temporary directory that is removed when the test drops it, even when
/// an assertion fails first.
pub(crate) struct TempRoot(TempDir);

impl TempRoot {
    /// Create an empty directory whose name starts with `intlify-cli-<name>-`.
    pub(crate) fn new(name: &str) -> Self {
        Self(
            Builder::new()
                .prefix(&format!("intlify-cli-{name}-"))
                .tempdir()
                .expect("a temporary root"),
        )
    }

    /// The directory's path.
    pub(crate) fn path(&self) -> &Path {
        self.0.path()
    }
}

impl Deref for TempRoot {
    type Target = Path;

    fn deref(&self) -> &Path {
        self.0.path()
    }
}

/// A link policy over `locales` and `fallbacks`, with compatible dynamic
/// references, duplicated placement and the default limits.
pub(crate) fn link_policy(locales: &[&str], fallbacks: Vec<LocaleFallback>) -> LinkPolicy {
    LinkPolicy::try_new(
        locales
            .iter()
            .map(|locale| Locale::try_new(*locale).unwrap())
            .collect(),
        fallbacks,
        Vec::new(),
        Vec::new(),
        DynamicReferenceMode::Compat,
        PlacementPolicy::Duplicate,
        &LinkLimits::default(),
    )
    .unwrap()
}

/// An exported artifact of the draft format at `path`, without
/// relationships.
pub(crate) fn export_artifact(
    path: &[&str],
    kind: &str,
    media: Option<&str>,
    payload: &[u8],
) -> ExportArtifact {
    ExportArtifact::new(
        ExportArtifactPath::try_new(path.iter().copied()).unwrap(),
        ExportArtifactKind::try_new(kind).unwrap(),
        ExportArtifactFormatVersion::DRAFT_V0_1,
        ExportArtifactPayload::try_new(payload.to_vec()).unwrap(),
        ExportArtifactMetadata::try_new(
            media.map(|value| ExportMediaType::try_new(value).unwrap()),
            Vec::new(),
        )
        .unwrap(),
    )
}

/// An ESM module artifact at `path`, of the kind and media type the ESM
/// exporter writes.
pub(crate) fn esm_module(path: &[&str], payload: &[u8]) -> ExportArtifact {
    export_artifact(
        path,
        "dev.intlify/esm-module",
        Some("text/javascript"),
        payload,
    )
}
