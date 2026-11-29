// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The Resolver Cases this crate writes (D15:3172-3237, 3271-3303).
//!
//! Every case starts from one storefront, the shape the benchmark's
//! Storefront recipe resolves: a profile `app` with two requested locales,
//! the five required policies and the two optional ones, and two targets in
//! one hydration group, each a sealed envelope of its sample content. The
//! selected Resource Limit Policy sets the scenario's limits, which the
//! implementation capability matches with room for every bootstrap bound,
//! and the Verification Input pins it. Each input is one its boundary admits
//! and each candidate the ID its slot fixes (D15:3252); the canonicalization
//! data is the committed ICU4X artifact, which the suite holds below its
//! root, since a fixture refers to nothing outside it (D15:2858).
//!
//! A file entry submits the configuration's bytes and a programmatic entry
//! the formal Snapshot of the value they spell, so each pair reaches one
//! Materialized Resolution Input Set (D15:3233). What each entry expects is
//! what the resolver does with it, written as a candidate for review: a
//! checked-in expectation is reviewable evidence, not output accepted
//! because the implementation produced it (D15:3800).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use serde_json::{json, Map, Value};

use crate::artifacts::content::sample;
use crate::artifacts::envelope::{envelope_of, ArtifactKind, ExactTuple, FormalMember};
use crate::artifacts::verification::{sealed, unsealed, VerificationInputArtifact};
use crate::boundary::capability::ImplementationCapability;
use crate::boundary::snapshot::{read_report, SnapshotReport};
use crate::boundary::source::file_source_revision;
use crate::construction::component::file_digest;
use crate::construction::generate;
use crate::construction::registry::check::CheckRegistry;
use crate::construction::resolver::{committed, ConstructedResolver};
use crate::construction::root::ConstructionRoot;
use crate::input_limits::{Bound, InputLimits, RawInputLimits, ValueLimits};
use crate::locale::VersionedIdentity;
use crate::materialize::{materialize_file, InputCounts, PortableNumber};
use crate::profile_fixtures::complete_config;
use crate::resolver::capability::{BootstrapLimits, SnapshotLimits};
use crate::resolver::evidence_source::hex;
use crate::resolver::limits::{fixture_limits, Group, ResolutionLimits, SECTION};
use crate::resolver::origin::SafeOriginKind;
use crate::snapshot::overrun::{overrun, place, submit, Slot};
use crate::snapshot::{Marker, MarkerReason, Node, SnapshotBound, SnapshotCounts};

use super::admission::node_view;
use super::case::{ManifestKind, RelationKind, REVISION};
use super::construction_cases::{Cases, CONSTRUCTED};
use super::fixture::{written, Bodies};
use super::index::SuiteFile;
use super::resolution::resolved;

/// Where the suite holds the Resolver Cases' manifests and their fixtures.
const CASES: &str = "cases/resolver";
const FIXTURES: &str = "fixtures/resolver";

/// The storefront, whose bodies the other cases share and with which every
/// relation compares a case.
pub(crate) const STOREFRONT: &str = "015-storefront-checked";

/// The storefront with a second group.
pub(crate) const TWO_GROUPS: &str = "015-storefront-two-groups";

/// The storefront whose targets negotiate among more locales.
pub(crate) const NEGOTIATION: &str = "015-storefront-negotiation";

/// The storefront without a project source default, with three fallback
/// sequences.
pub(crate) const FALLBACK: &str = "015-storefront-fallback";

/// Where the suite holds the committed canonicalization data, below its
/// root.
pub(crate) const DATA: &str = "fixtures/resolver/locale-data";

/// The committed ICU4X artifact: its manifest, and each payload at the
/// address the manifest names.
const MANIFEST: &[u8] = include_bytes!("../../../intlify_locale_icu4x/data/manifest.json");
const PAYLOADS: [(&str, &[u8]); 2] = [
    (
        "conformance.json",
        include_bytes!("../../../intlify_locale_icu4x/data/conformance.json"),
    ),
    (
        "markers.postcard",
        include_bytes!("../../../intlify_locale_icu4x/data/markers.postcard"),
    ),
];

const VOCABULARY_VECTORS: &[u8] = include_bytes!("../../fixtures/vocabulary/vectors.json");

/// The Profile ID every entry's selector names.
const SELECTED: &str = "app";

/// The Resource Limit Policy the profile selects.
const LIMITS: &str = "storefront-limits";

/// Every other policy the profile names: its slot, its kind, and its
/// identity.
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

/// Each target: its ID, its Target Profile's identity, and its hydration
/// role.
const TARGETS: [(&str, &str, &str); 2] = [
    ("browser", "storefront-browser", "browser-hydration-client"),
    ("server", "storefront-server", "ssr-renderer"),
];

/// The second group a storefront may have: its Group ID, and its one
/// member's Target ID and Target Profile identity.
const JOBS: (&str, &str, &str) = ("jobs", "worker", "storefront-worker");

/// The locales the negotiation storefront requests, its browser and server
/// supporting each: a language with a script beside it, a region, and the
/// storefront's two.
const NEGOTIATED: [&str; 6] = ["de", "en", "fr-FR", "ja", "zh", "zh-Hant"];

/// The negotiation storefront's aliases (D15:1478): a region to a supported
/// locale of another language, the language `fr` to its supported region,
/// and a supported locale itself to another, which an exact match precedes.
const ALIASES: [(&str, &str); 3] = [("en-AU", "fr-FR"), ("fr", "fr-FR"), ("fr-FR", "en")];

/// The Verification Input trusted setup supplies, by identity and revision.
const VERIFICATION: (&str, &str) = ("intlify-conformance-verification-input", "0");

/// A bootstrap bound with room for every input of the suite.
const ROOMY: &str = "1048576";

/// A bound with room for every artifact and every retained record.
const RECORDS: u64 = 1 << 30;

/// The record bounds the two exhaustion cases set: Shared exhausts within
/// its evaluation status, Entry after the first five records of a file
/// whose syntax fails.
const SHARED_RECORDS: u64 = 100;
const ENTRY_RECORDS: u64 = 5;

/// The scenario's limits: the fixture capacity's, with room for every
/// artifact the collection holds and, in both diagnostic domains, for every
/// record a case retains.
fn limits() -> ResolutionLimits {
    let current = fixture_limits(10_000).bounds();
    let room = Bound::new(RECORDS).expect("a finite positive bound");
    ResolutionLimits::from_bounds(|id| {
        if matches!(
            id.group,
            Group::ArtifactAdmission | Group::DiagnosticsEntry | Group::DiagnosticsShared
        ) {
            Some(room)
        } else {
            current
                .iter()
                .find(|(bound, _)| *bound == id)
                .map(|&(_, value)| value)
        }
    })
    .expect("every bound of the fixture limits is set")
}

/// The scenario's limits with the `maxRecords` bound of the diagnostic
/// domain `group` at `records`.
fn records_at(group: Group, records: u64) -> ResolutionLimits {
    bound_at(group, "maxRecords", records)
}

/// The scenario's limits with the bound `name` of `group` at `value`.
fn bound_at(group: Group, name: &str, value: u64) -> ResolutionLimits {
    let current = limits().bounds();
    let bound = Bound::new(value).expect("a finite positive bound");
    ResolutionLimits::from_bounds(|id| {
        if id.group == group && id.name == name {
            Some(bound)
        } else {
            current
                .iter()
                .find(|(other, _)| *other == id)
                .map(|&(_, value)| value)
        }
    })
    .expect("every bound of the scenario's limits is set")
}

/// What strict file entry counts in `bytes` under bounds with room for each:
/// the file's bytes and tokens, and its root value's counts. A case at a
/// bound sets it from these, so it sits exactly at the count or one below.
fn counts(bytes: &[u8]) -> InputCounts {
    materialize_file(Arc::from(bytes), counts_room())
        .ok()
        .and_then(|document| document.counts())
        .expect("a scenario's file materializes")
}

/// Strict file entry's bounds, with room for every scenario's file.
fn counts_room() -> InputLimits {
    let room = Bound::new(RECORDS).expect("a finite positive bound");
    InputLimits {
        raw: RawInputLimits {
            max_file_bytes: room,
            max_parser_tokens: room,
        },
        value: ValueLimits {
            max_nodes: room,
            max_depth: room,
            max_collection_entries: room,
            max_total_string_bytes: room,
            max_single_string_bytes: room,
        },
    }
}

/// The canonicalization data's files below the suite root, each with its
/// bytes: the manifest, then each payload.
pub(crate) fn data_files() -> Vec<(String, &'static [u8])> {
    std::iter::once(("manifest.json", MANIFEST))
        .chain(PAYLOADS)
        .map(|(name, bytes)| (format!("{DATA}/{name}"), bytes))
        .collect()
}

/// A reference to a file below the suite root.
fn reference(path: &str, bytes: &[u8]) -> Value {
    json!({
        "path": path,
        "digest": crate::construction::component::file_digest(bytes).as_str(),
    })
}

/// Raw bytes in a fixture.
fn raw(bytes: &[u8]) -> Value {
    json!({ "bytes": hex(bytes) })
}

/// The exact tuple a sealed member declares.
fn tuple_of(member: &Value) -> ExactTuple {
    FormalMember::new(member.clone())
        .ok()
        .and_then(|member| member.envelope().map(|envelope| envelope.tuple().clone()))
        .expect("a scenario member declares its tuple")
}

/// The reference a declaration writes for `tuple`.
fn reference_value(tuple: &ExactTuple) -> Value {
    json!({
        "kind": tuple.kind.spelling(),
        "identity": tuple.identity.as_str(),
        "revision": tuple.revision.as_str(),
        "specificationRevision": tuple.specification_revision.as_str(),
        "semanticDigest": tuple.semantic_digest.as_str(),
    })
}

/// The storefront every Resolver Case starts from.
pub(crate) struct Storefront {
    /// The configuration both entries submit.
    pub(crate) config: Value,
    /// The collection's members, the selected policy first.
    members: Vec<Value>,
    /// The sealed Verification Input pinning the selected policy.
    verification: Value,
    /// What trusted setup asserts about it.
    assertion: Value,
    /// The implementation capability's value.
    capability: Value,
}

impl Storefront {
    /// The storefront at the scenario's limits.
    pub(crate) fn new() -> Self {
        Self::at(limits())
    }

