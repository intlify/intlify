// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The Resolver Cases that relate a change to another case, and the
//! relations of the earlier cases whose change already is one.
//!
//! An equivalence changes only what no semantic group holds: a spelling that
//! canonicalizes to the storefront's, the order of a set, the bytes that
//! spell the configuration or a common input, the editor-only `$schema`, a
//! capability bound, or a Verification Input. A mutation names the one group
//! it changes: the project's identity, a target or a group, a policy
//! reference, a Target Profile, a fallback sequence, or a slot of the
//! Profile Resolution Specification Input and what the slot asserts. Each
//! relation holds on every side both cases pair, so a case that leaves one
//! side's inputs as they were, as one that rewrites only the file's bytes
//! does, declares no staleness, and a blocked case no profile relation.
//!
//! A twin spells its original's configuration in other bytes, some objects'
//! members in another order, and so reaches its original's Materialized
//! Resolution Input Set. Whatever its original concludes, the twin expects
//! the same outcome, Shared projection, and Shared terminal state, which no
//! relation compares, and only its file's Entry evidence differs.

use std::fmt::Write as _;

use serde_json::{json, Value};

use crate::artifacts::content::sample;
use crate::artifacts::envelope::{envelope_of, ArtifactKind};
use crate::construction::resolver::ConstructedResolver;
use crate::resolver::origin::SafeOriginKind;

use super::super::case::RelationKind::{
    self, InvocationNotStale, InvocationStale, MaterializedInputChanged, MaterializedInputEqual,
    ProfileChanged, ProfileEqual,
};
use super::super::fixture::decode;
use super::{
    file, paired, raw, Case, Related, Side, Storefront, FALLBACK, SELECTED, STOREFRONT, TARGETS,
};

/// What a case declares to another: for each group a mutation changes, or
/// none for an equivalence, the kinds that hold.
pub(super) type Declared = &'static [(Option<&'static str>, &'static [RelationKind])];

/// An equal profile from another invocation and another set.
pub(super) const SAME_PROFILE: &[RelationKind] =
    &[ProfileEqual, InvocationStale, MaterializedInputChanged];

/// Another profile from another invocation and another set.
pub(super) const OTHER_PROFILE: &[RelationKind] =
    &[ProfileChanged, InvocationStale, MaterializedInputChanged];

/// Another invocation and another set, beside a blocked outcome, which has no
/// profile to compare.
const NO_PROFILE: &[RelationKind] = &[InvocationStale, MaterializedInputChanged];

/// The earlier cases whose change already is an equivalence or a mutation,
/// each with what it declares to the storefront: each upper-case spelling a
/// warning replaces with the storefront's; each slot of the Profile
/// Resolution Specification Input that asserts another revision, the
/// vocabulary's identity, and the data's semantic digest, mutations of the
/// group the slot feeds; a capability bound, a Verification Input, and
/// bytes no value spells, which the file entry alone submits; and the
/// selected policy with another bound and a member submitted twice, which
/// change the policies' artifacts.
static EARLIER: [(&str, Declared); 23] = [
    (
        "015-locale-requested-non-canonical",
        &[(None, SAME_PROFILE)],
    ),
    (
        "015-locale-default-requested-non-canonical",
        &[(None, SAME_PROFILE)],
    ),
    (
        "015-locale-default-source-non-canonical",
        &[(None, SAME_PROFILE)],
    ),
    (
        "015-locale-alias-key-non-canonical",
        &[(None, SAME_PROFILE)],
    ),
    (
        "015-locale-alias-destination-non-canonical",
        &[(None, SAME_PROFILE)],
    ),
    (
        "015-locale-fallback-key-non-canonical",
        &[(None, SAME_PROFILE)],
    ),
    (
        "015-locale-target-requested-non-canonical",
        &[(None, SAME_PROFILE)],
    ),
    (
        "015-locale-target-default-requested-non-canonical",
        &[(None, SAME_PROFILE)],
    ),
    (
        "015-fallback-candidate-non-canonical",
        &[(None, SAME_PROFILE)],
    ),
    ("015-coverage-locale-non-canonical", &[(None, SAME_PROFILE)]),
    (
        "015-specification-coverage-incompatible",
        &[(Some("coverage"), NO_PROFILE)],
    ),
    (
        "015-specification-locale-negotiation-incompatible",
        &[(Some("localeNegotiation"), NO_PROFILE)],
    ),
    (
        "015-specification-message-locale-fallback-incompatible",
        &[(Some("messageFallback"), NO_PROFILE)],
    ),
    (
        "015-specification-locale-canonicalization-incompatible",
        &[(Some("localeCanonicalization"), NO_PROFILE)],
    ),
    (
        "015-specification-delivery-graph-incompatible",
        &[(Some("delivery"), NO_PROFILE)],
    ),
    (
        "015-specification-delivery-placement-incompatible",
        &[(Some("delivery"), NO_PROFILE)],
    ),
    (
        "015-vocabulary-identity-mismatch",
        &[(Some("coverage"), NO_PROFILE)],
    ),
    (
        "015-locale-data-semantic-digest-mismatch",
        &[(Some("localeCanonicalization"), NO_PROFILE)],
    ),
    ("015-entry-file-bytes-at-bound", &[(None, SAME_PROFILE)]),
    (
        "015-bootstrap-body-integrity-invalid",
        &[(None, NO_PROFILE)],
    ),
    // The file alone submits bytes no value spells, so the programmatic
    // entry is unpaired, and the file materializes no set to compare.
    ("015-entry-json-invalid", &[(None, &[InvocationStale])]),
    (
        "015-locale-identifier-at-bound",
        &[(Some("requiredPolicies"), OTHER_PROFILE)],
    ),
    (
        "015-artifact-member-duplicate-envelope",
        &[(Some("requiredPolicies"), NO_PROFILE)],
    ),
];

