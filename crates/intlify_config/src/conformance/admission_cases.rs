// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The suite's Resolver Input Admission Cases of the boundary kinds: for each
//! kind of the boundary table, one case its boundary admits, and one for each
//! row of the kind's failure precedence, refused with that row's reason; and
//! beside them, variations, each named by the admitted case or a row's case
//! and then by what it shows: more inputs the boundary admits, and more
//! inputs a row refuses. The admission steps' cases follow them.
//!
//! Every case is evaluated under the constructing construction case, which
//! its `resolverConstruction` names with the identity of the committed
//! construction vector. A failing case's fixture is its kind's
//! admitted fixture, or for a variation an admitted variation's, changed
//! only where its row looks, so that every row
//! before it holds. A boundary that reads capability bounds takes them from
//! the fixture's capability value: a fixture owner's, with each bound these
//! boundaries read raised past every input here, and a row over a bound
//! lowers that bound alone. A raw input that is strict UTF-8 JSON is a file
//! of its own beside the fixture, and any other raw input is its bytes in
//! lowercase hexadecimal.
//!
//! An admitted case expects the normalized input this generator derives from
//! the fixture itself, and a refused case its row's reason, so no case's
//! expectation is what the boundary it checks computes. A refusal shows only
//! its first reason, so two rows of a kind that share a reason are
//! told apart only by the inputs made for them, which differ. Each case traces,
//! as its rule IDs, its row's `015.input-admission.<kind>.<reason>` pair, an
//! admitted case each pair of its kind.

use std::collections::BTreeMap;

use serde_json::{json, Map, Value};

use crate::artifacts::content::sample;
use crate::artifacts::envelope::{envelope_of, sealed, ArtifactKind};
use crate::base64url::CONSTRUCTION_IDENTITY_PREFIX;
use crate::boundary::capability::ImplementationCapability;
use crate::boundary::source::{call_site_source_revision, file_source_revision};
use crate::construction::component::file_digest;
use crate::construction::generate;
use crate::resolver::capability::CapabilityBound;
use crate::resolver::evidence_source::hex;
use crate::resolver::limits::fixture_limits;
use crate::resolver::origin::SafeOriginKind;
use crate::snapshot::{SnapshotBound, BOOTSTRAP_LIMIT_EXCEEDED};

use super::case::{
    ManifestKind, BOUNDARY_PRECEDENCE, COMMON_SET, COMMON_SLOTS, ENTRY_SET, REVISION,
};
use super::construction_cases::{self, Cases, CONSTRUCTED};
use super::fixture::written;
use super::index::SuiteFile;

/// Where the manifests lie below the suite root.
const CASES: &str = "cases/admission";

/// Where the fixtures, and the raw inputs they keep in files, lie below the
/// suite root.
const FIXTURES: &str = "fixtures/admission";

/// A bound past every input here, which the capability value sets for each
/// bound these boundaries read.
const ROOMY: &str = "1048576";

/// The committed vectors these cases take their inputs from, which
/// independent checkers verify: vocabularies, envelopes, Verification Input
/// boundary inputs, and canonical Snapshots.
const VOCABULARY_VECTORS: &[u8] = include_bytes!("../../fixtures/vocabulary/vectors.json");
const ENVELOPE_VECTORS: &[u8] = include_bytes!("../../fixtures/envelope/vectors.json");
const VERIFICATION_VECTORS: &[u8] = include_bytes!("../../fixtures/verification/vectors.json");
const SNAPSHOT_VECTORS: &[u8] = include_bytes!("../../fixtures/snapshot/vectors.json");

/// The committed locale canonicalization data manifest.
const MANIFEST: &[u8] = include_bytes!("../../../intlify_locale_icu4x/data/manifest.json");

/// Where the locale data cases' placeholder payloads lie below the suite
/// root.
const PAYLOADS: &str = "fixtures/admission/locale-data";

/// A kind's cases before they are written: the fixture its boundary admits
/// and the normalized input that case expects, for each row of the kind's
/// failure precedence, in order, the fixture that row refuses, and the
/// variations beside them.
struct KindCases {
    admitted: Value,
    normalized: Value,
    refused: Vec<Value>,
    /// More inputs the boundary admits or a row refuses.
    more: Vec<More>,
    /// The files the fixtures reference beyond their raw inputs.
    files: Vec<SuiteFile>,
}

/// A variation of a kind's cases: the name its ID ends with, its fixture,
/// and what it expects.
struct More {
    name: &'static str,
    fixture: Value,
    expects: Expects,
}

/// What a variation expects: the normalized input its boundary admits, or
/// the reason of the row that refuses it. A refused one's fixture is the
/// kind's admitted fixture, or an admitted variation's, with its input
/// changed or one capability bound lowered.
enum Expects {
    Admitted(Value),
    Refused((&'static str, &'static str)),
}

/// A variation the boundary admits, expecting `normalized`.
const fn admits(name: &'static str, fixture: Value, normalized: Value) -> More {
    More {
        name,
        fixture,
        expects: Expects::Admitted(normalized),
    }
}

/// A variation `row` refuses.
const fn refuses(name: &'static str, row: (&'static str, &'static str), fixture: Value) -> More {
    More {
        name,
        fixture,
        expects: Expects::Refused(row),
    }
}

/// One boundary kind of the table: its name, the short name its case IDs
/// use, and its cases.
struct Kind {
    name: &'static str,
    short: &'static str,
    cases: fn(&Context) -> KindCases,
}

/// What the kinds' cases are written from: the capability value, and the
/// identity of the construction the cases name.
struct Context {
    capability: Value,
    identity: String,
}

/// Each boundary kind, in the order of the failure precedence.
const KINDS: [Kind; 13] = [
    Kind {
        name: "profile-resolution-specification-input",
        short: "specification",
        cases: specification,
    },
    Kind {
        name: "intent-surface-class-vocabulary-artifact",
        short: "vocabulary",
        cases: vocabulary,
    },
    Kind {
        name: "locale-canonicalization-data-artifact",
        short: "locale-data",
        cases: locale_data,
    },
    Kind {
        name: "submitted-profile-resolution-artifact-collection",
        short: "collection",
        cases: collection,
    },
    Kind {
        name: "resource-limit-policy-verification-input",
        short: "verification",
        cases: verification,
    },
    Kind {
        name: "safe-origin-kind",
        short: "origin",
        cases: origin,
    },
    Kind {
        name: "external-profile-selector-binding",
        short: "selector",
        cases: selector,
    },
    Kind {
        name: "file-source-identity-revision",
        short: "file-source",
        cases: file_source,
    },
    Kind {
        name: "programmatic-entry-identity-revision",
        short: "entry-source",
        cases: entry_source,
    },
    Kind {
        name: "programmatic-entry-snapshot",
        short: "snapshot",
        cases: snapshot,
    },
    Kind {
        name: "programmatic-call-site-evidence-input",
        short: "call-site",
        cases: call_site,
    },
    Kind {
        name: "implementation-capability",
        short: "capability",
        cases: implementation_capability,
    },
    Kind {
        name: "resolver-construction-identity-reference",
        short: "construction-identity",
        cases: construction_identity,
    },
];

/// The capability value of a case whose boundary reads bounds: a fixture
/// owner's, with every bound of the namespaces these boundaries read, and the
/// selector's, raised to [`ROOMY`].
pub(crate) fn capability() -> Value {
    let mut value = ImplementationCapability::fixture_owned(fixture_limits(1)).normalized();
    for namespace in [
        "inputBoundary",
        "snapshot",
        "evidenceMetadata",
        "localeData",
    ] {
        let bounds = value["bootstrapOnly"][namespace]
            .as_object_mut()
            .expect("the capability has each namespace");
        for bound in bounds.values_mut() {
            *bound = json!(ROOMY);
        }
    }
    value["policyComparable"]["configurationInput"]["maxProfileIdBytes"] = json!(ROOMY);
    value
}

/// The capability value with the bound at `pointer` set to `value`.
fn lowered(capability: &Value, pointer: &str, value: usize) -> Value {
    let mut capability = capability.clone();
    *capability
        .pointer_mut(pointer)
        .expect("the capability has the bound") = json!(value.to_string());
    capability
}

/// A raw input of `bytes`.
fn raw(bytes: &[u8]) -> Value {
    json!({ "bytes": hex(bytes) })
}

/// A raw input of `value`'s JSON text.
fn raw_json(value: &Value) -> Value {
    raw(&serde_json::to_vec(value).expect("a JSON value serializes"))
}

/// A fixture of a boundary that reads capability bounds: the capability
/// value and, unless absent, the input.
fn reads(capability: &Value, input: Option<Value>) -> Value {
    let mut fixture = json!({ "capability": { "json": capability } });
    if let Some(input) = input {
        fixture["input"] = input;
    }
    fixture
}

/// `value` with every object's members in ascending unsigned byte order of
/// their names, as an admitted input states its decoded value.
fn sorted(value: &Value) -> Value {
    match value {
        Value::Object(members) => {
            let mut names = members.keys().collect::<Vec<_>>();
            names.sort();
            Value::Object(
                names
                    .into_iter()
                    .map(|name| (name.clone(), sorted(&members[name])))
                    .collect(),
            )
        }
        Value::Array(items) => Value::Array(items.iter().map(sorted).collect()),
        other => other.clone(),
    }
}

/// The Profile Resolution Specification Input: every slot revision `"0"`
/// supports, refused when absent, over its byte bound, not one JSON value,
/// not an object, with a repeated or an unknown member, or with a field
/// outside its grammar.
fn specification(context: &Context) -> KindCases {
    let input = json!({
        "project-profile": { "identity": "intlify-project-profile", "revision": "0" },
        "locale-canonicalization": { "identity": "intlify-locale-canonicalization", "revision": "0" },
        "locale-negotiation": { "identity": "intlify-locale-negotiation", "revision": "0" },
        "message-locale-fallback": { "identity": "intlify-message-locale-fallback", "revision": "0" },
        "coverage": { "identity": "intlify-localization-coverage", "revision": "0" },
        "intent-surface-class-vocabulary": {
            "identity": "storefront-surfaces",
            "revision": "1",
            "semanticDigest": format!("sha256:{}", "1".repeat(64)),
        },
        "delivery-graph": { "identity": "intlify-delivery-graph", "revision": "0" },
        "delivery-placement": { "identity": "intlify-delivery-placement", "revision": "0" },
    });
    let text = serde_json::to_string(&input).expect("a JSON value serializes");
    let capability = &context.capability;
    let with = |input: Value| reads(capability, Some(input));
    let edited = |edit: &dyn Fn(&mut Value)| {
        let mut value = input.clone();
        edit(&mut value);
        with(raw_json(&value))
    };
    let repeated = prefixed(
        &text,
        r#""coverage":{"identity":"intlify-localization-coverage","revision":"0"}"#,
    );
    KindCases {
        admitted: with(raw(text.as_bytes())),
        normalized: json!({ "json": sorted(&input) }),
        refused: vec![
            reads(capability, None),
            reads(
                &lowered(
                    capability,
                    "/bootstrapOnly/inputBoundary/maxSpecificationInputBytes",
                    text.len() - 1,
                ),
                Some(raw(text.as_bytes())),
            ),
            with(raw(b"{")),
            with(raw(b"[]")),
            with(raw(repeated.as_bytes())),
            edited(&|value| value["schemaRevision"] = json!("0")),
            edited(&|value| {
                value["coverage"]["identity"] = json!("Intlify-Localization-Coverage");
            }),
        ],
        more: Vec::new(),
        files: Vec::new(),
    }
}

/// The Safe Origin Kind of the `configuration-file` slot: its own ID,
/// refused when absent, not a string, unregistered, a case or whitespace
/// variant, or another slot's ID; and in other slots, the file's ID in a
/// selector's slot and the capability's in the collection's, and in the
/// file's slot, a case and whitespace variant of another slot's ID, which is
/// refused for its spelling before its slot.
fn origin(_: &Context) -> KindCases {
    use SafeOriginKind as Slot;
    let slot = Slot::ConfigurationFile.id();
    let with = |candidate: Option<Value>| {
        let mut fixture = json!({ "slot": slot });
        if let Some(candidate) = candidate {
            fixture["candidate"] = candidate;
        }
        fixture
    };
    let other =
        |slot: Slot, candidate: Slot| json!({ "slot": slot.id(), "candidate": candidate.id() });
    let incompatible = ("assertion-comparison", "evidence-kind-incompatible");
    KindCases {
        admitted: with(Some(json!(slot))),
        normalized: json!({ "safeOriginKind": slot }),
        refused: vec![
            with(None),
            with(Some(Value::Null)),
            with(Some(json!("configuration -file"))),
            with(Some(json!(" Configuration-File\t"))),
            with(Some(json!(Slot::ConfigurationProgrammatic.id()))),
        ],
        more: vec![
            refuses(
                "file-in-selector",
                incompatible,
                other(Slot::ProfileSelectorCli, Slot::ConfigurationFile),
            ),
            refuses(
                "capability-in-collection",
                incompatible,
                other(
                    Slot::ProfileResolutionArtifactCollection,
                    Slot::ImplementationCapability,
                ),
            ),
            refuses(
                "other-slot",
                ("value-rules", "non-canonical-safe-origin-kind"),
                with(Some(json!(" Profile-Selector-CLI"))),
            ),
        ],
        files: Vec::new(),
    }
}

