// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Finite inputs of one file entry's complete invocation for 015's Evidence
//! materialization stages: 015's example as the resolver's tests submit it,
//! profile `app` of the complete fixture configuration with every policy and
//! Target Profile it names submitted once and each reference naming one
//! exactly, and one change of it for each kind of outcome a stage reports:
//! blocking Findings after materialization, many Findings, no value, and a
//! Shared domain its bound exhausts.
//! Every reference's semantic digest is computed from the envelope it names,
//! never written by hand.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::artifacts::content::sample;
use crate::artifacts::envelope::{envelope_of, ArtifactKind};
use crate::benchmark::work::WorkKind;
use crate::input_limits::Bound;
use crate::locale::VersionedIdentity;
use crate::profile_fixtures::complete_config;
use crate::resolver::capability::EvidenceMetadataLimits;
use crate::resolver::evaluation::ExhaustedBound;
use crate::resolver::evidence_metadata::fixtures::{unbounded, with};
use crate::resolver::evidence_metadata::MetadataBound;
use crate::resolver::limits::{BoundId, Group, ResolutionLimits};
use crate::resolver::specification::SpecificationInput;

use super::policy_inputs::{capacity, reference_value, selected_policy, tuple_of};
use super::{LimitEdge, LimitKind};

/// Each bound the Shared projection stage counts itself, and the recipe
/// whose count of it is at least 2, so that its first-over edge is a bound:
/// the Finding and cause counts are the blocked recipe's, the others the
/// example's. A collision comparison under SHA-256 is never counted, so it
/// has no edge (plan 025 decisions #256 and #263).
pub(in crate::benchmark) const SHARED_EDGES: [(LimitKind, EvidenceRecipe); 10] = [
    (LimitKind::SharedFindingOccurrences, EvidenceRecipe::Blocked),
    (LimitKind::SharedFindings, EvidenceRecipe::Blocked),
    (
        LimitKind::SharedEvaluationStatusEntries,
        EvidenceRecipe::Storefront,
    ),
    (
        LimitKind::SharedSuppressionCausesPerStatus,
        EvidenceRecipe::Blocked,
    ),
    (
        LimitKind::SharedSuppressionCauseOccurrences,
        EvidenceRecipe::Blocked,
    ),
    (LimitKind::SharedRecords, EvidenceRecipe::Storefront),
    (
        LimitKind::SharedTotalCanonicalBytes,
        EvidenceRecipe::Storefront,
    ),
    (
        LimitKind::SharedScopeSubjectOccurrences,
        EvidenceRecipe::Storefront,
    ),
    (
        LimitKind::SharedScopeTokenInputs,
        EvidenceRecipe::Storefront,
    ),
    (
        LimitKind::SharedScopeMetadataWorkUnits,
        EvidenceRecipe::Storefront,
    ),
];

/// Each bound the Entry projection stage counts itself, and the recipe whose
/// count of it is at least 2: the Entry Finding, related Evidence, and cause
/// counts are the inadmissible recipe's, the others the example's, whose
/// largest path is one Evidence cannot do without. A collision comparison
/// under SHA-256 is never counted, so it has no edge (plan 025 decisions
/// #256 and #264).
pub(in crate::benchmark) const ENTRY_EDGES: [(LimitKind, EvidenceRecipe); 16] = [
    (
        LimitKind::EntryFindingOccurrences,
        EvidenceRecipe::Inadmissible,
    ),
    (LimitKind::EntryFindings, EvidenceRecipe::Inadmissible),
    (
        LimitKind::EntryRelatedEvidencePerOccurrenceGroup,
        EvidenceRecipe::Inadmissible,
    ),
    (
        LimitKind::EntryRelatedEvidenceOccurrences,
        EvidenceRecipe::Inadmissible,
    ),
    (
        LimitKind::EntrySingleEvidenceBytes,
        EvidenceRecipe::Inadmissible,
    ),
    (
        LimitKind::EntryTotalEvidenceBytes,
        EvidenceRecipe::Inadmissible,
    ),
    (
        LimitKind::EntryEvaluationStatusEntries,
        EvidenceRecipe::Storefront,
    ),
    (
        LimitKind::EntrySuppressionCausesPerStatus,
        EvidenceRecipe::Inadmissible,
    ),
    (
        LimitKind::EntrySuppressionCauseOccurrences,
        EvidenceRecipe::Inadmissible,
    ),
    (LimitKind::EntryRecords, EvidenceRecipe::Storefront),
    (
        LimitKind::EntryTotalCanonicalBytes,
        EvidenceRecipe::Storefront,
    ),
    (
        LimitKind::InvocationLogicalPathSegments,
        EvidenceRecipe::Storefront,
    ),
    (
        LimitKind::InvocationLogicalPathCanonicalBytes,
        EvidenceRecipe::Storefront,
    ),
    (
        LimitKind::InvocationSubjectOccurrences,
        EvidenceRecipe::Storefront,
    ),
    (LimitKind::InvocationTokenInputs, EvidenceRecipe::Storefront),
    (
        LimitKind::InvocationMetadataWorkUnits,
        EvidenceRecipe::Storefront,
    ),
];

/// The edges of each diagnostic bound of the Entry domain that only the
/// selected policy governs in its case, on a recipe whose policy Phase 4
/// admits, which then recounts every slice the capability committed before:
/// the occurrences and Evidence of the blocked recipe's Findings after
/// materialization; the relations of the selector's Finding past the
/// policy's Profile ID bound; the one Finding an unsupported specification
/// assertion leaves beside an admitted policy, which has no first-over edge,
/// since no admitted policy follows two Entry Findings; and the example's
/// statuses, every one before the admission, whose exact edge both
/// authorities share in the rows above, so that only their first-over edge
/// is the policy's alone. The capability keeps room for every count.
pub(in crate::benchmark) const POLICY_ENTRY_EDGES: [(LimitKind, EvidenceRecipe, &[LimitEdge]); 7] = {
    use EvidenceRecipe as R;
    use LimitKind as K;
    const BOTH: &[LimitEdge] = &[LimitEdge::Exact, LimitEdge::FirstOver];
    [
        (K::PolicyEntryFindingOccurrences, R::Blocked, BOTH),
        (
            K::PolicyEntryFindings,
            R::UnsupportedProfileRevision,
            &[LimitEdge::Exact],
        ),
        (
            K::PolicyEntryRelatedEvidencePerOccurrenceGroup,
            R::SelectorPastPolicy,
            BOTH,
        ),
        (
            K::PolicyEntryRelatedEvidenceOccurrences,
            R::SelectorPastPolicy,
            BOTH,
        ),
        (K::PolicyEntrySingleEvidenceBytes, R::Blocked, BOTH),
        (K::PolicyEntryTotalEvidenceBytes, R::Blocked, BOTH),
        (
            K::PolicyEntryEvaluationStatusEntries,
            R::Storefront,
            &[LimitEdge::FirstOver],
        ),
    ]
};

/// The edges of each diagnostic bound of the Entry domain that only the
/// capability governs in its case, on the inadmissible recipe, which has no
/// value and so no policy.
pub(in crate::benchmark) const CAPABILITY_ENTRY_EDGES: [(LimitKind, EvidenceRecipe, &[LimitEdge]);
    2] = [
    (
        LimitKind::CapabilityEntryRecords,
        EvidenceRecipe::Inadmissible,
        &[LimitEdge::Exact, LimitEdge::FirstOver],
    ),
    (
        LimitKind::CapabilityEntryTotalCanonicalBytes,
        EvidenceRecipe::Inadmissible,
        &[LimitEdge::Exact, LimitEdge::FirstOver],
    ),
];

/// Each diagnostic bound of the Shared domain on the recipe whose value
/// admits no policy, so that only the capability governs every slice.
pub(in crate::benchmark) const CAPABILITY_SHARED_EDGES: [(LimitKind, EvidenceRecipe); 7] = [
    (
        LimitKind::CapabilitySharedFindingOccurrences,
        EvidenceRecipe::NoPolicy,
    ),
    (
        LimitKind::CapabilitySharedFindings,
        EvidenceRecipe::NoPolicy,
    ),
    (
        LimitKind::CapabilitySharedEvaluationStatusEntries,
        EvidenceRecipe::NoPolicy,
    ),
    (
        LimitKind::CapabilitySharedSuppressionCausesPerStatus,
        EvidenceRecipe::NoPolicy,
    ),
    (
        LimitKind::CapabilitySharedSuppressionCauseOccurrences,
        EvidenceRecipe::NoPolicy,
    ),
    (LimitKind::CapabilitySharedRecords, EvidenceRecipe::NoPolicy),
    (
        LimitKind::CapabilitySharedTotalCanonicalBytes,
        EvidenceRecipe::NoPolicy,
    ),
];

