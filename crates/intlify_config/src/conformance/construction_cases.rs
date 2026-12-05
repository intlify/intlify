// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The suite's Resolver Construction Cases: one that constructs from the
//! committed input, and one for each row of the construction-failure
//! precedence, refused with that row's reason; and beside them, variations,
//! each named by the case it varies and what it shows: more inputs a row
//! refuses, inputs at or past a construction-root bound, and other inputs
//! that construct.
//!
//! Each fixture is a complete five-component Resolver Construction Input Set,
//! changed only where its row looks, so that every row before it
//! holds. The few variations that break more than their row checks, to
//! show which one reason construction reports, are listed with why; the
//! generator writes no other case that does. A body the case does not
//! change is a reference to the
//! committed file below the suite root; one it changes is a file of its own
//! beside the fixture, or its bytes in lowercase hexadecimal when they are
//! not strict UTF-8 JSON. A failing case expects its row's
//! reason, and the construction-root bounds' row also the bound the input
//! exceeds. A constructing case expects the identity of the committed
//! construction vector, which an independent checker derives, so no case's
//! expectation is what the construction it checks computes.
//!
//! Each failing case traces, as its rule ID, the row's
//! `015.construction.<component>.<check>`; a constructing case traces
//! every row's, the positive case of each rule.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Map, Value};

use crate::construction::admission::{ConstructionBoundId, DRAFT_7};
use crate::construction::component::{file_digest, strict_json};
use crate::construction::failure::{self, Check, PrecedenceRow, PRECEDENCE};
use crate::construction::generate::{self, Artifact};
use crate::construction::registry::{self, RegistryRole};
use crate::construction::{authority_set, capability, profile};
use crate::model::CONFIGURATION_SCHEMA_VERSION;
use crate::resolver::evidence_source::hex;

use super::case::{ManifestKind, REVISION};
use super::index::SuiteFile;

/// The case that constructs from the committed input.
pub(crate) const CONSTRUCTED: &str = "015-construction-revision-0";

/// Where the manifests lie below the suite root.
const CASES: &str = "cases/construction";

/// Where the fixtures, and the bodies they keep in files, lie below the suite
/// root.
const FIXTURES: &str = "fixtures/construction";

/// The construction vectors, whose identity the constructing case expects.
const VECTORS: &[u8] =
    include_bytes!("../../conformance/construction/construction-vectors-v0.json");

/// The `schemaVersion` the committed set maps.
const MAPPED: &str = CONFIGURATION_SCHEMA_VERSION;

/// A `schemaVersion` the committed set does not map.
const UNMAPPED: &str = "1";

/// The registry members the cases change.
const ORIGINS: &str = "safe-origin-kind-registry";
const FINDINGS: &str = "finding-registry";

/// The construction root's value of `bound`, which the bounds' cases meet
/// or exceed by one.
fn limit(bound: ConstructionBoundId) -> usize {
    usize::try_from(bound.value().get()).expect("a construction bound fits in memory")
}

/// The cases this crate writes: their files, and the index entries that list
/// their manifests.
pub(crate) struct Cases {
    pub(crate) files: Vec<SuiteFile>,
    pub(crate) listing: Vec<Value>,
}

/// One of the five components, in the order of the input set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Schema,
    Specification,
    Set,
    Capability,
    Package,
}

impl Part {
    const ALL: [Self; 5] = [
        Self::Schema,
        Self::Specification,
        Self::Set,
        Self::Capability,
        Self::Package,
    ];

    /// The component's member of the fixture.
    const fn name(self) -> &'static str {
        match self {
            Self::Schema => "profileSpecificationSchema",
            Self::Specification => "profileSpecification",
            Self::Set => "configurationSchemaAuthoritySet",
            Self::Capability => "resolverCapabilitySpecification",
            Self::Package => "registryPackage",
        }
    }

    /// The name of the file a changed body of the component is kept in.
    const fn file(self) -> &'static str {
        match self {
            Self::Schema => "profile-specification-schema",
            Self::Specification => "profile-specification",
            Self::Set => "configuration-schema-authority-set",
            Self::Capability => "resolver-capability-specification",
            Self::Package => "registry-package",
        }
    }
}

/// One body of the input: the committed file at its path, or bytes the case
/// changed.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Body {
    Committed(String, Vec<u8>),
    Changed(Vec<u8>),
}

impl Body {
    fn bytes(&self) -> &[u8] {
        match self {
            Self::Committed(_, bytes) | Self::Changed(bytes) => bytes,
        }
    }
}

/// One component: its declared tuple, its body, and a container's members.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Component {
    tuple: Value,
    body: Body,
    members: Option<Vec<(String, Body)>>,
}

impl Component {
    /// A component declaring `identity`, `revision`, and the file digest of
    /// the committed `artifact`.
    fn committed(identity: &str, revision: &str, artifact: Artifact) -> Self {
        Self {
            tuple: json!({
                "identity": identity,
                "revision": revision,
                "digest": file_digest(&artifact.bytes).as_str(),
            }),
            body: Body::Committed(artifact.path.to_owned(), artifact.bytes),
            members: None,
        }
    }

    /// Declare the file digest of the body's bytes, as a component whose
    /// digest check holds does.
    fn declare(&mut self) {
        self.tuple["digest"] = json!(file_digest(self.body.bytes()).as_str());
    }

    /// Change the body's value and declare its new bytes.
    fn edit(&mut self, change: impl FnOnce(&mut Value)) {
        self.body = Body::Changed(edited(self.body.bytes(), change));
        self.declare();
    }

    /// A container's member.
    fn member(&mut self, key: &str) -> &mut Body {
        self.members
            .iter_mut()
            .flatten()
            .find(|(name, _)| name == key)
            .map(|(_, body)| body)
            .expect("the container has the member")
    }

    /// Change a container's record of a member and declare the container's
    /// new bytes.
    fn record(&mut self, key: &str, change: impl FnOnce(&mut Value)) {
        self.edit(|body| change(&mut body["members"][key]));
    }

    /// Give a container's member `bytes`, and record their file digest.
    fn replace(&mut self, key: &str, bytes: Vec<u8>) {
        let digest = file_digest(&bytes);
        *self.member(key) = Body::Changed(bytes);
        self.record(key, |record| record["digest"] = json!(digest.as_str()));
    }
}

/// The input of one case: each component, `None` when absent.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Input([Option<Component>; 5]);