    /// The storefront whose selected policy sets `limits`.
    pub(crate) fn at(limits: ResolutionLimits) -> Self {
        let mut config = complete_config();
        let app = &mut config["profiles"][SELECTED];
        app["requestedLocales"] = json!(["ja", "en"]);
        app["defaultRequestedLocale"] = json!("en");
        app["localeNegotiation"] = json!({ "aliases": { "de": "en" } });
        let policy = envelope_of(
            ArtifactKind::ResourceLimitPolicy,
            LIMITS,
            "1",
            json!({ SECTION: limits.section() }),
        );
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
        let pins = [reference_value(&tuple_of(&members[0]))];
        let verification = sealed(unsealed(VERIFICATION.0, VERIFICATION.1, &pins))
            .expect("the Verification Input seals");
        let read: VerificationInputArtifact = serde_json::from_value(verification.clone())
            .expect("the sealed Verification Input reads as its type");
        let assertion = json!({
            "identity": read.identity().as_str(),
            "revision": read.revision().as_str(),
            "semanticDigest": read
                .semantic_digest()
                .expect("the Verification Input has its digest")
                .as_str(),
        });
        let mut capability = ImplementationCapability::fixture_owned(limits).normalized();
        let bootstrap = capability["bootstrapOnly"]
            .as_object_mut()
            .expect("the capability has its bootstrap bounds");
        for namespace in bootstrap.values_mut() {
            for bound in namespace
                .as_object_mut()
                .expect("a namespace holds its bounds")
                .values_mut()
            {
                *bound = json!(ROOMY);
            }
        }
        Self {
            config,
            members,
            verification,
            assertion,
            capability,
        }
    }

    /// The storefront whose implementation capability sets the bootstrap
    /// bound `name` of `group` to `value`.
    fn with_bootstrap(mut self, group: &str, name: &str, value: u64) -> Self {
        let bound = &mut self.capability["bootstrapOnly"][group][name];
        assert!(bound.is_string(), "{group}.{name} is a bootstrap bound");
        *bound = json!(value.to_string());
        self
    }

    /// The storefront with a second group, `jobs`, whose one member `worker`
    /// requests `ja` alone, by default, under a Target Profile without a
    /// hydration role.
    fn two_groups() -> Self {
        let mut storefront = Self::new();
        storefront.add_worker(&["ja"]);
        storefront
    }

    /// Add the second group, `jobs`, whose one member `worker` requests
    /// `requested`, `ja` by default, under a Target Profile without a
    /// hydration role.
    fn add_worker(&mut self, requested: &[&str]) {
        let (group, target, identity) = JOBS;
        let mut content = sample(ArtifactKind::TargetProfile);
        content["hydration"]["roles"] = json!([]);
        let member = envelope_of(ArtifactKind::TargetProfile, identity, "1", content);
        let app = &mut self.config["profiles"][SELECTED];
        app["targetProfiles"][target] = json!({
            "profile": reference_value(&tuple_of(&member)),
            "requestedLocales": requested,
            "defaultRequestedLocale": "ja",
        });
        app["deploymentGroups"][group] = json!({ "members": [target], "hydrationRelations": [] });
        self.members.push(member);
    }

    /// The storefront whose project, browser, and server request the six
    /// negotiated locales, with the negotiation aliases, and whose second
    /// group's `worker` requests `en` and `ja`, `ja` by default: two
    /// supported subsets the same preferences negotiate differently from.
    /// The browser's and the server's Target Profiles give each of the six a
    /// direction.
    fn negotiation() -> Self {
        let mut storefront = Self::new();
        let directions = NEGOTIATED
            .map(|locale| json!({ "locale": locale, "direction": "LTR" }))
            .to_vec();
        let app = &mut storefront.config["profiles"][SELECTED];
        app["requestedLocales"] = json!(NEGOTIATED);
        app["localeNegotiation"]["aliases"] = ALIASES
            .iter()
            .map(|(key, destination)| ((*key).to_owned(), json!(destination)))
            .collect::<Map<_, _>>()
            .into();
        for (target, identity, role) in TARGETS {
            let mut content = sample(ArtifactKind::TargetProfile);
            content["hydration"]["roles"] = json!([role]);
            content["locale"]["directions"] = json!(directions);
            let member = envelope_of(ArtifactKind::TargetProfile, identity, "1", content);
            let app = &mut storefront.config["profiles"][SELECTED];
            app["targetProfiles"][target]["requestedLocales"] = json!(NEGOTIATED);
            app["targetProfiles"][target]["profile"] = reference_value(&tuple_of(&member));
            let at = storefront
                .members
                .iter()
                .position(|held| tuple_of(held).identity.as_str() == identity)
                .expect("the storefront holds each target's Target Profile");
            storefront.members[at] = member;
        }
        storefront.add_worker(&["en", "ja"]);
        storefront
    }

    /// The storefront that omits `defaultSourceLocale`, which leaves the
    /// project without a source default (D15:1373), and requests `ja-JP`
    /// beside its two locales, in no target's subset, under three complete
    /// fallback sequences: `ja-JP` to `ja` and the Intent source-locale
    /// candidate, `ja` to `en`, and `en` to `fr` (D15:1505-1518).
    fn fallback() -> Self {
        let mut storefront = Self::new();
        let app = &mut storefront.config["profiles"][SELECTED];
        app.as_object_mut()
            .expect("a profile is an object")
            .remove("defaultSourceLocale");
        app["requestedLocales"] = json!(["ja", "en", "ja-JP"]);
        app["messageFallback"] = json!({
            "ja-JP": ["ja", { "kind": "intent-source-locale" }],
            "ja": ["en"],
            "en": ["fr"],
        });
        storefront
    }

    /// The common input fixture on the resolver `constructed`: each slot's
    /// candidate its own ID and its input one its boundary admits, the
    /// specification asserting what the resolver supports and the
    /// vocabulary the committed one (D15:3252).
    pub(crate) fn common(&self, constructed: &ConstructedResolver) -> Value {
        use SafeOriginKind as Kind;
        let vectors: Value =
            serde_json::from_slice(VOCABULARY_VECTORS).expect("the vocabulary vectors are JSON");
        let vocabulary = vectors["vocabularies"]
            .as_array()
            .and_then(|vectors| vectors.iter().find(|vector| vector["id"] == "fixture"))
            .expect("the vectors hold the fixture vocabulary");
        let artifact = &vocabulary["artifact"];
        let specification = specification(constructed, artifact, &vocabulary["semanticDigest"]);
        let slot = |kind: Kind, input: Value| json!({ "candidate": kind.id(), "input": input });
        let mut payloads = Map::new();
        for (name, bytes) in PAYLOADS {
            payloads.insert(name.to_owned(), reference(&format!("{DATA}/{name}"), bytes));
        }
        let members = self
            .members
            .iter()
            .map(|member| raw(&serde_json::to_vec(member).expect("a member encodes")))
            .collect::<Vec<_>>();
        json!({
            "assertion": self.assertion,
            Kind::ProfileResolutionSpecificationInput.id(): slot(
                Kind::ProfileResolutionSpecificationInput,
                raw(&serde_json::to_vec(&specification).expect("a JSON value encodes")),
            ),
            Kind::IntentSurfaceClassVocabulary.id(): slot(
                Kind::IntentSurfaceClassVocabulary,
                raw(&serde_json::to_vec(artifact).expect("a JSON value encodes")),
            ),
            Kind::LocaleCanonicalizationData.id(): slot(
                Kind::LocaleCanonicalizationData,
                json!({
                    "manifest": reference(&format!("{DATA}/manifest.json"), MANIFEST),
                    "payloads": payloads,
                }),
            ),
            Kind::ProfileResolutionArtifactCollection.id(): slot(
                Kind::ProfileResolutionArtifactCollection,
                json!({ "members": members }),
            ),
            Kind::ResourceLimitPolicyVerification.id(): slot(
                Kind::ResourceLimitPolicyVerification,
                raw(&serde_json::to_vec(&self.verification).expect("a JSON value encodes")),
            ),
            Kind::ImplementationCapability.id(): slot(
                Kind::ImplementationCapability,
                json!({ "json": self.capability }),
            ),
        })
    }

    /// The configuration's bytes, as a file entry submits them.
    pub(crate) fn bytes(&self) -> Vec<u8> {
        serde_json::to_vec(&self.config).expect("a JSON value encodes")
    }

    /// The file entry's admission input fixture: the configuration's bytes
    /// under their source identity and revision, with a relative-path
    /// locator, and the CLI selector naming the profile.
    pub(crate) fn file(&self) -> Value {
        file(&self.bytes())
    }

    /// The configuration's bytes without their last, which leaves its root
    /// object unclosed: raw JSON syntax no programmatic value can spell.
    fn unclosed(&self) -> Vec<u8> {
        let mut bytes = self.bytes();
        bytes.pop();
        bytes
    }

    /// The programmatic entry's admission input fixture: the formal Snapshot
    /// of the value the configuration spells, its revision the Snapshot's
    /// digest (D15:890), with a safe-label locator, and the programmatic
    /// selector naming the profile.
    pub(crate) fn programmatic(&self) -> Value {
        snapshot_entry(&node(&self.config))
    }

