// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::profile_fixtures::minimal_config;

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub(in crate::benchmark) enum Recipe {
    Minimal,
    ReversedMembers,
    PaddedBytes,
    LongString,
    TwoProfiles,
    ManyProfiles,
    ManyLocaleOccurrences,
    NestedArray,
    ManyValues,
    PortableMaximum,
    NegativeZero,
    InvalidUtf8,
    InvalidJson,
    TrailingToken,
    DuplicateKey,
    EscapedDuplicateKey,
    InvalidSurrogate,
    NonPortableNumber,
    RootNull,
    MissingVersion,
    WrongVersionType,
    UnsupportedVersion,
    EmptyProfiles,
    UnknownMember,
    MissingNullablePolicy,
    NullSourceDefault,
    InvalidSibling,
    InvalidResourceReference,
    DenseInvalid,
    // The canonicalization of every spelling locale resolution hands its
    // canonicalizer over a locale policy resolution recipe's configuration,
    // through the finite provider or through the ICU4X provider's engine.
    LocaleCanonicalization(super::LocalePolicyResolutionRecipe),
    LocalePolicyResolution(super::LocalePolicyResolutionRecipe),
    Icu4xLocaleCanonicalization {
        input: super::LocalePolicyResolutionRecipe,
        engine: super::Engine,
    },
    Icu4xLocalePolicyResolution {
        input: super::LocalePolicyResolutionRecipe,
        engine: super::Engine,
    },
    ResourcePolicy(super::ResourcePolicyRecipe),
    ArtifactCollection(super::ArtifactCollectionRecipe),
    ResolvedBinding(super::ResolvedBindingRecipe),
    TargetAndGroup(super::TargetAndGroupRecipe),
    Hydration(super::HydrationRecipe),
    Construction(super::ConstructionRecipe),
    Evidence(super::EvidenceRecipe),
    Workflow {
        input: super::EvidenceRecipe,
        resolver: super::ResolverState,
    },
    Snapshot(super::SnapshotRecipe),
    ProgrammaticWorkflow {
        input: super::ProgrammaticRecipe,
        resolver: super::ResolverState,
    },
    ProgrammaticEvidence(super::ProgrammaticRecipe),
    Replay(super::ReplayRecipe),
}

impl Recipe {
    /// The entry kind of a case whose cost both entry kinds have: a file or a
    /// programmatic entry's invocation for an Evidence stage (plan 025 decision #255).
    /// `None` for every other case, whose cost names its
    /// entry or has none.
    pub(in crate::benchmark) const fn entry_kind(self) -> Option<super::EntryKind> {
        match self {
            Self::Evidence(_) => Some(super::EntryKind::File),
            Self::ProgrammaticEvidence(_) => Some(super::EntryKind::Programmatic),
            _ => None,
        }
    }

    /// The state of the resolver a complete invocation case invokes; `None`
    /// for every other case.
    pub(in crate::benchmark) const fn resolver_state(self) -> Option<super::ResolverState> {
        match self {
            Self::Workflow { resolver, .. } | Self::ProgrammaticWorkflow { resolver, .. } => {
                Some(resolver)
            }
            _ => None,
        }
    }

    /// The engine state of a case canonicalizing through the ICU4X provider;
    /// `None` for every other case.
    pub(in crate::benchmark) const fn icu4x_engine(self) -> Option<super::Engine> {
        match self {
            Self::Icu4xLocaleCanonicalization { engine, .. }
            | Self::Icu4xLocalePolicyResolution { engine, .. } => Some(engine),
            _ => None,
        }
    }