/// One case that changes only the configuration both entries spell, over
/// the storefront's common inputs: its ID, the change to the configuration,
/// and what it declares to the storefront.
type Spelled = (&'static str, fn(&mut Value), Declared);

/// The cases that change only the configuration: its sets in another order,
/// another `$schema`, and a mutation of the project's identity, of a Target
/// ID and a Group ID, of the browser's default, and of a fallback sequence.
static SPELLED: [Spelled; 6] = [
    ("015-sets-reordered", reorder_sets, &[(None, SAME_PROFILE)]),
    (
        "015-schema-uri-changed",
        point_schema_elsewhere,
        &[(None, SAME_PROFILE)],
    ),
    (
        "015-mutation-project-identity",
        rename_project,
        &[(Some("projectIdentity"), OTHER_PROFILE)],
    ),
    (
        "015-mutation-target-and-group-ids",
        rename_target_and_group,
        &[
            (Some("targets"), &[ProfileChanged]),
            (Some("deploymentGroups"), OTHER_PROFILE),
        ],
    ),
    (
        "015-target-default-override-absent",
        drop_browser_default,
        &[(Some("targets"), OTHER_PROFILE)],
    ),
    (
        "015-fallback-literals-unsorted",
        unsort_fallback_literals,
        &[(Some("messageFallback"), OTHER_PROFILE)],
    ),
];

/// The twin, which spells its original's configuration in other bytes, and
/// its original.
pub(super) const TWIN: (&str, &str) = (
    "015-locale-default-not-in-project-reformatted",
    "015-locale-default-not-in-project",
);

/// The objects of the selected declaration whose members the twin's file
/// writes in reverse order.
const TWIN_REVERSED: [&str; 4] = [
    "/targetProfiles",
    "/deploymentGroups",
    "/policies",
    "/localeNegotiation/aliases",
];

/// The relations to the case `case` that `declared` gives.
pub(super) fn related(case: &'static str, declared: Declared) -> Vec<Related> {
    declared
        .iter()
        .flat_map(|&(class, kinds)| match class {
            Some(class) => Related::mutation(case, class, kinds),
            None => Related::equivalence(case, kinds),
        })
        .collect()
}

/// Give each earlier case of [`EARLIER`] the relations it declares to the
/// storefront.
///
/// # Panics
///
/// Panics when a row names no case of `cases`, or one that declares
/// relations of its own, which the table rules out.
pub(super) fn relate(cases: &mut [Case]) {
    for (id, declared) in &EARLIER {
        let case = cases
            .iter_mut()
            .find(|case| case.id == *id)
            .unwrap_or_else(|| panic!("{id} is no case"));
        assert!(case.relations.is_empty(), "{id} declares relations already");
        case.relations = related(STOREFRONT, declared);
    }
}

/// The storefront's sets in another order: the project's and each target's
/// requested locales, the web group's members, and the coverage rules, the
/// rule of `ja` naming every surface class instead of none.
fn reorder_sets(config: &mut Value) {
    let app = &mut config["profiles"][SELECTED];
    for set in [
        "/requestedLocales",
        "/targetProfiles/browser/requestedLocales",
        "/targetProfiles/server/requestedLocales",
        "/deploymentGroups/web/members",
        "/coverage/rules",
    ] {
        app.pointer_mut(set)
            .and_then(Value::as_array_mut)
            .expect("the storefront has the set")
            .reverse();
    }
    app["coverage"]["rules"][2]["intentSurfaceClasses"] =
        json!(["nav", "internal-tool", "checkout"]);
}

/// The storefront with a `$schema` an editor reads at another URI.
fn point_schema_elsewhere(config: &mut Value) {
    config["$schema"] = json!("./intlify.schema.json");
}

/// The storefront under another Project ID and selection scope.
fn rename_project(config: &mut Value) {
    let app = &mut config["profiles"][SELECTED];
    app["projectId"] = json!("storefront-web");
    app["selectionScope"] = json!("storefront.staging");
}

/// The storefront whose server is the target `ssr`, in the group and its
/// hydration relation too, and whose group is `site`.
fn rename_target_and_group(config: &mut Value) {
    let app = &mut config["profiles"][SELECTED];
    for (map, from, to) in [
        ("targetProfiles", "server", "ssr"),
        ("deploymentGroups", "web", "site"),
    ] {
        let renamed = app[map]
            .as_object()
            .expect("an identity map is an object")
            .iter()
            .map(|(key, value)| (if key == from { to } else { key }.to_owned(), value.clone()))
            .collect();
        app[map] = Value::Object(renamed);
    }
    app["deploymentGroups"]["site"] = json!({
        "members": ["browser", "ssr"],
        "hydrationRelations": [{ "server": "ssr", "client": "browser" }],
    });
}

/// The storefront whose browser leaves its default to the project's.
fn drop_browser_default(config: &mut Value) {
    config["profiles"][SELECTED]["targetProfiles"]["browser"]
        .as_object_mut()
        .and_then(|browser| browser.remove("defaultRequestedLocale"))
        .expect("the browser overrides the project's default");
}

/// The storefront whose sequence of `ja` names `fr`, which no target
/// requests, before `en`.
fn unsort_fallback_literals(config: &mut Value) {
    config["profiles"][SELECTED]["messageFallback"]["ja"] =
        json!(["fr", "en", { "kind": "intent-source-locale" }]);
}

/// The storefront whose trust policy is another identity's, whose approval
/// policy is a second revision that needs no approval, and whose source
/// admission policy keeps its identity and revision with other content, so
/// another semantic digest. A Selection Policy has one admitted content, so
/// no other digest under one identity and revision.
fn other_policies() -> Storefront {
    let mut storefront = Storefront::new();
    for (at, member) in [
        (
            "/policies/trust",
            envelope_of(
                ArtifactKind::TrustPolicy,
                "storefront-trust-rotated",
                "1",
                sample(ArtifactKind::TrustPolicy),
            ),
        ),
        (
            "/policies/approval",
            envelope_of(
                ArtifactKind::ApprovalPolicy,
                "storefront-approval",
                "2",
                json!({ "localizedApproval": "not-required" }),
            ),
        ),
        (
            "/policies/sourceAdmission",
            envelope_of(
                ArtifactKind::SourceAdmissionPolicy,
                "storefront-source",
                "1",
                json!({ "sourceApproval": "required" }),
            ),
        ),
    ] {
        storefront.replace(at, member);
    }
    storefront
}

/// The storefront whose browser's Target Profile, under its identity and
/// revision, changes only what hydration's static compatibility does not
/// read: its mode, its adapter's and its binding table's revisions, its
/// grammar, and its file count.
fn physically_changed() -> Storefront {
    let (_, identity, role) = TARGETS[0];
    let mut content = sample(ArtifactKind::TargetProfile);
    content["hydration"]["roles"] = json!([role]);
    content["mode"] = json!("aot");
    content["adapter"]["revision"] = json!("1");
    content["host"]["grammar"]["revision"] = json!("2024");
    content["codecs"]["bindingTable"]["revision"] = json!("1");
    content["limits"]["maxFiles"] = json!("128");
    let mut storefront = Storefront::new();
    let member = envelope_of(ArtifactKind::TargetProfile, identity, "1", content);
    storefront.replace("/targetProfiles/browser/profile", member);
    storefront
}

/// `value` with every object's members in reverse order, at every depth.
fn reversed(value: &Value) -> Value {
    match value {
        Value::Object(members) => Value::Object(
            members
                .iter()
                .rev()
                .map(|(name, member)| (name.clone(), reversed(member)))
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.iter().map(reversed).collect()),
        other => other.clone(),
    }
}

/// `config` with the members of the selected declaration's objects at
/// `pointers` in reverse order, and every other object as it is.
fn reversed_at(config: &Value, pointers: &[&str]) -> Value {
    let mut config = config.clone();
    for pointer in pointers {
        let object = config["profiles"][SELECTED]
            .pointer_mut(pointer)
            .and_then(Value::as_object_mut)
            .expect("the declaration has an object there");
        *object = std::mem::take(object).into_iter().rev().collect();
    }
    config
}

/// The JSON string of `text` with its first character as `\u` escapes.
fn escaped(text: &str) -> String {
    let mut chars = text.chars();
    let Some(first) = chars.next() else {
        return Value::from(text).to_string();
    };
    let mut escaped = String::from("\"");
    for unit in first.encode_utf16(&mut [0; 2]).iter() {
        write!(escaped, "\\u{unit:04x}").expect("writing to a String does not fail");
    }
    let rest = Value::from(chars.as_str()).to_string();
    escaped.push_str(&rest[1..]);
    escaped
}

/// The bytes of `value` with two-space indentation, every object's members
/// in reverse order, and each string value's first character as `\u`
/// escapes: what a person might write for the same value.
fn reformatted(value: &Value) -> Vec<u8> {
    fn write(value: &Value, depth: usize, text: &mut String) {
        let indent = |depth: usize| "  ".repeat(depth);
        match value {
            Value::Object(members) if !members.is_empty() => {
                text.push_str("{\n");
                for (index, (name, member)) in members.iter().rev().enumerate() {
                    if index > 0 {
                        text.push_str(",\n");
                    }
                    text.push_str(&indent(depth + 1));
                    text.push_str(&Value::from(name.as_str()).to_string());
                    text.push_str(": ");
                    write(member, depth + 1, text);
                }
                text.push('\n');
                text.push_str(&indent(depth));
                text.push('}');
            }
            Value::Array(items) if !items.is_empty() => {
                text.push_str("[\n");
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        text.push_str(",\n");
                    }
                    text.push_str(&indent(depth + 1));
                    write(item, depth + 1, text);
                }
                text.push('\n');
                text.push_str(&indent(depth));
                text.push(']');
            }
            Value::String(text_value) => text.push_str(&escaped(text_value)),
            other => text.push_str(&other.to_string()),
        }
    }
    let mut text = String::new();
    write(value, 0, &mut text);
    text.push('\n');
    text.into_bytes()
}

