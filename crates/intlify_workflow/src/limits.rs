// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The bounds the workflow captures, analyzes, keeps and publishes under.
//!
//! They are set together because each step takes what the one before it
//! produced: everything capturing takes in has to be analyzable, everything
//! kept has to be readable again, and the host has to acquire every captured
//! unit. The tests check that they still nest.

use std::fmt;

use intlify_authoring::AuthoringLimits;
use intlify_authoring_identity::IdentityLimits;
use intlify_authoring_js::JsAuthoringLimits;
use intlify_local_host::host::{HostLimits, StateLimits};
use intlify_local_host::AuthorityLimits;
use intlify_shared_json::decode;

use crate::sources::CaptureLimits;

/// A number of bytes as a person reads it.
pub(crate) struct Bytes(pub(crate) u64);

impl fmt::Display for Bytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        const MEBIBYTE: u64 = 1024 * 1024;
        if self.0.is_multiple_of(MEBIBYTE) {
            write!(f, "{} MiB", self.0 / MEBIBYTE)
        } else {
            // Up to the next tenth, so that what is over a bound reads so.
            let tenths = self.0.saturating_mul(10).div_ceil(MEBIBYTE);
            write!(f, "{}.{} MiB", tenths / 10, tenths % 10)
        }
    }
}

/// How much of the project's sources one invocation captures.
pub(crate) const CAPTURE_LIMITS: CaptureLimits = CaptureLimits {
    units: 4096,
    unit_bytes: 4 * 1024 * 1024,
    total_bytes: 64 * 1024 * 1024,
};

/// How much kept state one invocation reads.
pub(crate) const STATE_LIMITS: StateLimits = StateLimits {
    file_bytes: decode::MAX_BYTES as u64,
    // The state keeps a copy of each unit that was captured.
    sources: CAPTURE_LIMITS.units,
    // It holds marks, the most of them where each line is a line break alone.
    source_bytes: 2 * CAPTURE_LIMITS.unit_bytes,
    all_source_bytes: CAPTURE_LIMITS.total_bytes,
};

/// The most explicit choices one invocation confirms.
pub(crate) const CONFIRMATIONS: usize = 256;

/// The bounds analysis works within.
pub(crate) fn analysis_limits() -> JsAuthoringLimits {
    JsAuthoringLimits {
        units: 4096,
        unit_bytes: 4 * 1024 * 1024,
        total_bytes: 64 * 1024 * 1024,
        ast_nodes: 1 << 22,
        input_segments: 1 << 16,
        references: 1 << 14,
        exclusions: 1 << 14,
        parameter_bindings: 256,
        alias_chain: 16,
        tracked_origins: 1024,
        proof_steps: 1 << 22,
        annotation_bytes: 16 * 1024,
        // Each of them is counted, and a report shows as many as it has room
        // for, so this only keeps one file from taking all of `diagnostics`.
        undecided_strings: 1 << 16,
        authoring: authoring_limits(),
    }
    .validate()
    .expect("satisfiable bounds")
}

/// The bounds the shared authoring crate works within.
pub(crate) fn authoring_limits() -> AuthoringLimits {
    AuthoringLimits {
        declarations: 1 << 14,
        message_text_bytes: 64 * 1024,
        emitted_mf2_bytes: 128 * 1024,
        extraction_segments: 1 << 16,
        parameter_names: 64,
        parameter_name_bytes: 256,
        metadata_value_bytes: 16 * 1024,
        vocabulary_members: 256,
        projection_nodes: 1 << 16,
        projection_depth: 64,
        // A project that begins to use Intlify may have each of its strings
        // to decide about.
        diagnostics: 1 << 18,
    }
}

/// How much the identity crate admits, compiles and reconciles in one
/// invocation.
pub(crate) fn identity_limits() -> IdentityLimits {
    IdentityLimits {
        // The IDs of messages that are gone stay.
        entries: 1 << 16,
        // Each message may give way to another, whose ID is new.
        decisions: 1 << 15,
        lineage_links: 256,
        lineage_members: 1024,
        // Each decision carries the edit of its unit, so one line written at
        // the top of a unit gives as many edits as the unit has messages.
        // How much of this one file keeps is checked where it is written.
        source_edits: 1 << 15,
        replacements: 1 << 19,
        replacement_bytes: 64 * 1024 * 1024,
        history_steps: 64,
        candidates: 1 << 14,
        // Each message, and each one that is gone, may need its ID chosen.
        diagnostics: 1 << 15,
        targets: 1 << 14,
    }
}

/// The bounds of the in-memory host.
pub(crate) fn host_limits() -> HostLimits {
    HostLimits {
        identity: identity_limits(),
        authority: AuthorityLimits {
            principals: 1,
            sources: 4096,
            anchors: 4,
            // One for each explicit choice an invocation names.
            confirmations: CONFIRMATIONS as u64,
        },
        generations: 4,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_number_of_bytes_is_said_in_mebibytes_up_to_the_next_tenth() {
        let said = [
            0,
            1,
            1024 * 1024,
            1024 * 1024 + 1,
            3 * 1024 * 1024,
            4_141_900,
        ]
        .map(|bytes| Bytes(bytes).to_string());
        assert_eq!(
            said,
            ["0 MiB", "0.1 MiB", "1 MiB", "1.1 MiB", "3 MiB", "4.0 MiB"]
        );
    }

    #[test]
    fn everything_captured_can_be_analyzed() {
        let analysis = analysis_limits();
        assert!(CAPTURE_LIMITS.units as u64 <= analysis.units);
        assert!(CAPTURE_LIMITS.unit_bytes <= analysis.unit_bytes);
        assert!(CAPTURE_LIMITS.total_bytes <= analysis.total_bytes);
    }

    #[test]
    fn everything_kept_can_be_read_again() {
        // The state keeps the captured units and their bytes, one file each.
        const { assert!(CAPTURE_LIMITS.units <= STATE_LIMITS.sources) };
        const { assert!(2 * CAPTURE_LIMITS.unit_bytes <= STATE_LIMITS.source_bytes) };
        const { assert!(CAPTURE_LIMITS.total_bytes <= STATE_LIMITS.all_source_bytes) };
        // An edit may put in as much text as a unit has, of which JSON writes
        // a quote or a line break as two bytes.
        const { assert!(2 * CAPTURE_LIMITS.unit_bytes <= decode::MAX_ATOM_BYTES as u64) };
    }

    #[test]
    fn the_host_acquires_every_captured_unit_and_confirms_every_choice() {
        let host = host_limits();
        assert!(CAPTURE_LIMITS.units as u64 <= host.authority.sources);
        assert_eq!(host.authority.confirmations, CONFIRMATIONS as u64);
        assert_eq!(host.identity, identity_limits());
    }

    #[test]
    fn every_message_may_give_way_to_another_in_one_update() {
        let identity = identity_limits();
        let messages = analysis_limits().authoring.declarations;
        assert!(identity.entries >= 2 * messages);
        assert!(identity.decisions >= 2 * messages);
        assert!(identity.candidates >= messages);
        assert!(identity.source_edits >= identity.decisions);
        assert!(identity.replacements >= identity.source_edits);
        assert!(identity.diagnostics >= 2 * messages);
    }

    #[test]
    fn the_analysis_bounds_are_satisfiable() {
        assert_eq!(analysis_limits().authoring, authoring_limits());
    }
}