/// A bound an Evidence projection stage counts: one of a diagnostic domain's,
/// which both the capability and the selected policy set, or only the policy
/// while the capability keeps room for every count; or one of the
/// `evidenceMetadata` counts, which only the capability sets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::benchmark) enum EvidenceBound {
    Diagnostic(Group, &'static str),
    PolicyDiagnostic(Group, &'static str),
    Metadata(MetadataBound),
}

impl EvidenceBound {
    /// The bound `kind` names and the work kind that counts it, in its unit.
    pub(in crate::benchmark) fn of(kind: LimitKind) -> Option<(Self, WorkKind)> {
        let shared = |name| Self::Diagnostic(Group::DiagnosticsShared, name);
        let entry = |name| Self::Diagnostic(Group::DiagnosticsEntry, name);
        let policy = |name| Self::PolicyDiagnostic(Group::DiagnosticsEntry, name);
        Some(match kind {
            LimitKind::PolicyEntryFindingOccurrences => (
                policy("maxFindingOccurrences"),
                WorkKind::EntryEvidenceFindingCandidates,
            ),
            LimitKind::PolicyEntryFindings => {
                (policy("maxFindings"), WorkKind::EntryEvidenceFindings)
            }
            LimitKind::PolicyEntryRelatedEvidencePerOccurrenceGroup => (
                policy("maxRelatedEvidencePerOccurrenceGroup"),
                WorkKind::EntryEvidenceMaximumRelatedEvidencePerOccurrenceGroup,
            ),
            LimitKind::PolicyEntryRelatedEvidenceOccurrences => (
                policy("maxRelatedEvidenceOccurrences"),
                WorkKind::EntryEvidenceRelatedEvidenceOccurrences,
            ),
            LimitKind::PolicyEntrySingleEvidenceBytes => (
                policy("maxSingleEvidenceBytes"),
                WorkKind::EntryEvidenceMaximumSingleEvidenceBytes,
            ),
            LimitKind::PolicyEntryTotalEvidenceBytes => (
                policy("maxTotalEvidenceBytes"),
                WorkKind::EntryEvidenceTotalEvidenceBytes,
            ),
            LimitKind::PolicyEntryEvaluationStatusEntries => (
                policy("maxEvaluationStatusEntries"),
                WorkKind::EntryEvidenceEvaluationStatuses,
            ),
            LimitKind::SharedFindingOccurrences | LimitKind::CapabilitySharedFindingOccurrences => {
                (
                    shared("maxFindingOccurrences"),
                    WorkKind::SharedEvidenceFindingCandidates,
                )
            }
            LimitKind::SharedFindings | LimitKind::CapabilitySharedFindings => {
                (shared("maxFindings"), WorkKind::SharedEvidenceFindings)
            }
            LimitKind::SharedEvaluationStatusEntries
            | LimitKind::CapabilitySharedEvaluationStatusEntries => (
                shared("maxEvaluationStatusEntries"),
                WorkKind::SharedEvidenceEvaluationStatuses,
            ),
            LimitKind::SharedSuppressionCausesPerStatus
            | LimitKind::CapabilitySharedSuppressionCausesPerStatus => (
                shared("maxSuppressionCausesPerStatus"),
                WorkKind::SharedEvidenceMaximumCausesPerStatus,
            ),
            LimitKind::SharedSuppressionCauseOccurrences
            | LimitKind::CapabilitySharedSuppressionCauseOccurrences => (
                shared("maxSuppressionCauseOccurrences"),
                WorkKind::SharedEvidenceCauseOccurrences,
            ),
            LimitKind::SharedRecords | LimitKind::CapabilitySharedRecords => {
                (shared("maxRecords"), WorkKind::SharedEvidenceRecords)
            }
            LimitKind::SharedTotalCanonicalBytes
            | LimitKind::CapabilitySharedTotalCanonicalBytes => (
                shared("maxTotalCanonicalBytes"),
                WorkKind::SharedEvidenceCanonicalBytes,
            ),
            LimitKind::SharedScopeSubjectOccurrences => (
                Self::Metadata(MetadataBound::SubjectOccurrences),
                WorkKind::SharedEvidenceSubjectOccurrences,
            ),
            LimitKind::SharedScopeTokenInputs => (
                Self::Metadata(MetadataBound::TokenInputs),
                WorkKind::SharedEvidenceTokenInputs,
            ),
            LimitKind::SharedScopeMetadataWorkUnits => (
                Self::Metadata(MetadataBound::MetadataWorkUnits),
                WorkKind::SharedEvidenceMetadataWorkUnits,
            ),
            LimitKind::EntryFindingOccurrences => (
                entry("maxFindingOccurrences"),
                WorkKind::EntryEvidenceFindingCandidates,
            ),
            LimitKind::EntryFindings => (entry("maxFindings"), WorkKind::EntryEvidenceFindings),
            LimitKind::EntryRelatedEvidencePerOccurrenceGroup => (
                entry("maxRelatedEvidencePerOccurrenceGroup"),
                WorkKind::EntryEvidenceMaximumRelatedEvidencePerOccurrenceGroup,
            ),
            LimitKind::EntryRelatedEvidenceOccurrences => (
                entry("maxRelatedEvidenceOccurrences"),
                WorkKind::EntryEvidenceRelatedEvidenceOccurrences,
            ),
            LimitKind::EntrySingleEvidenceBytes => (
                entry("maxSingleEvidenceBytes"),
                WorkKind::EntryEvidenceMaximumSingleEvidenceBytes,
            ),
            LimitKind::EntryTotalEvidenceBytes => (
                entry("maxTotalEvidenceBytes"),
                WorkKind::EntryEvidenceTotalEvidenceBytes,
            ),
            LimitKind::EntryEvaluationStatusEntries => (
                entry("maxEvaluationStatusEntries"),
                WorkKind::EntryEvidenceEvaluationStatuses,
            ),
            LimitKind::EntrySuppressionCausesPerStatus => (
                entry("maxSuppressionCausesPerStatus"),
                WorkKind::EntryEvidenceMaximumCausesPerStatus,
            ),
            LimitKind::EntrySuppressionCauseOccurrences => (
                entry("maxSuppressionCauseOccurrences"),
                WorkKind::EntryEvidenceCauseOccurrences,
            ),
            LimitKind::EntryRecords | LimitKind::CapabilityEntryRecords => {
                (entry("maxRecords"), WorkKind::EntryEvidenceRecords)
            }
            LimitKind::EntryTotalCanonicalBytes | LimitKind::CapabilityEntryTotalCanonicalBytes => {
                (
                    entry("maxTotalCanonicalBytes"),
                    WorkKind::EntryEvidenceCanonicalBytes,
                )
            }
            LimitKind::InvocationLogicalPathSegments => (
                Self::Metadata(MetadataBound::LogicalPathSegments),
                WorkKind::EntryEvidenceMaximumLogicalPathSegments,
            ),
            LimitKind::InvocationLogicalPathCanonicalBytes => (
                Self::Metadata(MetadataBound::LogicalPathCanonicalBytes),
                WorkKind::EntryEvidenceMaximumLogicalPathCanonicalBytes,
            ),
            LimitKind::InvocationSubjectOccurrences => (
                Self::Metadata(MetadataBound::SubjectOccurrences),
                WorkKind::EntryEvidenceSubjectOccurrences,
            ),
            LimitKind::InvocationTokenInputs => (
                Self::Metadata(MetadataBound::TokenInputs),
                WorkKind::EntryEvidenceTokenInputs,
            ),
            LimitKind::InvocationMetadataWorkUnits => (
                Self::Metadata(MetadataBound::MetadataWorkUnits),
                WorkKind::EntryEvidenceMetadataWorkUnits,
            ),
            _ => return None,
        })
    }

    /// The bound an exhausted domain's terminal Finding names.
    pub(in crate::benchmark) fn exhausted(self) -> ExhaustedBound {
        match self {
            Self::Diagnostic(group, name) | Self::PolicyDiagnostic(group, name) => {
                ExhaustedBound::Domain(BoundId { group, name })
            }
            Self::Metadata(bound) => ExhaustedBound::Capability(bound.id()),
        }
    }

    /// `recipe`'s bounds with this bound at `limit`: the capability's, the
    /// selected policy's, and the capability's `evidenceMetadata` bounds.
    pub(in crate::benchmark) fn limits(
        self,
        recipe: EvidenceRecipe,
        limit: Bound,
    ) -> (ResolutionLimits, ResolutionLimits, EvidenceMetadataLimits) {
        let at = |limits: ResolutionLimits, group: Group, name: &str| {
            let bounds = limits.bounds();
            ResolutionLimits::from_bounds(|id| {
                if id.group == group && id.name == name {
                    Some(limit)
                } else {
                    bounds
                        .iter()
                        .find(|(bound, _)| *bound == id)
                        .map(|&(_, value)| value)
                }
            })
            .expect("every bound of the limits is set")
        };
        let (capability, policy) = (recipe.capability_limits(), recipe.limits());
        match self {
            Self::Diagnostic(group, name) => (
                at(capability, group, name),
                at(policy, group, name),
                unbounded(),
            ),
            Self::PolicyDiagnostic(group, name) => {
                (capability, at(policy, group, name), unbounded())
            }
            Self::Metadata(bound) => (capability, policy, with(bound, limit.get())),
        }
    }
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "kebab-case")]
pub(in crate::benchmark) enum EvidenceRecipe {
    /// 015's example: no Finding.
    Storefront,
    /// The example without its project default and with an invalid target
    /// locale: blocking Findings after materialization, neither of which
    /// holds the other back (plan 025 interpretation #252).
    Blocked,
    /// The example with [`DENSE`] more targets, each requesting a locale
    /// outside the project's that its Target Profile has no direction for:
    /// many Findings, each of a target of its own.
    Dense,
    /// The example's file without its last byte, which is no JSON: no value,
    /// so no unit reports into the Shared domain (plan 025 decision #260).
    Malformed,
    /// The example under a Shared `maxRecords` its Shared records outgrow:
    /// the Shared domain is exhausted, so the bundle is incomplete and the
    /// outcome blocked (plan 025 decision #262).
    Truncated,
    /// The example's file with its project default three times and a locale
    /// string a lone surrogate: two Entry Findings, one of the duplicate
    /// members, whose two occurrences each relate the other two, and one of
    /// the string that is no JSON-compatible value, and the statuses that
    /// wait on both name both as causes; no value (plan 025 decision #264).
    Inadmissible,
    /// The example under a selected policy whose `maxProfileIdBytes` is
    /// below `app`, which the capability admits: Phase 4 admits the policy,
    /// and its rechecks of the declared Profile ID and of the selector each
    /// find a Finding, the selector's observed beside the declarations and
    /// the policy; the policy is not confirmed, so no later phase runs.
    SelectorPastPolicy,
    /// The example asserting another revision of the project profile
    /// specification than the one supported: one Entry Finding, which
    /// leaves the configuration to resolve and the policy to be admitted.
    UnsupportedProfileRevision,
    /// The example with an `approval` value that is no reference and a
    /// `resourceLimits` reference naming a policy no member is: a Finding of
    /// structural admission and Phase 4's before any policy is admitted, and
    /// statuses that wait on both name both as causes. No policy is
    /// admitted, so the capability alone governs every slice.
    NoPolicy,
}