impl Input {
    /// The committed input: every committed authority and member, each
    /// declared as construction admits it.
    fn committed() -> Result<Self, serde_json::Error> {
        let [profile_schema, profile, set, mapped, capability] =
            <[Artifact; 5]>::try_from(generate::authorities()?)
                .unwrap_or_else(|_| unreachable!("five authorities are written"));
        let [origin_schema, origins, check_schema, checks, finding_schema, findings, container] =
            <[Artifact; 7]>::try_from(generate::registries()?)
                .unwrap_or_else(|_| unreachable!("six members and the container are written"));
        let mut specification = Component::committed(profile::IDENTITY, profile::REVISION, profile);
        let semantic = generate::authority_pins()?.profile_specification_semantic;
        specification.tuple["semanticDigest"] = json!(semantic);
        let mut set = Component::committed(authority_set::IDENTITY, authority_set::REVISION, set);
        set.members = Some(vec![(
            CONFIGURATION_SCHEMA_VERSION.to_owned(),
            Body::Committed(mapped.path.to_owned(), mapped.bytes),
        )]);
        let mut package = Component::committed(registry::IDENTITY, registry::REVISION, container);
        let members = [
            origin_schema,
            check_schema,
            finding_schema,
            origins,
            checks,
            findings,
        ];
        package.members = Some(
            RegistryRole::ALL
                .into_iter()
                .zip(members)
                .map(|(role, member)| {
                    let body = Body::Committed(member.path.to_owned(), member.bytes);
                    (role.name().to_owned(), body)
                })
                .collect(),
        );
        Ok(Self([
            Some(Component::committed(
                profile::SCHEMA_IDENTITY,
                profile::REVISION,
                profile_schema,
            )),
            Some(specification),
            Some(set),
            Some(Component::committed(
                capability::IDENTITY,
                capability::REVISION,
                capability,
            )),
            Some(package),
        ]))
    }

    fn part(&mut self, part: Part) -> &mut Component {
        self.0[part as usize]
            .as_mut()
            .expect("the committed input has every component")
    }

    fn remove(&mut self, part: Part) {
        self.0[part as usize] = None;
    }

    /// What this input changes of `committed`: each component it changes, in
    /// the order of the input set, with the keys of the container members it
    /// changes.
    fn changes(&self, committed: &Self) -> Vec<(Part, BTreeSet<String>)> {
        Part::ALL
            .into_iter()
            .zip(self.0.iter().zip(&committed.0))
            .filter(|(_, (own, other))| own != other)
            .map(|(part, (own, other))| (part, changed_members(own.as_ref(), other.as_ref())))
            .collect()
    }
}

/// The keys of the members `own` changes of `other`, two states of one
/// component: each member whose bytes, or whose record in the container's
/// body, differ, or that only one of them has.
fn changed_members(own: Option<&Component>, other: Option<&Component>) -> BTreeSet<String> {
    let (own_bodies, other_bodies) = (member_bodies(own), member_bodies(other));
    let (own_records, other_records) = (member_records(own), member_records(other));
    own_bodies
        .keys()
        .copied()
        .chain(other_bodies.keys().copied())
        .chain(own_records.keys().map(String::as_str))
        .chain(other_records.keys().map(String::as_str))
        .filter(|key| {
            own_bodies.get(key) != other_bodies.get(key)
                || own_records.get(*key) != other_records.get(*key)
        })
        .map(str::to_owned)
        .collect()
}

/// A container's member bodies by key, none for another component.
fn member_bodies(component: Option<&Component>) -> BTreeMap<&str, &Body> {
    component
        .and_then(|component| component.members.as_ref())
        .into_iter()
        .flatten()
        .map(|(key, body)| (key.as_str(), body))
        .collect()
}

/// The records a container's body holds for its members, none for a body
/// that is no JSON object with members.
fn member_records(component: Option<&Component>) -> Map<String, Value> {
    component
        .and_then(|component| strict_json(component.body.bytes()))
        .and_then(|body| body.get("members").and_then(Value::as_object).cloned())
        .unwrap_or_default()
}

/// The component of the input set a row checks, `None` for a row that checks
/// the whole input.
const fn checked_part(component: failure::Component) -> Option<Part> {
    use failure::Component as C;
    match component {
        C::All => None,
        C::ProfileSpecificationSchema => Some(Part::Schema),
        C::ProfileSpecification => Some(Part::Specification),
        C::ConfigurationSchemaAuthoritySet | C::ConfigurationSchemaMember => Some(Part::Set),
        C::ResolverCapabilitySpecification => Some(Part::Capability),
        C::RegistryPackage | C::RegistryMember => Some(Part::Package),
    }
}

/// Whether a case that `row` refuses, with `changes` of the committed input,
/// changes only what the row checks: one component, the row's own unless the
/// row checks the whole input, and at a row of a container's members, one
/// member.
fn changes_only(row: PrecedenceRow, changes: &[(Part, BTreeSet<String>)]) -> bool {
    let [(part, members)] = changes else {
        return false;
    };
    let member_row = matches!(
        row.component,
        failure::Component::ConfigurationSchemaMember | failure::Component::RegistryMember
    );
    checked_part(row.component).is_none_or(|own| own == *part)
        && (!member_row || members.len() == 1)
}

/// Hold the refused case `id` to its row: it changes only what `row` checks
/// exactly when `several`, the reason it breaks more, is absent.
///
/// # Panics
///
/// Panics when it does not, so the generator writes no case that breaks more
/// than its row checks without saying why, and gives no reason for one that
/// does not.
fn defects(
    id: &str,
    row: PrecedenceRow,
    changes: &[(Part, BTreeSet<String>)],
    several: Option<&str>,
) {
    let only = changes_only(row, changes);
    assert!(
        only != several.is_some(),
        "{id} changes {} than its row checks, but {}",
        if only { "no more" } else { "more" },
        several.map_or_else(|| "says no reason".to_owned(), |why| format!("says {why}")),
    );
}

/// `bytes` read as JSON, changed, and written again.
fn edited(bytes: &[u8], change: impl FnOnce(&mut Value)) -> Vec<u8> {
    let mut value = strict_json(bytes).expect("a committed body is strict JSON");
    change(&mut value);
    generate::write(&value).expect("a JSON value serializes")
}

/// A digest that is no body's this input has.
fn other() -> Value {
    json!(file_digest(b"other").as_str())
}

/// A Draft 7 schema that the Draft 7 meta-schema refuses.
fn invalid_schema() -> Vec<u8> {
    generate::write(&json!({ "$schema": DRAFT_7, "type": 5 })).expect("a JSON value serializes")
}

/// Bytes that are no JSON value.
const NOT_JSON: &[u8] = b"{";