    /// No file reads, ambient config, arbitrary payloads, or network acquisition.
    /// All allocation scales are finite owner fixture constants outside intervals.
    pub(in crate::benchmark) fn source(self) -> Arc<[u8]> {
        if let Self::Snapshot(recipe) = self {
            // The file whose value the Snapshot submits; the input context
            // binds the tree as submitted.
            return recipe.file().source();
        }
        if let Self::ProgrammaticWorkflow { input, .. } | Self::ProgrammaticEvidence(input) = self {
            // Likewise for a programmatic entry's invocation.
            let file = input.file();
            return Arc::from(file.source(&file.limits()));
        }
        if let Self::LocaleCanonicalization(recipe)
        | Self::LocalePolicyResolution(recipe)
        | Self::Icu4xLocaleCanonicalization { input: recipe, .. }
        | Self::Icu4xLocalePolicyResolution { input: recipe, .. } = self
        {
            let mut value = recipe.value();
            if recipe.reverses_members() {
                reverse_objects(&mut value);
            }
            return Arc::from(
                serde_json::to_vec(&value).expect("finite owner locale-policy-resolution fixture"),
            );
        }
        if let Self::ResourcePolicy(recipe) = self {
            // The configuration under the default bounds; a bound edge
            // rewrites the policy, and with it the reference, in preparation.
            let fixture = recipe.fixture(&super::policy_inputs::capacity());
            return Arc::from(
                serde_json::to_vec(&fixture.config).expect("finite owner resource-policy fixture"),
            );
        }
        if let Self::ArtifactCollection(recipe) = self {
            // Every member in submission order; no configuration is read.
            return Arc::from(
                serde_json::to_vec(&recipe.members())
                    .expect("finite owner artifact-collection fixture"),
            );
        }
        if let Self::ResolvedBinding(recipe) = self {
            // The configuration whose selected declaration the references
            // come from; the input context binds the members.
            return Arc::from(
                serde_json::to_vec(&recipe.fixture().config)
                    .expect("finite owner resolved-binding fixture"),
            );
        }
        if let Self::TargetAndGroup(recipe) = self {
            // The configuration whose selected declaration the targets and
            // groups come from; the input context binds the members.
            return Arc::from(
                serde_json::to_vec(&recipe.fixture().config)
                    .expect("finite owner target-and-group fixture"),
            );
        }
        if let Self::Hydration(recipe) = self {
            // The configuration whose selected declaration the relations
            // come from; the input context binds the members, whose Target
            // Profiles declare the roles.
            return Arc::from(
                serde_json::to_vec(&recipe.fixture().config)
                    .expect("finite owner hydration fixture"),
            );
        }
        if let Self::Replay(recipe) = self {
            // The file whose invocation's set the replay replays; the input
            // context binds that invocation's other inputs.
            let file = if recipe.profiled() {
                super::EvidenceRecipe::Storefront
            } else {
                super::EvidenceRecipe::Blocked
            };
            return Arc::from(file.source(&file.limits()));
        }
        if let Self::Evidence(recipe) | Self::Workflow { input: recipe, .. } = self {
            // The configuration file the invocation reads; the input context
            // binds the members and the invocation's other inputs.
            return Arc::from(recipe.source(&recipe.limits()));
        }
        if let Self::Construction(recipe) = self {
            // What each component declares; the input context binds every
            // byte, which the committed artifacts make too many to keep here.
            return Arc::from(
                serde_json::to_vec(&recipe.source()).expect("finite owner construction fixture"),
            );
        }
        let raw: Option<&[u8]> = match self {
            Self::PortableMaximum => Some(b"9007199254740991"),
            Self::NegativeZero => Some(b"-0.0"),
            Self::InvalidUtf8 => Some(b"\xff"),
            Self::InvalidJson => Some(b"{bad"),
            Self::TrailingToken => Some(b"null true"),
            Self::DuplicateKey => Some(br#"{"x":0,"x":1}"#),
            Self::EscapedDuplicateKey => Some(br#"{"x":0,"\u0078":1}"#),
            Self::InvalidSurrogate => Some(br#""\ud800""#),
            Self::NonPortableNumber => Some(b"9007199254740992"),
            Self::RootNull => Some(b"null"),
            _ => None,
        };
        if let Some(raw) = raw {
            return Arc::from(raw);
        }
        if self == Self::NestedArray {
            return Arc::from(format!("{}null{}", "[".repeat(128), "]".repeat(128)).into_bytes());
        }
        if self == Self::ManyValues {
            return Arc::from(serde_json::to_vec(&vec![0; 256]).expect("finite array fixture"));
        }
        let mut value = minimal_config();
        match self {
            Self::Minimal | Self::PaddedBytes => {}
            Self::ReversedMembers => reverse_objects(&mut value),
            Self::LongString => value["profiles"]["app"]["projectId"] = json!("a".repeat(4096)),
            Self::TwoProfiles | Self::ManyProfiles => {
                let profile = value["profiles"]["app"].clone();
                let count = if self == Self::TwoProfiles { 2 } else { 16 };
                for index in 1..count {
                    value["profiles"][format!("app-{index}")] = profile.clone();
                }
            }
            Self::ManyLocaleOccurrences => {
                value["profiles"]["app"]["requestedLocales"] = json!(vec!["en"; 32]);
                // Duplicates are structurally valid; this fixture never claims
                // successful semantic locale resolution.
            }
            Self::MissingVersion => {
                value.as_object_mut().unwrap().remove("schemaVersion");
            }
            Self::WrongVersionType => value["schemaVersion"] = json!(0),
            Self::UnsupportedVersion => {
                value["schemaVersion"] = json!("unsupported-fixture-version");
            }
            Self::EmptyProfiles => value["profiles"] = json!({}),
            Self::UnknownMember => value["profiles"]["app"]["unexpected"] = json!(true),
            Self::MissingNullablePolicy => {
                value["profiles"]["app"]["policies"]
                    .as_object_mut()
                    .unwrap()
                    .remove("providerRouting");
            }
            Self::NullSourceDefault => {
                value["profiles"]["app"]["defaultSourceLocale"] = Value::Null;
            }
            Self::InvalidSibling => value["profiles"]["broken"] = json!({}),
            Self::InvalidResourceReference => {
                value["profiles"]["app"]["policies"]["resourceLimits"] = json!("not-a-reference");
            }
            Self::DenseInvalid => {
                for index in 0..16 {
                    value["profiles"][format!("bad-{index}")] = json!({
                        "projectId": false, "requestedLocales": null,
                        "unexpected": [false, null], "policies": {}
                    });
                }
            }
            _ => unreachable!("raw and collection recipes handled above"),
        }
        let mut bytes = serde_json::to_vec(&value).expect("finite owner config fixture");
        if self == Self::PaddedBytes {
            bytes.extend(std::iter::repeat_n(b' ', 4096));
        }
        Arc::from(bytes)
    }
}

pub(super) fn reverse_objects(value: &mut Value) {
    match value {
        Value::Object(object) => {
            for value in object.values_mut() {
                reverse_objects(value);
            }
            *object = std::mem::take(object).into_iter().rev().collect();
        }
        Value::Array(values) => {
            for value in values {
                reverse_objects(value);
            }
        }
        _ => {}
    }
}