/// A configuration and the members submitted with it, in submission order.
pub(in crate::benchmark) struct EvidenceFixture {
    pub(in crate::benchmark) config: Value,
    pub(in crate::benchmark) members: Vec<Value>,
}

/// The number of targets `Dense` adds.
pub(in crate::benchmark) const DENSE: usize = 64;

/// A value no diagnostic count of these inputs reaches.
const ROOM: u64 = 1 << 40;

/// The Shared records `Truncated` admits, fewer than the example's.
const TRUNCATED: u64 = 100;

/// Each policy slot besides `resourceLimits`, the kind its role takes, and
/// the identity of the artifact it names.
const POLICIES: [(&str, ArtifactKind, &str); 6] = [
    ("trust", ArtifactKind::TrustPolicy, "storefront-trust"),
    (
        "sourceAdmission",
        ArtifactKind::SourceAdmissionPolicy,
        "storefront-source",
    ),
    (
        "approval",
        ArtifactKind::ApprovalPolicy,
        "storefront-approval",
    ),
    (
        "selection",
        ArtifactKind::SelectionPolicy,
        "storefront-selection",
    ),
    (
        "providerRouting",
        ArtifactKind::ProviderRoutingPolicy,
        "storefront-routing",
    ),
    (
        "glossarySet",
        ArtifactKind::GlossarySet,
        "storefront-glossary",
    ),
];

/// Each target, the identity of the Target Profile it names, and the
/// hydration role that profile declares, the relation's (024).
const TARGETS: [(&str, &str, &str); 2] = [
    ("browser", "storefront-browser", "browser-hydration-client"),
    ("server", "storefront-server", "ssr-renderer"),
];

impl EvidenceRecipe {
    pub(in crate::benchmark) const ALL: [Self; 6] = [
        Self::Storefront,
        Self::Blocked,
        Self::Dense,
        Self::Malformed,
        Self::Truncated,
        Self::Inadmissible,
    ];

    /// The recipes of the Entry projection stage: every one but the one that
    /// exhausts only the Shared domain, which the Shared bounds' edges cover.
    pub(in crate::benchmark) const ENTRY: [Self; 5] = [
        Self::Storefront,
        Self::Blocked,
        Self::Dense,
        Self::Malformed,
        Self::Inadmissible,
    ];

    /// The recipes with a value, the only ones the Shared projection stage
    /// applies to.
    pub(in crate::benchmark) const VALUED: [Self; 3] =
        [Self::Storefront, Self::Blocked, Self::Dense];

    /// Whether the recipe's outcome is checked: only the example's is.
    pub(in crate::benchmark) fn checked(self) -> bool {
        self == Self::Storefront
    }

    /// The bounds the selected policy sets for this recipe: [`limits`], but
    /// `Truncated`'s Shared `maxRecords` and `SelectorPastPolicy`'s
    /// `maxProfileIdBytes`, one byte under `app`.
    pub(in crate::benchmark) fn limits(self) -> ResolutionLimits {
        let limits = limits();
        let (group, name, value) = match self {
            Self::Truncated => (Group::DiagnosticsShared, "maxRecords", TRUNCATED),
            Self::SelectorPastPolicy => (Group::ConfigurationInput, "maxProfileIdBytes", 2),
            _ => return limits,
        };
        let bounds = limits.bounds();
        ResolutionLimits::from_bounds(|id| {
            if id.group == group && id.name == name {
                Bound::new(value)
            } else {
                bounds
                    .iter()
                    .find(|(bound, _)| *bound == id)
                    .map(|&(_, value)| value)
            }
        })
        .expect("every bound of the limits is set")
    }

    /// The bounds the capability sets for this recipe: the selected
    /// policy's, but `SelectorPastPolicy`'s, which are [`limits`], so that
    /// the capability admits the selector the policy does not.
    pub(in crate::benchmark) fn capability_limits(self) -> ResolutionLimits {
        if self == Self::SelectorPastPolicy {
            limits()
        } else {
            self.limits()
        }
    }

    /// The Profile Resolution Specification Input of this recipe's
    /// invocation: every slot asserting what the resolver supports, but
    /// `UnsupportedProfileRevision`'s project profile, which asserts another
    /// revision.
    pub(in crate::benchmark) fn specifications(
        self,
    ) -> SpecificationInput<crate::benchmark::evidence::Id> {
        let mut specifications = crate::benchmark::evidence::specifications();
        if self == Self::UnsupportedProfileRevision {
            specifications.project_profile =
                specifications
                    .project_profile
                    .map(|supported| VersionedIdentity {
                        revision: "1",
                        ..supported
                    });
        }
        specifications
    }