/// The raw input `input`, a JSON value's bytes, written with indentation and
/// every object's members in reverse order.
fn respell(input: &mut Value) {
    let bytes = decode(input["bytes"].as_str().expect("the input is raw bytes"));
    let value: Value = serde_json::from_slice(&bytes).expect("the input is JSON");
    *input = raw(&serde_json::to_vec_pretty(&reversed(&value)).expect("a JSON value encodes"));
}

/// The storefront's common inputs with the Profile Resolution Specification
/// Input, the vocabulary, the Verification Input, and the trust policy's
/// member written in other bytes, each the same value.
fn respelled_common(constructed: &ConstructedResolver) -> Value {
    use SafeOriginKind as Kind;
    let mut common = Storefront::new().common(constructed);
    for slot in [
        Kind::ProfileResolutionSpecificationInput,
        Kind::IntentSurfaceClassVocabulary,
        Kind::ResourceLimitPolicyVerification,
    ] {
        respell(&mut common[slot.id()]["input"]);
    }
    let members = common[Kind::ProfileResolutionArtifactCollection.id()]["input"]["members"]
        .as_array_mut()
        .expect("the collection lists its members");
    let trust = members
        .iter_mut()
        .find(|member| {
            let bytes = decode(member["bytes"].as_str().unwrap_or_default());
            serde_json::from_slice::<Value>(&bytes)
                .is_ok_and(|member| member["kind"] == ArtifactKind::TrustPolicy.spelling())
        })
        .expect("the collection holds the trust policy");
    respell(trust);
    common
}