/// For each row of the construction-failure precedence, in order, the change
/// of the committed input that the row refuses and no row before it does.
#[rustfmt::skip]
fn changes() -> [fn(&mut Input); 43] {
    use Part::{Capability, Package, Schema, Set, Specification};
    [
        // 1: an array nested past the construction root's depth.
        |input| {
            let levels = limit(ConstructionBoundId::InputMaxDepth) + 1;
            let open = "[".repeat(levels);
            let close = "]".repeat(levels);
            let schema = input.part(Schema);
            schema.body = Body::Changed(format!("{open}{close}\n").into_bytes());
            schema.declare();
        },
        // 2-7: the Profile Specification Schema.
        |input| input.remove(Schema),
        |input| input.part(Schema).body = Body::Changed(NOT_JSON.to_vec()),
        |input| input.part(Schema).tuple["identity"] = json!("intlify-other"),
        |input| input.part(Schema).tuple["revision"] = json!("1"),
        |input| input.part(Schema).tuple["digest"] = other(),
        |input| {
            let schema = input.part(Schema);
            schema.body = Body::Changed(invalid_schema());
            schema.declare();
        },
        // 8-14: the Profile Specification.
        |input| input.remove(Specification),
        |input| input.part(Specification).body = Body::Changed(NOT_JSON.to_vec()),
        |input| input.part(Specification).tuple["identity"] = json!("intlify-other"),
        |input| input.part(Specification).tuple["revision"] = json!("1"),
        |input| input.part(Specification).tuple["digest"] = other(),
        |input| {
            let specification = input.part(Specification);
            specification.edit(|body| *body = json!({}));
            let semantic = profile::semantic_digest(&json!({})).expect("{} has no number");
            specification.tuple["semanticDigest"] = json!(semantic.as_str());
        },
        |input| input.part(Specification).tuple["semanticDigest"] = other(),
        // 15-19: the Configuration Schema Authority Set.
        |input| input.remove(Set),
        |input| input.part(Set).body = Body::Changed(NOT_JSON.to_vec()),
        |input| input.part(Set).tuple["identity"] = json!("intlify-other"),
        |input| input.part(Set).tuple["revision"] = json!("1"),
        |input| input.part(Set).tuple["digest"] = other(),
        // 20-24: the configuration schema it maps.
        |input| input.part(Set).record(MAPPED, |record| record["identity"] = json!("intlify-other")),
        |input| input.part(Set).record(MAPPED, |record| record["revision"] = json!("1")),
        |input| input.part(Set).record(MAPPED, |record| {
            record["dialect"] = json!("https://json-schema.org/draft/2020-12/schema");
        }),
        |input| input.part(Set).record(MAPPED, |record| record["digest"] = other()),
        |input| input.part(Set).replace(MAPPED, invalid_schema()),
        // 25-30: the Resolver Capability Specification.
        |input| input.remove(Capability),
        |input| input.part(Capability).body = Body::Changed(NOT_JSON.to_vec()),
        |input| input.part(Capability).tuple["identity"] = json!("intlify-other"),
        |input| input.part(Capability).tuple["revision"] = json!("1"),
        |input| input.part(Capability).tuple["digest"] = other(),
        |input| input.part(Capability).edit(|body| *body = json!({})),
        // 31-35: the Registry Package.
        |input| input.remove(Package),
        |input| input.part(Package).body = Body::Changed(NOT_JSON.to_vec()),
        |input| input.part(Package).tuple["identity"] = json!("intlify-other"),
        |input| input.part(Package).tuple["revision"] = json!("1"),
        |input| input.part(Package).tuple["digest"] = other(),
        // 36-40: a member of the Registry Package.
        |input| {
            if let Some(members) = &mut input.part(Package).members {
                members.retain(|(role, _)| role != FINDINGS);
            }
        },
        |input| input.part(Package).record(FINDINGS, |record| record["identity"] = json!("intlify-other")),
        |input| input.part(Package).record(FINDINGS, |record| record["revision"] = json!("1")),
        |input| input.part(Package).record(FINDINGS, |record| record["digest"] = other()),
        |input| input.part(Package).replace(ORIGINS, generate::write(&json!({})).expect("a JSON value serializes")),
        // 41: an ID the Safe Origin Kind Registry repeats.
        |input| {
            let package = input.part(Package);
            let origins = edited(package.member(ORIGINS).bytes(), |registry| {
                registry["rows"][1]["id"] = json!("configuration-file");
            });
            package.replace(ORIGINS, origins);
        },
        // 42: a set that belongs to another Profile Specification.
        |input| input.part(Set).edit(|set| set["profileSpecification"]["semanticDigest"] = other()),
        // 43: a Registry Package the resolver was not compiled from.
        |input| {
            let package = input.part(Package);
            let body = strict_json(package.body.bytes()).expect("a committed body is strict JSON");
            package.body = Body::Changed(serde_json::to_vec(&body).expect("a JSON value serializes"));
            package.declare();
        },
    ]
}

/// Where a variation lands: refused by a row, with the bound its input
/// exceeds at the bounds' row, or constructing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lands {
    Refused(PrecedenceRow, Option<ConstructionBoundId>),
    Constructs,
}

/// How a case's fixture writes its objects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Layout {
    /// Each object's members in the order the generator builds them.
    Built,
    /// Each object's members in reverse order, at every depth.
    Reversed,
}

/// A case beside the rows' own: the name its ID ends with, where it lands,
/// its change of the committed input, how its fixture is written, and, for
/// one that breaks more than its row checks, why.
struct Variation {
    name: &'static str,
    lands: Lands,
    change: fn(&mut Input),
    layout: Layout,
    several: Option<&'static str>,
}

/// The row of the precedence that checks `check` on `component`.
fn row(component: failure::Component, check: Check) -> PrecedenceRow {
    PRECEDENCE
        .into_iter()
        .find(|row| row.component == component && row.check == check)
        .expect("the precedence has the row")
}

/// Why the cases that show which of several defects construction reports
/// break more than their row checks.
const SEVERAL_COMPONENTS: &str =
    "two components are invalid, to show that only the first row's reason is reported";
const SEVERAL_MAPPED: &str = "two mapped schemas are invalid, the first at its last row and the \
                              second at its first, to show that each is checked through its rows \
                              in schemaVersion order";
const SEVERAL_MEMBERS: &str = "two registry members are invalid, the first at its last row and \
                               the second at its first, to show that each is checked through its \
                               rows in role order";
const REVERSED: &str = "it is its base's input with every object of its fixture in reverse \
                        order, to show that no order of members selects another reason";

/// Every variation: inputs that break more than their row checks, more
/// inputs a row refuses, and inputs at or past a construction-root bound.
fn variations() -> Vec<Variation> {
    let mut variations = several_variations();
    variations.extend(refused_variations());
    variations.extend(bound_variations());
    variations
}

/// Refused by the row that checks `check` on `component`.
fn refused_by(component: failure::Component, check: Check) -> Lands {
    Lands::Refused(row(component, check), None)
}

/// Refused by the bounds' row for `bound`.
fn exceeding(bound: ConstructionBoundId) -> Lands {
    Lands::Refused(
        row(failure::Component::All, Check::ConstructionBounds),
        Some(bound),
    )
}

/// A variation that changes only what its row checks, or constructs.
const fn one(name: &'static str, lands: Lands, change: fn(&mut Input)) -> Variation {
    Variation {
        name,
        lands,
        change,
        layout: Layout::Built,
        several: None,
    }
}

