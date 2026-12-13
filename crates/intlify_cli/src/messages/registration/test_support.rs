// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! What the registration tests share: a temporary project whose delivery
//! output is `generated/messages`, and the ESM target that writes there.

use std::path::{Path, PathBuf};

use crate::messages::delivery::{
    DeliveryTargetInput, ResolvedDeliveryTarget, ResolvedDeliveryTargets,
};
use crate::test_support::{link_policy, TempRoot};

/// A temporary project root, removed when the test drops it.
pub(super) struct TempProject(TempRoot);

impl TempProject {
    pub(super) fn new() -> Self {
        Self(TempRoot::new("registration"))
    }

    pub(super) fn path(&self) -> &Path {
        self.0.path()
    }

    /// The output root of [`target`].
    pub(super) fn output(&self) -> PathBuf {
        self.path().join("generated/messages")
    }

    /// The directory that holds [`TempProject::output`].
    pub(super) fn output_parent(&self) -> PathBuf {
        self.path().join("generated")
    }
}

/// The ESM delivery target `web`, which writes below `generated/messages`.
pub(super) fn target() -> ResolvedDeliveryTarget {
    ResolvedDeliveryTargets::try_new(
        &[DeliveryTargetInput::new(
            "web",
            "esm",
            "generated/messages",
            &[],
            None,
        )],
        &link_policy(&["en"], Vec::new()),
    )
    .unwrap()
    .targets()[0]
        .clone()
}
