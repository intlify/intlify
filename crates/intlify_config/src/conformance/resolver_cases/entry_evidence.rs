// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The Resolver Cases of what an entry submits and of the Evidence that
//! names where it came from.
//!
//! A file's bytes are rewritten where no value spells them: a comment, a
//! trailing comma, a single-quoted string, a byte that is no UTF-8, no byte
//! at all, and members written more than once, one name escaped. Each case
//! is file-only and reaches no value. Values at the edge of the JSON domain,
//! in members no schema declares, are spelled in the file and held in the
//! Snapshot: a key that is a lone surrogate and a number past the portable
//! integers as the markers of their reasons, and negative zero beside the
//! Snapshot's zero, which reach one value. A Snapshot alone holds markers
//! below a member no schema declares, a key longer than its single-string
//! bound, and a terminal marker whose witness is the largest a bound allows.
//!
//! An entry may leave its identity unmarked and its locator out, so its
//! Evidence names its source by a redacted token, which the identity's tag
//! alone gives; a programmatic entry may carry a call-site sidecar, whose
//! spans name the call-site source and its locator in place of the entry's;
//! and what an entry does not mark non-secret, its identity, its selector,
//! and an undeclared member's name, appears in no expected outcome, neither
//! as given nor as its SHA-256. Members no schema declares, map keys that
//! fail their syntax, and a value of the wrong type in a map are reported
//! by redacted paths, and a refused target's subject changes with its
//! Target ID.

use std::fmt::Write as _;

use serde_json::{json, Value};

use crate::boundary::source::call_site_source_revision;
use crate::construction::resolver::ConstructedResolver;
use crate::input_limits::Bound;
use crate::resolver::origin::SafeOriginKind;
use crate::snapshot::overrun::{overrun, place, Slot};
use crate::snapshot::{Marker, MarkerReason, Node, SnapshotBound, SnapshotCounts};

use super::super::case::RelationKind::{InvocationStale, MaterializedInputEqual, ProfileEqual};
use super::entry::{mark, DEFAULT};
use super::relations::{related, Declared};
use super::selection::selecting;
use super::{
    file, node, paired, raw, snapshot_entry, Case, Side, Storefront, SELECTED, STOREFRONT,
};

/// A rewrite of the storefront's bytes.
type Rewrite = fn(&[u8]) -> Vec<u8>;

/// The file's bytes no value spells, each by its case's ID, the closed
/// reason its programmatic entry is unpaired for, and the rewrite: a line
/// comment, a trailing comma, a single-quoted string, a byte no UTF-8
/// holds, and no byte at all.
static REWRITTEN: [(&str, &str, Rewrite); 5] = [
    ("015-entry-json-comment", "raw-json-syntax", commented),
    (
        "015-entry-json-trailing-comma",
        "raw-json-syntax",
        trailing_comma,
    ),
    (
        "015-entry-json-single-quote",
        "raw-json-syntax",
        single_quoted,
    ),
    (
        "015-entry-file-invalid-utf8",
        "malformed-encoding",
        invalid_utf8,
    ),
    ("015-entry-file-empty", "raw-json-syntax", |_| Vec::new()),
];

/// The JSON string escape of one UTF-16 code unit.
fn escape(unit: u16) -> String {
    let mut text = String::from('\\');
    write!(text, "u{unit:04x}").expect("writing to a String does not fail");
    text
}

/// The root object's bytes past its opening brace.
fn opened(bytes: &[u8]) -> &[u8] {
    let (open, rest) = bytes.split_first().expect("the root has bytes");
    assert_eq!(*open, b'{', "the root is an object");
    rest
}

/// The root object's bytes without its closing brace.
fn unclosed(bytes: &[u8]) -> &[u8] {
    let (close, rest) = bytes.split_last().expect("the root has bytes");
    assert_eq!(*close, b'}', "the root is an object");
    rest
}

/// `bytes` with a line comment after the root's opening brace.
fn commented(bytes: &[u8]) -> Vec<u8> {
    [b"{// intlify\n".as_slice(), opened(bytes)].concat()
}

/// `bytes` with a comma before the root's closing brace.
fn trailing_comma(bytes: &[u8]) -> Vec<u8> {
    [unclosed(bytes), b",}".as_slice()].concat()
}