/// The variations that break more than their row checks, each with why: two
/// invalid components, two invalid mapped schemas, and two invalid registry
/// members, the last two also with their fixtures in reverse order.
fn several_variations() -> Vec<Variation> {
    use failure::Component as C;
    let several = |name, lands, change, layout, why| Variation {
        name,
        lands,
        change,
        layout,
        several: Some(why),
    };
    let member_order = refused_by(C::ConfigurationSchemaMember, Check::MetaSchema);
    let role_order = refused_by(C::RegistryMember, Check::MemberSchema);
    vec![
        several(
            "several-invalid-components",
            refused_by(C::ProfileSpecificationSchema, Check::Presence),
            several_invalid,
            Layout::Built,
            SEVERAL_COMPONENTS,
        ),
        several(
            "member-order",
            member_order,
            member_order_change,
            Layout::Built,
            SEVERAL_MAPPED,
        ),
        several(
            "member-order-reversed",
            member_order,
            member_order_change,
            Layout::Reversed,
            REVERSED,
        ),
        several(
            "role-order",
            role_order,
            role_order_change,
            Layout::Built,
            SEVERAL_MEMBERS,
        ),
        several(
            "role-order-reversed",
            role_order,
            role_order_change,
            Layout::Reversed,
            REVERSED,
        ),
    ]
}

/// More inputs a row refuses: the set's envelope, the cross-authority rules,
/// the registry cross-references, and the implemented authority after every
/// other row holds; and a Profile Specification in other bytes, which
/// constructs.
fn refused_variations() -> Vec<Variation> {
    use failure::Component as C;
    let rules = refused_by(C::All, Check::CrossAuthorityRules);
    let implemented = refused_by(C::All, Check::ImplementedAuthority);
    vec![
        one(
            "profile-specification-respelled",
            Lands::Constructs,
            respelled,
        ),
        one(
            "mapping-association",
            refused_by(C::ConfigurationSchemaAuthoritySet, Check::Envelope),
            |input| {
                input.part(Part::Set).edit(|set| {
                    let association = set["profileSpecification"].clone();
                    set["members"][MAPPED]["profileSpecification"] = association;
                });
            },
        ),
        one("association-identity", rules, |input| {
            input.part(Part::Set).edit(|set| {
                set["profileSpecification"]["identity"] = json!("intlify-other");
            });
        }),
        one("association-revision", rules, |input| {
            input
                .part(Part::Set)
                .edit(|set| set["profileSpecification"]["revision"] = json!("1"));
        }),
        one(
            "duplicate-rank",
            refused_by(C::RegistryPackage, Check::CrossReferences),
            |input| {
                let package = input.part(Part::Package);
                let origins = edited(package.member(ORIGINS).bytes(), |registry| {
                    registry["rows"][1]["rank"] = registry["rows"][0]["rank"].clone();
                });
                package.replace(ORIGINS, origins);
            },
        ),
        one("two-schema-versions", implemented, |input| mapped(input, 2)),
        one("schema-names-other-specification", implemented, |input| {
            mapped_schema(input, |schema| {
                schema["profileSpecification"] = json!({
                    "identity": "intlify-other",
                    "revision": "1",
                    "semanticDigest": other(),
                });
            });
        }),
        one("schema-section-added", implemented, |input| {
            mapped_schema(input, |schema| {
                schema["properties"]["formatter"] = json!({ "type": "object" });
            });
        }),
    ]
}

/// Inputs at a construction-root bound, which pass it, and one past it,
/// which it refuses: a schema's depth, the mapped schemas, and one string.
fn bound_variations() -> Vec<Variation> {
    use ConstructionBoundId as B;
    let implemented = refused_by(failure::Component::All, Check::ImplementedAuthority);
    vec![
        one("input-depth-at-bound", implemented, depth_at_bound),
        one("configuration-schemas-at-bound", implemented, |input| {
            mapped(input, limit(B::SchemaMaxConfigurationSchemas));
        }),
        one(
            "configuration-schemas-exceeded",
            exceeding(B::SchemaMaxConfigurationSchemas),
            |input| mapped(input, limit(B::SchemaMaxConfigurationSchemas) + 1),
        ),
        one("single-string-at-bound", Lands::Constructs, |input| {
            unmapped_string(input, limit(B::InputMaxSingleStringBytes));
        }),
        one(
            "single-string-exceeded",
            exceeding(B::InputMaxSingleStringBytes),
            |input| unmapped_string(input, limit(B::InputMaxSingleStringBytes) + 1),
        ),
    ]
}

/// No Profile Specification Schema, and a Resolver Capability Specification
/// declared under another identity, which a later row refuses.
fn several_invalid(input: &mut Input) {
    input.remove(Part::Schema);
    input.part(Part::Capability).tuple["identity"] = json!("intlify-other");
}

/// Two mapped schemas: `"0"`, whose bytes are no JSON value, refused at its
/// last row, and `"1"`, the committed schema under another identity, which
/// its first row would refuse.
fn member_order_change(input: &mut Input) {
    let set = input.part(Part::Set);
    let schema = set.member(MAPPED).clone();
    let digest = json!(file_digest(schema.bytes()).as_str());
    set.replace(MAPPED, NOT_JSON.to_vec());
    set.edit(|body| {
        let mut record = body["members"][MAPPED].clone();
        record["identity"] = json!("intlify-other");
        record["digest"] = digest;
        body["members"][UNMAPPED] = record;
    });
    set.members
        .get_or_insert_with(Vec::new)
        .push((UNMAPPED.to_owned(), schema));
}

/// Two registry members: the first role's, a schema without `$schema`,
/// refused at its last row, and the second role's, whose bytes are absent,
/// which its first row would refuse.
fn role_order_change(input: &mut Input) {
    let [first, second, ..] = RegistryRole::ALL;
    let package = input.part(Part::Package);
    let schema = generate::write(&json!({ "type": "object" })).expect("a JSON value serializes");
    package.replace(first.name(), schema);
    if let Some(members) = &mut package.members {
        members.retain(|(role, _)| role != second.name());
    }
}

/// The Profile Specification in other bytes, every object's members reversed
/// and no whitespace, declared with their file digest beside the committed
/// semantic digest.
fn respelled(input: &mut Input) {
    let specification = input.part(Part::Specification);
    let body = strict_json(specification.body.bytes()).expect("a committed body is strict JSON");
    let bytes = serde_json::to_vec(&reversed(&body)).expect("a JSON value serializes");
    specification.body = Body::Changed(bytes);
    specification.declare();
}

/// The Profile Specification Schema as deep as the construction root allows:
/// the committed schema with arrays nested in its `examples` down to the
/// last level.
fn depth_at_bound(input: &mut Input) {
    let levels = limit(ConstructionBoundId::InputMaxDepth) - 1;
    input
        .part(Part::Schema)
        .edit(|schema| schema["examples"] = nested(levels));
}

/// `levels` arrays, each the only element of the one around it.
fn nested(levels: usize) -> Value {
    (1..levels).fold(json!([]), |inner, _| json!([inner]))
}