/// The cases on the resolver `constructed` that relate a change to another
/// case: each of [`SPELLED`]; the policy references and the browser's
/// Target Profile replaced, mutations; the fallback storefront's file
/// reformatted, and the storefront's common inputs written in other bytes,
/// equivalences; and the twin.
pub(super) fn cases(constructed: &ConstructedResolver) -> Vec<Case> {
    let mut cases = SPELLED
        .iter()
        .map(|&(id, change, declared)| {
            let mut storefront = Storefront::new();
            change(&mut storefront.config);
            Case {
                relations: related(STOREFRONT, declared),
                ..paired(constructed, id, &storefront, &[])
            }
        })
        .collect::<Vec<_>>();
    for (id, storefront, class) in [
        (
            "015-mutation-policy-references",
            other_policies(),
            "requiredPolicies",
        ),
        (
            "015-target-profile-physical-change",
            physically_changed(),
            "targets",
        ),
    ] {
        cases.push(Case {
            relations: Related::mutation(STOREFRONT, class, OTHER_PROFILE),
            ..paired(constructed, id, &storefront, &[])
        });
    }
    let fallback = Storefront::fallback();
    cases.push(Case {
        id: "015-configuration-reformatted",
        common: fallback.common(constructed),
        file: Side::Paired(file(&reformatted(&fallback.config))),
        programmatic: Side::Paired(fallback.programmatic()),
        checks: &[],
        relations: related(FALLBACK, &[(None, &[ProfileEqual, MaterializedInputEqual])]),
    });
    let storefront = Storefront::new();
    cases.push(Case {
        id: "015-common-inputs-respelled",
        common: respelled_common(constructed),
        file: Side::Paired(storefront.file()),
        programmatic: Side::Paired(storefront.programmatic()),
        checks: &[],
        relations: related(
            STOREFRONT,
            &[(
                None,
                &[ProfileEqual, InvocationNotStale, MaterializedInputEqual],
            )],
        ),
    });
    let original = Storefront::outside_default();
    let bytes = serde_json::to_vec(&reversed_at(&original.config, &TWIN_REVERSED))
        .expect("a JSON value encodes");
    cases.push(Case {
        id: TWIN.0,
        common: original.common(constructed),
        file: Side::Paired(file(&bytes)),
        programmatic: Side::Paired(original.programmatic()),
        checks: &[
            "locale.default-requested.member",
            "target.effective-default.supported",
        ],
        relations: related(TWIN.1, &[(None, &[MaterializedInputEqual])]),
    });
    cases
}

#[cfg(test)]
mod tests {
    use super::super::tests::{findings, run_of};
    use super::*;