    /// The configuration's bytes with the selected profile's
    /// `defaultRequestedLocale` member spelled as `member` instead.
    fn spelled(&self, member: &str) -> Vec<u8> {
        const HELD: &str = "intlify-spelled-member";
        let mut config = self.config.clone();
        config["profiles"][SELECTED]["defaultRequestedLocale"] = json!(HELD);
        let text = serde_json::to_string(&config).expect("a JSON value encodes");
        let held = format!(r#""defaultRequestedLocale":"{HELD}""#);
        assert_eq!(text.matches(&held).count(), 1, "one spelled member");
        text.replacen(&held, member, 1).into_bytes()
    }

    /// The programmatic entry whose Snapshot holds the ordinary marker of
    /// `reason` in place of the `defaultRequestedLocale` member's value.
    fn marked(&self, reason: MarkerReason) -> Value {
        snapshot_entry(&mark(node(&self.config), &DEFAULT, reason))
    }
}

/// One step of a path into a configuration's tree.
enum Step {
    Key(&'static str),
    Index(usize),
}

/// Where the selected profile's `defaultRequestedLocale` is.
const DEFAULT: [Step; 3] = [
    Step::Key("profiles"),
    Step::Key(SELECTED),
    Step::Key("defaultRequestedLocale"),
];

/// Where the selected profile's first requested locale is.
const FIRST_REQUESTED: [Step; 4] = [
    Step::Key("profiles"),
    Step::Key(SELECTED),
    Step::Key("requestedLocales"),
    Step::Index(0),
];

/// The tree at `root` with the ordinary marker of `reason` in place of the
/// node at `path`, as a binding that could not represent that value submits
/// it (D15:862).
fn mark(mut root: Node, path: &[Step], reason: MarkerReason) -> Node {
    let mut at = &mut root;
    for step in path {
        at = match (at, step) {
            (Node::Object(members), Step::Key(key)) => members.get_mut(*key),
            (Node::Array(items), Step::Index(index)) => items.get_mut(*index),
            _ => None,
        }
        .expect("the path leads through the configuration");
    }
    *at = Node::Marker(Marker::Rejected(reason));
    root
}

/// The programmatic entry's admission input fixture for the Snapshot whose
/// tree is `root`: its revision the Snapshot's digest (D15:890), with a
/// safe-label locator, and the programmatic selector naming the profile.
fn snapshot_entry(root: &Node) -> Value {
    use SafeOriginKind as Kind;
    let digest = root.digest();
    json!({
        Kind::ConfigurationProgrammatic.id(): {
            "candidate": Kind::ConfigurationProgrammatic.id(),
            "input": {
                "snapshot": { "snapshot": node_view(root), "digest": digest },
                "identity": "intlify-programmatic-entry.v0:storefront",
                "nonSecret": true,
                "revision": digest,
                "locator": {
                    "variant": "safe-label",
                    "payload": "storefront",
                    "nonSecret": true,
                },
            },
        },
        Kind::ProfileSelectorProgrammatic.id(): {
            "candidate": Kind::ProfileSelectorProgrammatic.id(),
            "input": { "report": "string", "value": SELECTED },
        },
    })
}

/// The file entry's admission input fixture for `bytes`: under their source
/// identity and revision, with a relative-path locator, and the CLI selector
/// naming the profile.
fn file(bytes: &[u8]) -> Value {
    use SafeOriginKind as Kind;
    json!({
        Kind::ConfigurationFile.id(): {
            "candidate": Kind::ConfigurationFile.id(),
            "input": {
                "bytes": raw(bytes),
                "identity": "intlify-file-source.v0:storefront/intlify.config.json",
                "nonSecret": true,
                "revision": file_source_revision(bytes),
                "locator": {
                    "variant": "relative-path",
                    "payload": "intlify.config.json",
                    "nonSecret": true,
                },
            },
        },
        Kind::ProfileSelectorCli.id(): {
            "candidate": Kind::ProfileSelectorCli.id(),
            "input": { "report": "string", "value": SELECTED },
        },
    })
}

/// The Profile Resolution Specification Input asserting what `constructed`
/// supports in each slot, and the vocabulary `artifact` with its semantic
/// digest `digest` in its own (D15:3252).
fn specification(constructed: &ConstructedResolver, artifact: &Value, digest: &Value) -> Value {
    let supported = constructed.supported();
    let slot = |pinned: &VersionedIdentity<String>| {
        let (identity, revision) = (&pinned.identity, &pinned.revision);
        json!({ "identity": identity, "revision": revision })
    };
    let canonicalization = supported
        .locale_canonicalization()
        .entries()
        .first()
        .expect("the resolver supports a canonicalization specification");
    json!({
        "project-profile": slot(&supported.project_profile().specification),
        "locale-canonicalization": slot(&canonicalization.specification),
        "locale-negotiation": slot(supported.locale_negotiation()),
        "message-locale-fallback": slot(supported.message_locale_fallback()),
        "coverage": slot(supported.coverage()),
        "intent-surface-class-vocabulary": {
            "identity": artifact["identity"],
            "revision": artifact["revision"],
            "semanticDigest": digest,
        },
        "delivery-graph": slot(supported.delivery_graph()),
        "delivery-placement": slot(supported.delivery_placement()),
    })
}

/// The canonical Snapshot node of `value`.
fn node(value: &Value) -> Node {
    match value {
        Value::Null => Node::Null,
        Value::Bool(value) => Node::Boolean(*value),
        Value::Number(number) => Node::Number(
            number
                .as_f64()
                .and_then(PortableNumber::new)
                .expect("the storefront's numbers are portable"),
        ),
        Value::String(text) => Node::String(text.clone()),
        Value::Array(items) => Node::Array(items.iter().map(node).collect()),
        Value::Object(members) => Node::Object(
            members
                .iter()
                .map(|(name, member)| (name.clone(), node(member)))
                .collect(),
        ),
    }
}

/// What one side of a case submits: its entry admission input fixture, or
/// the closed reason it is left unpaired for (D15:3235, 3237).
enum Side {
    Paired(Value),
    Unpaired(&'static str),
}

/// One Resolver Case before it is written: its ID, its common input fixture,
/// both sides, the decisions and checks it traces, and its relations.
struct Case {
    id: &'static str,
    common: Value,
    file: Side,
    programmatic: Side,
    decisions: &'static [&'static str],
    checks: &'static [&'static str],
    relations: Vec<Related>,
}

/// A relation a case declares to the storefront (D15:3305): its role, its
/// kind, and its class, a Coverage inventory item for an equivalence and a
/// semantic group for a mutation.
struct Related {
    role: &'static str,
    kind: RelationKind,
    class: &'static str,
}

impl Related {
    /// The relations of an input class whose change leaves the profile
    /// unchanged, each of `kinds`.
    fn equivalence(class: &'static str, kinds: &[RelationKind]) -> Vec<Self> {
        kinds
            .iter()
            .map(|&kind| Self {
                role: "equivalence",
                kind,
                class,
            })
            .collect()
    }

    /// The relations of a change to the semantic group `class`, each of
    /// `kinds`.
    fn mutation(class: &'static str, kinds: &[RelationKind]) -> Vec<Self> {
        kinds
            .iter()
            .map(|&kind| Self {
                role: "mutation",
                kind,
                class,
            })
            .collect()
    }