/// The selector's closed report: a string within the capability's
/// `maxProfileIdBytes`, refused as an unsafe inspection, as unrepresentable,
/// or as a string past the bound; and admitted as a value of each type that
/// is no string, which the resolver refuses.
fn selector(context: &Context) -> KindCases {
    let capability = &context.capability;
    let report = json!({ "report": "string", "value": "app" });
    let invalid = |name: &'static str, tag: &str| {
        let report = json!({ "report": "invalid-type", "type": tag });
        admits(
            name,
            reads(capability, Some(report.clone())),
            json!({ "selector": report }),
        )
    };
    KindCases {
        admitted: reads(capability, Some(report.clone())),
        normalized: json!({ "selector": report }),
        refused: vec![
            reads(capability, Some(json!({ "report": "unsafe" }))),
            reads(capability, Some(json!({ "report": "unrepresentable" }))),
            reads(
                &lowered(
                    capability,
                    "/policyComparable/configurationInput/maxProfileIdBytes",
                    2,
                ),
                Some(report),
            ),
        ],
        more: vec![
            invalid("invalid-type-null", "null"),
            invalid("invalid-type-boolean", "boolean"),
            invalid("invalid-type-number", "number"),
            invalid("invalid-type-array", "array"),
            invalid("invalid-type-object", "object"),
        ],
        files: Vec::new(),
    }
}

/// The Resolver Construction Identity reference: the constructed identity,
/// refused when absent, when no text, when its text presents no identity,
/// with the lowest unused bit of its last character set, and when it presents
/// another identity, its first digest character the next of the alphabet.
fn construction_identity(context: &Context) -> KindCases {
    let identity = &context.identity;
    let with = |reference: Option<Value>| match reference {
        Some(reference) => json!({ "input": { "json": reference } }),
        None => json!({}),
    };
    let mut unused_bit = identity.clone().into_bytes();
    *unused_bit.last_mut().expect("an identity has text") += 1;
    let unused_bit = String::from_utf8(unused_bit).expect("the next character is ASCII");
    let digest = &identity[CONSTRUCTION_IDENTITY_PREFIX.len()..];
    let first = digest.as_bytes()[0];
    let other = format!(
        "{CONSTRUCTION_IDENTITY_PREFIX}{}{}",
        char::from(if first == b'Z' { b'a' } else { first + 1 }),
        &digest[1..]
    );
    KindCases {
        admitted: with(Some(json!(identity))),
        normalized: json!({ "resolverConstructionIdentity": identity }),
        refused: vec![
            with(None),
            with(Some(json!([identity]))),
            with(Some(json!(unused_bit))),
            with(Some(json!(other))),
        ],
        more: Vec::new(),
        files: Vec::new(),
    }
}

/// `text`, a JSON object, with `member` in front of its first member.
fn prefixed(text: &str, member: &str) -> String {
    format!("{{{member},{}", &text[1..])
}

/// The member `id` of the array `array` of committed vectors.
fn vector(vectors: &[u8], array: &str, id: &str) -> Value {
    let vectors: Value = serde_json::from_slice(vectors).expect("committed vectors are JSON");
    vectors[array]
        .as_array()
        .expect("the vectors list them")
        .iter()
        .find(|vector| vector["id"] == id)
        .expect("the vectors have it")
        .clone()
}

/// A count a committed vector states as decimal text.
fn counted(text: &Value) -> usize {
    text.as_str()
        .and_then(|text| text.parse().ok())
        .expect("a vector states its counts as decimal text")
}