/// The set mapping `count` `schemaVersion`s, in ascending unsigned UTF-8
/// order, each to the committed configuration schema under its committed
/// record.
fn mapped(input: &mut Input, count: usize) {
    let set = input.part(Part::Set);
    let schema = set.member(MAPPED).clone();
    let mut versions = (0..count)
        .map(|version| version.to_string())
        .collect::<Vec<_>>();
    versions.sort();
    set.edit(|body| {
        let record = body["members"][MAPPED].clone();
        body["members"] = versions
            .iter()
            .map(|version| (version.clone(), record.clone()))
            .collect::<Map<_, _>>()
            .into();
    });
    set.members = Some(
        versions
            .into_iter()
            .map(|version| (version, schema.clone()))
            .collect(),
    );
}

/// The schema mapped to `"0"` after `change`, declared in its set.
fn mapped_schema(input: &mut Input, change: impl FnOnce(&mut Value)) {
    let set = input.part(Part::Set);
    let schema = edited(set.member(MAPPED).bytes(), change);
    set.replace(MAPPED, schema);
}

/// Bytes beside the set for a `schemaVersion` it does not map: one string of
/// `length` bytes, which the construction-root bounds count and no later row
/// reads.
fn unmapped_string(input: &mut Input, length: usize) {
    let bytes = generate::write(&json!("a".repeat(length))).expect("a JSON value serializes");
    input
        .part(Part::Set)
        .members
        .get_or_insert_with(Vec::new)
        .push((UNMAPPED.to_owned(), Body::Changed(bytes)));
}

/// `value` with every object's members in reverse order, at every depth.
fn reversed(value: &Value) -> Value {
    match value {
        Value::Object(members) => Value::Object(
            members
                .iter()
                .rev()
                .map(|(key, member)| (key.clone(), reversed(member)))
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.iter().map(reversed).collect()),
        other => other.clone(),
    }
}

/// A row's component and check, as the construction-admission body spells
/// them.
fn spelled(row: PrecedenceRow) -> Result<(String, String), serde_json::Error> {
    let row = serde_json::to_value(row)?;
    let text = |name: &str| row[name].as_str().unwrap_or_default().to_owned();
    Ok((text("component"), text("check")))
}

/// A row's construction rule ID.
pub(super) fn rule(row: PrecedenceRow) -> Result<String, serde_json::Error> {
    let (component, check) = spelled(row)?;
    Ok(format!("015.construction.{component}.{check}"))
}

/// The ID of the case for a row: `015-construction-`, the component in
/// kebab-case, unless the row checks the whole input, and the check, a
/// presence check named for what it refuses.
fn case_id(row: PrecedenceRow) -> Result<String, serde_json::Error> {
    let (component, check) = spelled(row)?;
    let check = match check.as_str() {
        "presence" => "missing",
        "construction-bounds" => "bounds",
        other => other,
    }
    .to_owned();
    if component == "all" {
        return Ok(format!("015-construction-{check}"));
    }
    let mut kebab = String::new();
    for character in component.chars() {
        if character.is_ascii_uppercase() {
            kebab.push('-');
        }
        kebab.push(character.to_ascii_lowercase());
    }
    Ok(format!("015-construction-{kebab}-{check}"))
}

/// What a case expects of a row: no identity and the row's reason, and at
/// the bounds' row, `bound`, the bound its input exceeds.
fn refused(row: PrecedenceRow, bound: Option<ConstructionBoundId>) -> Value {
    let mut expected = Map::new();
    expected.insert("constructed".into(), json!(false));
    expected.insert("resolverConstructionIdentity".into(), Value::Null);
    expected.insert("failureReason".into(), json!(row.reason));
    if let Some(bound) = bound {
        expected.insert("failureDetails".into(), json!({ "boundId": bound }));
    }
    expected.insert("resolverInvoked".into(), json!(false));
    Value::Object(expected)
}

/// The committed construction vector's identity, which an independent
/// checker derives: what the constructing case expects, and the identity
/// every input admission case names with it.
pub(crate) fn identity() -> Result<String, serde_json::Error> {
    let vectors: Value = serde_json::from_slice(VECTORS)?;
    Ok(vectors["constructionIdentity"]["text"]
        .as_str()
        .expect("the construction vector presents its identity")
        .to_owned())
}

/// What the constructing case expects: the committed construction vector's
/// identity.
fn constructed() -> Result<Value, serde_json::Error> {
    Ok(json!({
        "constructed": true,
        "resolverConstructionIdentity": identity()?,
        "resolverInvoked": false,
    }))
}

/// A body as a raw input of case `id`'s fixture, a changed one that is
/// strict UTF-8 JSON kept in a file named `name` beside the fixture.
fn raw(id: &str, name: &str, body: &Body, files: &mut Vec<SuiteFile>) -> Value {
    let reference =
        |path: &str, bytes: &[u8]| json!({ "path": path, "digest": file_digest(bytes).as_str() });
    match body {
        Body::Committed(path, bytes) => reference(path, bytes),
        Body::Changed(bytes) if strict_json(bytes).is_some() => {
            let path = format!("{FIXTURES}/{id}/{name}.json");
            let value = reference(&path, bytes);
            files.push(SuiteFile {
                path,
                bytes: bytes.clone(),
            });
            value
        }
        Body::Changed(bytes) => json!({ "bytes": hex(bytes) }),
    }
}

/// Case `id`'s fixture of `input`, written in `layout`, and the files of the
/// bodies it changed.
fn fixture(id: &str, input: &Input, layout: Layout, files: &mut Vec<SuiteFile>) -> Value {
    let mut fixture = Map::new();
    for (part, component) in Part::ALL.into_iter().zip(&input.0) {
        let Some(component) = component else {
            continue;
        };
        let mut value = Map::new();
        value.insert("tuple".into(), json!({ "json": component.tuple }));
        value.insert("bytes".into(), raw(id, part.file(), &component.body, files));
        if let Some(members) = &component.members {
            let members = members
                .iter()
                .map(|(key, body)| {
                    let name = format!("{}.{key}", part.file());
                    (key.clone(), raw(id, &name, body, files))
                })
                .collect::<Map<_, _>>();
            value.insert("members".into(), Value::Object(members));
        }
        fixture.insert(part.name().into(), Value::Object(value));
    }
    let fixture = Value::Object(fixture);
    match layout {
        Layout::Built => fixture,
        Layout::Reversed => reversed(&fixture),
    }
}

/// One case before it is written: its ID, input, expected outcome, the
/// rules it traces, and how its fixture is written.
struct Case {
    id: String,
    input: Input,
    expected: Value,
    rules: Vec<String>,
    layout: Layout,
}

/// Every row's rule, which a constructing case traces.
fn every_rule() -> Result<Vec<String>, serde_json::Error> {
    PRECEDENCE.into_iter().map(rule).collect()
}