    /// The relation as a manifest lists it.
    fn view(&self) -> Value {
        json!({ "role": self.role, "kind": self.kind.id(), "case": STOREFRONT, "class": self.class })
    }
}

impl Case {
    /// Each side, by its name in the manifest.
    fn sides(&self) -> [(&'static str, &Side); 2] {
        [("file", &self.file), ("programmatic", &self.programmatic)]
    }
}

/// The suite's Resolver Cases on the resolver `constructed`, in ascending
/// unsigned byte order of their IDs: the storefront checked; its collection
/// in the other order, an equivalence; its project default outside its
/// requested locales, blocked with Shared evidence; a requested locale
/// added, a mutation; its bytes unclosed, a file-only case without Shared
/// evidence; and each diagnostic domain exhausting, Entry before any Shared
/// evidence and Shared beside a complete Entry; the storefront without a
/// source default and with three fallback sequences, checked; the storefront
/// negotiating
/// among six locales, with aliases and a second group, checked; and the
/// storefront with a second group, checked; and the entry's bounded and
/// incompatible inputs ([`entry_cases`]). Each relation compares its case
/// with the storefront (D15:3305).
fn all(constructed: &ConstructedResolver) -> Vec<Case> {
    use RelationKind as Kind;
    let storefront = Storefront::new();
    let common = storefront.common(constructed);
    let mut default = Storefront::new();
    default.config["profiles"][SELECTED]["defaultRequestedLocale"] = json!("fr");
    let entry = Storefront::at(records_at(Group::DiagnosticsEntry, ENTRY_RECORDS));
    let shared = Storefront::at(records_at(Group::DiagnosticsShared, SHARED_RECORDS));
    let mut reordered = common.clone();
    reordered[SafeOriginKind::ProfileResolutionArtifactCollection.id()]["input"]["members"]
        .as_array_mut()
        .expect("the collection lists its members")
        .reverse();
    let two = Storefront::two_groups();
    let negotiation = Storefront::negotiation();
    let fallback = Storefront::fallback();
    let mut added = Storefront::new();
    added.config["profiles"][SELECTED]["requestedLocales"] = json!(["ja", "en", "fr"]);
    let changed = [Kind::InvocationStale, Kind::MaterializedInputChanged];
    let mut cases = vec![
        Case {
            id: "015-artifact-collection-reordered",
            common: reordered,
            file: Side::Paired(storefront.file()),
            programmatic: Side::Paired(storefront.programmatic()),
            decisions: &["015-036", "015-088", "015-129"],
            checks: &[],
            relations: Related::equivalence(
                "015-COV-028",
                &[
                    Kind::ProfileEqual,
                    Kind::InvocationNotStale,
                    Kind::MaterializedInputEqual,
                ],
            ),
        },
        Case {
            id: "015-entry-json-invalid",
            common: common.clone(),
            file: Side::Paired(file(&storefront.unclosed())),
            programmatic: Side::Unpaired("raw-json-syntax"),
            decisions: &["015-037", "015-065", "015-202"],
            checks: &["entry.input.well-formed-json"],
            relations: Vec::new(),
        },
        Case {
            id: "015-locale-default-not-in-project",
            common: common.clone(),
            file: Side::Paired(default.file()),
            programmatic: Side::Paired(default.programmatic()),
            decisions: &["015-028", "015-036", "015-129"],
            checks: &[
                "locale.default-requested.member",
                "target.effective-default.supported",
            ],
            relations: Related::mutation("projectLocales", &changed),
        },
        Case {
            id: "015-locale-requested-added",
            common: common.clone(),
            file: Side::Paired(added.file()),
            programmatic: Side::Paired(added.programmatic()),
            decisions: &["015-036", "015-129"],
            checks: &[],
            relations: Related::mutation(
                "projectLocales",
                &[
                    Kind::ProfileChanged,
                    Kind::InvocationStale,
                    Kind::MaterializedInputChanged,
                ],
            ),
        },
        Case {
            id: "015-reporting-entry-limit-exceeded",
            common: entry.common(constructed),
            file: Side::Paired(file(&entry.unclosed())),
            programmatic: Side::Unpaired("raw-json-syntax"),
            decisions: &["015-060", "015-065", "015-067", "015-069"],
            checks: &["reporting.diagnostic-domain.complete"],
            relations: Vec::new(),
        },
        Case {
            id: "015-reporting-shared-limit-exceeded",
            common: shared.common(constructed),
            file: Side::Paired(shared.file()),
            programmatic: Side::Paired(shared.programmatic()),
            decisions: &["015-036", "015-060", "015-067", "015-069", "015-129"],
            checks: &["reporting.diagnostic-domain.complete"],
            relations: Related::mutation("requiredPolicies", &changed),
        },
        Case {
            id: "015-storefront-checked",
            common,
            file: Side::Paired(storefront.file()),
            programmatic: Side::Paired(storefront.programmatic()),
            decisions: &["015-037", "015-060", "015-064", "015-066", "015-218"],
            // The checks that list no possible Finding code, each of which
            // owns a row of the storefront's outcomes (Decision 015-218).
            checks: &[
                "coverage.rule.normalized-domain",
                "coverage.table.complete",
                "delivery.placement.effective-mode",
                "dependency.coverage.established",
                "dependency.delivery.established",
                "dependency.deployment-groups.established",
                "dependency.entry.established-slots",
                "dependency.locale-canonicalization.established",
                "dependency.locale-negotiation.established",
                "dependency.materialized.established-slots",
                "dependency.message-fallback.established",
                "dependency.optional-policies.established",
                "dependency.profile-specification.established",
                "dependency.project-identity.established",
                "dependency.project-locales.established",
                "dependency.required-policies.established",
                "dependency.targets.established",
                "identity.declaration-field.opaque",
            ],
            relations: Vec::new(),
        },
        Case {
            id: FALLBACK,
            common: fallback.common(constructed),
            file: Side::Paired(fallback.file()),
            programmatic: Side::Paired(fallback.programmatic()),
            decisions: &["015-026", "015-030"],
            checks: &[],
            relations: Vec::new(),
        },
        Case {
            id: NEGOTIATION,
            common: negotiation.common(constructed),
            file: Side::Paired(negotiation.file()),
            programmatic: Side::Paired(negotiation.programmatic()),
            decisions: &["015-029", "015-055", "015-063"],
            checks: &[],
            relations: Vec::new(),
        },
        Case {
            id: TWO_GROUPS,
            common: two.common(constructed),
            file: Side::Paired(two.file()),
            programmatic: Side::Paired(two.programmatic()),
            decisions: &["015-034", "015-044", "015-049"],
            checks: &[],
            relations: Vec::new(),
        },
    ];
    cases.extend(entry_cases(constructed));
    cases.sort_by_key(|case| case.id);
    cases
}

/// The bounds a file entry's raw input has (D15:1795-1796), each with the ID
/// of its first-over case, the ID of its exact-bound case, and the check
/// that refuses the first-over one.
static RAW_BOUNDS: [(&str, &str, &str, &str); 2] = [
    (
        "maxFileBytes",
        "015-entry-file-bytes-exceeded",
        "015-entry-file-bytes-at-bound",
        "entry.input.within-file-bytes",
    ),
    (
        "maxParserTokens",
        "015-entry-parser-tokens-exceeded",
        "015-entry-parser-tokens-at-bound",
        "entry.input.within-parser-tokens",
    ),
];

/// The pre-policy root-value bounds of `configurationInput` (Decision
/// 015-160), likewise.
static ROOT_BOUNDS: [(&str, &str, &str, &str); 5] = [
    (
        "maxNodes",
        "015-entry-nodes-exceeded",
        "015-entry-nodes-at-bound",
        "entry.input.within-nodes",
    ),
    (
        "maxDepth",
        "015-entry-depth-exceeded",
        "015-entry-depth-at-bound",
        "entry.input.within-depth",
    ),
    (
        "maxCollectionEntries",
        "015-entry-collection-entries-exceeded",
        "015-entry-collection-entries-at-bound",
        "entry.input.within-collection-entries",
    ),
    (
        "maxTotalStringBytes",
        "015-entry-string-bytes-exceeded",
        "015-entry-string-bytes-at-bound",
        "entry.input.within-total-string-bytes",
    ),
    (
        "maxSingleStringBytes",
        "015-entry-single-string-exceeded",
        "015-entry-single-string-at-bound",
        "entry.input.within-single-string-bytes",
    ),
];

/// The `bootstrapOnly.snapshot` bounds a Snapshot of the storefront's value
/// reaches, likewise. `maxRejectedMarkers` needs a Snapshot with markers, and
/// `maxSingleMarkerCanonicalBytes` no marker frame reaches (Decision 015-219).
static SNAPSHOT_BOUNDS: [(SnapshotBound, &str, &str, &str); 7] = [
    (
        SnapshotBound::Nodes,
        "015-entry-snapshot-nodes-exceeded",
        "015-entry-snapshot-nodes-at-bound",
        "entry.input.within-snapshot-nodes",
    ),
    (
        SnapshotBound::Depth,
        "015-entry-snapshot-depth-exceeded",
        "015-entry-snapshot-depth-at-bound",
        "entry.input.within-snapshot-depth",
    ),
    (
        SnapshotBound::CollectionEntries,
        "015-entry-snapshot-collection-entries-exceeded",
        "015-entry-snapshot-collection-entries-at-bound",
        "entry.input.within-snapshot-collection-entries",
    ),
    (
        SnapshotBound::TotalStringBytes,
        "015-entry-snapshot-string-bytes-exceeded",
        "015-entry-snapshot-string-bytes-at-bound",
        "entry.input.within-snapshot-total-string-bytes",
    ),
    (
        SnapshotBound::SingleStringBytes,
        "015-entry-snapshot-single-string-exceeded",
        "015-entry-snapshot-single-string-at-bound",
        "entry.input.within-snapshot-single-string-bytes",
    ),
    (
        SnapshotBound::EnvelopeCanonicalBytes,
        "015-entry-snapshot-envelope-exceeded",
        "015-entry-snapshot-envelope-at-bound",
        "entry.input.within-snapshot-envelope-canonical-bytes",
    ),
    (
        SnapshotBound::TraversalUnits,
        "015-entry-snapshot-traversal-units-exceeded",
        "015-entry-snapshot-traversal-units-at-bound",
        "entry.input.within-snapshot-traversal-units",
    ),
];

/// The host-only reasons of an ordinary marker, which no file spells, each
/// with the ID of its case.
static HOST_MARKERS: [(MarkerReason, &str); 7] = [
    (
        MarkerReason::UnsupportedType,
        "015-entry-snapshot-unsupported-type",
    ),
    (
        MarkerReason::NonFiniteNumber,
        "015-entry-snapshot-non-finite-number",
    ),
    (
        MarkerReason::NonStringKey,
        "015-entry-snapshot-non-string-key",
    ),
    (
        MarkerReason::DynamicContainer,
        "015-entry-snapshot-dynamic-container",
    ),
    (
        MarkerReason::DynamicProperty,
        "015-entry-snapshot-dynamic-property",
    ),
    (MarkerReason::SparseArray, "015-entry-snapshot-sparse-array"),
    (MarkerReason::Cycle, "015-entry-snapshot-cycle"),
];

/// The entry's bounded and incompatible inputs on the resolver `constructed`.
/// For each raw-input bound and each pre-policy root-value bound, a case
/// whose bound is one below what the storefront's file counts, which the
/// entry refuses, and one at it, which the entry admits (D15:3406): a
/// raw-input bound holds only for the file, whose programmatic pair stays
/// checked, and a root-value bound for both, set in the selected policy and
/// the capability's `policyComparable` mirror alike. Then a file that repeats
/// a member, a file-only case (D15:3235), and a file and a Snapshot whose
/// default locale is a number past binary64 or a lone surrogate, which the
/// Snapshot holds as the ordinary marker of that reason (D15:2290).
fn entry_cases(constructed: &ConstructedResolver) -> Vec<Case> {
    let storefront = Storefront::new();
    let counted = counts(&storefront.bytes());
    let value = counted.value;
    let mut cases = Vec::new();
    for ((name, exceeded, at_bound, check), count) in RAW_BOUNDS
        .iter()
        .zip([counted.file_bytes, counted.parser_tokens])
    {
        for (id, limit, checks) in [
            (*exceeded, count - 1, std::slice::from_ref(check)),
            (*at_bound, count, &[][..]),
        ] {
            let bounded = Storefront::new().with_bootstrap("rawInput", name, limit);
            cases.push(Case {
                id,
                common: bounded.common(constructed),
                file: Side::Paired(bounded.file()),
                programmatic: Side::Paired(bounded.programmatic()),
                decisions: &["015-110", "015-202"],
                checks,
                relations: Vec::new(),
            });
        }
    }
    for ((name, exceeded, at_bound, check), count) in ROOT_BOUNDS.iter().zip([
        value.nodes,
        value.depth,
        value.collection_entries,
        value.total_string_bytes,
        value.single_string_bytes,
    ]) {
        for (id, limit, checks) in [
            (*exceeded, count - 1, std::slice::from_ref(check)),
            (*at_bound, count, &[][..]),
        ] {
            let bounded = Storefront::at(bound_at(Group::ConfigurationInput, name, limit));
            cases.push(Case {
                id,
                common: bounded.common(constructed),
                file: Side::Paired(bounded.file()),
                programmatic: Side::Paired(bounded.programmatic()),
                decisions: &["015-119", "015-160"],
                checks,
                relations: Vec::new(),
            });
        }
    }
    let common = storefront.common(constructed);
    let default = r#""defaultRequestedLocale":"en""#;
    cases.push(Case {
        id: "015-entry-member-duplicate",
        common: common.clone(),
        file: Side::Paired(file(&storefront.spelled(&format!("{default},{default}")))),
        programmatic: Side::Unpaired("duplicate-object-member"),
        decisions: &["015-150", "015-194", "015-202"],
        checks: &["entry.input.unique-members"],
        relations: Vec::new(),
    });
    for (id, spelling, reason) in [
        (
            "015-entry-number-not-portable",
            r#""defaultRequestedLocale":1e999"#,
            MarkerReason::NonPortableNumber,
        ),
        (
            "015-entry-string-not-unicode",
            r#""defaultRequestedLocale":"\ud800""#,
            MarkerReason::InvalidUnicode,
        ),
    ] {
        cases.push(Case {
            id,
            common: common.clone(),
            file: Side::Paired(file(&storefront.spelled(spelling))),
            programmatic: Side::Paired(storefront.marked(reason)),
            decisions: &["015-098", "015-202"],
            checks: &["entry.input.json-compatible"],
            relations: Vec::new(),
        });
    }
    cases.extend(snapshot_cases(constructed, &storefront));
    cases
}

/// The largest limit of `bound` below `count`, what the tree at `tree`
/// counts, at which the Snapshot a binding submits of it is one the
/// boundary admits, and that Snapshot: the terminal marker at the first
/// overrun and no node after it (D15:868, Decision 015-199). It is one below
/// the count unless the marker frames longer than what it takes the place of
/// and so takes the envelope past the limit (D15:870), as the envelope's
/// overrun at a configuration's last node, `schemaVersion`'s value, does;
/// a lower limit then moves the overrun to an earlier node. A bound inspected
/// as it streams has an at-least witness, so the limit need not be one below
/// the count (D15:3485).
fn first_over(tree: &Node, bound: SnapshotBound, count: u64) -> (u64, Node) {
    (1..count)
        .rev()
        .find_map(|limit| {
            let built = overrun(tree.clone(), bound, Bound::new(limit)?)?;
            let report = SnapshotReport::Formal {
                root: submit(&built)?,
                digest: built.digest(),
            };
            read_report(Some(&report), &snapshot_limits(bound, limit))
                .ok()
                .map(|_| (limit, built))
        })
        .expect("a limit below the count admits a first-over Snapshot")
}

/// The storefront capability's `bootstrapOnly.snapshot` bounds, each with
/// room for every Snapshot, but `bound` at `limit`.
fn snapshot_limits(bound: SnapshotBound, limit: u64) -> SnapshotLimits {
    let room: u64 = ROOMY.parse().expect("the room is a count");
    let at = |each| Bound::new(if each == bound { limit } else { room }).expect("a positive bound");
    SnapshotLimits {
        max_nodes: at(SnapshotBound::Nodes),
        max_depth: at(SnapshotBound::Depth),
        max_collection_entries: at(SnapshotBound::CollectionEntries),
        max_total_string_bytes: at(SnapshotBound::TotalStringBytes),
        max_single_string_bytes: at(SnapshotBound::SingleStringBytes),
        max_rejected_markers: at(SnapshotBound::RejectedMarkers),
        max_envelope_canonical_bytes: at(SnapshotBound::EnvelopeCanonicalBytes),
        max_single_marker_canonical_bytes: at(SnapshotBound::SingleMarkerCanonicalBytes),
        max_traversal_units: at(SnapshotBound::TraversalUnits),
    }
}

/// The first-over case of the Snapshot's single-marker bound, which no
/// marker frame reaches (D15:890, Decision 015-219).
const SINGLE_MARKER: &str = "015-entry-snapshot-single-marker-exceeded";

/// The cases of the `bootstrapOnly.snapshot` bounds and the host-only marker
/// reasons, each programmatic-only where its Snapshot holds a marker no file
/// spells (D15:3235). For each bound the storefront's tree reaches, a case
/// one below its count, whose Snapshot holds the terminal marker at the first
/// overrun (D15:868, Decision 015-199), and one at it, paired; for
/// `maxSingleMarkerCanonicalBytes`, which no marker frame reaches, only a
/// case at its minimum whose terminal marker names it in place of the last
/// node (D15:890, Decision 015-219); for `maxRejectedMarkers`, a Snapshot
/// whose default locale and first requested locale are markers, one below
/// and at its two; and for each host-only reason, the default locale as that
/// marker.
fn snapshot_cases(constructed: &ConstructedResolver, storefront: &Storefront) -> Vec<Case> {
    let tree = node(&storefront.config);
    let counted = SnapshotCounts::of(&tree).by_bound();
    let only = || Side::Unpaired("programmatic-entry-snapshot");
    let decisions: &[&str] = &["015-114", "015-199", "015-202"];
    let mut cases = Vec::new();
    for (bound, exceeded, at_bound, check) in &SNAPSHOT_BOUNDS {
        let count = counted
            .iter()
            .find(|(each, _)| each == bound)
            .map(|&(_, count)| count)
            .expect("each bound is counted");
        let name = bound.id().name;
        let (limit, first) = first_over(&tree, *bound, count);
        let over = Storefront::new().with_bootstrap("snapshot", name, limit);
        cases.push(Case {
            id: exceeded,
            common: over.common(constructed),
            file: only(),
            programmatic: Side::Paired(snapshot_entry(&first)),
            decisions,
            checks: std::slice::from_ref(check),
            relations: Vec::new(),
        });
        let at = Storefront::new().with_bootstrap("snapshot", name, count);
        cases.push(Case {
            id: at_bound,
            common: at.common(constructed),
            file: Side::Paired(at.file()),
            programmatic: Side::Paired(at.programmatic()),
            decisions,
            checks: &[],
            relations: Vec::new(),
        });
    }
    // No marker frame reaches the single-marker bound's minimum, so no
    // Snapshot sits exactly at it; a terminal marker that names the bound at
    // its minimum, its witness one past it, in place of the configuration's
    // last node, `schemaVersion`'s value, is still admitted (D15:868).
    let single = SnapshotBound::SingleMarkerCanonicalBytes;
    let minimum = BootstrapLimits::MINIMUM
        .snapshot
        .max_single_marker_canonical_bytes
        .get();
    let named = place(
        tree.clone(),
        &[Slot::Member("schemaVersion".to_owned())],
        Node::Marker(Marker::BootstrapLimitExceeded {
            bound: single,
            witness: minimum + 1,
        }),
    )
    .expect("the configuration ends in its schema version");
    let at_minimum = Storefront::new().with_bootstrap("snapshot", single.id().name, minimum);
    cases.push(Case {
        id: SINGLE_MARKER,
        common: at_minimum.common(constructed),
        file: only(),
        programmatic: Side::Paired(snapshot_entry(&named)),
        decisions: &["015-114", "015-199", "015-202", "015-219"],
        checks: &["entry.input.within-snapshot-single-marker-canonical-bytes"],
        relations: Vec::new(),
    });
    let two = mark(
        mark(tree, &DEFAULT, MarkerReason::UnsupportedType),
        &FIRST_REQUESTED,
        MarkerReason::UnsupportedType,
    );
    let (limit, first) = first_over(&two, SnapshotBound::RejectedMarkers, 2);
    for (id, limit, submitted, checks) in [
        (
            "015-entry-snapshot-markers-exceeded",
            limit,
            first,
            &[
                "entry.input.json-compatible",
                "entry.input.within-snapshot-rejected-markers",
            ][..],
        ),
        (
            "015-entry-snapshot-markers-at-bound",
            2,
            two,
            &["entry.input.json-compatible"][..],
        ),
    ] {
        let bounded = Storefront::new().with_bootstrap("snapshot", "maxRejectedMarkers", limit);
        cases.push(Case {
            id,
            common: bounded.common(constructed),
            file: only(),
            programmatic: Side::Paired(snapshot_entry(&submitted)),
            decisions: &["015-098", "015-114", "015-199"],
            checks,
            relations: Vec::new(),
        });
    }
    let common = storefront.common(constructed);
    for (reason, id) in &HOST_MARKERS {
        cases.push(Case {
            id,
            common: common.clone(),
            file: only(),
            programmatic: Side::Paired(storefront.marked(*reason)),
            decisions: &["015-098", "015-202"],
            checks: &["entry.input.json-compatible"],
            relations: Vec::new(),
        });
    }
    cases
}

/// The identity text of the resolver this crate commits, which every case
/// constructs.
fn identity(constructed: &ConstructedResolver) -> String {
    let root = ConstructionRoot::built_in().expect("the built-in construction root verifies");
    constructed.identity(root).text()
}

/// The canonicalization data's files, as the suite holds them and as the
/// runner keeps their verified bodies.
fn data_bodies() -> Bodies {
    data_files()
        .into_iter()
        .map(|(path, bytes)| (path, bytes.to_vec()))
        .collect()
}

/// The suite's Resolver Cases, in ascending unsigned byte order of their IDs:
/// the canonicalization data's files, then each case's raw inputs, entry
/// fixtures, expected outcomes, common input fixture, and manifest. Each
/// expected outcome is what the resolver does with its entry, a candidate
/// that review accepts or refuses, since a checked-in expectation is
/// reviewable evidence (D15:3800).
///
/// # Errors
///
/// Returns the serialization failure of a value, which their values rule
/// out.
///
/// # Panics
///
/// Panics when an entry does not run, a case traces an unregistered check,
/// or a case names checks its expected outcomes do not let it name, which
/// the cases rule out.
pub(crate) fn cases() -> Result<Cases, serde_json::Error> {
    let constructed = committed();
    let identity = identity(constructed);
    let registry = CheckRegistry::revision_zero();
    let bodies = data_bodies();
    let mut files = bodies
        .iter()
        .map(|(path, bytes)| SuiteFile {
            path: path.clone(),
            bytes: bytes.clone(),
        })
        .collect::<Vec<_>>();
    let mut kept = BTreeMap::new();
    let mut listing = Vec::new();
    // The storefront's bodies, which the other cases share, are written once
    // below the storefront's own directory, whichever case sorts first; the
    // listing keeps the cases in the order of their IDs.
    let mut cases = all(constructed);
    cases.sort_by_key(|case| case.id != STOREFRONT);
    for case in cases {
        let mut entries = Map::new();
        let mut outcomes = Vec::new();
        for (side, entry) in case.sides() {
            let value = match entry {
                Side::Unpaired(reason) => json!({
                    "unpaired": { "reason": reason, "verificationOwner": "intlify_config" }
                }),
                Side::Paired(input) => {
                    let outcome = resolved(&case.common, input, &bodies, constructed, &identity)
                        .unwrap_or_else(|unrunnable| {
                            panic!("{} {side} does not run: {unrunnable:?}", case.id)
                        })
                        .outcome;
                    let input = written(FIXTURES, case.id, input, &mut files, &mut kept);
                    let input = generate::write(&input)?;
                    let expected = expected_bytes(&outcome)?;
                    let input_path = format!("{FIXTURES}/{}.{side}-input.json", case.id);
                    let expected_path = expected_path(case.id, side);
                    let value = json!({
                        "entryAdmissionInputFixture": reference(&input_path, &input),
                        "expectedOutcomeFixture": reference(&expected_path, &expected),
                    });
                    files.push(SuiteFile {
                        path: input_path,
                        bytes: input,
                    });
                    files.push(SuiteFile {
                        path: expected_path,
                        bytes: expected,
                    });
                    outcomes.push(outcome);
                    value
                }
            };
            entries.insert(side.to_owned(), value);
        }
        let checks = checked(case.id, case.checks, &outcomes, &registry);
        let common = written(FIXTURES, case.id, &case.common, &mut files, &mut kept);
        let common = generate::write(&common)?;
        let common_path = format!("{FIXTURES}/{}.common.json", case.id);
        let rules = checks
            .iter()
            .map(|check| {
                registry
                    .rows
                    .iter()
                    .find(|row| row.check_id == *check)
                    .map(|row| row.rule_id.clone())
                    .expect("a case traces a registered check")
            })
            .collect::<Vec<_>>();
        let mut manifest = json!({
            "suiteRevision": REVISION,
            "manifestKind": ManifestKind::Resolver.name(),
            "id": case.id,
            "resolverConstruction": {
                "caseId": CONSTRUCTED,
                "identityReference": identity,
            },
            "commonInvocationInputFixture": reference(&common_path, &common),
            "entries": entries,
            "traceability": {
                "decisionIds": case.decisions,
                "ruleIds": rules,
                "checkIds": checks,
            },
        });
        if !case.relations.is_empty() {
            manifest["relations"] = case.relations.iter().map(Related::view).collect();
        }
        let manifest = generate::write(&manifest)?;
        let path = format!("{CASES}/{}.json", case.id);
        listing.push(json!({
            "id": case.id,
            "path": path,
            "digest": file_digest(&manifest).as_str(),
        }));
        files.push(SuiteFile {
            path: common_path,
            bytes: common,
        });
        files.push(SuiteFile {
            path,
            bytes: manifest,
        });
    }
    listing.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
    Ok(Cases { files, listing })
}

/// The checks `named` that the case `id` names, once they trace its expected
/// `outcomes` as 015 lets them.
///
/// # Panics
///
/// Panics when they do not, so the generator writes no such case.
fn checked<'a>(
    id: &str,
    named: &'a [&'a str],
    outcomes: &[Value],
    registry: &CheckRegistry,
) -> &'a [&'a str] {
    assert!(
        traces(named, outcomes, registry),
        "{id} does not name the checks its expected outcomes show"
    );
    named
}