    /// The configuration file of this recipe under `limits`.
    pub(in crate::benchmark) fn source(self, limits: &ResolutionLimits) -> Vec<u8> {
        let mut source =
            serde_json::to_vec(&self.fixture(limits).config).expect("a JSON value encodes");
        match self {
            Self::Malformed => {
                source.pop();
            }
            Self::Inadmissible => {
                let default = r#""defaultRequestedLocale":"en""#;
                source = String::from_utf8(source)
                    .expect("an encoded JSON value is UTF-8")
                    .replacen(default, &[default; 3].join(","), 1)
                    .replacen(r#""ja""#, r#""\ud800""#, 1)
                    .into_bytes();
            }
            Self::Storefront
            | Self::Blocked
            | Self::Dense
            | Self::Truncated
            | Self::SelectorPastPolicy
            | Self::UnsupportedProfileRevision
            | Self::NoPolicy => {}
        }
        source
    }

    /// The configuration and members of this recipe, the selected policy
    /// setting `limits` and submitted first.
    pub(in crate::benchmark) fn fixture(self, limits: &ResolutionLimits) -> EvidenceFixture {
        let mut config = complete_config();
        let app = &mut config["profiles"]["app"];
        app["requestedLocales"] = json!(["ja", "en"]);
        app["defaultRequestedLocale"] = json!("en");
        app["localeNegotiation"] = json!({"aliases": {"de": "en"}});
        let policy = selected_policy(limits);
        app["policies"]["resourceLimits"] = reference_value(&tuple_of(&policy));
        let mut members = vec![policy];
        for (slot, kind, identity) in POLICIES {
            let member = envelope_of(kind, identity, "1", sample(kind));
            app["policies"][slot] = reference_value(&tuple_of(&member));
            members.push(member);
        }
        for (target, identity, role) in TARGETS {
            let mut content = sample(ArtifactKind::TargetProfile);
            content["hydration"]["roles"] = json!([role]);
            let member = envelope_of(ArtifactKind::TargetProfile, identity, "1", content);
            app["targetProfiles"][target]["requestedLocales"] = json!(["ja", "en"]);
            app["targetProfiles"][target]["profile"] = reference_value(&tuple_of(&member));
            members.push(member);
        }
        match self {
            Self::Storefront
            | Self::Malformed
            | Self::Truncated
            | Self::Inadmissible
            | Self::SelectorPastPolicy
            | Self::UnsupportedProfileRevision => {}
            Self::NoPolicy => {
                app["policies"]["approval"] = json!("not-a-reference");
                app["policies"]["resourceLimits"]["identity"] = json!("storefront-missing-limits");
            }
            Self::Blocked => {
                app.as_object_mut()
                    .expect("the example's declaration is an object")
                    .remove("defaultRequestedLocale");
                app["targetProfiles"]["server"]["requestedLocales"] = json!(["en", "zz"]);
            }
            Self::Dense => {
                let browser = app["targetProfiles"]["browser"].clone();
                let mut members = app["deploymentGroups"]["web"]["members"]
                    .as_array()
                    .cloned()
                    .expect("the example's group lists its members");
                for target in 0..DENSE {
                    let id = format!("target-{target:02}");
                    let mut declared = browser.clone();
                    declared["requestedLocales"] = json!(["ja", "en", "fr"]);
                    app["targetProfiles"][&id] = declared;
                    members.push(json!(id));
                }
                app["deploymentGroups"]["web"]["members"] = Value::Array(members);
            }
        }
        EvidenceFixture { config, members }
    }
}

/// The bounds both the capability and the selected policy set: the cases'
/// capacity, but every diagnostic bound at a value no count here reaches,
/// since the example's records outgrow the fixture values. The policy's
/// equal the capability's, so it is compatible with it.
pub(in crate::benchmark) fn limits() -> ResolutionLimits {
    let current = capacity().bounds();
    let room = Bound::new(ROOM).expect("a finite positive bound");
    ResolutionLimits::from_bounds(|id| {
        if matches!(id.group, Group::DiagnosticsEntry | Group::DiagnosticsShared) {
            Some(room)
        } else {
            current
                .iter()
                .find(|(bound, _)| *bound == id)
                .map(|&(_, value)| value)
        }
    })
    .expect("every bound of the capacity is set")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each recipe submits the selected policy first, the six other policies,
    /// and the two Target Profiles, each once, and the declaration names each
    /// of them exactly, and nothing else.
    #[test]
    fn each_recipe_names_every_member_it_submits_exactly() {
        let limits = limits();
        for recipe in EvidenceRecipe::ALL {
            let fixture = recipe.fixture(&limits);
            assert_eq!(fixture.members.len(), 9, "{recipe:?}");
            assert_eq!(fixture.members[0], selected_policy(&limits));
            let app = &fixture.config["profiles"]["app"];
            let mut named: Vec<&Value> = app["policies"].as_object().unwrap().values().collect();
            named.extend(
                app["targetProfiles"]
                    .as_object()
                    .unwrap()
                    .values()
                    .map(|target| &target["profile"]),
            );
            let submitted: Vec<Value> = fixture
                .members
                .iter()
                .map(|member| reference_value(&tuple_of(member)))
                .collect();
            assert!(named.iter().all(|reference| submitted.contains(reference)));
            assert!(submitted.iter().all(|member| named.contains(&member)));
        }
    }

    /// Only the recipe's own change differs from the example.
    #[test]
    fn each_recipe_changes_only_what_it_names() {
        let limits = limits();
        let example = EvidenceRecipe::Storefront.fixture(&limits).config;
        assert_eq!(EvidenceRecipe::Malformed.fixture(&limits).config, example);
        assert_eq!(EvidenceRecipe::Truncated.fixture(&limits).config, example);
        let blocked = EvidenceRecipe::Blocked.fixture(&limits).config;
        let dense = EvidenceRecipe::Dense.fixture(&limits).config;
        let mut restored = blocked.clone();
        restored["profiles"]["app"]["defaultRequestedLocale"] = json!("en");
        restored["profiles"]["app"]["targetProfiles"]["server"]["requestedLocales"] =
            json!(["ja", "en"]);
        assert_eq!(restored, example);
        let mut restored = dense.clone();
        let app = &mut restored["profiles"]["app"];
        let targets = app["targetProfiles"].as_object_mut().unwrap();
        let added: Vec<String> = targets
            .keys()
            .filter(|id| id.starts_with("target-"))
            .cloned()
            .collect();
        assert_eq!(added.len(), DENSE);
        for id in &added {
            assert_eq!(targets[id]["requestedLocales"], json!(["ja", "en", "fr"]));
            targets.remove(id);
        }
        app["deploymentGroups"]["web"]["members"] =
            example["profiles"]["app"]["deploymentGroups"]["web"]["members"].clone();
        assert_eq!(restored, example);
    }

    /// Each recipe only an authority's edges run on changes only what it
    /// names. The selector-past-policy recipe's file and members are the
    /// example's under its policy's bounds, which set `maxProfileIdBytes`
    /// one byte under `app`'s three while the capability's are the others'.
    /// The unsupported revision's are the example's, its project profile
    /// asserting another revision. The no-policy recipe's file is the
    /// example's with its `approval` value no reference and its
    /// `resourceLimits` reference naming another identity, which no member
    /// has.
    #[test]
    fn each_authority_recipe_changes_only_what_it_names() {
        use EvidenceRecipe as R;

        let base = limits();
        let example = R::Storefront.fixture(&base);
        let policy = R::SelectorPastPolicy.limits();
        assert_eq!(R::SelectorPastPolicy.capability_limits(), base);
        let differ = policy
            .bounds()
            .into_iter()
            .filter(|bound| !base.bounds().contains(bound))
            .map(|(id, value)| (id.group, id.name, value.get()))
            .collect::<Vec<_>>();
        assert_eq!(
            differ,
            [(Group::ConfigurationInput, "maxProfileIdBytes", 2)]
        );
        let past = R::SelectorPastPolicy.fixture(&policy);
        let under = R::Storefront.fixture(&policy);
        assert_eq!(past.config, under.config);
        assert_eq!(past.members, under.members);
        for recipe in [R::UnsupportedProfileRevision, R::NoPolicy] {
            assert_eq!(recipe.limits(), base, "{recipe:?}");
            assert_eq!(recipe.capability_limits(), base, "{recipe:?}");
            assert_eq!(recipe.fixture(&base).members, example.members, "{recipe:?}");
        }
        assert_eq!(
            R::UnsupportedProfileRevision.fixture(&base).config,
            example.config
        );
        let mut asserted = R::UnsupportedProfileRevision.specifications();
        let supported = R::Storefront.specifications();
        let profile = asserted.project_profile.take().unwrap();
        assert_eq!(profile.revision, "1");
        assert_ne!(supported.project_profile.as_ref().unwrap().revision, "1");
        assert_eq!(
            profile.identity,
            supported.project_profile.as_ref().unwrap().identity
        );
        asserted
            .project_profile
            .clone_from(&supported.project_profile);
        assert_eq!(asserted, supported);
        let config = R::NoPolicy.fixture(&base).config;
        let policies = &config["profiles"]["app"]["policies"];
        assert_eq!(policies["approval"], json!("not-a-reference"));
        let named = &policies["resourceLimits"]["identity"];
        assert!(example
            .members
            .iter()
            .all(|member| member["body"]["identity"] != *named));
        let mut restored = config.clone();
        let app = &mut restored["profiles"]["app"];
        app["policies"]["approval"] =
            example.config["profiles"]["app"]["policies"]["approval"].clone();
        app["policies"]["resourceLimits"]["identity"] = json!("storefront-limits");
        assert_eq!(restored, example.config);
    }

    /// The input context of either stage refuses a candidate bound to
    /// another input: another recipe kind, another selector even with its
    /// own selector input, another selector input, another recipe's
    /// configuration, no vocabulary assertion, another recipe whose file
    /// differs only in its bounds, and a vocabulary that is not admitted.
    #[test]
    fn the_input_context_refuses_a_candidate_bound_to_another_input() {
        use std::sync::Arc;

        use crate::artifacts::vocabulary::{
            self, IntentSurfaceClassVocabularyArtifact, VocabularyLimits,
        };
        use crate::benchmark::cases::context::{observe, ContextFailure};
        use crate::benchmark::cases::prepare::{prepare, selector_input};
        use crate::benchmark::cases::{declarations, Recipe, Selector};
        use crate::benchmark::operation::{Operation, Prepared};

        let room = VocabularyLimits {
            artifact_bytes: u64::MAX,
            depth: u64::MAX,
            members: u64::MAX,
            member_bytes: u64::MAX,
            total_member_bytes: u64::MAX,
        };
        for (operation, change) in [
            Operation::SharedEvidence,
            Operation::EntryEvidence,
            Operation::OutcomeFinalization,
        ]
        .into_iter()
        .flat_map(|operation| (0..7).map(move |change| (operation, change)))
        {
            let declaration = declarations()
                .into_iter()
                .find(|case| {
                    case.operation == operation
                        && case.fixture == Recipe::Evidence(EvidenceRecipe::Storefront)
                })
                .unwrap();
            let mut candidate = prepare(&declaration).unwrap();
            assert!(observe(&candidate).is_ok());
            let prepared = match &mut candidate.prepared {
                Prepared::SharedEvidence(prepared) | Prepared::EntryEvidence(prepared) => {
                    &mut **prepared
                }
                Prepared::OutcomeFinalization(prepared) => &mut prepared.evidence,
                _ => unreachable!(),
            };
            let bound = prepared.structural.max_profile_id_bytes;
            match change {
                0 => candidate.declaration.fixture = Recipe::Minimal,
                1 => {
                    candidate.declaration.selector = Selector::Absent;
                    prepared.selector = selector_input(Selector::Absent, bound);
                }
                2 => prepared.selector = selector_input(Selector::Unknown, bound),
                3 => {
                    let blocked = EvidenceRecipe::Blocked.fixture(&limits()).config;
                    prepared.source = Arc::from(serde_json::to_vec(&blocked).unwrap());
                }
                4 => prepared.specifications.intent_surface_class_vocabulary = None,
                // The same file but for its Shared `maxRecords`.
                5 => {
                    candidate.declaration.fixture = Recipe::Evidence(EvidenceRecipe::Truncated);
                }
                // Members out of order: read, but not admitted.
                _ => {
                    let artifact = IntentSurfaceClassVocabularyArtifact::sealed(
                        "intlify-benchmark-vocabulary",
                        "0",
                        &["nav", "checkout"],
                    )
                    .unwrap();
                    let bytes = serde_json::to_vec(&artifact).unwrap();
                    prepared.vocabulary = vocabulary::read(Some(&bytes), &room).unwrap();
                }
            }
            assert_eq!(
                observe(&candidate),
                Err(ContextFailure::EvidenceInputMismatch),
                "{operation:?} change {change}"
            );
        }
    }

    /// At an edge whose bound only the selected policy sets, the file is the
    /// recipe's under the bounds of the policy the collection submits
    /// first: the recipe's file under the capability's bounds, whose
    /// reference names another policy, is not the case's input.
    #[test]
    fn an_edges_file_names_the_policy_the_collection_submits_first() {
        use std::sync::Arc;

        use crate::benchmark::cases::context::{observe, ContextFailure};
        use crate::benchmark::cases::prepare::prepare;
        use crate::benchmark::cases::{declarations, Recipe};
        use crate::benchmark::operation::Prepared;

        let declaration = declarations()
            .into_iter()
            .find(|case| {
                case.fixture == Recipe::Evidence(EvidenceRecipe::Blocked)
                    && case.limit
                        == Some((LimitKind::PolicyEntryFindingOccurrences, LimitEdge::Exact))
            })
            .unwrap();
        let mut candidate = prepare(&declaration).unwrap();
        assert!(observe(&candidate).is_ok());
        let Prepared::EntryEvidence(prepared) = &mut candidate.prepared else {
            unreachable!()
        };
        let capability = prepared.capability.policy_comparable().clone();
        prepared.source = Arc::from(EvidenceRecipe::Blocked.source(&capability));
        assert_eq!(
            observe(&candidate),
            Err(ContextFailure::EvidenceInputMismatch)
        );
    }

    /// The input context of each stage binds what the resolver supports in
    /// every slot it compares an assertion with: another identity, revision,
    /// canonicalization dataset, or active digest in any slot changes it.
    #[test]
    fn the_input_context_binds_every_supported_specification() {
        use crate::benchmark::cases::context::observe;
        use crate::benchmark::cases::prepare::{prepare, Candidate};
        use crate::benchmark::cases::{declarations, Recipe};
        use crate::benchmark::evidence::{supported, PreparedEvidence, ACTIVE};
        use crate::benchmark::operation::{Operation, Prepared};
        use crate::locale::fixtures::fixture_pins;
        use crate::locale::{DatasetPin, SemanticPins, Supported, VersionedIdentity};
        use crate::resolver::specification::{
            ActiveProfileSpecification, SupportedSpecifications, FIXTURE_PROFILE_DIGEST,
        };

        fn evidence(candidate: &mut Candidate) -> &mut PreparedEvidence {
            match &mut candidate.prepared {
                Prepared::SharedEvidence(prepared) | Prepared::EntryEvidence(prepared) => prepared,
                Prepared::OutcomeFinalization(prepared) => &mut prepared.evidence,
                _ => unreachable!(),
            }
        }

        // Every supported value in slot order: the active specification and
        // its digest, the canonicalization specification and its dataset,
        // and the five others.
        let pins = fixture_pins();
        let baseline = [
            ACTIVE.identity,
            ACTIVE.revision,
            FIXTURE_PROFILE_DIGEST,
            pins.specification.identity,
            pins.specification.revision,
            pins.dataset.identity,
            pins.dataset.semantic_digest,
            "intlify-locale-negotiation",
            "0",
            "intlify-message-locale-fallback",
            "0",
            "intlify-localization-coverage",
            "0",
            "intlify-delivery-graph",
            "0",
            "intlify-delivery-placement",
            "0",
        ];
        let built = |values: &[&'static str; 17]| {
            let versioned = |at: usize| VersionedIdentity {
                identity: values[at],
                revision: values[at + 1],
            };
            let canonicalization = SemanticPins {
                specification: versioned(3),
                dataset: DatasetPin {
                    identity: values[5],
                    semantic_digest: values[6],
                },
            };
            SupportedSpecifications::new(
                ActiveProfileSpecification {
                    specification: versioned(0),
                    semantic_digest: values[2],
                },
                Supported::new(vec![canonicalization]).unwrap(),
                versioned(7),
                versioned(9),
                versioned(11),
                versioned(13),
                versioned(15),
            )
        };
        assert_eq!(built(&baseline), supported().unwrap());
        for operation in [
            Operation::SharedEvidence,
            Operation::EntryEvidence,
            Operation::OutcomeFinalization,
        ] {
            let declaration = declarations()
                .into_iter()
                .find(|case| {
                    case.operation == operation
                        && case.fixture == Recipe::Evidence(EvidenceRecipe::Storefront)
                })
                .unwrap();
            let mut candidate = prepare(&declaration).unwrap();
            let mut seen = vec![observe(&candidate).unwrap()];
            for index in 0..baseline.len() {
                let mut values = baseline;
                values[index] = "another";
                evidence(&mut candidate).supported = built(&values);
                let observed = observe(&candidate).unwrap();
                assert!(!seen.contains(&observed), "{operation:?} value {index}");
                seen.push(observed);
            }
        }
    }

    /// Each file is its configuration's JSON, but the malformed one, which is
    /// the example's without its last byte and so no JSON, and the
    /// inadmissible one, which no JSON-compatible value holds.
    #[test]
    fn only_the_malformed_and_inadmissible_files_are_no_json() {
        let limits = limits();
        for recipe in EvidenceRecipe::ALL {
            let source = recipe.source(&limits);
            let parsed = serde_json::from_slice::<Value>(&source);
            if recipe == EvidenceRecipe::Malformed {
                assert!(parsed.is_err());
                let mut example = EvidenceRecipe::Storefront.source(&limits);
                assert_eq!(example.pop(), Some(b'}'));
                assert_eq!(source, example);
            } else if recipe == EvidenceRecipe::Inadmissible {
                assert!(parsed.is_err());
            } else {
                assert_eq!(
                    parsed.unwrap(),
                    recipe.fixture(&limits).config,
                    "{recipe:?}"
                );
            }
        }
        assert!(!EvidenceRecipe::VALUED.contains(&EvidenceRecipe::Malformed));
    }

    /// Only `Truncated`'s Shared `maxRecords` differs from every other
    /// recipe's bounds, and its Shared records outgrow it.
    #[test]
    fn only_the_truncated_recipe_tightens_a_bound() {
        let base = limits().bounds();
        for recipe in EvidenceRecipe::ALL {
            let differ: Vec<_> = recipe
                .limits()
                .bounds()
                .into_iter()
                .filter(|bound| !base.contains(bound))
                .collect();
            if recipe == EvidenceRecipe::Truncated {
                assert_eq!(differ.len(), 1);
                assert_eq!(differ[0].0.group, Group::DiagnosticsShared);
                assert_eq!(differ[0].0.name, "maxRecords");
                assert_eq!(differ[0].1.get(), TRUNCATED);
            } else {
                assert!(differ.is_empty(), "{recipe:?}");
            }
        }
    }

    /// What counts each edge's bound, and the bound by its group's path and
    /// its name, written apart from [`EvidenceBound::of`], which the edges'
    /// preparation reads, so that two bounds counting alike cannot trade
    /// places unseen (plan 025 decision #295).
    const COUNTED: [(LimitKind, WorkKind, &str); 42] = [
        (
            LimitKind::SharedFindingOccurrences,
            WorkKind::SharedEvidenceFindingCandidates,
            "diagnostics.shared.maxFindingOccurrences",
        ),
        (
            LimitKind::SharedFindings,
            WorkKind::SharedEvidenceFindings,
            "diagnostics.shared.maxFindings",
        ),
        (
            LimitKind::SharedEvaluationStatusEntries,
            WorkKind::SharedEvidenceEvaluationStatuses,
            "diagnostics.shared.maxEvaluationStatusEntries",
        ),
        (
            LimitKind::SharedSuppressionCausesPerStatus,
            WorkKind::SharedEvidenceMaximumCausesPerStatus,
            "diagnostics.shared.maxSuppressionCausesPerStatus",
        ),
        (
            LimitKind::SharedSuppressionCauseOccurrences,
            WorkKind::SharedEvidenceCauseOccurrences,
            "diagnostics.shared.maxSuppressionCauseOccurrences",
        ),
        (
            LimitKind::SharedRecords,
            WorkKind::SharedEvidenceRecords,
            "diagnostics.shared.maxRecords",
        ),
        (
            LimitKind::SharedTotalCanonicalBytes,
            WorkKind::SharedEvidenceCanonicalBytes,
            "diagnostics.shared.maxTotalCanonicalBytes",
        ),
        (
            LimitKind::SharedScopeSubjectOccurrences,
            WorkKind::SharedEvidenceSubjectOccurrences,
            "evidenceMetadata.maxSubjectOccurrences",
        ),
        (
            LimitKind::SharedScopeTokenInputs,
            WorkKind::SharedEvidenceTokenInputs,
            "evidenceMetadata.maxTokenInputs",
        ),
        (
            LimitKind::SharedScopeMetadataWorkUnits,
            WorkKind::SharedEvidenceMetadataWorkUnits,
            "evidenceMetadata.maxMetadataWorkUnits",
        ),
        (
            LimitKind::EntryFindingOccurrences,
            WorkKind::EntryEvidenceFindingCandidates,
            "diagnostics.entry.maxFindingOccurrences",
        ),
        (
            LimitKind::EntryFindings,
            WorkKind::EntryEvidenceFindings,
            "diagnostics.entry.maxFindings",
        ),
        (
            LimitKind::EntryRelatedEvidencePerOccurrenceGroup,
            WorkKind::EntryEvidenceMaximumRelatedEvidencePerOccurrenceGroup,
            "diagnostics.entry.maxRelatedEvidencePerOccurrenceGroup",
        ),
        (
            LimitKind::EntryRelatedEvidenceOccurrences,
            WorkKind::EntryEvidenceRelatedEvidenceOccurrences,
            "diagnostics.entry.maxRelatedEvidenceOccurrences",
        ),
        (
            LimitKind::EntrySingleEvidenceBytes,
            WorkKind::EntryEvidenceMaximumSingleEvidenceBytes,
            "diagnostics.entry.maxSingleEvidenceBytes",
        ),
        (
            LimitKind::EntryTotalEvidenceBytes,
            WorkKind::EntryEvidenceTotalEvidenceBytes,
            "diagnostics.entry.maxTotalEvidenceBytes",
        ),
        (
            LimitKind::EntryEvaluationStatusEntries,
            WorkKind::EntryEvidenceEvaluationStatuses,
            "diagnostics.entry.maxEvaluationStatusEntries",
        ),
        (
            LimitKind::EntrySuppressionCausesPerStatus,
            WorkKind::EntryEvidenceMaximumCausesPerStatus,
            "diagnostics.entry.maxSuppressionCausesPerStatus",
        ),
        (
            LimitKind::EntrySuppressionCauseOccurrences,
            WorkKind::EntryEvidenceCauseOccurrences,
            "diagnostics.entry.maxSuppressionCauseOccurrences",
        ),
        (
            LimitKind::EntryRecords,
            WorkKind::EntryEvidenceRecords,
            "diagnostics.entry.maxRecords",
        ),
        (
            LimitKind::EntryTotalCanonicalBytes,
            WorkKind::EntryEvidenceCanonicalBytes,
            "diagnostics.entry.maxTotalCanonicalBytes",
        ),
        (
            LimitKind::InvocationLogicalPathSegments,
            WorkKind::EntryEvidenceMaximumLogicalPathSegments,
            "evidenceMetadata.maxLogicalPathSegments",
        ),
        (
            LimitKind::InvocationLogicalPathCanonicalBytes,
            WorkKind::EntryEvidenceMaximumLogicalPathCanonicalBytes,
            "evidenceMetadata.maxLogicalPathCanonicalBytes",
        ),
        (
            LimitKind::InvocationSubjectOccurrences,
            WorkKind::EntryEvidenceSubjectOccurrences,
            "evidenceMetadata.maxSubjectOccurrences",
        ),
        (
            LimitKind::InvocationTokenInputs,
            WorkKind::EntryEvidenceTokenInputs,
            "evidenceMetadata.maxTokenInputs",
        ),
        (
            LimitKind::InvocationMetadataWorkUnits,
            WorkKind::EntryEvidenceMetadataWorkUnits,
            "evidenceMetadata.maxMetadataWorkUnits",
        ),
        (
            LimitKind::CapabilitySharedFindingOccurrences,
            WorkKind::SharedEvidenceFindingCandidates,
            "diagnostics.shared.maxFindingOccurrences",
        ),
        (
            LimitKind::CapabilitySharedFindings,
            WorkKind::SharedEvidenceFindings,
            "diagnostics.shared.maxFindings",
        ),
        (
            LimitKind::CapabilitySharedEvaluationStatusEntries,
            WorkKind::SharedEvidenceEvaluationStatuses,
            "diagnostics.shared.maxEvaluationStatusEntries",
        ),
        (
            LimitKind::CapabilitySharedSuppressionCausesPerStatus,
            WorkKind::SharedEvidenceMaximumCausesPerStatus,
            "diagnostics.shared.maxSuppressionCausesPerStatus",
        ),
        (
            LimitKind::CapabilitySharedSuppressionCauseOccurrences,
            WorkKind::SharedEvidenceCauseOccurrences,
            "diagnostics.shared.maxSuppressionCauseOccurrences",
        ),
        (
            LimitKind::CapabilitySharedRecords,
            WorkKind::SharedEvidenceRecords,
            "diagnostics.shared.maxRecords",
        ),
        (
            LimitKind::CapabilitySharedTotalCanonicalBytes,
            WorkKind::SharedEvidenceCanonicalBytes,
            "diagnostics.shared.maxTotalCanonicalBytes",
        ),
        (
            LimitKind::PolicyEntryFindingOccurrences,
            WorkKind::EntryEvidenceFindingCandidates,
            "diagnostics.entry.maxFindingOccurrences",
        ),
        (
            LimitKind::PolicyEntryFindings,
            WorkKind::EntryEvidenceFindings,
            "diagnostics.entry.maxFindings",
        ),
        (
            LimitKind::PolicyEntryRelatedEvidencePerOccurrenceGroup,
            WorkKind::EntryEvidenceMaximumRelatedEvidencePerOccurrenceGroup,
            "diagnostics.entry.maxRelatedEvidencePerOccurrenceGroup",
        ),
        (
            LimitKind::PolicyEntryRelatedEvidenceOccurrences,
            WorkKind::EntryEvidenceRelatedEvidenceOccurrences,
            "diagnostics.entry.maxRelatedEvidenceOccurrences",
        ),
        (
            LimitKind::PolicyEntrySingleEvidenceBytes,
            WorkKind::EntryEvidenceMaximumSingleEvidenceBytes,
            "diagnostics.entry.maxSingleEvidenceBytes",
        ),
        (
            LimitKind::PolicyEntryTotalEvidenceBytes,
            WorkKind::EntryEvidenceTotalEvidenceBytes,
            "diagnostics.entry.maxTotalEvidenceBytes",
        ),
        (
            LimitKind::PolicyEntryEvaluationStatusEntries,
            WorkKind::EntryEvidenceEvaluationStatuses,
            "diagnostics.entry.maxEvaluationStatusEntries",
        ),
        (
            LimitKind::CapabilityEntryRecords,
            WorkKind::EntryEvidenceRecords,
            "diagnostics.entry.maxRecords",
        ),
        (
            LimitKind::CapabilityEntryTotalCanonicalBytes,
            WorkKind::EntryEvidenceCanonicalBytes,
            "diagnostics.entry.maxTotalCanonicalBytes",
        ),
    ];

    /// The group's path and the name of the bound that exhausted a domain.
    fn path(bound: ExhaustedBound) -> String {
        match bound {
            ExhaustedBound::Domain(id) => format!("{}.{}", id.group.path(), id.name),
            ExhaustedBound::Capability(id) => format!("{}.{}", id.group.path(), id.name),
        }
    }

    /// Each edge of `edges` on `operation` sits on its recipe at the count
    /// the recipe's unbounded case reports in its logical work, and one
    /// under it: the capability sets the bound to that limit, and only the
    /// first-over edge's domain is exhausted, naming the bound, as `exhausted`
    /// reads it from the output. What counts the bound and the bound itself
    /// are the ones [`COUNTED`] writes.
    fn each_edge_sits_at_its_count_and_one_under(
        operation: crate::benchmark::operation::Operation,
        edges: &[(LimitKind, EvidenceRecipe)],
        exhausted: impl Fn(&crate::benchmark::operation::Output) -> Option<ExhaustedBound>,
    ) {
        use crate::benchmark::cases::prepare::prepare;
        use crate::benchmark::cases::{declarations, Declaration, LimitEdge, Recipe};
        use crate::benchmark::operation::Prepared;

        let case = |recipe, limit: Option<(LimitKind, LimitEdge)>| -> Declaration {
            declarations()
                .into_iter()
                .find(|case| {
                    case.operation == operation
                        && case.fixture == Recipe::Evidence(recipe)
                        && case.limit == limit
                })
                .unwrap()
        };
        for &(kind, recipe) in edges {
            let (bound, work) = EvidenceBound::of(kind).unwrap();
            let &(_, counts, named) = COUNTED
                .iter()
                .find(|(written, ..)| *written == kind)
                .unwrap_or_else(|| panic!("{kind:?} is not written"));
            assert_eq!(work, counts, "{kind:?}");
            assert_eq!(path(bound.exhausted()), named, "{kind:?}");
            let counted = prepare(&case(recipe, None))
                .unwrap()
                .logical_work
                .exact(work)
                .unwrap();
            for (edge, limit) in [
                (LimitEdge::Exact, counted),
                (LimitEdge::FirstOver, counted - 1),
            ] {
                let candidate = prepare(&case(recipe, Some((kind, edge))))
                    .unwrap_or_else(|error| panic!("{kind:?} {edge:?}: {error:?}"));
                let (Prepared::SharedEvidence(prepared) | Prepared::EntryEvidence(prepared)) =
                    &candidate.prepared
                else {
                    unreachable!()
                };
                let capability = &prepared.capability;
                let set = match bound {
                    EvidenceBound::Diagnostic(group, name) => capability
                        .policy_comparable()
                        .bounds()
                        .into_iter()
                        .find(|(id, _)| id.group == group && id.name == name)
                        .map(|(_, value)| value),
                    EvidenceBound::Metadata(metadata) => capability
                        .bootstrap_only()
                        .bounds()
                        .into_iter()
                        .find(|(id, _)| *id == metadata.id())
                        .map(|(_, value)| value),
                    EvidenceBound::PolicyDiagnostic(..) => {
                        unreachable!("these edges set the capability's bound")
                    }
                };
                assert_eq!(set.unwrap().get(), limit, "{kind:?} {edge:?}");
                let expected = (edge == LimitEdge::FirstOver).then(|| bound.exhausted());
                assert_eq!(exhausted(&candidate.output), expected, "{kind:?} {edge:?}");
            }
        }
    }

    /// Each bound the Shared projection stage counts has an exact and a
    /// first-over edge on its recipe, one apart: the exact edge's limit is the
    /// count the recipe's unbounded case reports in its logical work, and its
    /// Shared domain commits whole, and the first-over edge's bound exhausts
    /// the Shared domain, which its terminal Finding names (plan 025 decision
    /// #263).
    #[test]
    fn each_shared_edge_sits_at_its_count_and_one_under() {
        use crate::benchmark::operation::{Operation, Output};

        each_edge_sits_at_its_count_and_one_under(
            Operation::SharedEvidence,
            &SHARED_EDGES,
            |output| {
                let Output::SharedEvidence(resolved) = output else {
                    unreachable!()
                };
                let retained = resolved.result.as_ref().unwrap();
                retained.exhausted.as_ref().map(|(_, bound)| *bound)
            },
        );
    }

    /// Each bound the Entry projection stage counts has an exact and a
    /// first-over edge on its recipe, one apart: the exact edge's limit is the
    /// count the recipe's unbounded Entry case reports in its logical work,
    /// and its Entry domain commits whole, and the first-over edge's bound
    /// exhausts the Entry domain, which its terminal Finding names (plan 025
    /// decision #264).
    #[test]
    fn each_entry_edge_sits_at_its_count_and_one_under() {
        use crate::benchmark::operation::{Operation, Output};

        each_edge_sits_at_its_count_and_one_under(
            Operation::EntryEvidence,
            &ENTRY_EDGES,
            |output| {
                let Output::EntryEvidence(resolved) = output else {
                    unreachable!()
                };
                let retained = resolved.result.as_ref().unwrap();
                retained.exhausted.as_ref().map(|(_, bound)| *bound)
            },
        );
    }

    /// The bounds the selected policy of `prepared`, the member the
    /// collection submits first, sets.
    fn submitted_policy(
        prepared: &crate::benchmark::evidence::PreparedEvidence,
    ) -> ResolutionLimits {
        let selected = &prepared.collection.members()[0];
        ResolutionLimits::read(
            &selected.value()["body"]["content"][crate::resolver::limits::SECTION],
        )
        .unwrap()
    }

    /// The value `limits` sets for the diagnostic bound `name` of `group`.
    fn value_of(limits: &ResolutionLimits, group: Group, name: &str) -> u64 {
        limits
            .bounds()
            .into_iter()
            .find(|(id, _)| id.group == group && id.name == name)
            .map(|(_, value)| value.get())
            .unwrap()
    }

    /// Whether Phase 4 admitted a policy in `prepared`'s invocation, whose
    /// bounds then govern each diagnostic domain from its admission on.
    fn admits_a_policy(prepared: &crate::benchmark::evidence::PreparedEvidence) -> bool {
        use crate::resolver::evaluation::Evaluation;

        let invocation = prepared.invocation();
        let mut evaluation = Evaluation::default();
        let mut set = None;
        let invoked = prepared
            .invoke(&mut evaluation, &invocation, &mut set)
            .unwrap();
        invoked
            .state
            .as_ref()
            .is_ok_and(|state| state.policy.diagnostics.is_some())
    }

    /// Each edge of a diagnostic bound one authority alone governs sits on
    /// its recipe at the count the recipe's unbounded stage reports in its
    /// logical work, or one under it, and only the first-over edge's domain
    /// is exhausted, naming the bound. A policy's edge sets the bound in the
    /// selected policy alone, which Phase 4 admits, while the capability
    /// keeps room for every count, so only the policy's recount can exhaust
    /// the domain; a capability's edge sets it in the capability, in an
    /// invocation that admits no policy. What counts the bound and the bound
    /// itself are the ones [`COUNTED`] writes.
    #[test]
    fn each_authority_edge_sits_at_its_count_and_one_under() {
        use crate::benchmark::cases::prepare::{evidence_inputs, prepare};
        use crate::benchmark::cases::{declarations, Recipe, Selector};
        use crate::benchmark::operation::{Operation, Output, Prepared};
        use crate::benchmark::work::LogicalWork;

        let entry = POLICY_ENTRY_EDGES
            .into_iter()
            .chain(CAPABILITY_ENTRY_EDGES)
            .map(|(kind, recipe, edges)| (Operation::EntryEvidence, kind, recipe, edges));
        let both: &[LimitEdge] = &[LimitEdge::Exact, LimitEdge::FirstOver];
        let shared = CAPABILITY_SHARED_EDGES
            .into_iter()
            .map(|(kind, recipe)| (Operation::SharedEvidence, kind, recipe, both));
        let mut edges = 0;
        for (operation, kind, recipe, declared) in entry.chain(shared) {
            let (bound, work) = EvidenceBound::of(kind).unwrap();
            let &(_, counts, named) = COUNTED
                .iter()
                .find(|(written, ..)| *written == kind)
                .unwrap_or_else(|| panic!("{kind:?} is not written"));
            assert_eq!(work, counts, "{kind:?}");
            assert_eq!(path(bound.exhausted()), named, "{kind:?}");
            let own = (recipe.capability_limits(), recipe.limits());
            let baseline = evidence_inputs(recipe, Selector::App, own, unbounded()).unwrap();
            let (prepared, output) = if operation == Operation::EntryEvidence {
                let resolved = baseline.resolve_entry().unwrap();
                (
                    Prepared::EntryEvidence(Box::new(baseline)),
                    Output::EntryEvidence(resolved),
                )
            } else {
                let resolved = baseline.resolve_shared().unwrap();
                (
                    Prepared::SharedEvidence(Box::new(baseline)),
                    Output::SharedEvidence(resolved),
                )
            };
            let counted = LogicalWork::observe(&prepared, &output)
                .unwrap()
                .exact(work)
                .unwrap();
            for &edge in declared {
                edges += 1;
                let limit = match edge {
                    LimitEdge::Exact => counted,
                    LimitEdge::FirstOver => counted - 1,
                };
                let declaration = declarations()
                    .into_iter()
                    .find(|case| {
                        case.operation == operation
                            && case.fixture == Recipe::Evidence(recipe)
                            && case.limit == Some((kind, edge))
                    })
                    .unwrap();
                let candidate = prepare(&declaration)
                    .unwrap_or_else(|error| panic!("{kind:?} {edge:?}: {error:?}"));
                let (Prepared::SharedEvidence(prepared) | Prepared::EntryEvidence(prepared)) =
                    &candidate.prepared
                else {
                    unreachable!()
                };
                let capability = prepared.capability.policy_comparable();
                let policy = submitted_policy(prepared);
                let (EvidenceBound::Diagnostic(group, name)
                | EvidenceBound::PolicyDiagnostic(group, name)) = bound
                else {
                    panic!("{kind:?} is no diagnostic bound")
                };
                let governs = admits_a_policy(prepared);
                if matches!(bound, EvidenceBound::PolicyDiagnostic(..)) {
                    assert_eq!(value_of(capability, group, name), ROOM, "{kind:?} {edge:?}");
                    assert_eq!(value_of(&policy, group, name), limit, "{kind:?} {edge:?}");
                    assert!(governs, "{kind:?} {edge:?}");
                } else {
                    assert_eq!(
                        value_of(capability, group, name),
                        limit,
                        "{kind:?} {edge:?}"
                    );
                    assert!(!governs, "{kind:?} {edge:?}");
                }
                let retained = match &candidate.output {
                    Output::EntryEvidence(resolved) => resolved.result.as_ref().unwrap(),
                    Output::SharedEvidence(resolved) => resolved.result.as_ref().unwrap(),
                    _ => unreachable!(),
                };
                let expected = (edge == LimitEdge::FirstOver).then(|| bound.exhausted());
                assert_eq!(
                    retained.exhausted.as_ref().map(|(_, bound)| *bound),
                    expected,
                    "{kind:?} {edge:?}"
                );
            }
        }
        assert_eq!(edges, 30);
    }

    /// The inadmissible file is the example's with its project default three
    /// times and the first `ja` a lone surrogate, which no JSON-compatible
    /// value holds.
    #[test]
    fn the_inadmissible_file_repeats_a_member_and_holds_a_lone_surrogate() {
        let limits = limits();
        let source = String::from_utf8(EvidenceRecipe::Inadmissible.source(&limits)).unwrap();
        let example = String::from_utf8(EvidenceRecipe::Storefront.source(&limits)).unwrap();
        let default = r#""defaultRequestedLocale":"en""#;
        assert_eq!(
            source.matches(default).count(),
            example.matches(default).count() + 2
        );
        assert_eq!(source.matches(r#""\ud800""#).count(), 1);
        assert_eq!(
            source.replacen(r#""\ud800""#, r#""ja""#, 1).replacen(
                &[default; 3].join(","),
                default,
                1
            ),
            example
        );
        assert!(serde_json::from_str::<Value>(&source).is_err());
    }

    /// Every diagnostic bound is at its room, and every other bound is the
    /// capacity's.
    #[test]
    fn only_the_diagnostic_bounds_differ_from_the_capacity() {
        let capacity = capacity().bounds();
        for (id, value) in limits().bounds() {
            if matches!(id.group, Group::DiagnosticsEntry | Group::DiagnosticsShared) {
                assert_eq!(value.get(), ROOM, "{id:?}");
            } else {
                assert!(capacity.contains(&(id, value)), "{id:?}");
            }
        }
    }
}