/// `bytes` with the schema version's value in single quotes.
fn single_quoted(bytes: &[u8]) -> Vec<u8> {
    replaced(bytes, r#""schemaVersion":"0""#, r#""schemaVersion":'0'"#)
}

/// `bytes`, UTF-8, with its one occurrence of `from` as `to`.
fn replaced(bytes: &[u8], from: &str, to: &str) -> Vec<u8> {
    let text = std::str::from_utf8(bytes).expect("the storefront's bytes are UTF-8");
    assert_eq!(text.matches(from).count(), 1, "one {from}");
    text.replacen(from, to, 1).into_bytes()
}

/// The Project ID's member as the storefront's bytes spell it, up to its
/// value's first byte.
const PROJECT_ID: &str = r#""projectId":""#;

/// Where the Project ID's value starts in `bytes`.
fn project_id_at(bytes: &[u8]) -> usize {
    let text = std::str::from_utf8(bytes).expect("the storefront's bytes are UTF-8");
    assert_eq!(text.matches(PROJECT_ID).count(), 1, "one Project ID");
    text.find(PROJECT_ID).expect("the profile has a Project ID") + PROJECT_ID.len()
}

/// `bytes` with the Project ID's first byte replaced by `0xFF`, which no
/// UTF-8 holds.
fn invalid_utf8(bytes: &[u8]) -> Vec<u8> {
    let mut bytes = bytes.to_vec();
    let at = project_id_at(&bytes);
    bytes[at] = 0xFF;
    bytes
}

/// `bytes` with `members`, JSON text, after the root's last member.
fn appended(bytes: &[u8], members: &str) -> Vec<u8> {
    [unclosed(bytes), b",", members.as_bytes(), b"}"].concat()
}

/// The tree `root`, an object, with `members` beside its own.
fn beside(mut root: Node, members: Vec<(&str, Node)>) -> Node {
    let Node::Object(own) = &mut root else {
        panic!("the root is an object")
    };
    for (name, member) in members {
        assert!(
            own.insert(name.to_owned(), member).is_none(),
            "{name} is new"
        );
    }
    root
}

/// An ordinary marker of `reason`.
const fn marker(reason: MarkerReason) -> Node {
    Node::Marker(Marker::Rejected(reason))
}

/// The two members no schema declares that hold values at the edge of the
/// JSON domain: an object whose one key is a lone surrogate, and the least
/// integer past the portable ones.
fn incompatible_members() -> String {
    format!(
        r#""x-key":{{"{}":1}},"x-number":9007199254740992"#,
        escape(0xD800)
    )
}

/// The member no schema declares whose array holds the greatest portable
/// integer and negative zero, which the Snapshot holds as zero.
const NUMBERS: &str = r#""x-number":[9007199254740991,-0]"#;

/// The file and the programmatic entry of the storefront with values at the
/// edge of the JSON domain: the members [`incompatible_members`] spells,
/// which the Snapshot holds as the markers of their reasons, and the
/// member [`NUMBERS`] spells, which both entries spell as one value.
fn edges(storefront: &Storefront) -> [(Value, Value); 2] {
    let bytes = storefront.bytes();
    let tree = || node(&storefront.config);
    [
        (
            file(&appended(&bytes, &incompatible_members())),
            snapshot_entry(&beside(
                tree(),
                vec![
                    ("x-key", marker(MarkerReason::InvalidUnicode)),
                    ("x-number", marker(MarkerReason::NonPortableNumber)),
                ],
            )),
        ),
        (
            file(&appended(&bytes, NUMBERS)),
            snapshot_entry(&beside(
                tree(),
                vec![("x-number", node(&json!([9_007_199_254_740_991_u64, 0])))],
            )),
        ),
    ]
}

/// The storefront's bytes with members written more than once: the profile
/// `app` twice, the second key escaped, the web group twice in the first,
/// and a member no schema declares three times at the root.
fn repeated(storefront: &Storefront) -> Vec<u8> {
    let config = &storefront.config;
    let encode = |value: &Value| serde_json::to_string(value).expect("a JSON value encodes");
    let app = encode(&config["profiles"][SELECTED]);
    let web = format!(
        r#""web":{}"#,
        encode(&config["profiles"][SELECTED]["deploymentGroups"]["web"])
    );
    assert_eq!(app.matches(&web).count(), 1, "one web group");
    let doubled = app.replacen(&web, &format!("{web},{web}"), 1);
    let escaped = format!("{}pp", escape(u16::from(b'a')));
    let profiles = format!(r#""profiles":{{"{SELECTED}":{app}}}"#);
    let twice = format!(r#""profiles":{{"{SELECTED}":{doubled},"{escaped}":{app}}}"#);
    let text = replaced(&storefront.bytes(), &profiles, &twice);
    appended(&text, r#""x":1,"x":2,"x":3"#)
}

/// The undeclared root member whose members hold markers.
const EXTRA: &str = "x-extra";

/// The storefront's Snapshot with the ordinary marker of an unsupported
/// type in place of the default locale's value, and a member no schema
/// declares whose members are an unsupported type's marker and a dynamic
/// container's.
fn undeclared_markers(storefront: &Storefront) -> Node {
    let extra = Node::Object(
        [
            ("y".to_owned(), marker(MarkerReason::UnsupportedType)),
            ("z".to_owned(), marker(MarkerReason::DynamicContainer)),
        ]
        .into(),
    );
    beside(
        mark(
            node(&storefront.config),
            &DEFAULT,
            MarkerReason::UnsupportedType,
        ),
        vec![(EXTRA, extra)],
    )
}

/// The storefront's longest string, which the single-string bound of the
/// key case admits, and that case's key, longer than it by its prefix `x-`.
fn longest_and_key(storefront: &Storefront) -> (u64, String) {
    let longest = SnapshotCounts::of(&node(&storefront.config)).single_string_bytes;
    let length = usize::try_from(longest).expect("a string's length fits in memory");
    (longest, format!("x-{}", "k".repeat(length)))
}

/// The key case: the storefront under a single-string bound at its longest
/// string, and the Snapshot of the storefront with a member of the selected
/// profile whose key is longer, which holds the terminal marker at the
/// object that owns the key.
fn key_over_bound() -> (Storefront, Node) {
    let mut keyed = Storefront::new();
    let (longest, key) = longest_and_key(&keyed);
    keyed.config["profiles"][SELECTED][key.as_str()] = json!(true);
    let limit = Bound::new(longest).expect("the storefront holds a string");
    let snapshot = overrun(node(&keyed.config), SnapshotBound::SingleStringBytes, limit)
        .expect("the key overruns the bound");
    let bounded = Storefront::new().with_bootstrap("snapshot", "maxSingleStringBytes", longest);
    (bounded, snapshot)
}

/// The witness case: `maxNodes` at the largest limit whose witness a
/// terminal marker can name, and a Snapshot whose terminal marker names it
/// with that witness in place of the configuration's last node.
fn witness_at_max() -> (Storefront, Node) {
    let storefront = Storefront::new();
    let witness = u64::MAX;
    let named = place(
        node(&storefront.config),
        &[Slot::Member("schemaVersion".to_owned())],
        Node::Marker(Marker::BootstrapLimitExceeded {
            bound: SnapshotBound::Nodes,
            witness,
        }),
    )
    .expect("the configuration ends in its schema version");
    (
        storefront.with_bootstrap("snapshot", "maxNodes", witness - 1),
        named,
    )
}

/// The input of `entry`'s source slot, the file's or the programmatic
/// entry's.
fn source(entry: &mut Value) -> &mut Value {
    let kind = [
        SafeOriginKind::ConfigurationFile,
        SafeOriginKind::ConfigurationProgrammatic,
    ]
    .into_iter()
    .find(|kind| entry.get(kind.id()).is_some())
    .expect("an entry submits its source");
    &mut entry[kind.id()]["input"]
}

/// `entry` whose source identity is not marked non-secret and which gives no
/// locator.
fn unmarked(mut entry: Value) -> Value {
    let input = source(&mut entry);
    input["nonSecret"] = json!(false);
    input
        .as_object_mut()
        .and_then(|input| input.remove("locator"))
        .expect("the storefront's entry gives a locator");
    entry
}

/// `entry` whose source identity is `payload` under the identity's tag.
fn renamed(mut entry: Value, payload: &str) -> Value {
    let input = source(&mut entry);
    let identity = input["identity"]
        .as_str()
        .expect("the entry has an identity");
    let (tag, _) = identity.split_once(':').expect("an identity has a tag");
    input["identity"] = json!(format!("{tag}:{payload}"));
    entry
}

/// `entry` whose source identity, not marked non-secret, is `payload` under
/// the identity's tag.
fn secret(mut entry: Value, payload: &str) -> Value {
    source(&mut entry)["nonSecret"] = json!(false);
    renamed(entry, payload)
}

/// The case whose entries' identities are unmarked.
const UNMARKED: &str = "015-entry-sources-unmarked";

/// The other payload the regrouped case gives each entry's identity.
const REGROUPED: &str = "storefront-admin";

/// What a change to an entry's identity alone declares: an equal profile
/// and an equal set. Beside the storefront, whose identities are marked
/// non-secret, the unmarked identities are no stale invocation: one
/// identity that carries two marks is corrupt.
const SAME_SET: Declared = &[(None, &[ProfileEqual, MaterializedInputEqual])];

/// What a change that keeps the configuration's value declares beside a
/// case whose identities carry the same marks: an equal profile, a stale
/// invocation, and an equal set, as another identity under the same tag,
/// or a sidecar the entry adds, gives.
const STALE_SET: Declared = &[(
    None,
    &[ProfileEqual, InvocationStale, MaterializedInputEqual],
)];

/// The case whose entries submit the canaries.
const CANARY_CASE: &str = "015-entry-secret-canaries";

/// The secrets the canary case submits, none marked non-secret: each entry's
/// identity payload, the selector, and the name of a member no schema
/// declares.
pub(super) const CANARIES: [&str; 4] = [
    "intlify-canary-file-4b1d07",
    "intlify-canary-programmatic-9e2a51",
    "intlify-canary-selector-c7f0e3",
    "intlify-canary-member-58e3aa",
];

/// The call-site source a sidecar submits: the line of the program that
/// hands the binding its configuration.
const CALL_SITE: &str = "defineConfig(storefront)\n";

/// The call-site source's identity.
const CALL_SITE_IDENTITY: &str = "intlify-call-site.v0:storefront/app.ts";

/// One edge of a Snapshot path in a fixture: a key, or an index.
#[derive(Clone, Copy)]
enum Edge {
    Key(&'static str),
    Index(u64),
}

/// A sidecar's mapping of the Snapshot path `path` in `role` to the span
/// candidate `[start, end)`.
fn mapping(path: &[Edge], role: &str, (start, end): (i64, i64)) -> Value {
    let path = path
        .iter()
        .map(|edge| match edge {
            Edge::Key(key) => json!({ "key": key }),
            Edge::Index(index) => json!({ "index": index }),
        })
        .collect::<Vec<_>>();
    json!({ "path": path, "role": role, "span": { "start": start, "end": end } })
}

/// A sidecar of the call-site source, its identity marked non-secret, with
/// `mappings` and, when given, `locator`.
fn sidecar(mappings: &[Value], locator: Option<Value>) -> Value {
    let mut sidecar = json!({
        "identity": CALL_SITE_IDENTITY,
        "nonSecret": true,
        "revision": call_site_source_revision(CALL_SITE.as_bytes()),
        "source": raw(CALL_SITE.as_bytes()),
        "mappings": mappings,
    });
    if let Some(locator) = locator {
        sidecar["locator"] = locator;
    }
    sidecar
}

/// `entry`, a programmatic entry, carrying `sidecar`.
fn carrying(mut entry: Value, sidecar: Value) -> Value {
    source(&mut entry)["callSite"] = sidecar;
    entry
}

/// The path of a member of the selected profile, `rest` below it.
fn at(rest: &[Edge]) -> Vec<Edge> {
    [Edge::Key("profiles"), Edge::Key(SELECTED)]
        .into_iter()
        .chain(rest.iter().copied())
        .collect()
}

/// The length of the call-site source, the end of its last span.
fn call_site_length() -> i64 {
    i64::try_from(CALL_SITE.len()).expect("the source is short")
}

/// The path of the coverage rule at `index`.
fn rule(index: u64) -> Vec<Edge> {
    at(&[
        Edge::Key("coverage"),
        Edge::Key("rules"),
        Edge::Index(index),
    ])
}

/// The mappings of the spans case. Where its Evidence points, a valid span
/// for the default locale, for the coverage's default empty at the
/// source's start, for the first coverage rule the whole source, and for
/// the second empty at its end; for the third rule a span one past the
/// source and for the server's requested locales a reversed one, which are
/// none; and none for the project's requested locales. Elsewhere, a
/// negative span, a path no Snapshot holds, a role that does not apply to an
/// array element, and the third rule spelled with a key edge.
fn span_mappings() -> Vec<Value> {
    use Edge::Key;
    let length = call_site_length();
    vec![
        mapping(
            &at(&[Key("defaultRequestedLocale")]),
            "member-value",
            (0, 12),
        ),
        mapping(
            &at(&[Key("coverage"), Key("defaultMode")]),
            "member-value",
            (0, 0),
        ),
        mapping(&rule(0), "node", (0, length)),
        mapping(&rule(1), "node", (length, length)),
        mapping(&rule(2), "node", (length, length + 1)),
        mapping(
            &at(&[
                Key("targetProfiles"),
                Key("server"),
                Key("requestedLocales"),
            ]),
            "member-value",
            (5, 2),
        ),
        mapping(
            &at(&[
                Key("targetProfiles"),
                Key("browser"),
                Key("requestedLocales"),
            ]),
            "member-value",
            (-1, 3),
        ),
        mapping(&at(&[Key("nowhere")]), "member-value", (0, 1)),
        mapping(&rule(2), "member-key", (0, 1)),
        mapping(
            &at(&[Key("coverage"), Key("rules"), Key("2")]),
            "node",
            (0, 1),
        ),
    ]
}

/// The mappings of the checked call-site case: each coverage rule's span,
/// the first the whole source.
fn rule_mappings() -> Vec<Value> {
    let length = call_site_length();
    (0..3_u8)
        .map(|index| mapping(&rule(index.into()), "node", (i64::from(index) * 4, length)))
        .collect()
}

/// The storefront whose declaration has members whose names or keys are not
/// safe to retain: a member no schema declares in the first coverage rule
/// and, at the root, an empty name and an acute `e` both composed and
/// decomposed; two targets whose keys lack the identifier syntax, the first
/// without its requested locales; and an alias to a number.
fn redacted_members() -> Storefront {
    let mut storefront = Storefront::new();
    let composed = char::from_u32(0xE9).expect("a scalar value").to_string();
    let accent = char::from_u32(0x301).expect("a scalar value");
    let decomposed = format!("e{accent}");
    let config = &mut storefront.config;
    for name in ["", composed.as_str(), decomposed.as_str()] {
        config[name] = json!(true);
    }
    let app = &mut config["profiles"][SELECTED];
    app["coverage"]["rules"][0][NOTE] = json!(true);
    app["localeNegotiation"]["aliases"] = json!({ "de": 1 });
    let browser = app["targetProfiles"]["browser"].clone();
    let mut bad = browser.clone();
    bad.as_object_mut()
        .and_then(|target| target.remove("requestedLocales"))
        .expect("the browser requests locales");
    app["targetProfiles"]["Bad Key"] = bad;
    app["targetProfiles"]["Other Key"] = browser;
    storefront
}

/// The member no schema declares in the first coverage rule.
const NOTE: &str = "note";

/// The mappings of the redacted members case's sidecar: the first coverage
/// rule's undeclared member, its key and its value.
fn note_mappings() -> Vec<Value> {
    let mut path = rule(0);
    path.push(Edge::Key(NOTE));
    vec![
        mapping(&path, "member-key", (0, 12)),
        mapping(&path, "member-value", (13, 23)),
    ]
}

/// The Target ID the browser takes in the case whose target's field value
/// is refused under another parent.
const RENAMED_BROWSER: &str = "web-browser";

/// The storefront whose browser requests no locale, as the structural case
/// of a target's field value spoils it, under the Target ID `web-browser`,
/// in its group and its hydration relation too.
fn renamed_parent() -> Storefront {
    let mut storefront = Storefront::new();
    let app = &mut storefront.config["profiles"][SELECTED];
    app["targetProfiles"]["browser"]["requestedLocales"] = json!([]);
    let targets = app["targetProfiles"]
        .as_object()
        .expect("the targets are an object")
        .iter()
        .map(|(key, value)| {
            let key = if key == "browser" {
                RENAMED_BROWSER
            } else {
                key
            };
            (key.to_owned(), value.clone())
        })
        .collect();
    app["targetProfiles"] = Value::Object(targets);
    app["deploymentGroups"]["web"] = json!({
        "members": [RENAMED_BROWSER, "server"],
        "hydrationRelations": [{ "server": "server", "client": RENAMED_BROWSER }],
    });
    storefront
}

/// The cases of what an entry submits and of the Evidence that names it,
/// on the resolver `constructed`: each file of [`REWRITTEN`]; the values at
/// the edge of the JSON domain, paired; the members written more than once,
/// file-only; the Snapshots of markers below an undeclared member, of a key
/// past its bound, and of the largest witness, programmatic-only; the
/// unmarked identities and their regrouping; a sidecar's spans beside the
/// default outside the requested locales and beside the storefront,
/// programmatic-only; the canaries; the redacted members; and the target
/// field value under another parent.
pub(super) fn cases(constructed: &ConstructedResolver) -> Vec<Case> {
    let storefront = Storefront::new();
    let common = storefront.common(constructed);
    let bytes = storefront.bytes();
    let mut cases = REWRITTEN
        .iter()
        .map(|&(id, reason, rewrite)| Case {
            id,
            common: common.clone(),
            file: Side::Paired(file(&rewrite(&bytes))),
            programmatic: Side::Unpaired(reason),
            checks: &["entry.input.well-formed-json"],
            relations: Vec::new(),
        })
        .collect::<Vec<_>>();
    let [(incompatible_file, incompatible_snapshot), (numbers_file, numbers_snapshot)] =
        edges(&storefront);
    let only = || Side::Unpaired("programmatic-entry-snapshot");
    let (key_bounded, key_snapshot) = key_over_bound();
    let (witness_bounded, witness_snapshot) = witness_at_max();
    cases.extend([
        Case {
            id: "015-entry-json-compatibility-edges",
            common: common.clone(),
            file: Side::Paired(incompatible_file),
            programmatic: Side::Paired(incompatible_snapshot),
            checks: &["entry.input.json-compatible"],
            relations: Vec::new(),
        },
        Case {
            id: "015-entry-number-edges",
            common: common.clone(),
            file: Side::Paired(numbers_file),
            programmatic: Side::Paired(numbers_snapshot),
            checks: &["structural.root.known-field"],
            relations: Vec::new(),
        },
        Case {
            id: "015-entry-members-duplicate",
            common: common.clone(),
            file: Side::Paired(file(&repeated(&storefront))),
            programmatic: Side::Unpaired("duplicate-object-member"),
            checks: &["entry.input.unique-members"],
            relations: Vec::new(),
        },
        Case {
            id: "015-entry-snapshot-undeclared-markers",
            common: common.clone(),
            file: only(),
            programmatic: Side::Paired(snapshot_entry(&undeclared_markers(&storefront))),
            checks: &["entry.input.json-compatible"],
            relations: Vec::new(),
        },
        Case {
            id: "015-entry-snapshot-key-over-string-bound",
            common: key_bounded.common(constructed),
            file: only(),
            programmatic: Side::Paired(snapshot_entry(&key_snapshot)),
            checks: &["entry.input.within-snapshot-single-string-bytes"],
            relations: Vec::new(),
        },
        Case {
            id: "015-entry-limit-witness-max",
            common: witness_bounded.common(constructed),
            file: only(),
            programmatic: Side::Paired(snapshot_entry(&witness_snapshot)),
            checks: &["entry.input.within-snapshot-nodes"],
            relations: Vec::new(),
        },
        Case {
            id: UNMARKED,
            common: common.clone(),
            file: Side::Paired(unmarked(storefront.file())),
            programmatic: Side::Paired(unmarked(storefront.programmatic())),
            checks: &[],
            relations: related(STOREFRONT, SAME_SET),
        },
        Case {
            id: "015-entry-sources-unmarked-regrouped",
            common: common.clone(),
            file: Side::Paired(renamed(unmarked(storefront.file()), REGROUPED)),
            programmatic: Side::Paired(renamed(unmarked(storefront.programmatic()), REGROUPED)),
            checks: &[],
            relations: related(UNMARKED, STALE_SET),
        },
    ]);
    cases.extend(call_site_cases(constructed, &storefront));
    let mut secrets = Storefront::new();
    secrets.config[CANARIES[3]] = json!(true);
    let selector = json!({ "report": "string", "value": CANARIES[2] });
    let redacted = redacted_members();
    cases.extend([
        Case {
            id: CANARY_CASE,
            common: common.clone(),
            file: Side::Paired(selecting(secret(secrets.file(), CANARIES[0]), &selector)),
            programmatic: Side::Paired(selecting(
                secret(secrets.programmatic(), CANARIES[1]),
                &selector,
            )),
            checks: &["selection.selector.declared", "structural.root.known-field"],
            relations: Vec::new(),
        },
        Case {
            id: "015-structural-redacted-members",
            common,
            file: Side::Paired(redacted.file()),
            programmatic: Side::Paired(carrying(
                redacted.programmatic(),
                sidecar(&note_mappings(), None),
            )),
            checks: &[
                "structural.profile.field-type",
                "structural.profile.known-field",
                "structural.root.known-field",
                "structural.target-key.field-value",
                "structural.target.required-field",
            ],
            relations: Vec::new(),
        },
        paired(
            constructed,
            "015-structural-target-field-value-other-parent",
            &renamed_parent(),
            &["structural.target.field-value"],
        ),
    ]);
    cases
}

/// The two programmatic-only cases of a call-site sidecar: its spans beside
/// the storefront whose default is outside its requested locales, under a
/// `safe-uri` locator of the entry's and none of the sidecar's, and its
/// rules' spans beside the storefront under a `safe-label` of the sidecar's.
fn call_site_cases(constructed: &ConstructedResolver, storefront: &Storefront) -> [Case; 2] {
    let common = storefront.common(constructed);
    let mut located = Storefront::outside_default().programmatic();
    source(&mut located)["locator"] = json!({
        "variant": "safe-uri",
        "payload": "https://example.com/storefront",
        "nonSecret": true,
    });
    let label = json!({ "variant": "safe-label", "payload": "app.ts", "nonSecret": true });
    [
        Case {
            id: "015-entry-call-site-spans",
            common: common.clone(),
            file: Side::Unpaired("programmatic-call-site"),
            programmatic: Side::Paired(carrying(located, sidecar(&span_mappings(), None))),
            checks: &[
                "locale.default-requested.member",
                "target.effective-default.supported",
            ],
            relations: Vec::new(),
        },
        Case {
            id: "015-entry-call-site-checked",
            common,
            file: Side::Unpaired("programmatic-call-site"),
            programmatic: Side::Paired(carrying(
                storefront.programmatic(),
                sidecar(&rule_mappings(), Some(label)),
            )),
            checks: &[],
            relations: related(STOREFRONT, STALE_SET),
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::super::tests::{findings, run_of};
    use super::*;
    use crate::conformance::fixture::decode;
    use crate::conformance::resolution::{related as holds, Resolved};
    use crate::construction::resolver::committed;
    use crate::resolver::evidence_source::hex;

    /// The entries of the case `id` that run, by their sides.
    fn done(id: &str) -> &'static [(&'static str, Resolved)] {
        &run_of(id).1
    }

    /// The outcome the `side` entry of the case `id` expects.
    fn outcome(id: &str, side: &str) -> &'static Value {
        let (_, done) = done(id).iter().find(|(own, _)| *own == side).unwrap();
        &done.outcome
    }

    /// The Finding Occurrence records of an outcome's Entry projection.
    fn occurrences(outcome: &Value) -> Vec<&Value> {
        outcome["resolutionEvidence"]["entry"]["occurrences"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| &row["record"])
            .collect()
    }

    /// The codes and the reasons of an outcome's Findings, in their order.
    fn reported(outcome: &Value) -> Vec<(Value, Value)> {
        findings(outcome)
            .into_iter()
            .map(|finding| {
                (
                    finding["key"]["code"].clone(),
                    finding["details"]["reason"].clone(),
                )
            })
            .collect()
    }

    /// The span of a record's primary Evidence, as its two coordinates.
    fn span(record: &Value) -> (usize, usize) {
        let at = |name: &str| {
            record["primary"]["span"][name]
                .as_str()
                .unwrap()
                .parse()
                .unwrap()
        };
        (at("start"), at("end"))
    }

    /// Each rewritten file is refused for its strict syntax on its one side,
    /// with no Shared evidence, at its first offending byte: the comment's
    /// first slash, the brace past the trailing comma, the single quote, the
    /// byte no UTF-8 holds, and the empty file's end.
    #[test]
    fn each_rewritten_file_is_refused_at_its_first_offending_byte() {
        let bytes = Storefront::new().bytes();
        let text = std::str::from_utf8(&bytes).unwrap();
        let quote = text.find(r#""schemaVersion":"#).unwrap() + r#""schemaVersion":"#.len();
        let at = project_id_at(&bytes);
        let expected = [
            (1, 2),
            (bytes.len(), bytes.len() + 1),
            (quote, quote + 1),
            (at, at + 1),
            (0, 0),
        ];
        for ((id, reason, _), span_at) in REWRITTEN.iter().zip(expected) {
            let (case, done) = run_of(id);
            assert!(matches!(case.programmatic, Side::Unpaired(own) if own == *reason));
            assert_eq!(done.len(), 1, "{id}");
            let outcome = &done[0].1.outcome;
            assert_eq!(outcome["outcome"], "blocked", "{id}");
            assert!(outcome["resolutionEvidence"]["shared"].is_null(), "{id}");
            assert_eq!(
                reported(outcome),
                [(json!("project-profile-json-invalid"), Value::Null)],
                "{id}"
            );
            let occurrences = occurrences(outcome);
            assert_eq!(occurrences.len(), 1, "{id}");
            assert_eq!(span(occurrences[0]), span_at, "{id}");
        }
    }

    /// Each rewrite changes only what it names, and the bytes it leaves are
    /// no JSON; a byte no UTF-8 holds leaves the rest as it was.
    #[test]
    fn each_rewrite_spoils_only_what_it_names() {
        let bytes = br#"{"schemaVersion":"0","projectId":"app"}"#;
        assert_eq!(
            commented(bytes),
            br#"{// intlify
"schemaVersion":"0","projectId":"app"}"#
        );
        assert_eq!(
            trailing_comma(bytes),
            br#"{"schemaVersion":"0","projectId":"app",}"#
        );
        assert_eq!(
            single_quoted(bytes),
            br#"{"schemaVersion":'0',"projectId":"app"}"#
        );
        let spoiled = invalid_utf8(bytes);
        let at = project_id_at(bytes);
        assert_eq!(&bytes[at..=at], b"a");
        assert_eq!(spoiled[at], 0xFF);
        assert_eq!(
            spoiled
                .iter()
                .zip(bytes.iter())
                .filter(|(own, other)| own != other)
                .count(),
            1
        );
        assert!(std::str::from_utf8(&spoiled).is_err());
        for rewrite in [commented, trailing_comma, single_quoted] {
            assert!(serde_json::from_slice::<Value>(&rewrite(bytes)).is_err());
        }
        assert_eq!(appended(br#"{"a":1}"#, r#""b":2"#), br#"{"a":1,"b":2}"#);
        assert_eq!(escape(0xD800), format!("{}ud800", '\\'));
    }

    #[test]
    #[should_panic(expected = "the root is an object")]
    fn opening_bytes_that_are_no_object_is_refused() {
        opened(b"[1]");
    }

    #[test]
    #[should_panic(expected = "the root is an object")]
    fn closing_bytes_that_are_no_object_is_refused() {
        unclosed(b"[1]");
    }

    #[test]
    #[should_panic(expected = "a is new")]
    fn a_member_beside_one_of_its_name_is_refused() {
        beside(node(&json!({ "a": 1 })), vec![("a", Node::Null)]);
    }

    #[test]
    #[should_panic(expected = "one 1")]
    fn replacing_a_text_that_occurs_twice_is_refused() {
        replaced(b"[1,1]", "1", "2");
    }

    #[test]
    #[should_panic(expected = "one Project ID")]
    fn bytes_that_spell_two_project_ids_are_refused() {
        project_id_at(br#"{"projectId":"a","x":{"projectId":"b"}}"#);
    }

    #[test]
    #[should_panic(expected = "one web group")]
    fn a_profile_that_spells_its_web_group_twice_is_refused() {
        let mut storefront = Storefront::new();
        let app = &mut storefront.config["profiles"][SELECTED];
        let web = app["deploymentGroups"]["web"].clone();
        app["x"] = json!({ "web": web });
        repeated(&storefront);
    }

    /// A lone surrogate key and the least integer past the portable ones,
    /// in the file and as their markers in the Snapshot, are refused alike
    /// for those two reasons before any value; negative zero and zero reach
    /// one set, whose undeclared member alone is refused, with the
    /// JSON-compatibility check evaluated.
    #[test]
    fn the_edges_of_the_json_domain_are_refused_or_reached_alike() {
        let edges = "015-entry-json-compatibility-edges";
        for side in ["file", "programmatic"] {
            let outcome = outcome(edges, side);
            assert_eq!(outcome["outcome"], "blocked", "{side}");
            assert!(outcome["resolutionEvidence"]["shared"].is_null(), "{side}");
            assert_eq!(
                reported(outcome),
                [
                    (
                        json!("project-profile-input-not-json-compatible"),
                        json!("invalid-unicode")
                    ),
                    (
                        json!("project-profile-input-not-json-compatible"),
                        json!("non-portable-number")
                    ),
                ],
                "{side}"
            );
        }
        let numbers = done("015-entry-number-edges");
        assert_eq!(numbers.len(), 2);
        let sets = numbers
            .iter()
            .map(|(_, done)| done.materialized.as_ref().unwrap())
            .collect::<Vec<_>>();
        assert!(sets[0] == sets[1]);
        for (side, done) in numbers {
            assert_eq!(
                reported(&done.outcome),
                [(json!("project-profile-unknown-field"), Value::Null)],
                "{side}"
            );
            let compatible = done.outcome["resolutionEvidence"]["entry"]["evaluationStatus"]
                .as_array()
                .unwrap()
                .iter()
                .find(|row| row["owner"]["check"] == "entry.input.json-compatible")
                .unwrap();
            assert_eq!(compatible["record"]["state"], "evaluated", "{side}");
        }
        let text = incompatible_members();
        assert!(text.contains(&escape(0xD800)));
        assert!(text.ends_with("9007199254740992"));
        assert!(serde_json::from_str::<Value>(&format!("{{{NUMBERS}}}")).is_ok());
    }

    /// The file spells the greatest portable integer, past which the next
    /// integer is not portable, and negative zero, which reads as the zero
    /// the Snapshot holds: a spelling its value does not keep.
    #[test]
    fn the_file_spells_the_greatest_portable_integer_and_negative_zero() {
        use crate::materialize::PortableNumber;
        let spelled = format!("{{{NUMBERS}}}");
        let value: Value = serde_json::from_str(&spelled).unwrap();
        let numbers = value["x-number"].as_array().unwrap();
        assert_eq!(numbers.len(), 2);
        let greatest = numbers[0].as_f64().unwrap();
        assert!(PortableNumber::new(greatest).is_some());
        assert!(PortableNumber::new(greatest + 1.0).is_none());
        assert!(numbers[1]
            .as_f64()
            .is_some_and(|zero| zero.abs() < f64::EPSILON));
        assert_ne!(serde_json::to_string(&value).unwrap(), spelled);
    }

    /// The members written more than once are refused for each later member
    /// of a name, the profile's and the group's under their safe paths
    /// first, then the undeclared one's twice under its redacted path, each
    /// with every other member of its name as related Evidence.
    #[test]
    fn each_later_member_of_a_name_is_an_occurrence() {
        let outcome = outcome("015-entry-members-duplicate", "file");
        assert_eq!(
            reported(outcome),
            [(json!("project-profile-json-member-duplicate"), Value::Null)]
        );
        let occurrences = occurrences(outcome);
        let paths = occurrences
            .iter()
            .map(|record| record["primary"]["path"].clone())
            .collect::<Vec<_>>();
        let safe = |names: &[&str]| -> Value {
            names
                .iter()
                .map(|name| json!({ "safe-member": name }))
                .collect()
        };
        assert_eq!(paths[0], safe(&["profiles", SELECTED]));
        assert_eq!(
            paths[1],
            safe(&["profiles", SELECTED, "deploymentGroups", "web"])
        );
        for path in &paths[2..] {
            assert!(path[0].get("redacted-member").is_some());
        }
        let related = occurrences
            .iter()
            .map(|record| record["related"].as_array().unwrap().len())
            .collect::<Vec<_>>();
        assert_eq!(related, [1, 1, 2, 2]);
        let bytes = repeated(&Storefront::new());
        let text = String::from_utf8(bytes).unwrap();
        assert_eq!(text.matches(r#""x":"#).count(), 3);
        assert_eq!(
            text.matches(&format!(r#""{}pp":"#, escape(0x61))).count(),
            1
        );
    }

    /// The web group is written twice in the first profile, before the
    /// escaped key writes the profile again, so that the members of a member
    /// a later one of its name follows are read for their own repetitions;
    /// the second profile writes it once.
    #[test]
    fn the_web_group_is_repeated_in_the_profile_a_later_one_follows() {
        let text = String::from_utf8(repeated(&Storefront::new())).unwrap();
        let second = text.find(&format!(r#""{}pp":"#, escape(0x61))).unwrap();
        assert_eq!(text[..second].matches(r#""web":"#).count(), 2);
        assert_eq!(text[second..].matches(r#""web":"#).count(), 1);
    }

    /// Each Snapshot marker is reported where it stands: the default
    /// locale's under its safe path before those below the undeclared member,
    /// whose redacted path keeps both members; the key past its bound at the
    /// object that owns it, its witness one past the limit; and the largest
    /// witness a terminal marker can name, in place of the configuration's
    /// last node.
    #[test]
    fn each_snapshot_marker_is_reported_where_it_stands() {
        let markers = outcome("015-entry-snapshot-undeclared-markers", "programmatic");
        assert_eq!(
            reported(markers),
            [
                (
                    json!("project-profile-input-not-json-compatible"),
                    json!("dynamic-container")
                ),
                (
                    json!("project-profile-input-not-json-compatible"),
                    json!("unsupported-type")
                ),
            ]
        );
        let paths = occurrences(markers)
            .into_iter()
            .map(|record| record["primary"]["path"].as_array().unwrap().clone())
            .collect::<Vec<_>>();
        assert_eq!(paths.len(), 3);
        assert_eq!(
            paths[1],
            [
                json!({ "safe-member": "profiles" }),
                json!({ "safe-member": SELECTED }),
                json!({ "safe-member": "defaultRequestedLocale" }),
            ]
        );
        for path in [&paths[0], &paths[2]] {
            assert_eq!(path.len(), 2);
            assert!(path
                .iter()
                .all(|segment| segment.get("redacted-member").is_some()));
        }
        let (longest, key) = longest_and_key(&Storefront::new());
        assert!(u64::try_from(key.len()).unwrap() > longest);
        let over = outcome("015-entry-snapshot-key-over-string-bound", "programmatic");
        let finding = findings(over)[0];
        assert_eq!(
            finding["details"],
            json!({
                "bound": "bootstrapOnly.snapshot.maxSingleStringBytes",
                "limit": longest.to_string(),
                "actual": (longest + 1).to_string(),
                "actualRelation": "at-least",
            })
        );
        assert_eq!(
            occurrences(over)[0]["primary"]["path"],
            json!([{ "safe-member": "profiles" }, { "safe-member": SELECTED }])
        );
        let (_, snapshot) = key_over_bound();
        let Node::Object(root) = &snapshot else {
            panic!("the root is an object")
        };
        let Node::Object(profiles) = &root["profiles"] else {
            panic!("the profiles are an object")
        };
        assert!(
            profiles[SELECTED]
                == Node::Marker(Marker::BootstrapLimitExceeded {
                    bound: SnapshotBound::SingleStringBytes,
                    witness: longest + 1,
                })
        );
        let max = outcome("015-entry-limit-witness-max", "programmatic");
        let finding = findings(max)[0];
        assert_eq!(finding["details"]["limit"], (u64::MAX - 1).to_string());
        assert_eq!(finding["details"]["actual"], u64::MAX.to_string());
        assert_eq!(
            occurrences(max)[0]["primary"]["path"],
            json!([{ "safe-member": "schemaVersion" }])
        );
    }

    /// The source of an entry it does not mark non-secret is named by a
    /// redacted token without a locator, which another identity under the
    /// same tag shares; beside the storefront's marked identities, which are
    /// the same, the invocation is corrupt rather than stale.
    #[test]
    fn an_unmarked_identity_is_named_by_its_tag_s_token() {
        let source = |id: &str, side: &str| {
            outcome(id, side)["resolutionEvidence"]["entry"]["entryDependencies"][0]["record"]
                .clone()
        };
        for side in ["file", "programmatic"] {
            let own = source(UNMARKED, side);
            assert!(own["source"]["redacted"]["token"].is_string(), "{side}");
            assert!(own.get("locator").is_none(), "{side}");
            assert_eq!(
                source("015-entry-sources-unmarked-regrouped", side)["source"],
                own["source"],
                "{side}"
            );
            assert_eq!(
                outcome(UNMARKED, side)["profile"],
                outcome(STOREFRONT, side)["profile"]
            );
        }
        let (_, storefront) = run_of(STOREFRONT);
        for (side, later) in done(UNMARKED) {
            let (_, earlier) = storefront.iter().find(|(own, _)| own == side).unwrap();
            assert!(
                !holds(InvocationStale, earlier, later, committed()),
                "{side}"
            );
        }
    }

    /// The regrouped case changes, beside the case it relates to, whose
    /// identities carry the same marks, the payload of each identity alone.
    #[test]
    fn the_regrouped_case_renames_the_identities_of_the_case_it_relates_to() {
        let cases = super::super::all(committed());
        let case = |id: &str| cases.iter().find(|case| case.id == id).unwrap();
        let regrouped = case("015-entry-sources-unmarked-regrouped");
        let other = case(regrouped.relations[0].case);
        for ((side, own), (_, base)) in regrouped.sides().into_iter().zip(other.sides()) {
            let (Side::Paired(own), Side::Paired(base)) = (own, base) else {
                panic!("both cases pair their {side} entries")
            };
            assert_eq!(*own, renamed(base.clone(), REGROUPED), "{side}");
        }
    }

    /// A span the sidecar gives names the call-site source without a locator
    /// of the entry's; a candidate that is no span, or that no Evidence
    /// selects, leaves the Programmatic Entry's source and locator; the
    /// Shared result is the case's without a sidecar, and neither the
    /// source's bytes nor its mappings appear. Beside the storefront, the
    /// sidecar's locator names its spans and the profile is the same.
    #[test]
    fn a_span_names_the_call_site_source_and_no_other_locator() {
        let spans = outcome("015-entry-call-site-spans", "programmatic");
        let base = outcome("015-locale-default-not-in-project", "programmatic");
        assert_eq!(
            spans["resolutionEvidence"]["shared"],
            base["resolutionEvidence"]["shared"]
        );
        let call_site = json!({ "safe-opaque": hex(CALL_SITE_IDENTITY.as_bytes()) });
        let length = CALL_SITE.len().to_string();
        let mut named = Vec::new();
        for row in spans["resolutionEvidence"]["entry"]["evidenceIndex"]
            .as_array()
            .unwrap()
        {
            let record = &row["record"];
            let pointer = record["value"]["exact-json-pointer"].as_str().unwrap();
            if record.get("span").is_some() {
                assert_eq!(record["source"], call_site, "{pointer}");
                assert!(record.get("locator").is_none(), "{pointer}");
                named.push((pointer.to_owned(), record["span"].clone()));
            } else {
                assert_eq!(
                    record["locator"],
                    json!({ "safe-uri": "https://example.com/storefront" }),
                    "{pointer}"
                );
            }
        }
        let span = |start: &str, end: &str| json!({ "start": start, "end": end });
        assert_eq!(
            named,
            [
                (
                    "/profiles/app/coverage/defaultMode".to_owned(),
                    span("0", "0")
                ),
                (
                    "/profiles/app/coverage/rules/0".to_owned(),
                    span("0", &length)
                ),
                (
                    "/profiles/app/coverage/rules/1".to_owned(),
                    span(&length, &length)
                ),
                (
                    "/profiles/app/defaultRequestedLocale".to_owned(),
                    span("0", "12")
                ),
            ]
        );
        let dependency = spans["resolutionEvidence"]["entry"]["entryDependencies"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["record"]["slot"] == "call-site-source")
            .unwrap();
        assert_eq!(
            dependency["record"]["revision"],
            call_site_source_revision(CALL_SITE.as_bytes())
        );
        let text = spans.to_string();
        assert!(!text.contains(CALL_SITE.trim_end()));
        assert!(!text.contains(&hex(CALL_SITE.as_bytes())));
        let checked = outcome("015-entry-call-site-checked", "programmatic");
        assert_eq!(
            checked["profile"],
            outcome(STOREFRONT, "programmatic")["profile"]
        );
        let labelled = checked["resolutionEvidence"]["entry"]["evidenceIndex"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["record"]["locator"] == json!({ "safe-label": "app.ts" }))
            .count();
        assert_eq!(labelled, 3);
    }

    /// Beside the storefront, each coverage rule's Evidence names a span of
    /// its own, so that no rule's span stands for another's.
    #[test]
    fn each_rule_s_evidence_names_a_span_of_its_own() {
        use std::collections::{BTreeMap, BTreeSet};
        let checked = outcome("015-entry-call-site-checked", "programmatic");
        let spans = checked["resolutionEvidence"]["entry"]["evidenceIndex"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| &row["record"])
            .filter_map(|record| {
                let pointer = record["value"]["exact-json-pointer"].as_str()?;
                pointer
                    .starts_with("/profiles/app/coverage/rules/")
                    .then(|| (pointer.to_owned(), record["span"].to_string()))
            })
            .collect::<BTreeMap<_, _>>();
        assert_eq!(spans.len(), 3);
        assert_eq!(spans.values().collect::<BTreeSet<_>>().len(), 3);
    }

    /// Each case of an entry's identity or sidecar declares, to the case it
    /// relates to, each relation kind that holds on every side both pair,
    /// and no other.
    #[test]
    fn each_relation_declares_each_kind_that_holds() {
        use crate::conformance::case::RelationKind;
        for id in [
            UNMARKED,
            "015-entry-sources-unmarked-regrouped",
            "015-entry-call-site-checked",
        ] {
            let (case, later) = run_of(id);
            let other = case.relations[0].case;
            assert!(
                case.relations.iter().all(|relation| relation.case == other),
                "{id}"
            );
            let (_, earlier) = run_of(other);
            let declared = case
                .relations
                .iter()
                .map(|relation| relation.kind)
                .collect::<Vec<_>>();
            for kind in RelationKind::ALL {
                let holds = later.iter().all(|(side, later)| {
                    let (_, earlier) = earlier.iter().find(|(own, _)| own == side).unwrap();
                    holds(kind, earlier, later, committed())
                });
                assert_eq!(declared.contains(&kind), holds, "{id} {}", kind.id());
            }
        }
    }

    /// The canaries are in their case's entries and in no expected outcome of
    /// any case, neither as given, nor as the hexadecimal of their bytes, as
    /// an opaque value retains a non-secret identity, nor as the SHA-256 of
    /// their bytes.
    #[test]
    fn the_canaries_are_in_no_expected_outcome() {
        let hashed = CANARIES.map(|canary| {
            hex(&intlify_shared_json::encoding::digest_bytes(
                canary.as_bytes(),
            ))
        });
        let opaque = CANARIES.map(|canary| hex(canary.as_bytes()));
        for (case, done) in super::super::tests::runs() {
            for (side, done) in done {
                let text = done.outcome.to_string();
                for ((canary, hashed), opaque) in CANARIES.iter().zip(&hashed).zip(&opaque) {
                    assert!(!text.contains(canary), "{} {side} {canary}", case.id);
                    assert!(
                        !text.contains(hashed.as_str()),
                        "{} {side} {canary}",
                        case.id
                    );
                    assert!(
                        !text.contains(opaque.as_str()),
                        "{} {side} {canary}",
                        case.id
                    );
                }
            }
        }
        let (case, _) = run_of(CANARY_CASE);
        let (Side::Paired(file), Side::Paired(programmatic)) = (&case.file, &case.programmatic)
        else {
            panic!("the canary case pairs its entries")
        };
        let bytes = decode(
            file["configuration-file"]["input"]["bytes"]["bytes"]
                .as_str()
                .unwrap(),
        );
        let held = [
            file.to_string(),
            String::from_utf8(bytes).unwrap(),
            programmatic.to_string(),
        ]
        .concat();
        assert!(CANARIES.iter().all(|canary| held.contains(canary)));
    }

    /// Each name or key unsafe to retain is redacted where it is reported:
    /// the root's three undeclared members and the targets' two keys each
    /// an occurrence of one Finding, the rule's member and the alias key
    /// below safe members and an index, and the missing field below the
    /// redacted target key; the programmatic side names the rule's member by
    /// its sidecar's span.
    #[test]
    fn unsafe_names_are_redacted_where_they_are_reported() {
        for side in ["file", "programmatic"] {
            let outcome = outcome("015-structural-redacted-members", side);
            let occurrences = occurrences(outcome);
            let by_check = |check: &str| {
                occurrences
                    .iter()
                    .filter(|record| record["finding"]["check"] == check)
                    .map(|record| record["primary"].clone())
                    .collect::<Vec<_>>()
            };
            let root = by_check("structural.root.known-field");
            assert_eq!(root.len(), 3, "{side}");
            let keys = by_check("structural.target-key.field-value");
            assert_eq!(keys.len(), 2, "{side}");
            let last = |primary: &Value| {
                primary["value"]["redacted-logical-path"]
                    .as_array()
                    .unwrap()
                    .last()
                    .unwrap()
                    .clone()
            };
            for primary in root.iter().chain(&keys) {
                assert!(last(primary).get("redacted-member").is_some(), "{side}");
            }
            let note = &by_check("structural.profile.known-field")[0];
            let path = note["value"]["redacted-logical-path"].as_array().unwrap();
            assert_eq!(path[4], json!({ "array-index": "0" }), "{side}");
            assert!(path[5].get("redacted-member").is_some(), "{side}");
            let alias = &by_check("structural.profile.field-type")[0];
            assert!(last(alias).get("redacted-member").is_some(), "{side}");
            let missing = &by_check("structural.target.required-field")[0];
            let path = missing["value"]["redacted-logical-path"]
                .as_array()
                .unwrap();
            assert!(path[3].get("redacted-member").is_some(), "{side}");
            assert_eq!(
                path[4],
                json!({ "safe-member": "requestedLocales" }),
                "{side}"
            );
            let call_site = json!({ "safe-opaque": hex(CALL_SITE_IDENTITY.as_bytes()) });
            if side == "programmatic" {
                assert_eq!(note["span"], json!({ "start": "0", "end": "12" }));
                assert_eq!(note["source"], call_site);
            } else {
                assert_ne!(note["source"], call_site);
            }
        }
    }

    /// The browser's field value refused under another Target ID is the same
    /// check and code, with another subject, since a target's fields are
    /// scoped by its key.
    #[test]
    fn a_target_s_subject_changes_with_its_target_id() {
        for side in ["file", "programmatic"] {
            let key = |id: &str| findings(outcome(id, side))[0]["key"].clone();
            let (own, other) = (
                key("015-structural-target-field-value-other-parent"),
                key("015-structural-target-field-value"),
            );
            assert_eq!(own["check"], other["check"], "{side}");
            assert_eq!(own["code"], other["code"], "{side}");
            assert_ne!(own["subject"], other["subject"], "{side}");
        }
        let renamed = renamed_parent();
        let app = &renamed.config["profiles"][SELECTED];
        let targets = app["targetProfiles"].as_object().unwrap();
        assert_eq!(
            targets.keys().collect::<Vec<_>>(),
            [RENAMED_BROWSER, "server"]
        );
        assert_eq!(targets[RENAMED_BROWSER]["requestedLocales"], json!([]));
    }

    /// An entry's source is the file's or the programmatic entry's input;
    /// unmarking it drops its locator, renaming it keeps its tag, and a
    /// secret is both unmarked and renamed.
    #[test]
    fn an_entry_s_source_is_changed_where_it_is() {
        let storefront = Storefront::new();
        for mut entry in [storefront.file(), storefront.programmatic()] {
            let tag = source(&mut entry)["identity"]
                .as_str()
                .unwrap()
                .split_once(':')
                .unwrap()
                .0
                .to_owned();
            let unmarked = unmarked(entry.clone());
            let mut held = unmarked.clone();
            assert_eq!(source(&mut held)["nonSecret"], false);
            assert!(source(&mut held).get("locator").is_none());
            let mut renamed = renamed(entry.clone(), "other");
            assert_eq!(source(&mut renamed)["identity"], format!("{tag}:other"));
            assert_eq!(source(&mut renamed)["nonSecret"], true);
            let mut secret = secret(entry.clone(), "other");
            assert_eq!(source(&mut secret)["nonSecret"], false);
            assert!(source(&mut secret).get("locator").is_some());
        }
    }

    #[test]
    #[should_panic(expected = "an entry submits its source")]
    fn an_entry_without_a_source_is_refused() {
        source(&mut json!({}));
    }

    /// A mapping writes each edge of its path as a key or an index, beside
    /// its role and its span; a sidecar holds its identity, its revision, its
    /// source, and a locator only when given; a path below the profile
    /// starts at its declaration; and the spans case gives a negative span.
    #[test]
    fn a_sidecar_holds_its_mappings_and_its_locator() {
        let mapped = mapping(&rule(2), "node", (-1, 3));
        assert_eq!(
            mapped,
            json!({
                "path": [
                    { "key": "profiles" },
                    { "key": SELECTED },
                    { "key": "coverage" },
                    { "key": "rules" },
                    { "index": 2 },
                ],
                "role": "node",
                "span": { "start": -1, "end": 3 },
            })
        );
        let bare = sidecar(&[], None);
        assert!(bare.get("locator").is_none());
        assert_eq!(bare["identity"], CALL_SITE_IDENTITY);
        assert_eq!(
            decode(bare["source"]["bytes"].as_str().unwrap()),
            CALL_SITE.as_bytes()
        );
        let label = json!({ "variant": "safe-label", "payload": "app.ts", "nonSecret": true });
        assert_eq!(sidecar(&[], Some(label.clone()))["locator"], label);
        let carried = carrying(Storefront::new().programmatic(), bare.clone());
        assert_eq!(
            carried["configuration-programmatic"]["input"]["callSite"],
            bare
        );
        assert_eq!(rule_mappings().len(), 3);
        assert_eq!(span_mappings().len(), 10);
        assert_eq!(note_mappings().len(), 2);
        // Among the candidates that are no span, one starts before the source.
        assert!(span_mappings()
            .iter()
            .any(|mapping| mapping["span"]["start"]
                .as_i64()
                .is_some_and(|start| start < 0)));
    }
}
