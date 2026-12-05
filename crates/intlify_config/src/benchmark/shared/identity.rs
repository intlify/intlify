// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The instance-identity domains this owner registers.
//!
//! The common domains, the Measurement Case presentation, and the governing
//! specification belong to `intlify_measurement`. This module only registers
//! the two domains this owner owns, names the source an ordinary run draws
//! its instance values from, and narrows the shared names to the visibility
//! used inside the measurement implementation.

pub(in crate::benchmark) use intlify_measurement::identity::{
    CaseIdentity, IdentityFailure, InstanceSource, NativeChecksum, OwnerLabel, OwnerRecordIdentity,
    RecordIdentity, Token, VersionedIdentity,
};

/// The operating system's randomness, which an ordinary run draws every value
/// it issues before capture from: the nonce that binds its captures, and the
/// identities of its runner, its Plan, its measurement run, and its owner
/// result. No timestamp, process identifier, host name, or caller input enters
/// a value. Elsewhere than on Linux and macOS nothing is drawn, and the run
/// fails explicitly rather than selecting another source.
pub(in crate::benchmark) struct SystemEntropy;

impl InstanceSource for SystemEntropy {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn draw(&mut self) -> Result<[u8; 32], IdentityFailure> {
        let mut value = [0; 32];
        getrandom::fill(&mut value).map_err(|_| IdentityFailure::EntropyUnavailable)?;
        Ok(value)
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    fn draw(&mut self) -> Result<[u8; 32], IdentityFailure> {
        Err(IdentityFailure::EntropyUnavailable)
    }
}

/// Native schema v1 explicitly gives one fresh immutable ID to the one-shot
/// owner result. The native content checksum remains independently retained.
pub(in crate::benchmark) const OWNER_RESULT_DOMAIN: &str = "intlify-config-owner-result-v0";

/// Per-run local harness instance, not a machine identity or qualification.
pub(in crate::benchmark) const LOCAL_RUNNER_DOMAIN: &str =
    "intlify-config-local-runner-instance-v0";