    /// The outcome the `side` entry of the case `id` expects.
    fn outcome(id: &str, side: &str) -> &'static Value {
        let (_, done) = run_of(id);
        let (_, done) = done.iter().find(|(own, _)| *own == side).unwrap();
        &done.outcome
    }

    /// The names of the members of the object `value`, in their order.
    fn names(value: &Value) -> Vec<&str> {
        value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect()
    }

    /// The bytes of the raw input `input`.
    fn bytes(input: &Value) -> Vec<u8> {
        decode(input["bytes"].as_str().unwrap())
    }

    /// The input the `side` of `case` submits.
    fn submitted(side: &Side) -> &Value {
        match side {
            Side::Paired(input) => input,
            Side::Unpaired(reason) => panic!("unpaired for {reason}"),
        }
    }

    /// The relations as manifests list them.
    fn views(relations: &[Related]) -> Vec<Value> {
        relations.iter().map(Related::view).collect()
    }

    #[test]
    fn a_declaration_relates_by_its_role() {
        let declared: Declared = &[
            (None, &[ProfileEqual]),
            (Some("coverage"), &[InvocationStale, ProfileChanged]),
        ];
        assert_eq!(
            views(&related("015-x", declared)),
            [
                json!({ "role": "equivalence", "kind": "profile-equal", "case": "015-x" }),
                json!({ "role": "mutation", "kind": "invocation-stale", "case": "015-x", "class": "coverage" }),
                json!({ "role": "mutation", "kind": "profile-changed", "case": "015-x", "class": "coverage" }),
            ]
        );
    }

    /// Each earlier case declares to the storefront what its row gives,
    /// fifty-seven relations in all.
    #[test]
    fn each_earlier_case_declares_its_row_to_the_storefront() {
        let mut declared = 0;
        for (id, row) in &EARLIER {
            let (case, _) = run_of(id);
            assert_eq!(
                views(&case.relations),
                views(&related(STOREFRONT, row)),
                "{id}"
            );
            declared += case.relations.len();
        }
        assert_eq!(declared, 57);
    }

    #[test]
    #[should_panic(expected = "015-locale-requested-non-canonical is no case")]
    fn a_row_without_its_case_is_refused() {
        relate(&mut []);
    }

    #[test]
    #[should_panic(expected = "015-locale-requested-non-canonical declares relations already")]
    fn a_case_that_declares_relations_is_refused() {
        let mut cases = EARLIER
            .iter()
            .map(|(id, _)| Case {
                id,
                common: Value::Null,
                file: Side::Unpaired("raw-json-syntax"),
                programmatic: Side::Unpaired("raw-json-syntax"),
                checks: &[],
                relations: Vec::new(),
            })
            .collect::<Vec<_>>();
        cases[0].relations = related(STOREFRONT, &[(None, &[ProfileEqual])]);
        relate(&mut cases);
    }

    /// A reformatted value reads back as itself, its objects' members in
    /// reverse order at every depth, two spaces a level, and each string's
    /// first character, a pair of UTF-16 units past the Basic Multilingual
    /// Plane, as `\u` escapes; an empty string stays empty.
    #[test]
    fn a_reformatted_value_reads_back_as_itself() {
        let emoji = char::from_u32(0x1f600).unwrap();
        let value = json!({
            "a": ["xy", { "b": 1, "c": "z" }],
            "d": {},
            "e": [],
            "f": "",
            "g": format!("{emoji}!"),
        });
        let bytes = reformatted(&value);
        let read: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(read, value);
        assert_eq!(names(&read), ["g", "f", "e", "d", "a"]);
        assert_eq!(names(&read["a"][1]), ["c", "b"]);
        let text = String::from_utf8(bytes).unwrap();
        let escape = |units: &str| format!("{}u{units}", '\\');
        assert!(text.starts_with("{\n  \"g\": \""), "{text}");
        assert!(text.ends_with("\n}\n"), "{text}");
        assert!(text.contains(&format!("{}{}!", escape("d83d"), escape("de00"))));
        assert!(text.contains(&format!("{}y", escape("0078"))));
        assert!(text.contains(&escape("007a")));
        assert!(text.contains("\"f\": \"\""));
        assert!(text.contains("\"d\": {}") && text.contains("\"e\": []"));
        assert!(text.contains("\n    {\n      \"c\""), "{text}");
        assert!(!text.contains(emoji));
    }

    /// Reversing a value reverses every object's members and no array, and
    /// reversing some objects of a declaration leaves the others as they
    /// are.
    #[test]
    fn reversing_reorders_members_only() {
        let value = json!({ "a": [{ "b": 1, "c": 2 }, 3], "d": { "e": 4, "f": 5 } });
        let all = reversed(&value);
        assert_eq!(all, value);
        assert_eq!(names(&all), ["d", "a"]);
        assert_eq!(names(&all["a"][0]), ["c", "b"]);
        assert_eq!(names(&all["d"]), ["f", "e"]);
        let config = Storefront::new().config;
        let some = reversed_at(&config, &["/targetProfiles", "/policies"]);
        assert_eq!(some, config);
        let app = &some["profiles"][SELECTED];
        assert_eq!(names(&app["targetProfiles"]), ["server", "browser"]);
        assert_eq!(names(&app["policies"])[0], "glossarySet");
        assert_eq!(
            names(&app["targetProfiles"]["browser"]),
            names(&config["profiles"][SELECTED]["targetProfiles"]["browser"])
        );
        assert_eq!(names(app), names(&config["profiles"][SELECTED]));
    }

    /// The reordered sets decide each cell as the storefront does, on the
    /// same Bases, and each Basis's evidence points at where its rule now
    /// is: the rules are reversed.
    #[test]
    fn the_reordered_sets_decide_as_the_storefront() {
        let pointers = |outcome: &Value| {
            outcome["resolutionEvidence"]["entry"]["coverageDecisionEvidence"]
                .as_array()
                .unwrap()
                .iter()
                .map(|row| {
                    row["record"]["evidence"]["value"]["exact-json-pointer"]
                        .as_str()
                        .unwrap()
                        .to_owned()
                })
                .collect::<Vec<_>>()
        };
        for side in ["file", "programmatic"] {
            let (reordered, storefront) = (
                outcome("015-sets-reordered", side),
                outcome(STOREFRONT, side),
            );
            let bases = |outcome: &Value| {
                outcome["resolutionEvidence"]["shared"]["coverageDecisionBases"].clone()
            };
            assert_eq!(bases(reordered), bases(storefront), "{side}");
            let moved = pointers(storefront)
                .into_iter()
                .map(|pointer| match pointer.strip_suffix("/rules/0") {
                    Some(rules) => format!("{rules}/rules/2"),
                    None => pointer.replace("/rules/2", "/rules/0"),
                })
                .collect::<Vec<_>>();
            assert_eq!(pointers(reordered), moved, "{side}");
            assert!(pointers(reordered)
                .iter()
                .any(|pointer| pointer.ends_with("/rules/0")));
        }
    }

    /// The twin expects its original's outcome, Shared projection, and
    /// Shared terminal state on both sides; its programmatic entry submits
    /// its original's Snapshot, and only its file's Entry evidence differs.
    #[test]
    fn the_twin_has_its_original_s_shared_result() {
        let (twin, original) = TWIN;
        for side in ["file", "programmatic"] {
            let (own, other) = (outcome(twin, side), outcome(original, side));
            assert_eq!(own["outcome"], "blocked", "{side}");
            assert_eq!(own["outcome"], other["outcome"], "{side}");
            for member in [
                "complete",
                "terminalStates",
                "shared",
                "sharedUnavailableCauseKeys",
            ] {
                assert_eq!(
                    own["resolutionEvidence"][member], other["resolutionEvidence"][member],
                    "{side} {member}"
                );
            }
        }
        assert_ne!(
            outcome(twin, "file")["resolutionEvidence"]["entry"],
            outcome(original, "file")["resolutionEvidence"]["entry"]
        );
        assert_eq!(
            outcome(twin, "programmatic"),
            outcome(original, "programmatic")
        );
    }

    /// Each reformatted file spells its original's value in other bytes,
    /// beside its original's common inputs and Snapshot.
    #[test]
    fn each_reformatted_file_spells_its_original_s_value() {
        let source = SafeOriginKind::ConfigurationFile.id();
        for (id, original) in [("015-configuration-reformatted", FALLBACK), TWIN] {
            let ((case, _), (base, _)) = (run_of(id), run_of(original));
            let file = |case: &Case| bytes(&submitted(&case.file)[source]["input"]["bytes"]);
            assert_ne!(file(case), file(base), "{id}");
            assert_eq!(
                serde_json::from_slice::<Value>(&file(case)).unwrap(),
                serde_json::from_slice::<Value>(&file(base)).unwrap(),
                "{id}"
            );
            assert_eq!(
                submitted(&case.programmatic),
                submitted(&base.programmatic),
                "{id}"
            );
            assert_eq!(case.common, base.common, "{id}");
        }
    }

    /// The respelled common inputs hold the storefront's values: the
    /// specification input, the vocabulary, the Verification Input, and one
    /// member of the collection in other bytes, and every other input as
    /// the storefront's.
    #[test]
    fn each_respelled_common_input_holds_the_storefront_s_value() {
        use SafeOriginKind as Kind;
        let ((case, _), (storefront, _)) =
            (run_of("015-common-inputs-respelled"), run_of(STOREFRONT));
        let read = |bytes: &[u8]| serde_json::from_slice::<Value>(bytes).unwrap();
        for slot in [
            Kind::ProfileResolutionSpecificationInput,
            Kind::IntentSurfaceClassVocabulary,
            Kind::ResourceLimitPolicyVerification,
        ] {
            let (own, other) = (
                bytes(&case.common[slot.id()]["input"]),
                bytes(&storefront.common[slot.id()]["input"]),
            );
            assert_ne!(own, other, "{}", slot.id());
            assert_eq!(read(&own), read(&other), "{}", slot.id());
        }
        let members = |common: &Value| {
            common[Kind::ProfileResolutionArtifactCollection.id()]["input"]["members"]
                .as_array()
                .unwrap()
                .iter()
                .map(bytes)
                .collect::<Vec<_>>()
        };
        let (own, other) = (members(&case.common), members(&storefront.common));
        assert_eq!(own.len(), other.len());
        let respelled = own
            .iter()
            .zip(&other)
            .filter(|(own, other)| own != other)
            .inspect(|(own, other)| assert_eq!(read(own), read(other)))
            .map(|(own, _)| read(own)["kind"].clone())
            .collect::<Vec<_>>();
        assert_eq!(respelled, ["trust-policy"]);
        for slot in [
            Kind::LocaleCanonicalizationData,
            Kind::ImplementationCapability,
        ] {
            assert_eq!(case.common[slot.id()], storefront.common[slot.id()]);
        }
        assert_eq!(case.common["assertion"], storefront.common["assertion"]);
    }

    /// Each earlier case that blocks names as its group the one whose
    /// dependency it leaves unevaluated, which the storefront evaluates.
    #[test]
    fn each_blocked_mutation_names_the_group_it_leaves_unevaluated() {
        let state = |outcome: &Value, class: &str| {
            let mut kind = String::new();
            for character in class.chars() {
                if character.is_ascii_uppercase() {
                    kind.push('-');
                }
                kind.push(character.to_ascii_lowercase());
            }
            kind.push_str("-dependency");
            outcome["resolutionEvidence"]["shared"]["evaluationStatus"]
                .as_array()
                .unwrap()
                .iter()
                .find(|row| row["owner"]["subjectKind"] == kind.as_str())
                .map(|row| row["record"]["state"].clone())
        };
        let mut blocked = 0;
        for (id, declared) in &EARLIER {
            for &(class, kinds) in *declared {
                let Some(class) = class.filter(|_| kinds == NO_PROFILE) else {
                    continue;
                };
                for side in ["file", "programmatic"] {
                    let unevaluated = Some(json!("not-evaluated"));
                    assert_eq!(state(outcome(id, side), class), unevaluated, "{id} {side}");
                    let evaluated = Some(json!("evaluated"));
                    assert_eq!(
                        state(outcome(STOREFRONT, side), class),
                        evaluated,
                        "{id} {side}"
                    );
                }
                blocked += 1;
            }
        }
        assert_eq!(blocked, 9);
    }

    /// The reordered sets are the storefront's in reverse order, each of more
    /// than one item, and the `ja` rule, which names no surface class in the
    /// storefront, names every class of the vocabulary.
    #[test]
    fn the_reordered_sets_are_the_storefront_s_in_reverse() {
        let storefront = Storefront::new().config;
        let mut reordered = storefront.clone();
        reorder_sets(&mut reordered);
        let set = |config: &Value, at: &str| {
            config["profiles"][SELECTED]
                .pointer(at)
                .and_then(Value::as_array)
                .unwrap()
                .clone()
        };
        for at in [
            "/requestedLocales",
            "/targetProfiles/browser/requestedLocales",
            "/targetProfiles/server/requestedLocales",
            "/deploymentGroups/web/members",
            "/coverage/rules",
        ] {
            let mut expected = set(&storefront, at);
            assert!(expected.len() > 1, "{at}");
            expected.reverse();
            let mut own = set(&reordered, at);
            if at == "/coverage/rules" {
                let rule = own[2].as_object_mut().unwrap();
                let mut classes = rule
                    .remove("intentSurfaceClasses")
                    .and_then(|classes| classes.as_array().cloned())
                    .unwrap();
                classes.sort_by_key(ToString::to_string);
                assert_eq!(classes, ["checkout", "internal-tool", "nav"]);
                assert!(expected[2].get("intentSurfaceClasses").is_none());
            }
            assert_eq!(own, expected, "{at}");
        }
    }

    /// Each case that spells its original's configuration in other bytes
    /// declares that both reach one Materialized Resolution Input Set.
    #[test]
    fn each_respelled_file_declares_its_original_s_set() {
        for (id, original) in [("015-configuration-reformatted", FALLBACK), TWIN] {
            let (case, _) = run_of(id);
            assert!(
                case.relations
                    .iter()
                    .any(|relation| relation.case == original
                        && relation.kind == MaterializedInputEqual),
                "{id}"
            );
        }
    }

    /// Each case that changes only the configuration declares to the
    /// storefront what its row gives.
    #[test]
    fn each_spelled_case_declares_its_row_to_the_storefront() {
        for (id, _, row) in &SPELLED {
            let (case, _) = run_of(id);
            assert_eq!(
                views(&case.relations),
                views(&related(STOREFRONT, row)),
                "{id}"
            );
        }
    }

    /// The physical change gives the browser's Target Profile, under its
    /// identity and revision and with its hydration role, another mode,
    /// adapter and binding table revisions, grammar revision, and file count.
    #[test]
    fn the_physical_change_changes_each_part_hydration_does_not_read() {
        use super::super::{reference_value, tuple_of};
        let browser = |storefront: &Storefront| {
            let reference =
                &storefront.config["profiles"][SELECTED]["targetProfiles"]["browser"]["profile"];
            storefront
                .members
                .iter()
                .find(|member| reference_value(&tuple_of(member)) == *reference)
                .unwrap()["body"]
                .clone()
        };
        let (before, after) = (browser(&Storefront::new()), browser(&physically_changed()));
        assert_eq!(after["identity"], before["identity"]);
        assert_eq!(after["revision"], before["revision"]);
        assert_eq!(
            after["content"]["hydration"],
            before["content"]["hydration"]
        );
        for at in [
            "/mode",
            "/adapter/revision",
            "/host/grammar/revision",
            "/codecs/bindingTable/revision",
            "/limits/maxFiles",
        ] {
            assert_ne!(
                after["content"].pointer(at),
                before["content"].pointer(at),
                "{at}"
            );
        }
    }

    /// A respelled input holds the same value with every object's members in
    /// reverse order and two spaces a level.
    #[test]
    fn a_respelled_input_is_indented_with_its_members_reversed() {
        let value = json!({ "a": 1, "b": { "c": 2, "d": 3 } });
        let mut input = raw(&serde_json::to_vec(&value).unwrap());
        respell(&mut input);
        let text = String::from_utf8(bytes(&input)).unwrap();
        let read: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(read, value);
        assert_eq!(names(&read), ["b", "a"]);
        assert_eq!(names(&read["b"]), ["d", "c"]);
        assert!(text.starts_with("{\n  \"b\": {\n    \"d\""), "{text}");
    }

    /// A reformatted value writes each member and each item on its own line.
    #[test]
    fn each_reformatted_member_and_item_is_on_its_own_line() {
        let text = String::from_utf8(reformatted(&json!({ "a": [1, 2], "b": 3 }))).unwrap();
        assert_eq!(text, "{\n  \"b\": 3,\n  \"a\": [\n    1,\n    2\n  ]\n}\n");
    }

    /// The twin's file writes the members of the target profiles, the
    /// deployment groups, the policies, and the aliases in reverse order, and
    /// every other object of the declaration in its original's order.
    #[test]
    fn the_twin_s_file_reverses_the_four_objects() {
        let source = SafeOriginKind::ConfigurationFile.id();
        let read = |id: &str| -> Value {
            let (case, _) = run_of(id);
            serde_json::from_slice(&bytes(&submitted(&case.file)[source]["input"]["bytes"]))
                .unwrap()
        };
        let (own, other) = (read(TWIN.0), read(TWIN.1));
        let (own, other) = (&own["profiles"][SELECTED], &other["profiles"][SELECTED]);
        for at in [
            "/targetProfiles",
            "/deploymentGroups",
            "/policies",
            "/localeNegotiation/aliases",
        ] {
            let mut reversed = names(other.pointer(at).unwrap());
            reversed.reverse();
            assert_eq!(names(own.pointer(at).unwrap()), reversed, "{at}");
        }
        assert_eq!(names(own), names(other));
        assert_eq!(
            names(&own["targetProfiles"]["browser"]),
            names(&other["targetProfiles"]["browser"])
        );
    }

    /// Each mutation changes in the profile what its ID names, and the
    /// physical change of a Target Profile only its reference's digest,
    /// with no hydration Finding.
    #[test]
    fn each_mutation_changes_what_its_id_names() {
        let profile = |id: &str| outcome(id, "file")["profile"].clone();
        let storefront = profile(STOREFRONT);
        assert_eq!(
            profile("015-mutation-project-identity")["projectIdentity"],
            json!({ "projectId": "storefront-web", "selectionScope": "storefront.staging" })
        );
        let renamed = profile("015-mutation-target-and-group-ids");
        assert_eq!(names(&renamed["targets"]), ["browser", "ssr"]);
        assert_eq!(renamed["targets"]["ssr"], storefront["targets"]["server"]);
        assert_eq!(
            renamed["deploymentGroups"],
            json!({ "site": {
                "members": ["browser", "ssr"],
                "hydrationRelations": [{ "server": "ssr", "client": "browser" }],
            } })
        );
        let browser = &profile("015-target-default-override-absent")["targets"]["browser"];
        assert!(browser["defaultRequestedLocale"].is_null());
        assert_eq!(browser["effectiveDefaultRequestedLocale"], "en");
        assert_eq!(
            profile("015-fallback-literals-unsorted")["messageFallback"]["mappings"]["ja"],
            json!(["fr", "en", { "kind": "intent-source-locale" }])
        );
        let (policies, before) = (
            &profile("015-mutation-policy-references")["requiredPolicies"],
            &storefront["requiredPolicies"],
        );
        assert_eq!(policies["trust"]["identity"], "storefront-trust-rotated");
        assert_eq!(policies["approval"]["revision"], "2");
        let source = (&policies["sourceAdmission"], &before["sourceAdmission"]);
        assert_eq!(source.0["identity"], source.1["identity"]);
        assert_eq!(source.0["revision"], source.1["revision"]);
        assert_ne!(source.0["semanticDigest"], source.1["semanticDigest"]);
        assert_eq!(policies["selection"], before["selection"]);
        let changed = profile("015-target-profile-physical-change");
        let digest = &changed["targets"]["browser"]["profile"]["semanticDigest"];
        assert_ne!(
            *digest,
            storefront["targets"]["browser"]["profile"]["semanticDigest"]
        );
        let mut expected = storefront.clone();
        expected["targets"]["browser"]["profile"]["semanticDigest"] = digest.clone();
        assert_eq!(changed, expected);
        for side in ["file", "programmatic"] {
            assert!(findings(outcome("015-target-profile-physical-change", side)).is_empty());
        }
    }
}