/// Whether a Resolver Case that names the checks `named` traces its expected
/// `outcomes` as 015 lets it (D15:3229): it names every check whose Finding
/// an outcome reports, and besides those only checks whose Check Registry
/// row lists no possible Finding code and that own a row of an outcome. The
/// suite names them once each, in ascending unsigned byte order.
fn traces(named: &[&str], outcomes: &[Value], registry: &CheckRegistry) -> bool {
    let reported = outcomes.iter().flat_map(reported).collect::<BTreeSet<_>>();
    let owners = outcomes.iter().flat_map(owners).collect::<BTreeSet<_>>();
    let codeless = |check: &str| {
        registry
            .rows
            .iter()
            .any(|row| row.check_id == check && row.possible_finding_codes.is_empty())
    };
    named.windows(2).all(|pair| pair[0] < pair[1])
        && reported.iter().all(|check| named.contains(check))
        && named
            .iter()
            .all(|check| reported.contains(check) || (codeless(check) && owners.contains(check)))
}

/// The checks whose Findings an expected outcome reports, in either
/// projection.
fn reported(outcome: &Value) -> impl Iterator<Item = &str> {
    ["shared", "entry"].into_iter().flat_map(move |domain| {
        outcome["resolutionEvidence"][domain]["findings"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|row| row["record"]["key"]["check"].as_str())
    })
}