/// Every case: the constructing one, one for each row, and the variations.
fn all() -> Result<Vec<Case>, serde_json::Error> {
    let committed = Input::committed()?;
    let mut cases = vec![Case {
        id: CONSTRUCTED.to_owned(),
        input: committed.clone(),
        expected: constructed()?,
        rules: every_rule()?,
        layout: Layout::Built,
    }];
    for (row, change) in PRECEDENCE.into_iter().zip(changes()) {
        let mut input = committed.clone();
        change(&mut input);
        let id = case_id(row)?;
        defects(&id, row, &input.changes(&committed), None);
        let bound =
            (row.check == Check::ConstructionBounds).then_some(ConstructionBoundId::InputMaxDepth);
        cases.push(Case {
            id,
            input,
            expected: refused(row, bound),
            rules: vec![rule(row)?],
            layout: Layout::Built,
        });
    }
    for variation in variations() {
        cases.push(varied(&variation, &committed)?);
    }
    cases.sort_by(|left, right| left.id.cmp(&right.id));
    Ok(cases)
}

/// The case of `variation`, whose ID is the ID of the case it varies and its
/// name: the committed input after its change, which a refused one changes
/// only where its row looks unless it says why not.
fn varied(variation: &Variation, committed: &Input) -> Result<Case, serde_json::Error> {
    let mut input = committed.clone();
    (variation.change)(&mut input);
    let layout = variation.layout;
    match variation.lands {
        Lands::Refused(row, bound) => {
            let id = format!("{}-{}", case_id(row)?, variation.name);
            defects(&id, row, &input.changes(committed), variation.several);
            Ok(Case {
                id,
                input,
                expected: refused(row, bound),
                rules: vec![rule(row)?],
                layout,
            })
        }
        Lands::Constructs => Ok(Case {
            id: format!("{CONSTRUCTED}-{}", variation.name),
            input,
            expected: constructed()?,
            rules: every_rule()?,
            layout,
        }),
    }
}