/// The Intent Surface-Class Vocabulary Artifact of the committed `fixture`
/// vocabulary vector, refused when absent, over its byte bound, cut short,
/// with more members than its count bound, with an identity outside its
/// grammar, or with a repeated or an unknown member.
fn vocabulary(context: &Context) -> KindCases {
    let artifact = vector(VOCABULARY_VECTORS, "vocabularies", "fixture")["artifact"].clone();
    let text = serde_json::to_string(&artifact).expect("a JSON value serializes");
    let members = artifact["members"]
        .as_array()
        .expect("a vocabulary lists its members")
        .len();
    let capability = &context.capability;
    let with = |bytes: &[u8]| reads(capability, Some(raw(bytes)));
    let mut renamed = artifact.clone();
    renamed["identity"] = json!("Intlify");
    let bound = |name: &str, value: usize| {
        lowered(
            capability,
            &format!("/bootstrapOnly/inputBoundary/{name}"),
            value,
        )
    };
    KindCases {
        admitted: with(text.as_bytes()),
        normalized: json!({ "json": sorted(&artifact) }),
        refused: vec![
            reads(capability, None),
            reads(
                &bound("maxVocabularyBytes", text.len() - 1),
                Some(raw(text.as_bytes())),
            ),
            with(&text.as_bytes()[..text.len() - 1]),
            reads(
                &bound("maxVocabularyMembers", members - 1),
                Some(raw(text.as_bytes())),
            ),
            reads(capability, Some(raw_json(&renamed))),
            with(prefixed(&text, r#""revision":"9""#).as_bytes()),
            with(prefixed(&text, r#""description":"x""#).as_bytes()),
        ],
        more: Vec::new(),
        files: Vec::new(),
    }
}

/// The committed locale canonicalization data manifest, with a placeholder
/// payload at the address it names for its conformance role and another at
/// an address it does not name, since the boundary reads no payload's bytes;
/// refused when absent, over its byte bound, cut short, of another schema
/// revision, or with a repeated or an unknown member.
fn locale_data(context: &Context) -> KindCases {
    let text = std::str::from_utf8(MANIFEST).expect("the manifest is UTF-8");
    let manifest: Value = serde_json::from_slice(MANIFEST).expect("the manifest is JSON");
    let payload = |name: &str, bytes: &[u8]| {
        let path = format!("{PAYLOADS}/{name}");
        let reference = json!({ "path": path, "digest": file_digest(bytes).as_str() });
        let file = SuiteFile {
            path,
            bytes: bytes.to_vec(),
        };
        (reference, file)
    };
    let (named, named_file) = payload("conformance.json", b"{}\n");
    let (unnamed, unnamed_file) = payload("unnamed.json", b"[]\n");
    let payloads = json!({ "conformance.json": named, "unnamed.json": unnamed });
    let capability = &context.capability;
    let with = |capability: &Value, bytes: &[u8]| {
        reads(
            capability,
            Some(json!({ "manifest": raw(bytes), "payloads": payloads })),
        )
    };
    let mut revised = manifest.clone();
    revised["schemaRevision"] = json!("1");
    let admitted = json!({ "manifest": manifest, "payloads": { "conformance.json": named } });
    KindCases {
        admitted: with(capability, MANIFEST),
        normalized: json!({ "json": sorted(&admitted) }),
        refused: vec![
            reads(capability, None),
            with(
                &lowered(
                    capability,
                    "/bootstrapOnly/inputBoundary/maxLocaleDataManifestBytes",
                    MANIFEST.len() - 1,
                ),
                MANIFEST,
            ),
            with(capability, &MANIFEST[..MANIFEST.len() - 1]),
            with(
                capability,
                &serde_json::to_vec(&revised).expect("a JSON value serializes"),
            ),
            with(
                capability,
                prefixed(text, r#""kind":"locale-canonicalization-data""#).as_bytes(),
            ),
            with(capability, prefixed(text, r#""comment":"x""#).as_bytes()),
        ],
        more: Vec::new(),
        files: vec![named_file, unnamed_file],
    }
}

/// A collection of the committed approval-policy envelope vector, refused
/// when absent, unsafe to inspect, not a formal container, with a member
/// over its byte bound, with a member cut short, or with a member that holds
/// a number; and admitted with members the resolver refuses beside it, a
/// Trust Policy whose body 017 does not admit, a Glossary Set under a schema
/// revision 017 does not register, and the vector again, each kept in the
/// order submitted.
fn collection(context: &Context) -> KindCases {
    let member = vector(ENVELOPE_VECTORS, "members", "approval-policy")["member"].clone();
    let text = serde_json::to_string(&member).expect("a JSON value serializes");
    let capability = &context.capability;
    let members = |capability: &Value, members: &[Value]| {
        reads(capability, Some(json!({ "members": members })))
    };
    let mut numbered = member.clone();
    numbered["schemaRevision"] = json!(0);
    let mut glossary = envelope_of(
        ArtifactKind::GlossarySet,
        "storefront-unreferenced",
        "1",
        sample(ArtifactKind::GlossarySet),
    );
    glossary["schemaRevision"] = json!("1");
    let several = [
        member.clone(),
        envelope_of(
            ArtifactKind::TrustPolicy,
            "storefront-unreferenced",
            "1",
            json!({ "authority": "untrusted" }),
        ),
        sealed(glossary),
        member.clone(),
    ];
    KindCases {
        admitted: members(capability, &[raw(text.as_bytes())]),
        normalized: json!({ "members": [{ "json": member }] }),
        refused: vec![
            reads(capability, None),
            reads(capability, Some(json!({ "hostInspection": "unsafe" }))),
            reads(capability, Some(json!({ "container": "malformed" }))),
            members(
                &lowered(
                    capability,
                    "/bootstrapOnly/inputBoundary/maxCollectionMemberBytes",
                    text.len() - 1,
                ),
                &[raw(text.as_bytes())],
            ),
            members(capability, &[raw(&text.as_bytes()[..text.len() - 1])]),
            members(capability, &[raw_json(&numbered)]),
        ],
        more: vec![admits(
            "invalid-members",
            members(capability, &several.each_ref().map(raw_json)),
            json!({ "members": several.each_ref().map(|member| json!({ "json": member })) }),
        )],
        files: Vec::new(),
    }
}

/// The committed Verification Input boundary vectors: the admitted input
/// with the assertion it makes about itself, refused when absent, over its
/// byte or pin bound, or as the vector of each other row, each with its
/// assertion.
fn verification(context: &Context) -> KindCases {
    let capability = &context.capability;
    let with = |capability: &Value, id: &str| {
        let vector = vector(VERIFICATION_VECTORS, "boundary", id);
        let text = vector["text"].as_str().expect("a vector has its text");
        json!({
            "assertion": vector["assertion"],
            "capability": { "json": capability },
            "input": raw(text.as_bytes()),
        })
    };
    let admitted = vector(VERIFICATION_VECTORS, "boundary", "admitted");
    let text = admitted["text"].as_str().expect("a vector has its text");
    let input: Value = serde_json::from_str(text).expect("the admitted input is JSON");
    let pins = input["pins"]
        .as_array()
        .expect("an input lists its pins")
        .len();
    let mut missing = with(capability, "admitted");
    missing
        .as_object_mut()
        .expect("a fixture is an object")
        .remove("input");
    let bound = |name: &str, value: usize| {
        lowered(
            capability,
            &format!("/bootstrapOnly/inputBoundary/{name}"),
            value,
        )
    };
    let mut refused = vec![
        missing,
        with(
            &bound("maxVerificationInputBytes", text.len() - 1),
            "admitted",
        ),
        with(capability, "syntax"),
        with(&bound("maxVerificationPins", pins - 1), "admitted"),
    ];
    for id in [
        "another-kind",
        "repeated-member",
        "unknown-member",
        "private-key",
        "trust-store",
        "stale-integrity",
        "identity-mismatch",
        "revision-mismatch",
        "digest-mismatch",
    ] {
        refused.push(with(capability, id));
    }
    KindCases {
        admitted: with(capability, "admitted"),
        normalized: json!({ "json": sorted(&input) }),
        refused,
        more: Vec::new(),
        files: Vec::new(),
    }
}

/// The cases of an identity and revision boundary: the pair beside its
/// `content` member, with the mark `non_secret`; refused when the identity or
/// the revision is absent or over its bound, when the identity is
/// `unstable`, when the revision is presented in upper case, or when it is
/// `other`.
fn pair_cases(
    context: &Context,
    content: (&str, &Value),
    non_secret: bool,
    identity: &str,
    revision: &str,
    unstable: &str,
    other: &str,
) -> KindCases {
    let capability = &context.capability;
    let pair = |capability: &Value, identity: Option<&str>, revision: Option<&str>| {
        let mut input = json!({ "nonSecret": non_secret });
        input[content.0] = content.1.clone();
        if let Some(identity) = identity {
            input["identity"] = json!(identity);
        }
        if let Some(revision) = revision {
            input["revision"] = json!(revision);
        }
        json!({ "capability": { "json": capability }, "input": input })
    };
    let bound = |name: &str, value: &str| {
        lowered(
            capability,
            &format!("/bootstrapOnly/evidenceMetadata/{name}"),
            value.len() - 1,
        )
    };
    let upper = format!(
        "sha256:{}",
        revision["sha256:".len()..].to_ascii_uppercase()
    );
    KindCases {
        admitted: pair(capability, Some(identity), Some(revision)),
        normalized: json!({ "identity": identity, "nonSecret": non_secret, "revision": revision }),
        refused: vec![
            pair(capability, None, Some(revision)),
            pair(capability, Some(identity), None),
            pair(
                &bound("maxSourceIdentityBytes", identity),
                Some(identity),
                Some(revision),
            ),
            pair(
                &bound("maxSourceRevisionBytes", revision),
                Some(identity),
                Some(revision),
            ),
            pair(capability, Some(unstable), Some(revision)),
            pair(capability, Some(identity), Some(&upper)),
            pair(capability, Some(identity), Some(other)),
        ],
        more: Vec::new(),
        files: Vec::new(),
    }
}

/// A configuration file's identity and the revision of its bytes, marked
/// non-secret; the other revision is that of other bytes. Beside the pair
/// cases: an identity outside the form in each way it can be, a path, and a
/// URI, each refused as unstable, and a tag of several names and a payload
/// with a further `:`, each admitted.
fn file_source(context: &Context) -> KindCases {
    let content = b"{\"schemaVersion\":\"0\"}\n";
    let revision = file_source_revision(content);
    let mut cases = pair_cases(
        context,
        ("bytes", &raw(content)),
        true,
        "intlify-file-source.v0:storefront/intlify.config.json",
        &revision,
        "intlify-file-source:storefront/intlify.config.json",
        &file_source_revision(b"{}"),
    );
    let named = |identity: &str| {
        let mut fixture = cases.admitted.clone();
        fixture["input"]["identity"] = json!(identity);
        fixture
    };
    let mut more = [
        ("no-colon", "intlify-file-source.v0"),
        ("empty-payload", "intlify-file-source.v0:"),
        ("empty-name", ".v0:storefront/intlify.config.json"),
        (
            "edge-hyphen",
            "intlify-file-source-.v0:storefront/intlify.config.json",
        ),
        (
            "uppercase",
            "Intlify-file-source.v0:storefront/intlify.config.json",
        ),
        (
            "underscore",
            "intlify_file_source.v0:storefront/intlify.config.json",
        ),
        (
            "leading-zero-version",
            "intlify-file-source.v01:storefront/intlify.config.json",
        ),
        ("path", "/home/u/app/intlify.config.json"),
        ("uri", "https://example.com/x"),
    ]
    .into_iter()
    .map(|(name, identity)| {
        refuses(
            name,
            ("value-rules", "unstable-source-identity"),
            named(identity),
        )
    })
    .collect::<Vec<_>>();
    for (name, identity) in [
        ("versioned-tag", "x.y-z.v3:a"),
        ("payload-colon", "intlify-file-source.v0:a:b"),
    ] {
        let normalized = json!({ "identity": identity, "nonSecret": true, "revision": revision });
        more.push(admits(name, named(identity), normalized));
    }
    cases.more = more;
    cases
}

/// A Programmatic Entry's identity, not marked non-secret, and the digest of
/// its canonical Snapshot, the committed `null` vector; the other revision is
/// the `false` vector's digest.
fn entry_source(context: &Context) -> KindCases {
    let entry = vector(SNAPSHOT_VECTORS, "snapshots", "null");
    let other = vector(SNAPSHOT_VECTORS, "snapshots", "false");
    let digest = entry["digest"].as_str().expect("a vector has its digest");
    pair_cases(
        context,
        (
            "snapshot",
            &json!({ "snapshot": entry["snapshot"], "digest": digest }),
        ),
        false,
        "intlify-programmatic-entry.v0:storefront",
        digest,
        "intlify-programmatic-entry:storefront",
        other["digest"].as_str().expect("a vector has its digest"),
    )
}

/// The committed `array-of-scalars` Snapshot vector, refused when absent,
/// unsafe to inspect, over its node bound, with a node of a variant 015 does
/// not name, with a number past the portable range, or with another
/// Snapshot's digest. Beside those: a terminal marker at the first overrun of
/// a lowered node bound, submitted with its members out of order and `-0`,
/// and one in a Snapshot that fills its envelope exactly, each admitted as
/// its committed canonical vector, as is a number spelled longer than its
/// shortest decimal; the filled envelope one byte smaller, refused at the
/// bounds; and a bootstrap marker that is not the last node, a terminal one
/// with the wrong witness, a number past binary64, and a repeated key, each
/// refused by the value rules.
fn snapshot(context: &Context) -> KindCases {
    let vector = vector(SNAPSHOT_VECTORS, "snapshots", "array-of-scalars");
    let other = self::vector(SNAPSHOT_VECTORS, "snapshots", "null")["digest"].clone();
    let snapshot = json!({ "snapshot": vector["snapshot"], "digest": vector["digest"] });
    let capability = &context.capability;
    let with = |input: Value| reads(capability, Some(input));
    let changed = |pointer: &str, value: Value| {
        let mut changed = snapshot.clone();
        *changed
            .pointer_mut(pointer)
            .expect("the Snapshot has the node") = value;
        with(changed)
    };
    let value_rules = ("value-rules", "snapshot-envelope-over-bound");
    let roomy: u64 = ROOMY.parse().expect("the roomy bound is decimal");
    let mut more = terminal_markers(capability);
    more.extend([
        admits(
            "non-shortest-number",
            changed("/snapshot/array/2", json!({ "number": "2.0" })),
            snapshot.clone(),
        ),
        refuses(
            "non-terminal-marker",
            value_rules,
            changed("/snapshot/array/0", nodes_marker(roomy + 1)),
        ),
        refuses(
            "wrong-witness",
            value_rules,
            changed("/snapshot/array/3", nodes_marker(roomy + 2)),
        ),
        refuses(
            "non-finite-number",
            value_rules,
            changed("/snapshot/array/2", json!({ "number": "1e999" })),
        ),
        refuses(
            "repeated-key",
            value_rules,
            changed(
                "/snapshot/array/3",
                json!({ "object": [["k", { "null": null }], ["k", { "null": null }]] }),
            ),
        ),
    ]);
    KindCases {
        admitted: with(snapshot.clone()),
        normalized: snapshot.clone(),
        refused: vec![
            reads(capability, None),
            with(json!({ "hostInspection": "unsafe" })),
            reads(
                &lowered(
                    capability,
                    "/bootstrapOnly/snapshot/maxNodes",
                    counted(&vector["counts"]["maxNodes"]) - 1,
                ),
                Some(snapshot.clone()),
            ),
            changed("/snapshot/array/0", json!({ "undefined": null })),
            changed("/snapshot/array/2", json!({ "number": "9007199254740992" })),
            changed("/digest", other),
        ],
        more,
        files: Vec::new(),
    }
}

/// A terminal marker naming `maxNodes`, with `witness`.
fn nodes_marker(witness: u64) -> Value {
    json!({ "marker": {
        "reason": BOOTSTRAP_LIMIT_EXCEEDED,
        "boundPath": SnapshotBound::Nodes.path(),
        "witness": witness.to_string(),
    } })
}

/// A committed Snapshot vector's notation as an admission fixture writes it,
/// a terminal marker's bound path as `boundPath`.
fn case_notation(node: &Value) -> Value {
    match node {
        Value::Object(members) => Value::Object(
            members
                .iter()
                .map(|(name, member)| {
                    let name = if name == "bound" { "boundPath" } else { name };
                    (name.to_owned(), case_notation(member))
                })
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.iter().map(case_notation).collect()),
        other => other.clone(),
    }
}

/// The variations of terminal markers: the committed vectors whose marker
/// stands at the first overrun of `maxNodes`, the node bound lowered to
/// the nodes before it: one submitted with its members in reverse order and
/// its zero as `-0`, and one that fills its envelope, the envelope bound
/// lowered to its bytes, admitted as its vector, and refused at the bounds
/// one byte smaller.
fn terminal_markers(capability: &Value) -> Vec<More> {
    let committed = |id: &str| {
        let vector = vector(SNAPSHOT_VECTORS, "snapshots", id);
        let snapshot = json!({
            "snapshot": case_notation(&vector["snapshot"]),
            "digest": vector["digest"],
        });
        let nodes = counted(&vector["counts"]["maxNodes"]);
        let envelope = counted(&vector["counts"]["maxEnvelopeCanonicalBytes"]);
        let overrun = lowered(capability, "/bootstrapOnly/snapshot/maxNodes", nodes - 1);
        (snapshot, overrun, envelope)
    };
    let (member, overrun, _) = committed("terminal-marker-last-member");
    let mut submitted = member.clone();
    let members = submitted["snapshot"]["object"]
        .as_array_mut()
        .expect("the vector is an object");
    members.reverse();
    for pair in members {
        if pair[1] == json!({ "number": "0" }) {
            pair[1] = json!({ "number": "-0" });
        }
    }
    let (filling, overrun_filled, envelope) = committed("terminal-marker-filling-the-envelope");
    let envelope_bound = "/bootstrapOnly/snapshot/maxEnvelopeCanonicalBytes";
    let filled = lowered(&overrun_filled, envelope_bound, envelope);
    vec![
        admits("terminal-marker", reads(&overrun, Some(submitted)), member),
        admits(
            "exact-reserve",
            reads(&filled, Some(filling.clone())),
            filling.clone(),
        ),
        refuses(
            "marker-past-reserve",
            ("raw-bounds", "snapshot-envelope-over-bound"),
            reads(
                &lowered(&filled, envelope_bound, envelope - 1),
                Some(filling),
            ),
        ),
    ]
}

/// A call-site sidecar over a configuration call's source, with a locator,
/// its mappings out of canonical order, and one key as code units; refused
/// when unsafe to inspect, over the source's byte bound or the mappings'
/// count bound, with a role 015 does not name, with a source that is not
/// UTF-8, with a repeated mapping, without its identity or revision, with an
/// identity without a versioned tag, with a revision out of its presentation,
/// or with the file source revision of the same bytes. Beside those: an
/// index edge and a key edge at one position, submitted index first and
/// admitted key first; and an index that is negative, fractional, or past
/// the largest unsigned 64-bit integer, each refused for its shape.
fn call_site(context: &Context) -> KindCases {
    let source = "defineConfig({ profiles: { app: {} } }) // \u{8a2d}\u{5b9a}\n";
    let bytes = source.as_bytes();
    let identity = "intlify-call-site.v0:storefront/app.ts";
    let revision = call_site_source_revision(bytes);
    let profiles = json!({ "key": "profiles" });
    let mappings = vec![
        mapping(
            &json!([profiles, { "keyUtf16": [97, 112, 112] }]),
            "member-value",
            32,
            34,
        ),
        mapping(&json!([]), "node", 13, 38),
        mapping(&json!([profiles]), "member-key", 15, 23),
        mapping(&json!([profiles]), "member-value", 25, 36),
    ];
    let capability = &context.capability;
    let sidecar = |capability: &Value,
                   identity: Option<&str>,
                   revision: Option<&str>,
                   bytes: &[u8],
                   mappings: &[Value]| {
        let mut input = json!({
            "nonSecret": false,
            "locator": { "variant": "safe-label", "payload": "app.ts", "nonSecret": true },
            "source": raw(bytes),
            "mappings": mappings,
        });
        if let Some(identity) = identity {
            input["identity"] = json!(identity);
        }
        if let Some(revision) = revision {
            input["revision"] = json!(revision);
        }
        json!({ "capability": { "json": capability }, "input": input })
    };
    let complete = |identity: Option<&str>, revision: Option<&str>| {
        sidecar(capability, identity, revision, bytes, &mappings)
    };
    let bound = |name: &str, value: usize| {
        lowered(
            capability,
            &format!("/bootstrapOnly/evidenceMetadata/{name}"),
            value,
        )
    };
    let mut unnamed = mappings.clone();
    unnamed[2]["role"] = json!("value");
    let mut unreadable = bytes.to_vec();
    unreadable.push(0xff);
    let mut repeated = mappings.clone();
    repeated.push(mapping(&json!([]), "node", 0, 1));
    let upper = format!(
        "sha256:{}",
        revision["sha256:".len()..].to_ascii_uppercase()
    );
    let canonical = json!([
        mapping(&json!([]), "node", 13, 38),
        mapping(&json!([profiles]), "member-key", 15, 23),
        mapping(&json!([profiles]), "member-value", 25, 36),
        mapping(&json!([profiles, { "key": "app" }]), "member-value", 32, 34),
    ]);
    let admitted = json!({
        "identity": identity,
        "nonSecret": false,
        "revision": revision,
        "locator": { "safe-label": "app.ts" },
        "source": source,
        "mappings": canonical,
    });
    let unsafe_host = json!({
        "capability": { "json": capability },
        "input": { "hostInspection": "unsafe" },
    });
    let fixture = complete(Some(identity), Some(&revision));
    let more = call_site_more(&fixture, &admitted);
    KindCases {
        admitted: fixture,
        normalized: json!({ "json": sorted(&admitted) }),
        refused: vec![
            unsafe_host,
            sidecar(
                &bound("maxCallSiteSourceBytes", bytes.len() - 1),
                Some(identity),
                Some(&revision),
                bytes,
                &mappings,
            ),
            sidecar(
                &bound("maxCallSiteMappings", mappings.len() - 1),
                Some(identity),
                Some(&revision),
                bytes,
                &mappings,
            ),
            sidecar(capability, Some(identity), Some(&revision), bytes, &unnamed),
            sidecar(
                capability,
                Some(identity),
                Some(&revision),
                &unreadable,
                &mappings,
            ),
            sidecar(
                capability,
                Some(identity),
                Some(&revision),
                bytes,
                &repeated,
            ),
            complete(None, Some(&revision)),
            complete(Some(identity), None),
            complete(Some("intlify-call-site:storefront/app.ts"), Some(&revision)),
            complete(Some(identity), Some(&upper)),
            complete(Some(identity), Some(&file_source_revision(bytes))),
        ],
        more,
        files: Vec::new(),
    }
}

/// A call-site mapping of the structural path `path` in `role`, over
/// `start..end`.
fn mapping(path: &Value, role: &str, start: u64, end: u64) -> Value {
    json!({ "path": path, "role": role, "span": { "start": start, "end": end } })
}

/// The call-site variations, each changing the mappings of `fixture`, the
/// admitted case's, whose sidecar `admitted` is: an index edge and a key edge
/// at one position, submitted index first and admitted key first; and an
/// index that is negative, fractional, or past the largest unsigned 64-bit
/// integer, each refused for its shape.
fn call_site_more(fixture: &Value, admitted: &Value) -> Vec<More> {
    let with = |mappings: &[Value]| {
        let mut changed = fixture.clone();
        changed["input"]["mappings"] = json!(mappings);
        changed
    };
    let submitted = fixture["input"]["mappings"]
        .as_array()
        .expect("the sidecar lists its mappings");
    let index = mapping(&json!([{ "index": 0 }]), "node", 0, 1);
    let key = mapping(&json!([{ "key": "a" }]), "member-value", 1, 2);
    let mut both = submitted.clone();
    both.extend([index.clone(), key.clone()]);
    // In canonical order the key follows the root's node, which comes first,
    // and the index follows every path that starts with a key.
    let mut key_first = admitted.clone();
    let canonical = key_first["mappings"]
        .as_array_mut()
        .expect("the admitted sidecar lists its mappings");
    canonical.insert(1, key);
    canonical.push(index);
    let indexed = |index: Value| {
        let mut indexed = submitted.clone();
        indexed[0]["path"][1] = json!({ "index": index });
        with(&indexed)
    };
    let malformed = ("closed-shape", "malformed-input");
    let past_u64: Value =
        serde_json::from_str("18446744073709551616").expect("a JSON number reads as one");
    vec![
        admits(
            "key-before-index",
            with(&both),
            json!({ "json": sorted(&key_first) }),
        ),
        refuses("index-negative", malformed, indexed(json!(-1))),
        refuses("index-fractional", malformed, indexed(json!(0.5))),
        refuses("index-past-u64", malformed, indexed(past_u64)),
    ]
}

/// The capability value itself, refused when absent, with a member outside
/// its closed shape, for another Capability Specification's identity or
/// revision, with a bound 015 does not name, without one of its bounds, or
/// with a bound that is not canonical, not positive, not representable, or
/// below its bootstrap minimum; and beside those, admitted at every
/// mandatory minimum, refused one below the two other minima past one, and
/// refused for a bound written as a JSON number.
fn implementation_capability(context: &Context) -> KindCases {
    let capability = &context.capability;
    let with = |value: Value| json!({ "input": { "json": value } });
    let changed = |change: &dyn Fn(&mut Value)| {
        let mut value = capability.clone();
        change(&mut value);
        with(value)
    };
    KindCases {
        admitted: with(capability.clone()),
        normalized: json!({ "json": capability }),
        refused: vec![
            json!({}),
            changed(&|value| value["profile"] = json!({})),
            changed(&|value| value["specification"]["identity"] = json!("another-capability")),
            changed(&|value| value["specification"]["revision"] = json!("1")),
            changed(&|value| value["bootstrapOnly"]["rawInput"]["maxUnknownBytes"] = json!("1")),
            changed(&|value| {
                value["bootstrapOnly"]["rawInput"]
                    .as_object_mut()
                    .expect("the capability has its raw input bounds")
                    .remove("maxParserTokens");
            }),
            changed(&|value| {
                value["policyComparable"]["configurationInput"]["maxNodes"] = json!("01");
            }),
            changed(&|value| value["bootstrapOnly"]["rawInput"]["maxFileBytes"] = json!("0")),
            changed(&|value| {
                value["bootstrapOnly"]["rawInput"]["maxFileBytes"] = json!(u64::MAX.to_string());
            }),
            changed(&|value| {
                value["bootstrapOnly"]["snapshot"]["maxEnvelopeCanonicalBytes"] = json!("4095");
            }),
        ],
        more: vec![
            admits("minimum-vector", with(least()), json!({ "json": least() })),
            refuses(
                "single-marker",
                ("value-rules", "below-bootstrap-minimum"),
                changed(&|value| {
                    value["bootstrapOnly"]["snapshot"]["maxSingleMarkerCanonicalBytes"] =
                        json!("1023");
                }),
            ),
            refuses(
                "reserve",
                ("value-rules", "below-bootstrap-minimum"),
                changed(&|value| {
                    value["bootstrapOnly"]["mandatoryReserve"]["maxCanonicalBytes"] =
                        json!("65535");
                }),
            ),
            refuses(
                "number",
                ("value-rules", "non-canonical-bound"),
                changed(&|value| {
                    value["policyComparable"]["configurationInput"]["maxNodes"] = json!(1);
                }),
            ),
        ],
        files: Vec::new(),
    }
}

/// The capability value with every bound at its mandatory minimum, the
/// least the constructed Capability Specification admits.
fn least() -> Value {
    let mut value = capability();
    for (bound, minimum) in CapabilityBound::inventory() {
        let pointer = format!("/{}", bound.to_string().replace('.', "/"));
        *value
            .pointer_mut(&pointer)
            .expect("the capability has every bound") = json!(minimum.get().to_string());
    }
    value
}

/// A kind's failure precedence rows.
fn rows(kind: &str) -> &'static [(&'static str, &'static str)] {
    BOUNDARY_PRECEDENCE
        .iter()
        .find(|(name, _)| *name == kind)
        .map(|(_, rows)| *rows)
        .expect("every kind has its precedence")
}

/// A pair's pre-invocation rule ID.
pub(super) fn rule(kind: &str, reason: &str) -> String {
    format!("015.input-admission.{kind}.{reason}")
}

/// The ID of the case for a kind's row: `015-admission-`, the kind's short
/// name, and the row's check, followed by its reason when another row of the
/// kind takes the same check.
fn case_id(kind: &Kind, (check, reason): (&str, &str)) -> String {
    let shared = rows(kind.name)
        .iter()
        .filter(|(other, _)| *other == check)
        .count()
        > 1;
    if shared {
        format!("015-admission-{}-{check}-{reason}", kind.short)
    } else {
        format!("015-admission-{}-{check}", kind.short)
    }
}

/// What an admitted case expects: the normalized input.
fn admitted(normalized: Value) -> Value {
    let mut expected = Map::new();
    expected.insert("admitted".into(), json!(true));
    expected.insert("normalizedInput".into(), normalized);
    expected.insert("resolverInvoked".into(), json!(false));
    Value::Object(expected)
}

/// What a refused case expects: no input and its row's reason.
fn refused(reason: &str) -> Value {
    json!({
        "admitted": false,
        "normalizedInput": null,
        "failureReason": reason,
        "resolverInvoked": false,
    })
}

/// One case before it is written.
struct Case {
    id: String,
    kind: &'static str,
    fixture: Value,
    expected: Value,
    rules: Vec<String>,
}

/// Every case: each kind's admitted one, one for each of its rows, and its
/// variations, in ascending ID order, then the two admission steps' cases in
/// ascending ID order, so that a step's raw input is the file a kind's case
/// wrote; and the files the fixtures reference beyond their raw inputs.
fn all() -> Result<(Vec<Case>, Vec<SuiteFile>), serde_json::Error> {
    let context = Context {
        capability: capability(),
        identity: construction_cases::identity()?,
    };
    let mut cases = Vec::new();
    let mut files = Vec::new();
    let mut kinds = BTreeMap::new();
    for kind in &KINDS {
        let built = (kind.cases)(&context);
        files.extend(built.files);
        let rows = rows(kind.name);
        kinds.insert(
            kind.name,
            Built {
                admitted: built.admitted.clone(),
                normalized: built.normalized.clone(),
                refused: rows.iter().copied().zip(built.refused.clone()).collect(),
            },
        );
        let mut pairs = Vec::new();
        for (_, reason) in rows {
            let pair = rule(kind.name, reason);
            if !pairs.contains(&pair) {
                pairs.push(pair);
            }
        }
        for more in built.more {
            cases.push(varied(kind, more, &pairs));
        }
        cases.push(Case {
            id: format!("015-admission-{}-admitted", kind.short),
            kind: kind.name,
            fixture: built.admitted,
            expected: admitted(built.normalized),
            rules: pairs,
        });
        for (row, fixture) in rows.iter().zip(built.refused) {
            cases.push(Case {
                id: case_id(kind, *row),
                kind: kind.name,
                fixture,
                expected: refused(row.1),
                rules: vec![rule(kind.name, row.1)],
            });
        }
    }
    cases.sort_by(|left, right| left.id.cmp(&right.id));
    let mut steps = steps(&context, &kinds);
    steps.sort_by(|left, right| left.id.cmp(&right.id));
    cases.extend(steps);
    Ok((cases, files))
}

/// The case of a kind's variation: an admitted one, named by the kind's
/// admitted case and tracing every pair of its kind, `pairs`, or a refused
/// one, named by its row's case and tracing that row's pair; either then by
/// the variation's name.
fn varied(kind: &Kind, more: More, pairs: &[String]) -> Case {
    let (id, expected, rules) = match more.expects {
        Expects::Admitted(normalized) => (
            format!("015-admission-{}-admitted", kind.short),
            admitted(normalized),
            pairs.to_vec(),
        ),
        Expects::Refused(row) => (
            case_id(kind, row),
            refused(row.1),
            vec![rule(kind.name, row.1)],
        ),
    };
    Case {
        id: format!("{id}-{}", more.name),
        kind: kind.name,
        fixture: more.fixture,
        expected,
        rules,
    }
}

/// What the admission steps' cases take from a boundary kind's cases: the
/// fixture its boundary admits, the normalized input that case expects, and
/// each row with the fixture it refuses.
struct Built {
    admitted: Value,
    normalized: Value,
    refused: Vec<((&'static str, &'static str), Value)>,
}

impl Built {
    /// The input of the fixture the row of this check and reason refuses.
    fn input(&self, check: &str, reason: &str) -> Value {
        self.refused
            .iter()
            .find(|(row, _)| *row == (check, reason))
            .map(|(_, fixture)| fixture["input"].clone())
            .expect("the kind has the row")
    }
}

/// A step case's failure: its slot, its boundary kind, and its reason.
type Failure = (SafeOriginKind, &'static str, &'static str);

/// The origin boundary's kind.
const ORIGIN: &str = "safe-origin-kind";

/// A step case: its ID's tail, its kind, its fixture, and the admitted set
/// it expects, or its failures. An admitted case traces every
/// pair of its step's boundaries, and a refused one each pair it fails with.
fn step_case(
    tail: &str,
    kind: &'static str,
    fixture: Value,
    expected: Result<Value, &[Failure]>,
    boundaries: &[&str],
) -> Case {
    let mut rules = Vec::new();
    let expected = match expected {
        Ok(normalized) => {
            for boundary in boundaries {
                for (_, reason) in rows(boundary) {
                    let pair = rule(boundary, reason);
                    if !rules.contains(&pair) {
                        rules.push(pair);
                    }
                }
            }
            admitted(normalized)
        }
        Err(failures) => {
            for (_, boundary, reason) in failures {
                let pair = rule(boundary, reason);
                if !rules.contains(&pair) {
                    rules.push(pair);
                }
            }
            let failures = failures
                .iter()
                .map(|(slot, boundary, reason)| {
                    json!({ "slot": slot.id(), "boundaryKind": boundary, "failureReason": reason })
                })
                .collect::<Vec<_>>();
            json!({
                "admitted": false,
                "normalizedInput": null,
                "failures": failures,
                "resolverInvoked": false,
            })
        }
    };
    Case {
        id: format!("015-admission-{tail}"),
        kind,
        fixture,
        expected,
        rules,
    }
}

/// The common step's cases: every slot's admitted input; and
/// its failures in slot rank, under a refused capability, which leaves a
/// refused vocabulary unevaluated, and of one slot's origin before its
/// value.
fn common_steps(kinds: &BTreeMap<&str, Built>) -> Vec<Case> {
    use SafeOriginKind as Slot;
    let kind = |name: &str| &kinds[name];
    let mut fixture = json!({
        "assertion": kind("resource-limit-policy-verification-input").admitted["assertion"],
    });
    let mut normalized = Map::new();
    for (slot, name) in COMMON_SLOTS {
        fixture[slot.id()] =
            json!({ "candidate": slot.id(), "input": kind(name).admitted["input"] });
        normalized.insert(slot.id().to_owned(), kind(name).normalized.clone());
    }
    let with = |change: &dyn Fn(&mut Value)| {
        let mut changed = fixture.clone();
        change(&mut changed);
        changed
    };
    let vocabulary = "intent-surface-class-vocabulary-artifact";
    let verification = "resource-limit-policy-verification-input";
    let capability = "implementation-capability";
    let malformed = kind(vocabulary).input("strict-syntax", "malformed-envelope");
    let boundaries = COMMON_SLOTS.map(|(_, name)| name);
    let case = |tail: &str, fixture: Value, expected: Result<Value, &[Failure]>| {
        step_case(
            tail,
            COMMON_SET,
            fixture,
            expected,
            &[&[ORIGIN][..], &boundaries[..]].concat(),
        )
    };
    vec![
        case(
            "common-admitted",
            fixture.clone(),
            Ok(Value::Object(normalized)),
        ),
        case(
            "common-rank-order",
            with(&|fixture| {
                fixture[Slot::ProfileResolutionSpecificationInput.id()]["candidate"] =
                    json!(" profile-resolution-specification-input");
                fixture[Slot::IntentSurfaceClassVocabulary.id()]["input"] = malformed.clone();
                remove(
                    fixture,
                    Slot::ProfileResolutionArtifactCollection,
                    "candidate",
                );
            }),
            Err(&[
                (
                    Slot::ProfileResolutionSpecificationInput,
                    ORIGIN,
                    "non-canonical-safe-origin-kind",
                ),
                (
                    Slot::IntentSurfaceClassVocabulary,
                    vocabulary,
                    "malformed-envelope",
                ),
                (
                    Slot::ProfileResolutionArtifactCollection,
                    ORIGIN,
                    "missing-safe-origin-kind",
                ),
            ]),
        ),
        case(
            "common-refused-capability",
            with(&|fixture| {
                fixture[Slot::ImplementationCapability.id()]["input"] =
                    kind(capability).input("closed-shape", "malformed-capability");
                fixture[Slot::LocaleCanonicalizationData.id()]["candidate"] = json!("x");
                fixture[Slot::IntentSurfaceClassVocabulary.id()]["input"] = malformed.clone();
            }),
            Err(&[
                (
                    Slot::LocaleCanonicalizationData,
                    ORIGIN,
                    "unknown-safe-origin-kind",
                ),
                (
                    Slot::ImplementationCapability,
                    capability,
                    "malformed-capability",
                ),
            ]),
        ),
        case(
            "common-origin-before-value",
            with(&|fixture| {
                remove(fixture, Slot::ResourceLimitPolicyVerification, "candidate");
                fixture[Slot::ResourceLimitPolicyVerification.id()]["input"] =
                    kind(verification).input("strict-syntax", "malformed-input");
            }),
            Err(&[
                (
                    Slot::ResourceLimitPolicyVerification,
                    ORIGIN,
                    "missing-safe-origin-kind",
                ),
                (
                    Slot::ResourceLimitPolicyVerification,
                    verification,
                    "malformed-input",
                ),
            ]),
        ),
    ]
}

/// Remove `member` from the fixture's slot.
fn remove(fixture: &mut Value, slot: SafeOriginKind, member: &str) {
    fixture[slot.id()]
        .as_object_mut()
        .expect("a slot is an object")
        .remove(member);
}

/// An entry's step: the fixture the step admits and the set it admits of
/// it, which each case changes.
struct EntryStep {
    fixture: Value,
    admitted: Value,
}

impl EntryStep {
    /// The fixture after `change`.
    fn with(&self, change: impl FnOnce(&mut Value)) -> Value {
        let mut changed = self.fixture.clone();
        change(&mut changed);
        changed
    }

    /// The admitted set after `change`.
    fn admits(&self, change: impl FnOnce(&mut Value)) -> Value {
        let mut changed = self.admitted.clone();
        change(&mut changed);
        changed
    }
}

/// The boundaries of a file entry's step, in the order its failures run.
const FILE_BOUNDARIES: [&str; 3] = [
    ORIGIN,
    "file-source-identity-revision",
    "external-profile-selector-binding",
];

/// A file entry's step case.
fn file_case(tail: &str, fixture: Value, expected: Result<Value, &[Failure]>) -> Case {
    step_case(tail, ENTRY_SET, fixture, expected, &FILE_BOUNDARIES)
}

/// A file entry's step cases: the admitted set with its `relative-path`
/// locator, the locators it admits and those it does not, which are absence,
/// and its failures.
fn file_steps(context: &Context, kinds: &BTreeMap<&str, Built>) -> Vec<Case> {
    let step = file_step(context, kinds);
    let mut cases = vec![file_case(
        "entry-file-admitted",
        step.fixture.clone(),
        Ok(step.admitted.clone()),
    )];
    cases.extend(file_locator_steps(&step));
    cases.extend(file_failure_steps(&step, kinds));
    cases
}

/// A file entry's admitted step: its pair's input with a `relative-path`
/// locator, beside the selector's.
fn file_step(context: &Context, kinds: &BTreeMap<&str, Built>) -> EntryStep {
    use SafeOriginKind as Slot;
    let [_, source, selector] = FILE_BOUNDARIES;
    let pair = &kinds[source].admitted["input"];
    let mut input = pair.clone();
    input["locator"] =
        json!({ "variant": "relative-path", "payload": FILE_LOCATOR, "nonSecret": true });
    EntryStep {
        fixture: json!({
            "capability": { "json": context.capability },
            "entry": {
                Slot::ConfigurationFile.id(): { "candidate": Slot::ConfigurationFile.id(), "input": input },
                Slot::ProfileSelectorCli.id(): {
                    "candidate": Slot::ProfileSelectorCli.id(),
                    "input": kinds[selector].admitted["input"],
                },
            },
        }),
        admitted: json!({
            Slot::ConfigurationFile.id(): {
                "bytes": { "bytes": pair["bytes"]["bytes"] },
                "identity": pair["identity"],
                "nonSecret": pair["nonSecret"],
                "revision": pair["revision"],
                "locator": { "relative-path": FILE_LOCATOR },
            },
            Slot::ProfileSelectorCli.id(): kinds[selector].normalized,
        }),
    }
}

/// The `relative-path` a file entry's admitted step submits.
const FILE_LOCATOR: &str = "intlify.config.json";

/// A `relative-path` with colons past its first segment's start and
/// non-ASCII text, which is no drive.
const COLONS_AND_NON_ASCII: &str = "ab:c/C:b/日本語.json";

/// A file entry's locator cases: the `relative-path` it admits with colons
/// and non-ASCII text, and as long as the locator bound allows; and each
/// candidate it does not, which is absence: one with a `..` segment, one
/// past the bound, an unclassified one, and one that is absolute, rooted,
/// drive-prefixed, or holds a backslash, an empty or `.` segment, or NUL.
fn file_locator_steps(step: &EntryStep) -> Vec<Case> {
    let file = SafeOriginKind::ConfigurationFile.id();
    let located = |payload: &str| {
        step.with(|fixture| fixture["entry"][file]["input"]["locator"]["payload"] = json!(payload))
    };
    let at = |locator: Value| step.admits(|set| set[file]["locator"] = locator);
    let bounded = |bound: usize| {
        step.with(|fixture| {
            fixture["capability"]["json"]["bootstrapOnly"]["evidenceMetadata"]["maxLocatorBytes"] =
                json!(bound.to_string());
        })
    };
    let mut cases = vec![
        file_case(
            "entry-file-locator-absence",
            located("../intlify.config.json"),
            Ok(at(Value::Null)),
        ),
        file_case(
            "entry-file-locator-colon-and-non-ascii",
            located(COLONS_AND_NON_ASCII),
            Ok(at(json!({ "relative-path": COLONS_AND_NON_ASCII }))),
        ),
        file_case(
            "entry-file-locator-at-max-bytes",
            bounded(FILE_LOCATOR.len()),
            Ok(at(json!({ "relative-path": FILE_LOCATOR }))),
        ),
        file_case(
            "entry-file-locator-absent-over-bound",
            bounded(FILE_LOCATOR.len() - 1),
            Ok(at(Value::Null)),
        ),
        file_case(
            "entry-file-locator-absent-unclassified",
            step.with(|fixture| {
                fixture["entry"][file]["input"]["locator"]["nonSecret"] = json!(false);
            }),
            Ok(at(Value::Null)),
        ),
    ];
    for (name, payload) in [
        ("absolute", "/srv/app/intlify.config.json"),
        ("rooted", "//server/share/intlify.config.json"),
        ("drive-prefixed", "c:intlify.config.json"),
        ("backslash", "app\\intlify.config.json"),
        ("empty-segment", "app//intlify.config.json"),
        ("dot-segment", "app/./intlify.config.json"),
        ("nul", "app/intlify\0.config.json"),
    ] {
        cases.push(file_case(
            &format!("entry-file-locator-absent-{name}"),
            located(payload),
            Ok(at(Value::Null)),
        ));
    }
    cases
}

/// A file entry's failure cases: under a refused capability, none when both
/// origins hold, even beside values its boundaries would refuse, and only
/// the origin's when one does not; and in slot rank, a slot's origin before
/// its value.
fn file_failure_steps(step: &EntryStep, kinds: &BTreeMap<&str, Built>) -> Vec<Case> {
    use SafeOriginKind as Slot;
    let [_, source, selector] = FILE_BOUNDARIES;
    let refused = kinds["implementation-capability"].input("closed-shape", "malformed-capability");
    let unstable =
        kinds[source].input("value-rules", "unstable-source-identity")["identity"].clone();
    let unsafe_selector = kinds[selector].input("unsafe-host-inspection", "unsafe-host-inspection");
    let file = Slot::ConfigurationFile.id();
    let cli = Slot::ProfileSelectorCli.id();
    vec![
        file_case(
            "entry-file-refused-capability",
            step.with(|fixture| fixture["capability"] = refused.clone()),
            Err(&[]),
        ),
        file_case(
            "entry-file-refused-capability-unevaluated",
            step.with(|fixture| {
                fixture["capability"] = refused.clone();
                fixture["entry"][file]["input"]["identity"] = unstable.clone();
                fixture["entry"][file]["input"]["locator"]["payload"] =
                    json!("../intlify.config.json");
                fixture["entry"][cli]["input"] = unsafe_selector.clone();
            }),
            Err(&[]),
        ),
        file_case(
            "entry-file-refused-capability-origin",
            step.with(|fixture| {
                fixture["capability"] = refused.clone();
                fixture["entry"][cli]["candidate"] = json!("x");
            }),
            Err(&[(Slot::ProfileSelectorCli, ORIGIN, "unknown-safe-origin-kind")]),
        ),
        file_case(
            "entry-file-rank-order",
            step.with(|fixture| {
                fixture["entry"][file]["input"]["identity"] = unstable.clone();
                fixture["entry"][cli]["input"] = unsafe_selector.clone();
            }),
            Err(&[
                (Slot::ConfigurationFile, source, "unstable-source-identity"),
                (Slot::ProfileSelectorCli, selector, "unsafe-host-inspection"),
            ]),
        ),
        file_case(
            "entry-file-origin-before-value",
            step.with(|fixture| {
                fixture["entry"][file]["candidate"] = json!(" configuration-file");
                fixture["entry"][file]["input"]["identity"] = unstable.clone();
            }),
            Err(&[
                (
                    Slot::ConfigurationFile,
                    ORIGIN,
                    "non-canonical-safe-origin-kind",
                ),
                (Slot::ConfigurationFile, source, "unstable-source-identity"),
            ]),
        ),
    ]
}

/// The boundaries of a programmatic entry's step, in the order its failures
/// run.
const PROGRAMMATIC_BOUNDARIES: [&str; 5] = [
    ORIGIN,
    "programmatic-entry-identity-revision",
    "programmatic-entry-snapshot",
    "programmatic-call-site-evidence-input",
    "external-profile-selector-binding",
];

/// A programmatic entry's step case.
fn programmatic_case(tail: &str, fixture: Value, expected: Result<Value, &[Failure]>) -> Case {
    step_case(tail, ENTRY_SET, fixture, expected, &PROGRAMMATIC_BOUNDARIES)
}

/// A programmatic entry's step cases: the admitted set with
/// its call-site sidecar and its `safe-label` locator, and without the
/// sidecar; its failures after a refused Snapshot, which leaves the
/// identity and revision unevaluated, and in the boundary table's order;
/// and the locators of the entry and its sidecar it admits and those it does
/// not, which are absence.
fn programmatic_steps(context: &Context, kinds: &BTreeMap<&str, Built>) -> Vec<Case> {
    let step = programmatic_step(context, kinds);
    let entry = SafeOriginKind::ConfigurationProgrammatic.id();
    let mut cases = vec![
        programmatic_case(
            "entry-programmatic-admitted",
            step.fixture.clone(),
            Ok(step.admitted.clone()),
        ),
        programmatic_case(
            "entry-programmatic-no-call-site",
            step.with(|fixture| {
                fixture["entry"][entry]["input"]
                    .as_object_mut()
                    .expect("the input is an object")
                    .remove("callSite");
            }),
            Ok(step.admits(|set| set[entry]["callSite"] = Value::Null)),
        ),
    ];
    cases.extend(programmatic_failure_steps(&step, kinds));
    cases.extend(programmatic_label_steps(&step));
    cases.extend(programmatic_uri_steps(&step));
    cases
}

/// A programmatic entry's admitted step: its pair's Snapshot and pair with a
/// `safe-label` locator and the call-site sidecar, beside the selector's.
fn programmatic_step(context: &Context, kinds: &BTreeMap<&str, Built>) -> EntryStep {
    use SafeOriginKind as Slot;
    let [_, source, _, call_site, selector] = PROGRAMMATIC_BOUNDARIES;
    let pair = &kinds[source].admitted["input"];
    EntryStep {
        fixture: json!({
            "capability": { "json": context.capability },
            "entry": {
                Slot::ConfigurationProgrammatic.id(): {
                    "candidate": Slot::ConfigurationProgrammatic.id(),
                    "input": {
                        "snapshot": pair["snapshot"],
                        "identity": pair["identity"],
                        "nonSecret": pair["nonSecret"],
                        "revision": pair["revision"],
                        "locator": { "variant": "safe-label", "payload": "app", "nonSecret": true },
                        "callSite": kinds[call_site].admitted["input"],
                    },
                },
                Slot::ProfileSelectorProgrammatic.id(): {
                    "candidate": Slot::ProfileSelectorProgrammatic.id(),
                    "input": kinds[selector].admitted["input"],
                },
            },
        }),
        admitted: json!({
            Slot::ConfigurationProgrammatic.id(): {
                "snapshot": pair["snapshot"]["snapshot"],
                "digest": pair["snapshot"]["digest"],
                "identity": pair["identity"],
                "nonSecret": pair["nonSecret"],
                "revision": pair["revision"],
                "locator": { "safe-label": "app" },
                "callSite": kinds[call_site].normalized,
            },
            Slot::ProfileSelectorProgrammatic.id(): kinds[selector].normalized,
        }),
    }
}

/// A programmatic entry's failure cases: after a refused Snapshot, which
/// leaves the identity and revision unevaluated, and its values in the
/// boundary table's order.
fn programmatic_failure_steps(step: &EntryStep, kinds: &BTreeMap<&str, Built>) -> Vec<Case> {
    use SafeOriginKind as Slot;
    let [_, source, snapshot, call_site, selector] = PROGRAMMATIC_BOUNDARIES;
    let entry = Slot::ConfigurationProgrammatic.id();
    let unstable =
        kinds[source].input("value-rules", "unstable-entry-identity")["identity"].clone();
    vec![
        programmatic_case(
            "entry-programmatic-refused-snapshot",
            step.with(|fixture| {
                fixture["entry"][entry]["input"]["snapshot"] =
                    kinds[snapshot].input("closed-shape", "malformed-snapshot");
                fixture["entry"][entry]["input"]["identity"] = unstable.clone();
            }),
            Err(&[(
                Slot::ConfigurationProgrammatic,
                snapshot,
                "malformed-snapshot",
            )]),
        ),
        programmatic_case(
            "entry-programmatic-value-order",
            step.with(|fixture| {
                fixture["entry"][entry]["input"]["identity"] = unstable.clone();
                fixture["entry"][entry]["input"]["callSite"] =
                    kinds[call_site].input("closed-shape", "invalid-utf8-source");
                fixture["entry"][Slot::ProfileSelectorProgrammatic.id()]["input"] =
                    kinds[selector].input("unsafe-host-inspection", "unsafe-host-inspection");
            }),
            Err(&[
                (
                    Slot::ConfigurationProgrammatic,
                    source,
                    "unstable-entry-identity",
                ),
                (
                    Slot::ConfigurationProgrammatic,
                    call_site,
                    "invalid-utf8-source",
                ),
                (
                    Slot::ProfileSelectorProgrammatic,
                    selector,
                    "unsafe-host-inspection",
                ),
            ]),
        ),
    ]
}

/// A payload no admitted value may carry: a sidecar locator's that its
/// frontend did not classify non-secret.
const CANARY: &str = "intlify-canary-locator-7f3c9e1d";

/// A `safe-uri` already canonical: a lowercase scheme and A-label host, a
/// port that is not the scheme's default in its shortest decimal, an
/// unreserved `~` written as itself, and an escape it keeps, upper case.
const CANONICAL_URI: &str = "https://xn--bcher-kva.example:8443/~x/a%2Fb";

/// `é` as one scalar value, and as `e` and the combining acute accent.
fn composed_and_decomposed() -> (String, String) {
    let composed = char::from_u32(0xE9).expect("a scalar value");
    let accent = char::from_u32(0x301).expect("a scalar value");
    (composed.to_string(), format!("e{accent}"))
}

/// A programmatic locator candidate: a `safe-label` with its mark.
fn label(payload: &str, non_secret: bool) -> Value {
    json!({ "variant": "safe-label", "payload": payload, "nonSecret": non_secret })
}

/// A programmatic locator candidate: a `safe-uri` marked non-secret.
fn uri(payload: &str) -> Value {
    json!({ "variant": "safe-uri", "payload": payload, "nonSecret": true })
}

/// The programmatic entry's fixture with the locator candidate `own` and
/// its sidecar's `sidecar`.
fn located(step: &EntryStep, own: Value, sidecar: Value) -> Value {
    let entry = SafeOriginKind::ConfigurationProgrammatic.id();
    step.with(|fixture| {
        fixture["entry"][entry]["input"]["locator"] = own;
        fixture["entry"][entry]["input"]["callSite"]["locator"] = sidecar;
    })
}

/// `fixture` with the capability's locator bound at `bound`.
fn bounded(mut fixture: Value, bound: usize) -> Value {
    fixture["capability"]["json"]["bootstrapOnly"]["evidenceMetadata"]["maxLocatorBytes"] =
        json!(bound.to_string());
    fixture
}

/// The programmatic entry's admitted set with the locator `own` and its
/// sidecar's `sidecar`, absent when `None`.
fn located_set(step: &EntryStep, own: Value, sidecar: Option<Value>) -> Value {
    let entry = SafeOriginKind::ConfigurationProgrammatic.id();
    step.admits(|set| {
        set[entry]["locator"] = own;
        let mut view = set[entry]["callSite"]["json"].clone();
        let members = view.as_object_mut().expect("the sidecar is an object");
        match sidecar {
            Some(locator) => members.insert("locator".to_owned(), locator),
            None => members.remove("locator"),
        };
        set[entry]["callSite"]["json"] = sorted(&view);
    })
}

/// A programmatic entry's label cases, each changing the entry's candidate
/// or its sidecar's: two labels that differ only in their normalization
/// form, each kept as given; an empty label beside the sidecar's; the
/// sidecar's label past the bound; and two unclassified labels, one a canary.
fn programmatic_label_steps(step: &EntryStep) -> Vec<Case> {
    let (composed, decomposed) = composed_and_decomposed();
    let sidecar = "app.ts";
    vec![
        programmatic_case(
            "entry-programmatic-labels-composed-decomposed",
            located(step, label(&composed, true), label(&decomposed, true)),
            Ok(located_set(
                step,
                json!({ "safe-label": composed }),
                Some(json!({ "safe-label": decomposed })),
            )),
        ),
        programmatic_case(
            "entry-programmatic-label-empty-beside-sidecar",
            located(step, label("", true), label(sidecar, true)),
            Ok(located_set(
                step,
                Value::Null,
                Some(json!({ "safe-label": sidecar })),
            )),
        ),
        programmatic_case(
            "entry-programmatic-sidecar-label-over-bound",
            bounded(step.fixture.clone(), "app".len()),
            Ok(located_set(step, json!({ "safe-label": "app" }), None)),
        ),
        programmatic_case(
            "entry-programmatic-labels-unclassified-and-canary",
            located(step, label("app", false), label(CANARY, false)),
            Ok(located_set(step, Value::Null, None)),
        ),
    ]
}

/// A programmatic entry's `safe-uri` cases, each changing the entry's
/// candidate and its sidecar's: two canonical ones, each kept as given;
/// seven pairs an adapter must rewrite or cannot give, each absence; and one
/// past the bound.
fn programmatic_uri_steps(step: &EntryStep) -> Vec<Case> {
    let sidecar = "app.ts";
    let admitted_uri = "http://example.com/a/b";
    let long_uri = "https://example.com/config";
    let mut cases = vec![
        programmatic_case(
            "entry-programmatic-safe-uri-admitted",
            located(step, uri(CANONICAL_URI), uri(admitted_uri)),
            Ok(located_set(
                step,
                json!({ "safe-uri": CANONICAL_URI }),
                Some(json!({ "safe-uri": admitted_uri })),
            )),
        ),
        programmatic_case(
            "entry-programmatic-safe-uri-over-bound",
            bounded(
                located(step, uri(long_uri), label(sidecar, true)),
                long_uri.len() - 1,
            ),
            Ok(located_set(
                step,
                Value::Null,
                Some(json!({ "safe-label": sidecar })),
            )),
        ),
    ];
    for (name, own, other) in NON_CANONICAL_URIS {
        cases.push(programmatic_case(
            &format!("entry-programmatic-safe-uri-{name}"),
            located(step, uri(own), uri(other)),
            Ok(located_set(step, Value::Null, None)),
        ));
    }
    cases
}

/// Pairs of `safe-uri` candidates no programmatic locator admits, the
/// entry's and its sidecar's, each named by what keeps it from being one: a
/// spelling an adapter must rewrite to RFC 3986's normal form, or a part a
/// `safe-uri` cannot have.
const NON_CANONICAL_URIS: [(&str, &str, &str); 7] = [
    (
        "uppercase-scheme-and-uppercase-host",
        "HTTPS://example.com/x",
        "https://EXAMPLE.com/x",
    ),
    (
        "unicode-host-and-userinfo",
        "https://bücher.example/x",
        "https://user@example.com/x",
    ),
    (
        "query-and-fragment",
        "https://example.com/x?q",
        "https://example.com/x#f",
    ),
    (
        "file-scheme-and-default-port",
        "file:///etc/intlify.json",
        "https://example.com:443/x",
    ),
    (
        "non-shortest-port-and-malformed-escape",
        "https://example.com:08443/x",
        "https://example.com/%zz",
    ),
    (
        "lowercase-escape-and-encoded-unreserved",
        "https://example.com/%c3%a9",
        "https://example.com/%7Ex",
    ),
    (
        "dot-segment-and-credentials",
        "https://example.com/a/../b",
        "https://user:secret@example.com/x",
    ),
];

/// The two admission steps' cases.
fn steps(context: &Context, kinds: &BTreeMap<&str, Built>) -> Vec<Case> {
    let mut cases = common_steps(kinds);
    cases.extend(file_steps(context, kinds));
    cases.extend(programmatic_steps(context, kinds));
    cases
}

/// The suite's input admission cases of the boundary kinds, in ascending
/// unsigned byte order of their IDs: each manifest, fixture, and raw input
/// kept in a file, and the index entry of each manifest.
///
/// # Errors
///
/// Returns the serialization failure of a value, which their values rule
/// out.
pub(crate) fn cases() -> Result<Cases, serde_json::Error> {
    let identity = construction_cases::identity()?;
    let (all, mut files) = all()?;
    let mut listing = Vec::new();
    let mut kept = BTreeMap::new();
    for case in all {
        let fixture = written(FIXTURES, &case.id, &case.fixture, &mut files, &mut kept);
        let fixture = generate::write(&fixture)?;
        let fixture_path = format!("{FIXTURES}/{}.json", case.id);
        let manifest = generate::write(&json!({
            "suiteRevision": REVISION,
            "manifestKind": ManifestKind::ResolverInputAdmission.name(),
            "id": case.id,
            "resolverConstruction": {
                "caseId": CONSTRUCTED,
                "identityReference": identity,
            },
            "boundaryKind": case.kind,
            "inputFixture": {
                "path": fixture_path,
                "digest": file_digest(&fixture).as_str(),
            },
            "expected": case.expected,
            "verificationOwner": "intlify_config",
            "traceability": {
                "ruleIds": case.rules,
                "checkIds": [],
            },
        }))?;
        let path = format!("{CASES}/{}.json", case.id);
        listing.push(json!({
            "id": case.id,
            "path": path,
            "digest": file_digest(&manifest).as_str(),
        }));
        files.push(SuiteFile {
            path: fixture_path,
            bytes: fixture,
        });
        files.push(SuiteFile {
            path,
            bytes: manifest,
        });
    }
    listing.sort_by(|left, right| left["id"].as_str().cmp(&right["id"].as_str()));
    Ok(Cases { files, listing })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::PathBuf;

    use super::*;
    use crate::conformance::admission;
    use crate::conformance::construction::{self, Constructed};
    use crate::conformance::fixture::Bodies;
    use crate::construction::flow::testing::committed;

    /// The committed file at `path` below the suite root.
    fn committed_file(path: &str) -> Option<Vec<u8>> {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("conformance");
        std::fs::read(root.join(path)).ok()
    }

    fn constructed() -> Constructed {
        construction::constructed(&committed()).unwrap()
    }

    /// The kinds whose admitted value states its members in byte order.
    const SORTED: [&str; 5] = [
        "profile-resolution-specification-input",
        "intent-surface-class-vocabulary-artifact",
        "locale-canonicalization-data-artifact",
        "resource-limit-policy-verification-input",
        "programmatic-call-site-evidence-input",
    ];

    fn context() -> Context {
        Context {
            capability: capability(),
            identity: construction_cases::identity().unwrap(),
        }
    }

    #[test]
    fn the_committed_cases_are_the_ones_this_crate_writes() {
        let cases = &crate::conformance::index::written::cases().admission;
        for file in &cases.files {
            assert_eq!(
                committed_file(&file.path).as_deref(),
                Some(file.bytes.as_slice()),
                "{} is stale; regenerate it with the generate_conformance_suite example",
                file.path
            );
        }
        assert_eq!(cases.listing.len(), 105 + 36 + 13 + 26);
        assert!(cases
            .listing
            .windows(2)
            .all(|pair| pair[0]["id"].as_str() < pair[1]["id"].as_str()));
    }

    /// Each kind of the boundary table, in the order of the precedence, has
    /// its admitted case, which traces each of its pairs, and at least one
    /// case for each row, which traces its row's pair: the row's own and its
    /// variations, each named by the row's case and then by its name, as an
    /// admitted variation is by the admitted case.
    #[test]
    fn each_kind_has_its_admitted_case_and_at_least_one_for_each_row() {
        assert_eq!(
            KINDS.map(|kind| kind.name),
            BOUNDARY_PRECEDENCE.map(|(name, _)| name)
        );
        let context = context();
        for kind in &KINDS {
            let built = (kind.cases)(&context);
            assert_eq!(built.refused.len(), rows(kind.name).len(), "{}", kind.name);
        }
        let (cases, _) = all().unwrap();
        let cases = cases
            .iter()
            .filter(|case| KINDS.iter().any(|kind| kind.name == case.kind))
            .collect::<Vec<_>>();
        assert_eq!(cases.len(), 13 + 92 + 36);
        let ids = cases
            .iter()
            .map(|case| case.id.as_str())
            .collect::<BTreeSet<_>>();
        assert_eq!(ids.len(), cases.len());
        assert!(cases.windows(2).all(|pair| pair[0].id < pair[1].id));
        // The ID is the named case's, or it and a variation's name.
        let names = |id: &str, named: &str| {
            id == named
                || id
                    .strip_prefix(named)
                    .is_some_and(|name| name.starts_with('-'))
        };
        for case in cases {
            let kind = KINDS.iter().find(|kind| kind.name == case.kind).unwrap();
            if case.expected["admitted"] == true {
                let named = format!("015-admission-{}-admitted", kind.short);
                assert!(names(&case.id, &named), "{}", case.id);
                let reasons = rows(kind.name)
                    .iter()
                    .map(|(_, reason)| *reason)
                    .collect::<BTreeSet<_>>();
                assert_eq!(case.rules.len(), reasons.len(), "{}", case.id);
                let mut pairs = Vec::new();
                for (_, reason) in rows(kind.name) {
                    let pair = rule(kind.name, reason);
                    if !pairs.contains(&pair) {
                        pairs.push(pair);
                    }
                }
                assert_eq!(case.rules, pairs, "{}", case.id);
                // A decoded value states its members in byte order.
                if SORTED.contains(&case.kind) {
                    let normalized = &case.expected["normalizedInput"];
                    assert_eq!(
                        serde_json::to_string(normalized).unwrap(),
                        serde_json::to_string(&sorted(normalized)).unwrap(),
                        "{}",
                        case.id
                    );
                }
            } else {
                let reason = case.expected["failureReason"].as_str().unwrap();
                assert_eq!(case.rules, [rule(kind.name, reason)], "{}", case.id);
                let named = rows(kind.name)
                    .iter()
                    .filter(|row| names(&case.id, &case_id(kind, **row)))
                    .collect::<Vec<_>>();
                assert_eq!(named.len(), 1, "{}", case.id);
                assert_eq!(named[0].1, reason, "{}", case.id);
            }
        }
        for kind in &KINDS {
            for row in rows(kind.name) {
                assert!(ids.contains(case_id(kind, *row).as_str()), "{row:?}");
            }
        }
    }

    /// The two admission steps' 39 cases follow the kinds': the
    /// common step, a file entry, and a programmatic entry each have an
    /// admitted case and a refused one. A refused one traces the pair of each
    /// of its failures,
    /// which run in slot rank with an origin's first, and an admitted one
    /// every pair of its step's boundaries, those of its refused cases among
    /// them.
    #[test]
    fn each_step_has_its_admitted_and_refused_cases() {
        let (cases, _) = all().unwrap();
        let steps = &cases[13 + 92 + 36..];
        assert_eq!(steps.len(), 13 + 26);
        assert!(steps
            .iter()
            .all(|case| [COMMON_SET, ENTRY_SET].contains(&case.kind)));
        assert!(steps.windows(2).all(|pair| pair[0].id < pair[1].id));
        let rank = |slot: &Value| {
            SafeOriginKind::ALL
                .into_iter()
                .find(|kind| *slot == kind.id())
                .unwrap()
                .rank()
        };
        let mut seen = 0;
        for (prefix, kind) in [
            ("015-admission-common-", COMMON_SET),
            ("015-admission-entry-file-", ENTRY_SET),
            ("015-admission-entry-programmatic-", ENTRY_SET),
        ] {
            let own = steps
                .iter()
                .filter(|case| case.id.starts_with(prefix))
                .collect::<Vec<_>>();
            seen += own.len();
            let admitted = own
                .iter()
                .filter(|case| case.expected["admitted"] == true)
                .collect::<Vec<_>>();
            assert!(!admitted.is_empty(), "{prefix}");
            assert!(admitted.len() < own.len(), "{prefix}");
            for case in &own {
                assert_eq!(case.kind, kind, "{}", case.id);
                if case.expected["admitted"] == true {
                    assert_eq!(case.rules, admitted[0].rules, "{}", case.id);
                    continue;
                }
                let failures = case.expected["failures"].as_array().unwrap();
                let mut pairs = Vec::new();
                for failure in failures {
                    let pair = rule(
                        failure["boundaryKind"].as_str().unwrap(),
                        failure["failureReason"].as_str().unwrap(),
                    );
                    if !pairs.contains(&pair) {
                        pairs.push(pair);
                    }
                }
                assert_eq!(case.rules, pairs, "{}", case.id);
                assert!(pairs.iter().all(|pair| admitted[0].rules.contains(pair)));
                let order = failures
                    .iter()
                    .map(|failure| (rank(&failure["slot"]), failure["boundaryKind"] != ORIGIN))
                    .collect::<Vec<_>>();
                assert!(
                    order.windows(2).all(|pair| pair[0] <= pair[1]),
                    "{}",
                    case.id
                );
            }
        }
        assert_eq!(seen, steps.len());
    }

    /// A step case that shows a boundary left unevaluated holds an input
    /// that boundary refuses: the common step's refused capability
    /// beside a vocabulary of a malformed envelope, and a programmatic entry's
    /// refused Snapshot beside an unstable identity, which the admitted
    /// case's canonical Snapshot shows.
    #[test]
    fn a_step_case_holds_what_its_unevaluated_boundary_refuses() {
        let constructed = constructed();
        let (cases, files) = all().unwrap();
        let bodies = files
            .iter()
            .map(|file| (file.path.clone(), file.bytes.clone()))
            .collect::<Bodies>();
        let fixture = |id: &str| {
            cases
                .iter()
                .find(|case| case.id == id)
                .unwrap()
                .fixture
                .clone()
        };
        let reason = |kind: &str, input: &Value| {
            let fixture = json!({ "capability": { "json": capability() }, "input": input });
            admission::outcome(kind, &fixture, &bodies, &constructed)["failureReason"].clone()
        };
        let common = fixture("015-admission-common-refused-capability");
        assert_eq!(
            reason(
                "intent-surface-class-vocabulary-artifact",
                &common[SafeOriginKind::IntentSurfaceClassVocabulary.id()]["input"]
            ),
            "malformed-envelope"
        );
        let programmatic = SafeOriginKind::ConfigurationProgrammatic.id();
        let refused = fixture("015-admission-entry-programmatic-refused-snapshot");
        let mut pair = fixture("015-admission-entry-programmatic-admitted")["entry"][programmatic]
            ["input"]
            .clone();
        pair["identity"] = refused["entry"][programmatic]["input"]["identity"].clone();
        let pair = json!({
            "identity": pair["identity"],
            "nonSecret": pair["nonSecret"],
            "revision": pair["revision"],
            "snapshot": pair["snapshot"],
        });
        assert_eq!(
            reason("programmatic-entry-identity-revision", &pair),
            "unstable-entry-identity"
        );
    }

    /// Each case's fixture, run through the harness as the runner reads it,
    /// does what the case expects, the admitted case under its prepared
    /// parts too.
    #[test]
    fn each_case_expects_what_its_boundary_does() {
        let constructed = constructed();
        let (cases, files) = all().unwrap();
        let bodies = files
            .iter()
            .map(|file| (file.path.clone(), file.bytes.clone()))
            .collect::<Bodies>();
        for case in &cases {
            assert!(
                admission::prepared(case.kind, &case.fixture, &constructed),
                "{}",
                case.id
            );
            assert_eq!(
                admission::outcome(case.kind, &case.fixture, &bodies, &constructed),
                case.expected,
                "{}",
                case.id
            );
        }
    }

    /// The file pair's and the entry pair's admitted cases hold different
    /// marks, so writing an admitted pair's mark from anything but its
    /// fixture fails one of them.
    #[test]
    fn the_two_pairs_hold_both_marks() {
        let (cases, _) = all().unwrap();
        let mark = |kind: &str| {
            let case = cases
                .iter()
                .find(|case| case.kind == kind && case.expected["admitted"] == true)
                .unwrap();
            case.fixture["input"]["nonSecret"].clone()
        };
        assert_ne!(
            mark("file-source-identity-revision"),
            mark("programmatic-entry-identity-revision")
        );
    }

    /// How many bounds `to` lowers from `from`, two capability values of one
    /// shape: each bound whose decimal text is smaller, every other value
    /// unchanged.
    fn lowered_bounds(from: &Value, to: &Value) -> usize {
        match (from, to) {
            (Value::Object(left), Value::Object(right)) => {
                assert!(left.keys().eq(right.keys()));
                left.iter()
                    .map(|(name, value)| lowered_bounds(value, &right[name]))
                    .sum()
            }
            (Value::String(left), Value::String(right)) if left != right => {
                assert!(right.parse::<u64>().unwrap() < left.parse::<u64>().unwrap());
                1
            }
            (left, right) => {
                assert_eq!(left, right);
                0
            }
        }
    }

    /// Whether `fixture` is `base` with its input changed or one capability
    /// bound lowered, never both.
    fn changes_input_or_one_bound(base: &Value, fixture: &Value) -> bool {
        let rest = |fixture: &Value| {
            let mut rest = fixture.clone();
            rest.as_object_mut().unwrap().remove("capability");
            rest
        };
        let lowered = lowered_bounds(&base["capability"], &fixture["capability"]);
        let changed = rest(fixture) != rest(base);
        lowered <= 1 && changed != (lowered == 1)
    }

    /// A refused case's fixture is its kind's admitted fixture, or for a
    /// variation an admitted variation's, with its input changed or one
    /// capability bound lowered, never both, so every check before its row
    /// holds; and no two fixtures of a kind are alike, so two cases that
    /// share a reason have inputs of their own.
    #[test]
    fn each_row_changes_the_input_or_lowers_one_bound() {
        let context = context();
        for kind in &KINDS {
            let built = (kind.cases)(&context);
            for (row, fixture) in rows(kind.name).iter().zip(&built.refused) {
                assert!(
                    changes_input_or_one_bound(&built.admitted, fixture),
                    "{} {row:?}",
                    kind.name
                );
            }
            let bases = std::iter::once(&built.admitted)
                .chain(built.more.iter().filter_map(|more| match more.expects {
                    Expects::Admitted(_) => Some(&more.fixture),
                    Expects::Refused(_) => None,
                }))
                .collect::<Vec<_>>();
            for more in &built.more {
                if let Expects::Refused(_) = more.expects {
                    assert!(
                        bases
                            .iter()
                            .any(|base| changes_input_or_one_bound(base, &more.fixture)),
                        "{} {}",
                        kind.name,
                        more.name
                    );
                }
            }
            let fixtures = std::iter::once(&built.admitted)
                .chain(&built.refused)
                .chain(built.more.iter().map(|more| &more.fixture))
                .map(|fixture| serde_json::to_string(fixture).unwrap())
                .collect::<BTreeSet<_>>();
            assert_eq!(
                fixtures.len(),
                1 + built.refused.len() + built.more.len(),
                "{}",
                kind.name
            );
        }
        // A fixture that changes both, or two bounds, or neither, is no row's.
        let base = json!({ "capability": { "json": capability() }, "input": 1 });
        let lowered = |base: &Value| {
            let mut fixture = base.clone();
            fixture["capability"]["json"]["bootstrapOnly"]["snapshot"]["maxNodes"] = json!("1");
            fixture
        };
        let mut both = lowered(&base);
        both["input"] = json!(2);
        let mut two = lowered(&base);
        two["capability"]["json"]["bootstrapOnly"]["snapshot"]["maxDepth"] = json!("1");
        assert!(changes_input_or_one_bound(&base, &lowered(&base)));
        assert!(!changes_input_or_one_bound(&base, &both));
        assert!(!changes_input_or_one_bound(&base, &two));
        assert!(!changes_input_or_one_bound(&base, &base));
    }

    #[test]
    fn a_case_id_names_its_check_and_its_reason_when_the_check_repeats() {
        let kind = |name: &str| KINDS.iter().find(|kind| kind.name == name).unwrap();
        assert_eq!(
            case_id(
                kind("profile-resolution-specification-input"),
                ("strict-syntax", "malformed-input")
            ),
            "015-admission-specification-strict-syntax"
        );
        assert_eq!(
            case_id(
                kind("resource-limit-policy-verification-input"),
                ("reserved-members", "ambient-authority")
            ),
            "015-admission-verification-reserved-members-ambient-authority"
        );
        // A variation is named by its case and then its name.
        let pairs = vec!["a".to_owned()];
        let origin = kind("safe-origin-kind");
        let refused = varied(
            origin,
            refuses(
                "x",
                ("missing-input", "missing-safe-origin-kind"),
                json!({}),
            ),
            &pairs,
        );
        assert_eq!(refused.id, "015-admission-origin-missing-input-x");
        assert_eq!(
            refused.rules,
            ["015.input-admission.safe-origin-kind.missing-safe-origin-kind"]
        );
        assert_eq!(refused.expected, super::refused("missing-safe-origin-kind"));
        let admitted = varied(origin, admits("y", json!({}), json!({ "z": 1 })), &pairs);
        assert_eq!(admitted.id, "015-admission-origin-admitted-y");
        assert_eq!(admitted.rules, pairs);
        assert_eq!(admitted.expected, super::admitted(json!({ "z": 1 })));
    }

    /// The capability value is one the constructed Capability Specification
    /// admits, with each bound these boundaries read at [`ROOMY`].
    #[test]
    fn the_capability_value_is_admitted_and_roomy() {
        let value = capability();
        assert!(
            crate::boundary::capability::admit(Some(&value), &constructed().capability).is_ok()
        );
        for namespace in [
            "inputBoundary",
            "snapshot",
            "evidenceMetadata",
            "localeData",
        ] {
            for bound in value["bootstrapOnly"][namespace]
                .as_object()
                .unwrap()
                .values()
            {
                assert_eq!(bound, ROOMY, "{namespace}");
            }
        }
        assert_eq!(
            value["policyComparable"]["configurationInput"]["maxProfileIdBytes"],
            ROOMY
        );
        assert_eq!(
            lowered(&value, "/bootstrapOnly/snapshot/maxNodes", 4)["bootstrapOnly"]["snapshot"]
                ["maxNodes"],
            "4"
        );
    }

    /// The pointer and value of each leaf `changed` holds other than `base`,
    /// two values of one shape.
    fn changed_leaves(base: &Value, changed: &Value, at: &str) -> Vec<(String, Value)> {
        match (base, changed) {
            (Value::Object(left), Value::Object(right)) => left
                .iter()
                .flat_map(|(name, value)| {
                    changed_leaves(value, &right[name], &format!("{at}/{name}"))
                })
                .collect(),
            (left, right) if left != right => vec![(at.to_owned(), right.clone())],
            _ => Vec::new(),
        }
    }

    /// Each capability variation below a minimum sets one bound exactly one
    /// under its mandatory minimum.
    #[test]
    fn each_below_minimum_variation_is_one_under_its_minimum() {
        let built = implementation_capability(&context());
        let minimums = CapabilityBound::inventory().map(|(bound, minimum)| {
            (
                format!("/{}", bound.to_string().replace('.', "/")),
                minimum.get(),
            )
        });
        let mut seen = 0;
        for more in &built.more {
            if let Expects::Refused((_, "below-bootstrap-minimum")) = more.expects {
                let leaves = changed_leaves(&capability(), &more.fixture["input"]["json"], "");
                let [(pointer, value)] = &leaves[..] else {
                    panic!("{} changes {leaves:?}", more.name);
                };
                let (_, minimum) = minimums.iter().find(|(at, _)| at == pointer).unwrap();
                assert_eq!(value, &json!((minimum - 1).to_string()), "{}", more.name);
                seen += 1;
            }
        }
        assert_eq!(seen, 2);
    }

    /// Each entry step case that lowers the locator bound sets it at the
    /// bytes of one of its locators, or one under them.
    #[test]
    fn each_lowered_locator_bound_sits_at_a_locator_or_one_under_it() {
        let (cases, _) = all().unwrap();
        let mut seen = 0;
        for case in cases.iter().filter(|case| case.kind == ENTRY_SET) {
            let bound = &case.fixture["capability"]["json"]["bootstrapOnly"]["evidenceMetadata"]
                ["maxLocatorBytes"];
            let Some(bound) = bound.as_str().filter(|bound| *bound != ROOMY) else {
                continue;
            };
            let bound = bound.parse::<usize>().unwrap();
            let entry = &case.fixture["entry"];
            let payloads = [
                &entry["configuration-file"]["input"]["locator"]["payload"],
                &entry["configuration-programmatic"]["input"]["locator"]["payload"],
                &entry["configuration-programmatic"]["input"]["callSite"]["locator"]["payload"],
            ];
            assert!(
                payloads
                    .iter()
                    .filter_map(|payload| payload.as_str())
                    .any(|payload| [bound, bound + 1].contains(&payload.len())),
                "{}",
                case.id
            );
            seen += 1;
        }
        assert_eq!(seen, 4);
    }

    /// The file entry's case under a refused capability holds an identity and
    /// a selector their boundaries refuse and a locator that is absence,
    /// which the refused capability leaves unevaluated.
    #[test]
    fn the_unevaluated_file_entry_holds_what_its_boundaries_refuse() {
        use crate::boundary::locator::{read_file_locator, LocatorCandidate, LocatorVariant};
        let constructed = constructed();
        let (cases, files) = all().unwrap();
        let bodies = files
            .iter()
            .map(|file| (file.path.clone(), file.bytes.clone()))
            .collect::<Bodies>();
        let fixture = &cases
            .iter()
            .find(|case| case.id == "015-admission-entry-file-refused-capability-unevaluated")
            .unwrap()
            .fixture;
        let reason = |kind: &str, input: &Value| {
            let fixture = json!({ "capability": { "json": capability() }, "input": input });
            admission::outcome(kind, &fixture, &bodies, &constructed)["failureReason"].clone()
        };
        let file = &fixture["entry"][SafeOriginKind::ConfigurationFile.id()]["input"];
        let pair = json!({
            "bytes": file["bytes"],
            "identity": file["identity"],
            "nonSecret": file["nonSecret"],
            "revision": file["revision"],
        });
        assert_eq!(
            reason("file-source-identity-revision", &pair),
            "unstable-source-identity"
        );
        let selector = &fixture["entry"][SafeOriginKind::ProfileSelectorCli.id()]["input"];
        assert_eq!(
            reason("external-profile-selector-binding", selector),
            "unsafe-host-inspection"
        );
        let locator = LocatorCandidate {
            variant: LocatorVariant::RelativePath,
            payload: file["locator"]["payload"].as_str().unwrap(),
            non_secret: true,
        };
        let bound = crate::input_limits::Bound::new(1 << 20).unwrap();
        assert!(read_file_locator(Some(locator), bound).is_none());
    }

    /// A Snapshot variation refused at the raw bounds holds its base's input
    /// under a lowered capability, and one the value rules refuse holds
    /// another input under the roomy capability.
    #[test]
    fn each_snapshot_variation_changes_what_its_row_checks() {
        let built = snapshot(&context());
        for more in &built.more {
            let Expects::Refused((check, _)) = more.expects else {
                continue;
            };
            let roomy = more.fixture["capability"]["json"] == capability();
            match check {
                "raw-bounds" => assert!(!roomy, "{}", more.name),
                "value-rules" => assert!(roomy, "{}", more.name),
                other => panic!("{other}"),
            }
        }
    }

    /// The other-slot variation spells, but for case and whitespace, the ID
    /// of a slot other than the file's.
    #[test]
    fn the_other_slot_variation_spells_another_slot_s_id() {
        let built = origin(&context());
        let other = built
            .more
            .iter()
            .find(|more| more.name == "other-slot")
            .unwrap();
        let spelled = other.fixture["candidate"]
            .as_str()
            .unwrap()
            .trim()
            .to_ascii_lowercase();
        assert!(SafeOriginKind::ALL
            .into_iter()
            .any(|kind| kind != SafeOriginKind::ConfigurationFile && kind.id() == spelled));
    }

    /// key-before-index submits its index edge before its key edge, so the
    /// boundary, not the fixture, puts the key first.
    #[test]
    fn key_before_index_submits_the_index_first() {
        let built = call_site(&context());
        let more = built
            .more
            .iter()
            .find(|more| more.name == "key-before-index")
            .unwrap();
        let paths = more.fixture["input"]["mappings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|mapping| mapping["path"].clone())
            .collect::<Vec<_>>();
        let at = |path: Value| paths.iter().position(|each| *each == path).unwrap();
        assert!(at(json!([{ "index": 0 }])) < at(json!([{ "key": "a" }])));
    }

    /// The canary a sidecar's unclassified locator holds is in its case's
    /// fixture and in no expected outcome, neither as given nor as the
    /// SHA-256 of its bytes.
    #[test]
    fn the_canary_is_in_no_expected_outcome() {
        let (cases, _) = all().unwrap();
        let hashed = hex(&intlify_shared_json::encoding::digest_bytes(
            CANARY.as_bytes(),
        ));
        let mut held = 0;
        for case in &cases {
            let expected = serde_json::to_string(&case.expected).unwrap();
            assert!(!expected.contains(CANARY), "{}", case.id);
            assert!(!expected.contains(&hashed), "{}", case.id);
            held += usize::from(
                serde_json::to_string(&case.fixture)
                    .unwrap()
                    .contains(CANARY),
            );
        }
        assert_eq!(held, 1);
    }

    /// Each admitted terminal marker stands at the first overrun of the node
    /// bound its fixture lowers to the nodes before it, and names it with
    /// that bound plus one; the envelope bound of the one that fills it is
    /// the Snapshot's bytes, and one less refuses it.
    #[test]
    fn each_terminal_marker_stands_at_its_first_overrun() {
        let more = terminal_markers(&capability());
        let bound = |fixture: &Value, name: &str| {
            fixture["capability"]["json"]["bootstrapOnly"]["snapshot"][name]
                .as_str()
                .unwrap()
                .parse::<u64>()
                .unwrap()
        };
        let witnesses = |node: &Value| -> Vec<u64> {
            let text = serde_json::to_string(node).unwrap();
            let mut found = Vec::new();
            for (at, _) in text.match_indices("\"witness\":\"") {
                let rest = &text[at + 11..];
                found.push(rest[..rest.find('"').unwrap()].parse().unwrap());
            }
            found
        };
        for (more, nodes) in more.iter().zip([3, 2, 2]) {
            assert_eq!(bound(&more.fixture, "maxNodes"), nodes, "{}", more.name);
            assert_eq!(
                witnesses(&more.fixture["input"]),
                [nodes + 1],
                "{}",
                more.name
            );
        }
        let filling = vector(
            SNAPSHOT_VECTORS,
            "snapshots",
            "terminal-marker-filling-the-envelope",
        );
        let length = filling["bytes"].as_str().unwrap().len() / 2;
        let length = u64::try_from(length).unwrap();
        assert_eq!(bound(&more[1].fixture, "maxEnvelopeCanonicalBytes"), length);
        assert_eq!(
            bound(&more[2].fixture, "maxEnvelopeCanonicalBytes"),
            length - 1
        );
        assert!(matches!(
            more[2].expects,
            Expects::Refused(("raw-bounds", _))
        ));
        // The submitted members are out of byte order, with zero as `-0`.
        let submitted = &more[0].fixture["input"]["snapshot"]["object"];
        let keys = submitted
            .as_array()
            .unwrap()
            .iter()
            .map(|pair| pair[0].as_str().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(keys, ["z", "b", "a"]);
        assert_eq!(submitted[2][1], json!({ "number": "-0" }));
    }

    /// The least capability sets every bound at its mandatory minimum, and
    /// the constructed Capability Specification admits it.
    #[test]
    fn the_least_capability_sets_every_bound_at_its_minimum() {
        let value = least();
        for (bound, minimum) in CapabilityBound::inventory() {
            let pointer = format!("/{}", bound.to_string().replace('.', "/"));
            assert_eq!(
                value.pointer(&pointer).unwrap(),
                &json!(minimum.get().to_string())
            );
        }
        assert!(
            crate::boundary::capability::admit(Some(&value), &constructed().capability).is_ok()
        );
        let mut below = value.clone();
        below["bootstrapOnly"]["snapshot"]["maxEnvelopeCanonicalBytes"] = json!("4095");
        assert!(
            crate::boundary::capability::admit(Some(&below), &constructed().capability).is_err()
        );
    }

    /// A vector's notation is written as a fixture's: a terminal marker's
    /// bound as `boundPath`, every other member as it is.
    #[test]
    fn a_vector_s_marker_names_its_bound_path() {
        let vector = json!({ "object": [["bound", { "marker": {
            "reason": "bootstrap-limit-exceeded",
            "bound": "bootstrapOnly.snapshot.maxNodes",
            "witness": "2",
        } }]] });
        assert_eq!(
            case_notation(&vector),
            json!({ "object": [["bound", { "marker": {
                "reason": "bootstrap-limit-exceeded",
                "boundPath": "bootstrapOnly.snapshot.maxNodes",
                "witness": "2",
            } }]] })
        );
        assert_eq!(
            nodes_marker(5)["marker"]["boundPath"],
            "bootstrapOnly.snapshot.maxNodes"
        );
        assert_eq!(nodes_marker(5)["marker"]["witness"], "5");
    }

    /// The two labels spell one character in two normalization forms, as
    /// different bytes.
    #[test]
    fn the_two_labels_differ_only_in_their_normalization_form() {
        let (composed, decomposed) = composed_and_decomposed();
        assert_eq!(composed.as_bytes(), [0xC3, 0xA9]);
        assert_eq!(decomposed.as_bytes(), [b'e', 0xCC, 0x81]);
    }

    /// The canonical `safe-uri` is a programmatic locator, and each of the
    /// other candidates, the entry's and the sidecar's alike, is absence on
    /// its own.
    #[test]
    fn each_non_canonical_uri_is_absence_on_its_own() {
        use crate::boundary::locator::{
            read_programmatic_locator, LocatorCandidate, LocatorVariant,
        };
        let read = |payload: &str| {
            let candidate = LocatorCandidate {
                variant: LocatorVariant::SafeUri,
                payload,
                non_secret: true,
            };
            read_programmatic_locator(
                Some(candidate),
                crate::input_limits::Bound::new(1 << 20).unwrap(),
            )
        };
        assert!(read(CANONICAL_URI).is_some());
        assert!(read("http://example.com/a/b").is_some());
        for (name, own, other) in NON_CANONICAL_URIS {
            assert!(read(own).is_none(), "{name}");
            assert!(read(other).is_none(), "{name}");
        }
    }
}