/// The checks that own a row of an expected outcome's projections; a
/// reserved row has no owner.
fn owners(outcome: &Value) -> impl Iterator<Item = &str> {
    ["shared", "entry"].into_iter().flat_map(move |domain| {
        outcome["resolutionEvidence"][domain]
            .as_object()
            .into_iter()
            .flat_map(Map::values)
            .filter_map(Value::as_array)
            .flatten()
            .filter_map(|row| row["owner"]["check"].as_str())
    })
}

/// Where the suite holds the outcome the `side` entry of the case `id`
/// expects.
pub(crate) fn expected_path(id: &str, side: &str) -> String {
    format!("{FIXTURES}/{id}.{side}-expected.json")
}

/// The bytes of an expected outcome: two-space indentation, as the suite's
/// other files have, but each row of a projection's arrays, each binding,
/// each terminal state, and each cause key on a line of its own, so review
/// reads one record a line.
fn expected_bytes(outcome: &Value) -> Result<Vec<u8>, serde_json::Error> {
    /// Whether the array at `path`, by member names from the root, holds
    /// one record a line.
    fn rows(path: &[String]) -> bool {
        let path = path.iter().map(String::as_str).collect::<Vec<_>>();
        matches!(
            path[..],
            ["resolvedProfileArtifactBindings"]
                | [
                    "resolutionEvidence",
                    "terminalStates" | "sharedUnavailableCauseKeys"
                ]
                | ["resolutionEvidence", "shared" | "entry", _]
        )
    }
    fn write(
        value: &Value,
        path: &mut Vec<String>,
        depth: usize,
        text: &mut String,
    ) -> Result<(), serde_json::Error> {
        let indent = |depth: usize| "  ".repeat(depth);
        match value {
            Value::Object(members) if !members.is_empty() => {
                text.push_str("{\n");
                for (index, (name, member)) in members.iter().enumerate() {
                    text.push_str(&indent(depth + 1));
                    text.push_str(&serde_json::to_string(name)?);
                    text.push_str(": ");
                    path.push(name.clone());
                    write(member, path, depth + 1, text)?;
                    path.pop();
                    if index + 1 < members.len() {
                        text.push(',');
                    }
                    text.push('\n');
                }
                text.push_str(&indent(depth));
                text.push('}');
            }
            Value::Array(items) if !items.is_empty() => {
                let one_line = rows(path);
                text.push_str("[\n");
                for (index, item) in items.iter().enumerate() {
                    text.push_str(&indent(depth + 1));
                    if one_line {
                        text.push_str(&serde_json::to_string(item)?);
                    } else {
                        write(item, path, depth + 1, text)?;
                    }
                    if index + 1 < items.len() {
                        text.push(',');
                    }
                    text.push('\n');
                }
                text.push_str(&indent(depth));
                text.push(']');
            }
            other => text.push_str(&serde_json::to_string(other)?),
        }
        Ok(())
    }
    let mut text = String::new();
    write(outcome, &mut Vec::new(), 0, &mut text)?;
    text.push('\n');
    Ok(text.into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::conformance::construction_cases;
    use crate::conformance::resolution::{duties, paired, Resolved};
    use crate::construction::admission::DRAFT_7;
    use crate::construction::component::strict_json;
    use crate::construction::validator::schema::Schema;

    /// A case of [`all`], with each of its paired entries by its side,
    /// resolved.
    type Run = (Case, Vec<(&'static str, Resolved)>);

    /// Each case of [`all`] and its paired entries, resolved once for all the
    /// tests here, so that a case the suite adds is resolved once more, not
    /// once more for each test.
    fn runs() -> &'static [Run] {
        static RUNS: std::sync::OnceLock<Vec<Run>> = std::sync::OnceLock::new();
        RUNS.get_or_init(|| {
            all(committed())
                .into_iter()
                .map(|case| {
                    let done = run(&case);
                    (case, done)
                })
                .collect()
        })
    }

    /// The case `id` of [`all`] and its paired entries, resolved.
    fn run_of(id: &str) -> &'static Run {
        runs().iter().find(|(case, _)| case.id == id).unwrap()
    }

    /// Each paired entry of `case`, by its side, resolved.
    fn run(case: &Case) -> Vec<(&'static str, Resolved)> {
        let constructed = committed();
        let identity = identity(constructed);
        let bodies = data_bodies();
        case.sides()
            .into_iter()
            .filter_map(|(side, entry)| match entry {
                Side::Paired(input) => Some((
                    side,
                    resolved(&case.common, input, &bodies, constructed, &identity).unwrap(),
                )),
                Side::Unpaired(_) => None,
            })
            .collect()
    }

    /// The Finding records of both projections of `outcome`.
    fn findings(outcome: &Value) -> Vec<&Value> {
        ["shared", "entry"]
            .iter()
            .flat_map(|domain| {
                outcome["resolutionEvidence"][domain]["findings"]
                    .as_array()
                    .into_iter()
                    .flatten()
            })
            .map(|row| &row["record"])
            .collect()
    }

    /// Every case constructs the resolver this crate commits, the one the
    /// suite's successful construction case expects.
    #[test]
    fn every_case_names_the_construction_case_s_identity() {
        assert_eq!(
            identity(committed()),
            construction_cases::identity().unwrap()
        );
        for (_, done) in runs().iter().flat_map(|(_, done)| done) {
            assert_eq!(
                done.outcome["resolverConstructionIdentity"],
                identity(committed())
            );
        }
    }

    /// Each entry runs, breaks no duty, and its outcome is in the expected
    /// outcome's form, as this crate's validator and the oracle both read
    /// it.
    #[test]
    fn each_entry_runs_and_its_outcome_keeps_the_duties_and_the_form() {
        let schema = crate::conformance::case::schema().unwrap();
        let root = json!({
            "$schema": DRAFT_7,
            "$ref": "#/definitions/expectedOutcomeFixture",
            "definitions": schema["definitions"],
        });
        let read = Schema::compile(&root).unwrap();
        let oracle = jsonschema::draft7::new(&root).unwrap();
        for (case, done) in runs() {
            for (side, done) in done {
                assert!(
                    duties(&done.outcome).is_empty(),
                    "{}/{side}: {:?}",
                    case.id,
                    duties(&done.outcome)
                );
                assert!(read.validate(&done.outcome).valid, "{}/{side}", case.id);
                assert!(oracle.is_valid(&done.outcome), "{}/{side}", case.id);
            }
        }
    }

    /// Both entries of a paired case reach one Materialized Resolution Input
    /// Set and agree where 015 makes them agree, unless an entry stops before
    /// it, which only an entry admission check's Finding does: then they
    /// agree in their construction identity (D15:3233). A file-only or
    /// programmatic-only case pairs no other entry and has no Shared evidence
    /// (D15:3235).
    #[test]
    fn paired_entries_reach_one_set_and_agree() {
        for (case, done) in runs() {
            match &done[..] {
                [("file", file), ("programmatic", programmatic)] => {
                    let stops = [file, programmatic].iter().any(|entry| {
                        findings(&entry.outcome).iter().any(|finding| {
                            finding["key"]["check"]
                                .as_str()
                                .is_some_and(|check| check.starts_with("entry.input."))
                        })
                    });
                    let materialized = file.materialized.is_some()
                        && file.materialized == programmatic.materialized;
                    assert_eq!(materialized, !stops, "{}", case.id);
                    assert!(
                        paired(&file.outcome, &programmatic.outcome, materialized),
                        "{}",
                        case.id
                    );
                }
                [(_, only)] => {
                    assert!(only.materialized.is_none(), "{}", case.id);
                    assert!(only.outcome["resolutionEvidence"]["shared"].is_null());
                }
                _ => panic!("{} pairs neither side", case.id),
            }
        }
    }

    /// A case names each check whose Finding its outcomes report, and
    /// besides those only checks that list no possible Finding code and own
    /// a row of its outcomes (D15:3229). The storefront names every such
    /// check, so each is traced.
    #[test]
    fn each_case_traces_the_checks_its_outcomes_report() {
        let registry = CheckRegistry::revision_zero();
        for (case, done) in runs() {
            let outcomes = done
                .iter()
                .map(|(_, done)| done.outcome.clone())
                .collect::<Vec<_>>();
            assert!(traces(case.checks, &outcomes, &registry), "{}", case.id);
        }
        let codeless = registry
            .rows
            .iter()
            .filter(|row| row.possible_finding_codes.is_empty())
            .map(|row| row.check_id.as_str())
            .collect::<Vec<_>>();
        assert_eq!(codeless.len(), 18);
        let (storefront, _) = run_of(STOREFRONT);
        assert!(codeless
            .iter()
            .all(|check| storefront.checks.contains(check)));
    }

    /// No marker frames as long as the mandatory minimum of
    /// `maxSingleMarkerCanonicalBytes`: neither an ordinary marker of any
    /// reason nor a terminal marker of any bound with the widest witness, so
    /// no Snapshot has a marker frame exactly at that bound, and the bound has
    /// no exact-bound case (D15:890, 3406, Decision 015-219).
    #[test]
    fn no_marker_frame_reaches_the_single_marker_minimum() {
        let frame =
            |marker| SnapshotCounts::of(&Node::Marker(marker)).single_marker_canonical_bytes;
        let ordinary = MarkerReason::ALL.map(|reason| frame(Marker::Rejected(reason)));
        let terminal = SnapshotBound::ALL.map(|bound| {
            frame(Marker::BootstrapLimitExceeded {
                bound,
                witness: u64::MAX,
            })
        });
        assert_eq!(ordinary.into_iter().max(), Some(37));
        assert_eq!(terminal.into_iter().max(), Some(120));
        let minimum = BootstrapLimits::MINIMUM
            .snapshot
            .max_single_marker_canonical_bytes
            .get();
        assert!(ordinary
            .into_iter()
            .chain(terminal)
            .all(|bytes| bytes < minimum));
    }

    /// The rule a case's checks follow, on outcomes made for it: every check
    /// whose Finding an outcome reports, a reserved row's too; a check with a
    /// possible Finding code only when it reports one, not when it only owns
    /// a row; a check without one only when it owns a row; each once, in
    /// ascending unsigned byte order.
    #[test]
    fn a_case_names_only_the_checks_its_outcomes_let_it_name() {
        let registry = CheckRegistry::revision_zero();
        let row = |check: &str| json!({ "owner": { "check": check }, "record": {} });
        let outcomes = [json!({
            "resolutionEvidence": {
                "shared": {
                    "findings": [{
                        "owner": { "check": "locale.default-requested.member" },
                        "record": { "key": { "check": "locale.default-requested.member" } },
                    }],
                    "evaluationStatus": [row("target.requested-locales.project-subset")],
                    "semanticDependencies": [row("dependency.project-locales.established")],
                },
                "entry": {
                    "findings": [{
                        "owner": null,
                        "record": { "key": { "check": "reporting.diagnostic-domain.complete" } },
                    }],
                },
            },
        })];
        let named = |checks: &[&str]| traces(checks, &outcomes, &registry);
        let finding = "locale.default-requested.member";
        let reserved = "reporting.diagnostic-domain.complete";
        assert!(named(&[finding, reserved]));
        assert!(named(&[
            "dependency.project-locales.established",
            finding,
            reserved
        ]));
        // A reported check left out.
        assert!(!named(&[finding]));
        assert!(!named(&[reserved]));
        // A check with a possible Finding code that only owns a row.
        assert!(!named(&[
            finding,
            reserved,
            "target.requested-locales.project-subset"
        ]));
        // A check without one that owns no row.
        assert!(!named(&[
            "dependency.delivery.established",
            finding,
            reserved
        ]));
        // Out of order, or twice.
        assert!(!named(&[reserved, finding]));
        assert!(!named(&[finding, finding, reserved]));
        // An outcome without Resolution Evidence reports and owns nothing.
        assert!(traces(&[], &[json!({})], &registry));
    }

    /// The generator writes no case whose checks break the rule.
    #[test]
    #[should_panic(expected = "015-x does not name the checks its expected outcomes show")]
    fn the_generator_refuses_a_case_that_names_other_checks() {
        let registry = CheckRegistry::revision_zero();
        checked(
            "015-x",
            &["dependency.delivery.established"],
            &[json!({})],
            &registry,
        );
    }

    /// The storefront resolves to a checked profile whose bindings are the
    /// exact reference each sealed member of its collection declares, one
    /// row each, in ascending unsigned byte order of the keys' canonical
    /// bytes (D15:3303).
    #[test]
    fn the_storefront_resolves_to_a_checked_profile_with_each_binding() {
        let encode = |key: &Value| intlify_shared_json::encoding::encode(key).unwrap();
        let mut declared = Storefront::new()
            .members
            .iter()
            .map(|member| reference_value(&tuple_of(member)))
            .collect::<Vec<_>>();
        declared.sort_by_key(|key| encode(key));
        for (_, done) in &run_of("015-storefront-checked").1 {
            let outcome = &done.outcome;
            assert_eq!(outcome["outcome"], "checked");
            assert_eq!(outcome["resolutionEvidence"]["complete"], true);
            assert!(findings(outcome).is_empty());
            let keys = outcome["resolvedProfileArtifactBindings"]
                .as_array()
                .unwrap()
                .iter()
                .map(|row| row["key"].clone())
                .collect::<Vec<_>>();
            assert_eq!(keys, declared);
            let bytes = keys.iter().map(encode).collect::<Vec<_>>();
            assert!(bytes.windows(2).all(|pair| pair[0] < pair[1]));
        }
    }

    /// A file-only case names the reason its file entry is file-only: a
    /// case of raw JSON syntax submits bytes that are no JSON, and one of a
    /// duplicate member bytes that strict JSON reads but strict file entry
    /// refuses for a repeated member (D15:3235).
    #[test]
    fn a_file_only_case_names_why_its_file_entry_is_file_only() {
        let cases = all(committed());
        let mut file_only = 0;
        for case in &cases {
            let (Side::Unpaired(reason), Side::Paired(file)) = (&case.programmatic, &case.file)
            else {
                continue;
            };
            file_only += 1;
            let bytes = &file["configuration-file"]["input"]["bytes"]["bytes"];
            let bytes = crate::conformance::fixture::decode(bytes.as_str().unwrap());
            match *reason {
                "raw-json-syntax" => {
                    assert!(
                        serde_json::from_slice::<Value>(&bytes).is_err(),
                        "{}",
                        case.id
                    );
                }
                "duplicate-object-member" => {
                    assert!(
                        serde_json::from_slice::<Value>(&bytes).is_ok(),
                        "{}",
                        case.id
                    );
                    let refused = materialize_file(Arc::from(&bytes[..]), counts_room())
                        .err()
                        .map(|error| error.reason);
                    assert!(
                        matches!(
                            &refused,
                            Some(crate::materialize::InputFailure::Inadmissible(inadmissible))
                                if !inadmissible.duplicates.is_empty()
                        ),
                        "{}",
                        case.id
                    );
                }
                other => panic!("{}: no file-only case of {other}", case.id),
            }
        }
        assert_eq!(file_only, 3);
    }

    /// The entry cases do what their IDs say. A first-over case's entry
    /// reports its bound one below what the storefront's file counts, and
    /// only the file stops for a raw-input bound; an exact-bound case's
    /// entries are checked; the repeated member is refused for the file; and
    /// each spoiled value is refused for the same reason on both sides
    /// (D15:2290, 3406).
    #[test]
    fn each_entry_case_bounds_or_spoils_what_its_id_says() {
        let counted = counts(&Storefront::new().bytes());
        let value = counted.value;
        let raw = RAW_BOUNDS
            .iter()
            .zip([counted.file_bytes, counted.parser_tokens])
            .map(|(bound, count)| (bound, count, true));
        let root = ROOT_BOUNDS
            .iter()
            .zip([
                value.nodes,
                value.depth,
                value.collection_entries,
                value.total_string_bytes,
                value.single_string_bytes,
            ])
            .map(|(bound, count)| (bound, count, false));
        let first = |done: &Resolved| findings(&done.outcome).first().copied().cloned();
        for ((name, exceeded, at_bound, check), count, file_only) in raw.chain(root) {
            for (side, done) in &run_of(exceeded).1 {
                if file_only && *side == "programmatic" {
                    assert_eq!(done.outcome["outcome"], "checked", "{exceeded}");
                    assert!(first(done).is_none(), "{exceeded}");
                    continue;
                }
                assert_eq!(done.outcome["outcome"], "blocked", "{exceeded}/{side}");
                let finding = first(done).unwrap();
                assert_eq!(finding["key"]["check"], *check, "{exceeded}/{side}");
                let details = &finding["details"];
                assert!(
                    details["bound"].as_str().unwrap().ends_with(name),
                    "{exceeded}/{side}"
                );
                assert_eq!(
                    details["limit"],
                    (count - 1).to_string(),
                    "{exceeded}/{side}"
                );
            }
            for (side, done) in &run_of(at_bound).1 {
                assert_eq!(done.outcome["outcome"], "checked", "{at_bound}/{side}");
                assert!(first(done).is_none(), "{at_bound}/{side}");
            }
        }
        let (_, done) = run_of("015-entry-member-duplicate");
        let finding = first(&done[0].1).unwrap();
        assert_eq!(finding["key"]["check"], "entry.input.unique-members");
        for (id, reason) in [
            (
                "015-entry-number-not-portable",
                MarkerReason::NonPortableNumber,
            ),
            ("015-entry-string-not-unicode", MarkerReason::InvalidUnicode),
        ] {
            for (side, done) in &run_of(id).1 {
                let finding = first(done).unwrap();
                assert_eq!(
                    finding["key"]["check"], "entry.input.json-compatible",
                    "{id}"
                );
                assert_eq!(finding["details"]["reason"], reason.id(), "{id}/{side}");
            }
        }
        // A Snapshot bound stops only the programmatic entry, whose Snapshot
        // holds the terminal marker; at the bound, both entries are checked.
        let tree = node(&Storefront::new().config);
        let counted = SnapshotCounts::of(&tree).by_bound();
        for (bound, exceeded, at_bound, check) in &SNAPSHOT_BOUNDS {
            let count = counted.iter().find(|(each, _)| each == bound).unwrap().1;
            let (limit, _) = first_over(&tree, *bound, count);
            if *bound != SnapshotBound::EnvelopeCanonicalBytes {
                assert_eq!(limit, count - 1, "{exceeded}");
            }
            let (_, done) = run_of(exceeded);
            assert_eq!(done.len(), 1, "{exceeded}");
            let (side, done) = &done[0];
            assert_eq!(*side, "programmatic", "{exceeded}");
            assert_eq!(done.outcome["outcome"], "blocked", "{exceeded}");
            let finding = first(done).unwrap();
            assert_eq!(finding["key"]["check"], *check, "{exceeded}");
            assert_eq!(finding["details"]["bound"], bound.path(), "{exceeded}");
            assert_eq!(finding["details"]["limit"], limit.to_string(), "{exceeded}");
            for (side, done) in &run_of(at_bound).1 {
                assert_eq!(done.outcome["outcome"], "checked", "{at_bound}/{side}");
                assert!(first(done).is_none(), "{at_bound}/{side}");
            }
        }
        // Two ordinary markers past a limit of one, and at a limit of two,
        // where only the markers' own Finding stays.
        let reported = |id: &str| -> Vec<Value> {
            let (_, done) = run_of(id);
            findings(&done[0].1.outcome)
                .into_iter()
                .map(|finding| finding["key"]["check"].clone())
                .collect()
        };
        let markers = reported("015-entry-snapshot-markers-exceeded");
        assert!(markers.contains(&json!("entry.input.within-snapshot-rejected-markers")));
        assert!(markers.contains(&json!("entry.input.json-compatible")));
        let markers = reported("015-entry-snapshot-markers-at-bound");
        assert!(markers
            .iter()
            .all(|check| check == "entry.input.json-compatible"));
        assert!(!markers.is_empty());
        // A terminal marker that names the single-marker bound at its
        // minimum is admitted, and the bound's check reports it with the
        // witness one past the minimum.
        let (_, done) = run_of(SINGLE_MARKER);
        assert_eq!(done.len(), 1);
        let (side, done) = &done[0];
        assert_eq!(*side, "programmatic");
        assert_eq!(done.outcome["outcome"], "blocked");
        let finding = first(done).unwrap();
        assert_eq!(
            finding["key"]["check"],
            "entry.input.within-snapshot-single-marker-canonical-bytes"
        );
        let bound = SnapshotBound::SingleMarkerCanonicalBytes;
        let minimum = BootstrapLimits::MINIMUM
            .snapshot
            .max_single_marker_canonical_bytes
            .get();
        assert_eq!(finding["details"]["bound"], bound.path());
        assert_eq!(finding["details"]["limit"], minimum.to_string());
        assert_eq!(finding["details"]["actual"], (minimum + 1).to_string());
        // The marker stands in place of the configuration's last node,
        // `schemaVersion`'s value, so the root keeps all its members.
        let (case, _) = run_of(SINGLE_MARKER);
        let Side::Paired(input) = &case.programmatic else {
            panic!("{SINGLE_MARKER} submits its programmatic entry");
        };
        let root = &input["configuration-programmatic"]["input"]["snapshot"]["snapshot"]["object"];
        let keys: Vec<&str> = root
            .as_array()
            .unwrap()
            .iter()
            .map(|member| member[0].as_str().unwrap())
            .collect();
        assert_eq!(keys, ["$schema", "profiles", "schemaVersion"]);
        assert_eq!(root[2][1]["marker"]["boundPath"], bound.path());
        assert_eq!(root[2][1]["marker"]["witness"], (minimum + 1).to_string());
        // Each host-only marker is refused for its own reason.
        for (reason, id) in &HOST_MARKERS {
            let (_, done) = run_of(id);
            let finding = first(&done[0].1).unwrap();
            assert_eq!(finding["details"]["reason"], reason.id(), "{id}");
        }
    }

    /// A programmatic-only case names the reason its programmatic entry is
    /// programmatic-only: its Snapshot holds a marker no file spells, an
    /// ordinary one or the terminal one of a `bootstrapOnly.snapshot` bound
    /// (D15:3235).
    #[test]
    fn a_programmatic_only_case_names_why_its_programmatic_entry_is_programmatic_only() {
        fn holds_marker(node: &Value) -> bool {
            match node {
                Value::Object(members) => {
                    members.contains_key("marker") || members.values().any(holds_marker)
                }
                Value::Array(items) => items.iter().any(holds_marker),
                _ => false,
            }
        }
        let mut programmatic_only = 0;
        for case in all(committed()) {
            let (Side::Unpaired(reason), Side::Paired(programmatic)) =
                (&case.file, &case.programmatic)
            else {
                continue;
            };
            programmatic_only += 1;
            assert_eq!(*reason, "programmatic-entry-snapshot", "{}", case.id);
            let snapshot = &programmatic["configuration-programmatic"]["input"]["snapshot"];
            assert!(holds_marker(&snapshot["snapshot"]), "{}", case.id);
        }
        assert_eq!(
            programmatic_only,
            SNAPSHOT_BOUNDS.len() + 1 + 2 + HOST_MARKERS.len()
        );
    }

    /// Every file the cases write lies below the Resolver Cases' own
    /// directories, the copy of the locale data among the fixtures.
    #[test]
    fn every_file_lies_below_the_resolver_cases_directories() {
        let written = &crate::conformance::index::written::cases().resolver;
        assert!(written.files.iter().all(|file| {
            file.path.starts_with(&format!("{CASES}/"))
                || file.path.starts_with(&format!("{FIXTURES}/"))
        }));
        assert!(written
            .files
            .iter()
            .any(|file| file.path.starts_with(&format!("{DATA}/"))));
    }

    /// Exhausting Entry before any Shared evidence keeps the terminal Finding
    /// and the reserve's cause, both without an owner; exhausting Shared
    /// keeps the terminal Finding last in Shared, beside a complete Entry
    /// (D15:3271-3303).
    #[test]
    fn the_exhaustion_cases_keep_their_reserved_records() {
        let last = |outcome: &Value, domain: &str, name: &str| {
            outcome["resolutionEvidence"][domain][name]
                .as_array()
                .unwrap()
                .last()
                .unwrap()
                .clone()
        };
        for (_, done) in &run_of("015-reporting-entry-limit-exceeded").1 {
            let evidence = &done.outcome["resolutionEvidence"];
            assert_eq!(evidence["complete"], false);
            assert_eq!(evidence["terminalStates"][0]["domain"], "entry");
            assert!(evidence["shared"].is_null());
            let finding = last(&done.outcome, "entry", "findings");
            let cause = last(&done.outcome, "entry", "sharedUnavailabilityCauses");
            assert!(finding["owner"].is_null() && cause["owner"].is_null());
            assert_eq!(cause["record"]["cause"], finding["record"]["key"]);
            assert_eq!(
                evidence["sharedUnavailableCauseKeys"]
                    .as_array()
                    .unwrap()
                    .last(),
                Some(&finding["record"]["key"])
            );
        }
        for (_, done) in &run_of("015-reporting-shared-limit-exceeded").1 {
            let evidence = &done.outcome["resolutionEvidence"];
            assert_eq!(evidence["complete"], false);
            assert_eq!(evidence["terminalStates"].as_array().unwrap().len(), 1);
            assert_eq!(evidence["terminalStates"][0]["domain"], "shared");
            let finding = last(&done.outcome, "shared", "findings");
            assert!(finding["owner"].is_null());
            assert_eq!(
                finding["record"]["key"]["check"],
                "reporting.diagnostic-domain.complete"
            );
        }
    }

    /// Each relation holds on every side both cases pair, and the cases
    /// together show each of 015's six kinds; a case that relates to the
    /// storefront changes its inputs, an equivalence never changes the
    /// profile, and a mutation names a semantic group (D15:3305).
    #[test]
    fn each_relation_holds_on_every_side_both_cases_pair() {
        use crate::conformance::resolution::related;
        let constructed = committed();
        let (storefront, base) = run_of(STOREFRONT);
        let input = |side: &Side| match side {
            Side::Paired(input) => Some(input.clone()),
            Side::Unpaired(_) => None,
        };
        let inputs = |case: &Case| {
            (
                case.common.clone(),
                input(&case.file),
                input(&case.programmatic),
            )
        };
        let mut kinds = Vec::new();
        for (case, done) in runs() {
            assert!(
                case.relations.is_empty() || inputs(case) != inputs(storefront),
                "{} changes no input",
                case.id
            );
            for relation in &case.relations {
                for (side, later) in done {
                    let (_, earlier) = base.iter().find(|(own, _)| own == side).unwrap();
                    assert!(
                        related(relation.kind, earlier, later, constructed),
                        "{} {} {side}",
                        case.id,
                        relation.kind.id()
                    );
                }
                assert!(
                    relation.role != "equivalence" || relation.kind != RelationKind::ProfileChanged
                );
                if relation.role == "mutation" {
                    assert!(crate::resolver::dependency::SemanticGroup::ALL
                        .iter()
                        .any(|group| group.id() == relation.class));
                }
                if !kinds.contains(&relation.kind) {
                    kinds.push(relation.kind);
                }
            }
        }
        kinds.sort_by_key(|kind| kind.id());
        let mut all = RelationKind::ALL.to_vec();
        all.sort_by_key(|kind| kind.id());
        assert_eq!(kinds, all);
    }

    /// Each kind holds only where its comparison does: an entry against
    /// itself has an equal profile, a fresh invocation, and an equal set, and
    /// one with a requested locale added has a changed profile, a stale
    /// invocation, and a changed set; no profile kind holds beside a blocked
    /// outcome, no set kind beside an entry that never materialized, and no
    /// staleness kind beside an entry whose source identity carries another
    /// non-secret mark, which is corrupt rather than stale (D15:2586, 2590,
    /// 3305).
    #[test]
    fn each_kind_holds_only_where_its_comparison_does() {
        use crate::conformance::resolution::related;
        use RelationKind::{
            InvocationNotStale, InvocationStale, MaterializedInputChanged, MaterializedInputEqual,
            ProfileChanged, ProfileEqual,
        };
        let constructed = committed();
        let file = |id: &str| {
            let (_, done) = run_of(id)
                .1
                .iter()
                .find(|(side, _)| *side == "file")
                .unwrap();
            done
        };
        let storefront = file(STOREFRONT);
        let added = file("015-locale-requested-added");
        let blocked = file("015-locale-default-not-in-project");
        let unclosed = file("015-entry-json-invalid");
        let holds =
            |kind: RelationKind, later: &Resolved| related(kind, storefront, later, constructed);
        let same = [true, false, false, true, true, false];
        let kinds = [
            ProfileEqual,
            ProfileChanged,
            InvocationStale,
            InvocationNotStale,
            MaterializedInputEqual,
            MaterializedInputChanged,
        ];
        for (kind, same) in kinds.into_iter().zip(same) {
            assert_eq!(holds(kind, storefront), same, "itself {}", kind.id());
            assert_eq!(holds(kind, added), !same, "added {}", kind.id());
        }
        assert_eq!(blocked.outcome["outcome"], "blocked");
        assert!(!holds(ProfileEqual, blocked) && !holds(ProfileChanged, blocked));
        assert!(unclosed.materialized.is_none());
        assert!(!holds(MaterializedInputEqual, unclosed));
        assert!(!holds(MaterializedInputChanged, unclosed));
        // Two blocked outcomes have no profiles to compare, and two entries
        // that never materialized no sets.
        assert!(!related(ProfileEqual, blocked, blocked, constructed));
        assert!(!related(
            MaterializedInputEqual,
            unclosed,
            unclosed,
            constructed
        ));
        let (case, _) = run_of(STOREFRONT);
        let Side::Paired(input) = &case.file else {
            panic!("the storefront pairs its file entry")
        };
        let mut marked = input.clone();
        marked["configuration-file"]["input"]["nonSecret"] = json!(false);
        let bodies = data_bodies();
        let corrupt = resolved(
            &case.common,
            &marked,
            &bodies,
            constructed,
            &identity(constructed),
        );
        let corrupt = corrupt.unwrap();
        assert!(!holds(InvocationStale, &corrupt) && !holds(InvocationNotStale, &corrupt));
    }

    /// An expected outcome reads back as the value written, with each record
    /// of a projection on a line of its own and the rest as two-space
    /// indentation writes it.
    #[test]
    fn an_expected_outcome_is_written_one_record_a_line() {
        let plain = json!({ "a": [1, { "b": [] }], "c": {}, "d": "e" });
        let mut pretty = serde_json::to_string_pretty(&plain).unwrap();
        pretty.push('\n');
        assert_eq!(expected_bytes(&plain).unwrap(), pretty.into_bytes());
        let outcome = json!({
            "resolvedProfileArtifactBindings": [{ "key": { "kind": "a" } }],
            "resolutionEvidence": {
                "terminalStates": [{ "domain": "shared" }],
                "shared": { "findings": [{ "owner": null, "record": { "a": [1] } }, { "x": 2 }] },
                "entry": { "evidenceIndex": [{ "y": [3] }] },
            },
        });
        let bytes = expected_bytes(&outcome).unwrap();
        assert_eq!(strict_json(&bytes), Some(outcome));
        let text = String::from_utf8(bytes).unwrap();
        for line in [
            r#"    {"key":{"kind":"a"}}"#,
            r#"      {"domain":"shared"}"#,
            r#"        {"owner":null,"record":{"a":[1]}},"#,
            r#"        {"x":2}"#,
            r#"        {"y":[3]}"#,
        ] {
            assert!(text.lines().any(|own| own == line), "{line}\n{text}");
        }
    }
}