/// The suite's construction cases, in ascending unsigned byte order of their
/// IDs: each manifest, fixture, and changed body kept in a file, and the
/// index entry of each manifest.
///
/// # Errors
///
/// Returns the serialization failure of a value, which their values rule
/// out.
pub(crate) fn cases() -> Result<Cases, serde_json::Error> {
    let mut files = Vec::new();
    let mut listing = Vec::new();
    for case in all()? {
        let fixture = generate::write(&fixture(&case.id, &case.input, case.layout, &mut files))?;
        let fixture_path = format!("{FIXTURES}/{}.json", case.id);
        let manifest = generate::write(&json!({
            "suiteRevision": REVISION,
            "manifestKind": ManifestKind::ResolverConstruction.name(),
            "id": case.id,
            "constructionInputFixture": {
                "path": fixture_path,
                "digest": file_digest(&fixture).as_str(),
            },
            "expected": case.expected,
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
    Ok(Cases { files, listing })
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::conformance::construction;
    use crate::conformance::fixture::Bodies;
    use crate::construction::bounds;
    use crate::construction::flow::construct;
    use crate::construction::root::ConstructionRoot;

    /// The committed file at `path` below the suite root.
    fn committed_file(path: &str) -> Option<Vec<u8>> {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("conformance");
        std::fs::read(root.join(path)).ok()
    }

    #[test]
    fn the_committed_cases_are_the_ones_this_crate_writes() {
        let cases = &crate::conformance::index::written::cases().construction;
        for file in &cases.files {
            assert_eq!(
                committed_file(&file.path).as_deref(),
                Some(file.bytes.as_slice()),
                "{} is stale; regenerate it with the generate_conformance_suite example",
                file.path
            );
        }
        assert_eq!(cases.listing.len(), 1 + 43 + 18);
    }

    /// The bodies a case's input has, by the paths its fixture references.
    fn bodies(input: &Input, files: &[SuiteFile]) -> Bodies {
        let mut bodies = files
            .iter()
            .map(|file| (file.path.clone(), file.bytes.clone()))
            .collect::<Bodies>();
        for component in input.0.iter().flatten() {
            let members = component.members.iter().flatten().map(|(_, body)| body);
            for body in std::iter::once(&component.body).chain(members) {
                if let Body::Committed(path, bytes) = body {
                    bodies.insert(path.clone(), bytes.clone());
                }
            }
        }
        bodies
    }

    /// The input a case's fixture materializes, as the runner reads it.
    fn materialized(case: &Case) -> crate::construction::flow::ConstructionInput {
        let mut files = Vec::new();
        let fixture = fixture(&case.id, &case.input, case.layout, &mut files);
        construction::input(&fixture, &bodies(&case.input, &files))
    }

    /// Each failing case's input is refused by exactly its row, each row
    /// refuses at least one case, and each constructing case's input
    /// constructs: a reason two rows share cannot hide a case that fails
    /// before its row.
    #[test]
    fn each_case_is_refused_by_its_own_row() {
        let root = ConstructionRoot::built_in().unwrap();
        let mut rows = BTreeSet::new();
        for case in all().unwrap() {
            let input = materialized(&case);
            assert_eq!(construction::outcome(&input), case.expected, "{}", case.id);
            let Err(refusal) = construct(root, &input) else {
                assert_eq!(case.rules, every_rule().unwrap(), "{}", case.id);
                assert_eq!(
                    case.rules,
                    PRECEDENCE.map(|row| rule(row).unwrap()),
                    "{}",
                    case.id
                );
                continue;
            };
            let row = PRECEDENCE[refusal.number() - 1];
            assert_eq!(case.rules, [rule(row).unwrap()], "{}", case.id);
            rows.insert(refusal.number());
        }
        assert_eq!(rows.len(), PRECEDENCE.len());
    }

    /// The constructing case expects the committed vector's identity, which
    /// is the one construction derives.
    #[test]
    fn the_constructing_case_expects_the_vector_s_identity() {
        let expected = constructed().unwrap();
        let text = expected["resolverConstructionIdentity"].as_str().unwrap();
        assert!(text.starts_with("rci0_"));
        let input = crate::construction::flow::testing::committed();
        assert_eq!(construction::outcome(&input), expected);
    }

    /// The IDs are unique, in the case-ID grammar, and name their rows; a
    /// variation's is the ID of the case it varies, then its name.
    #[test]
    fn the_ids_name_their_rows() {
        let ids = PRECEDENCE
            .into_iter()
            .map(|row| case_id(row).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(ids[0], "015-construction-bounds");
        assert_eq!(
            ids[1],
            "015-construction-profile-specification-schema-missing"
        );
        assert_eq!(ids[38], "015-construction-registry-member-file-digest");
        assert_eq!(ids[42], "015-construction-implemented-authority");
        let committed = Input::committed().unwrap();
        let mut every = ids.clone();
        every.push(CONSTRUCTED.to_owned());
        for variation in variations() {
            let id = varied(&variation, &committed).unwrap().id;
            let base = match variation.lands {
                Lands::Refused(row, _) => case_id(row).unwrap(),
                Lands::Constructs => CONSTRUCTED.to_owned(),
            };
            assert_eq!(id, format!("{base}-{}", variation.name));
            every.push(id);
        }
        assert_eq!(every.iter().collect::<BTreeSet<_>>().len(), every.len());
        // `015-` and lowercase kebab-case, as the Case Schema's grammar has it.
        assert!(every.iter().all(|id| {
            id.starts_with("015-")
                && id.split('-').all(|word| {
                    !word.is_empty()
                        && word.chars().all(|character| {
                            character.is_ascii_lowercase() || character.is_ascii_digit()
                        })
                })
        }));
        assert!(!ids.contains(&CONSTRUCTED.to_owned()));
    }

    /// What an input changes is counted by component and, for a container,
    /// by member: a member whose bytes or record change, which is added, or
    /// which is removed.
    #[test]
    fn a_change_is_counted_by_component_and_member() {
        let committed = Input::committed().unwrap();
        let changes = |change: fn(&mut Input)| {
            let mut input = committed.clone();
            change(&mut input);
            input.changes(&committed)
        };
        let keys = |keys: &[&str]| {
            keys.iter()
                .map(|&key| key.to_owned())
                .collect::<BTreeSet<_>>()
        };
        assert_eq!(changes(|_| {}), []);
        assert_eq!(
            changes(|input| input.remove(Part::Schema)),
            [(Part::Schema, keys(&[]))]
        );
        assert_eq!(
            changes(several_invalid),
            [(Part::Schema, keys(&[])), (Part::Capability, keys(&[]))]
        );
        assert_eq!(
            changes(|input| input.part(Part::Set).record(MAPPED, |record| {
                record["revision"] = json!("1");
            })),
            [(Part::Set, keys(&[MAPPED]))]
        );
        assert_eq!(
            changes(|input| input.part(Part::Set).replace(MAPPED, NOT_JSON.to_vec())),
            [(Part::Set, keys(&[MAPPED]))]
        );
        assert_eq!(
            changes(|input| unmapped_string(input, 1)),
            [(Part::Set, keys(&[UNMAPPED]))]
        );
        assert_eq!(
            changes(member_order_change),
            [(Part::Set, keys(&[MAPPED, UNMAPPED]))]
        );
        assert_eq!(
            changes(|input| {
                if let Some(members) = &mut input.part(Part::Package).members {
                    members.retain(|(role, _)| role != FINDINGS);
                }
            }),
            [(Part::Package, keys(&[FINDINGS]))]
        );
        let [first, second, ..] = RegistryRole::ALL.map(RegistryRole::name);
        assert_eq!(
            changes(role_order_change),
            [(Part::Package, keys(&[first, second]))]
        );
        // A body that is no JSON value has no records, so only its bytes
        // change.
        assert_eq!(
            changes(|input| input.part(Part::Set).body = Body::Changed(NOT_JSON.to_vec())),
            [(Part::Set, keys(&[MAPPED]))]
        );
    }

    /// A member counts as changed whichever input the change is read from,
    /// when only its bytes or only its record is there.
    #[test]
    fn a_member_of_one_input_counts_read_from_either() {
        let committed = Input::committed().unwrap();
        let mut bytes_only = committed.clone();
        unmapped_string(&mut bytes_only, 1);
        let mut record_only = committed.clone();
        record_only.part(Part::Set).record(UNMAPPED, |record| {
            *record = json!({ "identity": "intlify-other" });
        });
        let unmapped = [(Part::Set, BTreeSet::from([UNMAPPED.to_owned()]))];
        for input in [&bytes_only, &record_only] {
            assert_eq!(input.changes(&committed), unmapped);
            assert_eq!(committed.changes(input), unmapped);
        }
    }

    /// A refused case changes only what its row checks: one component, the
    /// row's own unless the row checks the whole input, and at a row of a
    /// container's members, one member.
    #[test]
    fn only_its_row_s_component_and_one_member_may_change() {
        use failure::Component as C;
        let keys = |keys: &[&str]| {
            keys.iter()
                .map(|&key| key.to_owned())
                .collect::<BTreeSet<_>>()
        };
        let only = |component, check, changes: &[(Part, BTreeSet<String>)]| {
            changes_only(row(component, check), changes)
        };
        // One component, and nothing else.
        assert!(!only(C::All, Check::ImplementedAuthority, &[]));
        assert!(!only(
            C::All,
            Check::ImplementedAuthority,
            &[(Part::Schema, keys(&[])), (Part::Set, keys(&[]))]
        ));
        // Any component at a row that checks the whole input.
        for part in Part::ALL {
            assert!(only(
                C::All,
                Check::ConstructionBounds,
                &[(part, keys(&[MAPPED, UNMAPPED]))]
            ));
        }
        // The row's own component elsewhere, whatever its members.
        let schema = C::ProfileSpecificationSchema;
        assert!(only(schema, Check::Presence, &[(Part::Schema, keys(&[]))]));
        assert!(!only(
            schema,
            Check::Presence,
            &[(Part::Specification, keys(&[]))]
        ));
        let set = C::ConfigurationSchemaAuthoritySet;
        assert!(only(
            set,
            Check::Envelope,
            &[(Part::Set, keys(&[MAPPED, UNMAPPED]))]
        ));
        let package = C::RegistryPackage;
        assert!(only(
            package,
            Check::CrossReferences,
            &[(Part::Package, keys(&[ORIGINS]))]
        ));
        assert!(!only(
            package,
            Check::CrossReferences,
            &[(Part::Set, keys(&[]))]
        ));
        // One member of the container at a row of its members.
        let member = C::ConfigurationSchemaMember;
        assert!(only(
            member,
            Check::MetaSchema,
            &[(Part::Set, keys(&[MAPPED]))]
        ));
        assert!(!only(member, Check::MetaSchema, &[(Part::Set, keys(&[]))]));
        assert!(!only(
            member,
            Check::MetaSchema,
            &[(Part::Set, keys(&[MAPPED, UNMAPPED]))]
        ));
        assert!(!only(
            member,
            Check::MetaSchema,
            &[(Part::Package, keys(&[ORIGINS]))]
        ));
        let registry_member = C::RegistryMember;
        assert!(only(
            registry_member,
            Check::Identity,
            &[(Part::Package, keys(&[FINDINGS]))]
        ));
        assert!(!only(
            registry_member,
            Check::Identity,
            &[(Part::Package, keys(&[ORIGINS, FINDINGS]))]
        ));
        assert!(!only(
            registry_member,
            Check::Identity,
            &[(Part::Set, keys(&[MAPPED]))]
        ));
        // Each component a row checks is its own.
        assert_eq!(checked_part(C::All), None);
        assert_eq!(
            checked_part(C::ProfileSpecification),
            Some(Part::Specification)
        );
        assert_eq!(
            checked_part(C::ResolverCapabilitySpecification),
            Some(Part::Capability)
        );
    }

    /// The generator writes no case that breaks more than its row checks
    /// without saying why.
    #[test]
    #[should_panic(expected = "015-x changes more than its row checks, but says no reason")]
    fn the_generator_refuses_a_case_that_breaks_more_unexplained() {
        let committed = Input::committed().unwrap();
        let mut input = committed.clone();
        several_invalid(&mut input);
        let row = row(
            failure::Component::ProfileSpecificationSchema,
            Check::Presence,
        );
        defects("015-x", row, &input.changes(&committed), None);
    }

    /// The generator gives no reason for a case that breaks no more than its
    /// row checks.
    #[test]
    #[should_panic(expected = "015-x changes no more than its row checks, but says why")]
    fn the_generator_refuses_a_reason_for_a_case_that_breaks_no_more() {
        let committed = Input::committed().unwrap();
        let mut input = committed.clone();
        input.remove(Part::Schema);
        let row = row(
            failure::Component::ProfileSpecificationSchema,
            Check::Presence,
        );
        defects("015-x", row, &input.changes(&committed), Some("why"));
    }

    /// The cases that break more than their row checks are the five that
    /// show which reason of several construction reports, and each is
    /// refused by its row.
    #[test]
    fn the_listed_cases_show_one_reason_of_several() {
        let listed = variations()
            .into_iter()
            .filter(|variation| variation.several.is_some())
            .map(|variation| variation.name)
            .collect::<Vec<_>>();
        assert_eq!(
            listed,
            [
                "several-invalid-components",
                "member-order",
                "member-order-reversed",
                "role-order",
                "role-order-reversed",
            ]
        );
        let reasons = all()
            .unwrap()
            .into_iter()
            .filter(|case| case.id.ends_with("-order") || case.id.ends_with("-components"))
            .map(|case| case.expected["failureReason"].clone())
            .collect::<Vec<_>>();
        assert_eq!(
            reasons,
            [
                json!("configuration-schema-member-schema-invalid"),
                json!("profile-specification-schema-missing"),
                json!("registry-member-schema-invalid"),
            ]
        );
    }

    /// The later defect of each case that shows which of several defects
    /// construction reports is one the first row that checks it refuses on
    /// its own.
    #[test]
    fn each_later_defect_is_refused_on_its_own() {
        use failure::Component as C;
        let root = ConstructionRoot::built_in().unwrap();
        let committed = Input::committed().unwrap();
        let refused_by = |input: Input| {
            let case = Case {
                id: "015-x".to_owned(),
                input,
                expected: Value::Null,
                rules: Vec::new(),
                layout: Layout::Built,
            };
            let refusal = construct(root, &materialized(&case)).unwrap_err();
            PRECEDENCE[refusal.number() - 1]
        };
        // The capability under another identity, beside the committed schema.
        let mut capability = committed.clone();
        several_invalid(&mut capability);
        capability.0[Part::Schema as usize].clone_from(&committed.0[Part::Schema as usize]);
        assert_eq!(
            refused_by(capability),
            row(C::ResolverCapabilitySpecification, Check::Identity)
        );
        // The schema mapped to "1", beside "0" as committed.
        let mut mapped = committed.clone();
        member_order_change(&mut mapped);
        let schema = committed
            .clone()
            .part(Part::Set)
            .member(MAPPED)
            .bytes()
            .to_vec();
        mapped.part(Part::Set).replace(MAPPED, schema);
        assert_eq!(
            refused_by(mapped),
            row(C::ConfigurationSchemaMember, Check::Identity)
        );
        // The second role's absent bytes, beside the first role's as
        // committed.
        let mut roles = committed.clone();
        role_order_change(&mut roles);
        let [first, ..] = RegistryRole::ALL;
        let bytes = committed
            .clone()
            .part(Part::Package)
            .member(first.name())
            .bytes()
            .to_vec();
        roles.part(Part::Package).replace(first.name(), bytes);
        assert_eq!(refused_by(roles), row(C::RegistryMember, Check::Presence));
    }

    /// A reversed case's fixture is its base's with every object's members
    /// in reverse order: other bytes, which materialize the same input.
    #[test]
    fn a_reversed_case_writes_its_base_s_fixture_in_reverse() {
        let cases = all().unwrap();
        let case = |id: &str| cases.iter().find(|case| case.id == id).unwrap();
        for base in [
            "015-construction-configuration-schema-member-meta-schema-member-order",
            "015-construction-registry-member-member-schema-role-order",
        ] {
            let (base, twin) = (case(base), case(&format!("{base}-reversed")));
            assert_eq!(base.input, twin.input);
            let written =
                |case: &Case| fixture(&case.id, &case.input, case.layout, &mut Vec::new());
            let (forward, backward) = (written(base), written(twin));
            assert_ne!(
                serde_json::to_string(&forward).unwrap(),
                serde_json::to_string(&backward).unwrap()
            );
            let renamed = fixture(&base.id, &twin.input, Layout::Reversed, &mut Vec::new());
            assert_eq!(
                serde_json::to_string(&renamed).unwrap(),
                serde_json::to_string(&reversed(&forward)).unwrap()
            );
            assert_eq!(materialized(base), materialized(twin));
        }
        assert_eq!(
            reversed(&json!({ "a": [{ "b": 1, "c": 2 }], "d": 3 })).to_string(),
            r#"{"d":3,"a":[{"c":2,"b":1}]}"#
        );
    }

    /// A case's fixture is written in reverse exactly when its ID ends with
    /// `-reversed`: two fixtures of one input already differ in the paths of
    /// their changed bodies, which name the case, so only the layout itself
    /// shows that a twin is its base in reverse.
    #[test]
    fn only_a_reversed_case_is_written_in_reverse() {
        let cases = all().unwrap();
        for case in &cases {
            assert_eq!(
                case.layout == Layout::Reversed,
                case.id.ends_with("-reversed"),
                "{}",
                case.id
            );
        }
        assert_eq!(
            cases
                .iter()
                .filter(|case| case.layout == Layout::Reversed)
                .count(),
            2
        );
    }

    /// Each bound case counts exactly the construction root's value of its
    /// bound, or one more.
    #[test]
    fn each_bound_case_meets_its_bound_or_exceeds_it_by_one() {
        let root = ConstructionRoot::built_in().unwrap();
        let cases = all().unwrap();
        for (name, bound, over) in [
            (
                "implemented-authority-input-depth-at-bound",
                ConstructionBoundId::InputMaxDepth,
                0,
            ),
            ("bounds", ConstructionBoundId::InputMaxDepth, 1),
            (
                "implemented-authority-configuration-schemas-at-bound",
                ConstructionBoundId::SchemaMaxConfigurationSchemas,
                0,
            ),
            (
                "bounds-configuration-schemas-exceeded",
                ConstructionBoundId::SchemaMaxConfigurationSchemas,
                1,
            ),
            (
                "revision-0-single-string-at-bound",
                ConstructionBoundId::InputMaxSingleStringBytes,
                0,
            ),
            (
                "bounds-single-string-exceeded",
                ConstructionBoundId::InputMaxSingleStringBytes,
                1,
            ),
        ] {
            let case = cases
                .iter()
                .find(|case| case.id == format!("015-construction-{name}"))
                .unwrap();
            let totals = bounds::totals(root, &materialized(case));
            assert_eq!(
                totals.get(bound),
                Some(bound.value().get() + over),
                "{name}"
            );
        }
        assert_eq!(nested(1), json!([]));
        assert_eq!(nested(3), json!([[[]]]));
    }
}
