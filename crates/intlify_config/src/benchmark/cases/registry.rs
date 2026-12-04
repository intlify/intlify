// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Checked-in finite fixture expectations, never learned from measured samples.
//! Only this gate constructs the private fixture passed to normal collection.
//! The registry pins logical observations, not machine performance or 017 IDs.

use serde::{Deserialize, Serialize};

use crate::benchmark::observation::{Digest, Frame, Observation};
use crate::benchmark::operation::Prepared;
use crate::benchmark::work::LogicalWork;

use super::context::{self, ContextFailure};
use super::prepare::{prepare, Candidate, PreparationFailure};
use super::{declarations, Declaration};

/// These expectations are the Workload Profile: every required case with the
/// digest of its input and its expected semantic checksum. Its identity and
/// revision enter each case's identity with that digest and checksum, so a
/// case whose input or expected result is rewritten in place is another
/// case.
const IDENTITY: &str = "intlify-config-profile-resolver-workloads";
const REVISION: &str = "0";
const OBSERVATION_CODEC: &str = "intlify-config-minimum-observation/0";
const EXPECTATIONS: &str = include_str!("expectations-v0.json");

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(in crate::benchmark) struct RegistryBinding {
    identity: String,
    revision: String,
    observation_codec: String,
}

impl RegistryBinding {
    /// The identity and revision of the Workload Profile.
    pub(in crate::benchmark) fn workload_profile(&self) -> (&str, &str) {
        (&self.identity, &self.revision)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Document {
    identity: String,
    revision: String,
    observation_codec: String,
    rows: Vec<FixtureExpectation>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(in crate::benchmark) struct FixtureExpectation {
    declaration: Declaration,
    input_context: Digest,
    result: Observation,
    logical_work: Digest,
    work: LogicalWork,
}

impl FixtureExpectation {
    pub(in crate::benchmark) fn declaration(&self) -> &Declaration {
        &self.declaration
    }

    /// The digest of the input the case prepares.
    pub(in crate::benchmark) fn input_context(&self) -> Digest {
        self.input_context
    }

    /// The semantic checksum the case's interval is expected to observe.
    pub(in crate::benchmark) fn result(&self) -> Observation {
        self.result
    }

    pub(in crate::benchmark) fn work(&self) -> &LogicalWork {
        &self.work
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::benchmark) enum RegistryFailure {
    Malformed,
    Identity,
    Revision,
    ObservationCodec,
    Inventory,
    LogicalWork,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    content = "detail",
    rename_all = "kebab-case",
    deny_unknown_fields
)]
pub(in crate::benchmark) enum FixtureFailure {
    UndeclaredCase,
    Preparation(PreparationFailure),
    Context(ContextFailure),
    InputContextMismatch,
    ObservationEncoding,
    ResultMismatch,
    LogicalWorkMismatch,
}

/// No Deserialize or external registry override: only the compiled owner
/// expectations may authorize fixtures used by ordinary benchmark collection.
pub(in crate::benchmark) struct Registry {
    binding: RegistryBinding,
    rows: Vec<FixtureExpectation>,
}

/// The operation and its expected observations remain immutable and inseparable.
/// There is no public constructor, Deserialize, mutable getter, or Profile output.
pub(in crate::benchmark) struct AdmittedFixture {
    declaration: Declaration,
    input_context: Digest,
    prepared: Prepared,
    expected: Observation,
    expected_work: LogicalWork,
}

impl Registry {
    pub(in crate::benchmark) fn load() -> Result<Self, RegistryFailure> {
        let document =
            serde_json::from_str(EXPECTATIONS).map_err(|_| RegistryFailure::Malformed)?;
        Self::admit_document(document)
    }

    fn admit_document(document: Document) -> Result<Self, RegistryFailure> {
        if document.identity != IDENTITY {
            return Err(RegistryFailure::Identity);
        }
        if document.revision != REVISION {
            return Err(RegistryFailure::Revision);
        }
        if document.observation_codec != OBSERVATION_CODEC {
            return Err(RegistryFailure::ObservationCodec);
        }
        // Exact order and equality detect missing, duplicate, unknown, moved,
        // or modified declarations, rather than accepting a valid prefix.
        let declared = declarations();
        if document.rows.len() != declared.len()
            || !document
                .rows
                .iter()
                .zip(declared)
                .all(|(row, case)| row.declaration == case)
        {
            return Err(RegistryFailure::Inventory);
        }
        for row in &document.rows {
            if work_digest(&row.work).map_err(|_| RegistryFailure::LogicalWork)? != row.logical_work
            {
                return Err(RegistryFailure::LogicalWork);
            }
        }
        Ok(Self {
            binding: RegistryBinding {
                identity: document.identity,
                revision: document.revision,
                observation_codec: document.observation_codec,
            },
            rows: document.rows,
        })
    }

    pub(in crate::benchmark) fn binding(&self) -> &RegistryBinding {
        &self.binding
    }

    pub(in crate::benchmark) fn declarations(&self) -> impl Iterator<Item = &Declaration> {
        self.rows.iter().map(|row| &row.declaration)
    }

    pub(in crate::benchmark) fn expectations(&self) -> &[FixtureExpectation] {
        &self.rows
    }

    pub(in crate::benchmark) fn prepare(
        &self,
        declaration: &Declaration,
    ) -> Result<AdmittedFixture, FixtureFailure> {
        // Check membership before allocating/preparing an operation.
        self.row(declaration)?;
        self.admit_candidate(prepare(declaration).map_err(FixtureFailure::Preparation)?)
    }

    fn row(&self, declaration: &Declaration) -> Result<&FixtureExpectation, FixtureFailure> {
        self.rows
            .iter()
            .find(|row| row.declaration == *declaration)
            .ok_or(FixtureFailure::UndeclaredCase)
    }

    fn admit_candidate(&self, candidate: Candidate) -> Result<AdmittedFixture, FixtureFailure> {
        let row = self.row(&candidate.declaration)?;
        let input_context = context::observe(&candidate).map_err(FixtureFailure::Context)?;
        if input_context != row.input_context {
            return Err(FixtureFailure::InputContextMismatch);
        }
        // Re-observe complete ordinary output, not cached candidate summaries.
        let result = candidate
            .output
            .observe()
            .map_err(|_| FixtureFailure::ObservationEncoding)?;
        if result != row.result || candidate.observation != row.result {
            return Err(FixtureFailure::ResultMismatch);
        }
        let work = LogicalWork::observe(&candidate.prepared, &candidate.output)
            .map_err(|_| FixtureFailure::ObservationEncoding)?;
        if work_digest(&work)? != row.logical_work
            || !work.matches_expected(&row.work)
            || !work.matches_expected(&candidate.logical_work)
        {
            return Err(FixtureFailure::LogicalWorkMismatch);
        }
        Ok(AdmittedFixture {
            declaration: candidate.declaration,
            input_context,
            prepared: candidate.prepared,
            expected: row.result,
            expected_work: row.work.clone(),
        })
    }
}

impl AdmittedFixture {
    pub(in crate::benchmark) fn declaration(&self) -> &Declaration {
        &self.declaration
    }
    pub(in crate::benchmark) fn input_context(&self) -> Digest {
        self.input_context
    }
    pub(in crate::benchmark) fn prepared(&self) -> &Prepared {
        &self.prepared
    }
    pub(in crate::benchmark) fn expected(&self) -> Observation {
        self.expected
    }
    pub(in crate::benchmark) fn expected_work(&self) -> &LogicalWork {
        &self.expected_work
    }
}

fn work_digest(work: &LogicalWork) -> Result<Digest, FixtureFailure> {
    let mut frame = Frame::new("fixture-logical-work");
    frame.json(&serde_json::to_value(work).map_err(|_| FixtureFailure::ObservationEncoding)?);
    Ok(frame.finish())
}

#[cfg(test)]
mod tests;
