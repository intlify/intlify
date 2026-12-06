// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The Resolver Cases of the forms a locale spelling takes.
//!
//! The project's requested locales spell the forms a valid locale takes:
//! scripts and regions, a language alone, `und`, pseudo and user-assigned
//! regions, and `-u-` and `-t-` extensions whose keys and values are
//! canonical, each listed canonically in byte order, beside one spelling in
//! upper case, a warning that suggests its canonical form. Negotiation alias
//! keys spell deprecated languages and regions, keywords out of order, and
//! keyword values whose canonical form is another, each a warning that
//! suggests its replacement, and beside them the same aliases spelled
//! canonically, an equivalence. The requested locales also spell forms that
//! are no valid locale, each refused at its own position and none repaired,
//! a wildcard, a range, and a protocol token among them.
//!
//! Two spellings of one locale are one duplicate once canonicalized, which
//! the requested set's bound counts once; every raw occurrence counts
//! toward the occurrence bound before any canonicalization. A project of
//! one requested locale is checked; without its default it is refused,
//! and a target whose default its project's default does not supply is
//! refused, neither inferring the one locale it has. A Target Profile's
//! direction spelled in upper case gives the canonical locale none.
//!
//! Each case changes the configuration both entries spell, or a bound or
//! a Target Profile, common inputs, so each is paired.

use serde_json::{json, Map, Value};

use crate::artifacts::content::sample;
use crate::artifacts::envelope::{envelope_of, ArtifactKind};
use crate::construction::resolver::ConstructedResolver;
use crate::resolver::limits::Group;

use super::relations::{related, SAME_PROFILE};
use super::{bound_at, paired, Case, Storefront, JOBS, SELECTED};

/// The valid forms the project's requested locales spell, `EN` in upper case.
const EXTENDED: [&str; 23] = [
    "zh-Hant",
    "zh-HK",
    "ja-JP",
    "ja",
    "EN",
    "zh-Hant-TW",
    "ar-EG-u-nu-latn",
    "und-Latn-t-und-cyrl",
    "en-XA",
    "ar-XB",
    "en-XK",
    "und",
    "en-ZZ",
    "en-u-ca-buddhist",
    "und-t-m0-bgn",
    "und-t-x0-abcdef",
    "und-t-x0-abc-defgh",
    "en-u-kn",
    "en-u-ca-islamic-umalqura",
    "en-u-kr-latn-digit",
    "en-u-rg-uszzzz",
    "en-u-dx-thai",
    "en-u-kr-others",
];

/// An alias key as a case spells it, its canonical form, and its
/// destination.
type AliasKey = (&'static str, &'static str, &'static str);

/// The alias keys whose canonical form is another, each with that form and
/// its destination, and the one already canonical, `en-u-ca-islamic-civil`.
const ALIAS_KEYS: [AliasKey; 9] = [
    ("iw-IL", "he-IL", "en"),
    ("en-SU", "en-RU", "en"),
    ("en-u-nu-latn-ca-gregory", "en-u-ca-gregory-nu-latn", "en"),
    ("und-u-ca-islamicc", "und-u-ca-islamic-civil", "en"),
    ("en-u-ms-imperial", "en-u-ms-uksystem", "en"),
    ("en-u-ca-ethiopic-amete-alem", "en-u-ca-ethioaa", "en"),
    ("en-u-kn-yes", "en-u-kn", "en"),
    ("en-u-sd-no23", "en-u-sd-no50", "en"),
    ("en-u-ca-islamic-civil", "en-u-ca-islamic-civil", "ja"),
];

/// The spellings that are no valid locale, which the requested locales
/// spell after `ja` and `en`.
const INVALID: [&str; 35] = [
    "root",
    "Latn",
    "en_US.UTF-8",
    "en_US@calendar=gregorian",
    "my locale",
    "abcdefgh",
    "abcde-US",
    "zz",
    "en-u-ca-madeup",
    "en-u-zz-abc",
    "qfz",
    "und-Qaaq",
    "en-XC",
    "en-t-qfz",
    "en-x-brand",
    "en-a-foo",
    "en-US-u-ca-gregory-x-brand",
    "en-u-ca-gregorian",
    "en-u-attr-ca-gregory",
    "en-u-ca-gregory-ca-buddhist",
    "en-t-ja-m0-bgn-m0-ungegn",
    "en-u-ca",
    "en-u-ca-gregory-japanese",
    "en-u-kr-latn-latn",
    "en-u-sd-uszzzz",
    "en-u-kh",
    "en-u-vt-0041",
    "en-u-co-big5han",
    "en-u-hc-c12",
    "aoh",
    "und-t-hy-arevela",
    "und-u-sd-fi01",
    "*",
    "en-*",
    "en-US;q=0.8",
];

/// The aliases' case with each key spelled non-canonically.
const NON_CANONICAL_KEYS: &str = "015-locale-alias-keys-non-canonical-forms";

/// The project of one requested locale.
const SINGLE: &str = "015-locale-single-requested";

/// The storefront whose aliases add each key of [`ALIAS_KEYS`], spelled as
/// `spelled` gives it, to its destination.
fn aliased(spelled: fn(&AliasKey) -> &'static str) -> Storefront {
    let mut storefront = Storefront::new();
    let aliases = &mut storefront.config["profiles"][SELECTED]["localeNegotiation"]["aliases"];
    for key in &ALIAS_KEYS {
        aliases[spelled(key)] = json!(key.2);
    }
    storefront
}

/// The storefront that requests `requested` in the project.
fn requesting(requested: &[&str]) -> Storefront {
    let mut storefront = Storefront::new();
    storefront.config["profiles"][SELECTED]["requestedLocales"] = json!(requested);
    storefront
}

/// The storefront under `limits` that requests `requested` in the project.
fn requesting_under(requested: &[&str], group: Group, name: &str, limit: u64) -> Storefront {
    let mut storefront = Storefront::at(bound_at(group, name, limit));
    storefront.config["profiles"][SELECTED]["requestedLocales"] = json!(requested);
    storefront
}

/// The storefront of one requested locale, `en`, in the project, both
/// targets, and the browser's override, without the fallback sequence and
/// the coverage rules of `ja`.
fn single() -> Storefront {
    let mut storefront = Storefront::new();
    let app = &mut storefront.config["profiles"][SELECTED];
    app["requestedLocales"] = json!(["en"]);
    for target in ["browser", "server"] {
        app["targetProfiles"][target]["requestedLocales"] = json!(["en"]);
    }
    app["messageFallback"] = Value::Object(Map::new());
    app["coverage"]["rules"]
        .as_array_mut()
        .expect("the coverage lists its rules")
        .retain(|rule| rule.get("requestedLocales").is_none());
    storefront
}

/// `storefront` without the selected declaration's member at `pointer`.
fn without(mut storefront: Storefront, pointer: &str) -> Storefront {
    let (parent, name) = pointer
        .rsplit_once('/')
        .expect("a pointer below the declaration");
    storefront.config["profiles"][SELECTED]
        .pointer_mut(parent)
        .and_then(Value::as_object_mut)
        .and_then(|object| object.remove(name))
        .expect("the declaration has the member");
    storefront
}

/// The storefront whose worker, in the second group, requests `ja` and `zh`,
/// a locale the project also requests, under a Target Profile that gives
/// directions to the sample's locales and to `ZH`, the upper-case spelling
/// of `zh`.
fn upper_case_direction() -> Storefront {
    let mut storefront = Storefront::new();
    storefront.config["profiles"][SELECTED]["requestedLocales"] = json!(["ja", "en", "zh"]);
    storefront.add_worker(&["ja", "zh"]);
    let mut content = sample(ArtifactKind::TargetProfile);
    content["hydration"]["roles"] = json!([]);
    let directions = content["locale"]["directions"]
        .as_array_mut()
        .expect("a Target Profile lists its directions");
    directions.insert(0, json!({ "locale": "ZH", "direction": "LTR" }));
    let (_, target, identity) = JOBS;
    let member = envelope_of(ArtifactKind::TargetProfile, identity, "1", content);
    storefront.replace(&format!("/targetProfiles/{target}/profile"), member);
    storefront
}

/// The cases of the forms a locale spelling takes, on the resolver
/// `constructed`.
pub(super) fn cases(constructed: &ConstructedResolver) -> Vec<Case> {
    let invalid = ["ja", "en"].into_iter().chain(INVALID).collect::<Vec<_>>();
    let mut not_inherited = Storefront::two_groups();
    let worker = &mut not_inherited.config["profiles"][SELECTED]["targetProfiles"][JOBS.1];
    worker
        .as_object_mut()
        .and_then(|worker| worker.remove("defaultRequestedLocale"))
        .expect("the worker overrides the project's default");
    vec![
        paired(
            constructed,
            "015-locale-requested-extended",
            &requesting(&EXTENDED),
            &["locale.requested.canonical"],
        ),
        paired(
            constructed,
            NON_CANONICAL_KEYS,
            &aliased(|key| key.0),
            &["locale.alias-key.canonical"],
        ),
        Case {
            relations: related(NON_CANONICAL_KEYS, &[(None, SAME_PROFILE)]),
            ..paired(
                constructed,
                "015-locale-alias-keys-canonical-forms",
                &aliased(|key| key.1),
                &[],
            )
        },
        paired(
            constructed,
            "015-locale-requested-invalid-forms",
            &requesting(&invalid),
            &["locale.requested.canonical"],
        ),
        paired(
            constructed,
            "015-locale-requested-alias-collision",
            &requesting_under(
                &["ja", "en", "he-IL", "iw-IL"],
                Group::LocaleResolution,
                "maxRequestedLocales",
                3,
            ),
            &["locale.requested.canonical", "locale.requested.unique"],
        ),
        paired(
            constructed,
            "015-locale-occurrences-duplicate-heavy",
            &requesting_under(
                &["ja", "en", "en", "en"],
                Group::LocaleResolution,
                "maxLocaleOccurrences",
                16,
            ),
            &["locale.occurrences.within-bound"],
        ),
        paired(constructed, SINGLE, &single(), &[]),
        paired(
            constructed,
            "015-locale-single-requested-default-missing",
            &without(single(), "/defaultRequestedLocale"),
            &["structural.profile.required-field"],
        ),
        paired(
            constructed,
            "015-target-default-not-inherited",
            &not_inherited,
            &["target.effective-default.supported"],
        ),
        paired(
            constructed,
            "015-target-direction-non-canonical",
            &upper_case_direction(),
            &["target.requested-locales.directed"],
        ),
    ]
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::super::locales::Spelling;
    use super::super::tests::{findings, run_of};
    use super::*;

    /// The outcome the `side` entry of the case `id` expects.
    fn outcome(id: &str, side: &str) -> &'static Value {
        let (_, done) = run_of(id);
        let (_, done) = done.iter().find(|(own, _)| *own == side).unwrap();
        &done.outcome
    }

    /// The pointer of the project's requested locale at `index`.
    fn requested_at(index: usize) -> String {
        format!("/profiles/{SELECTED}/requestedLocales/{index}")
    }

    /// The pointer of the alias key `key`.
    fn alias_at(key: &str) -> String {
        format!("/profiles/{SELECTED}/localeNegotiation/aliases/{key}")
    }

    /// Each valid form is checked in the project's set, which lists each
    /// canonically in unsigned byte order, and only `EN` warns, suggesting
    /// `en`.
    #[test]
    fn each_valid_form_is_checked_in_canonical_order() {
        let id = "015-locale-requested-extended";
        let at = EXTENDED
            .iter()
            .position(|spelling| *spelling == "EN")
            .unwrap();
        Spelling::NonCanonical.assert_each_reported(
            id,
            "locale.requested.canonical",
            &BTreeMap::from([(requested_at(at), json!("en"))]),
        );
        for side in ["file", "programmatic"] {
            let requested = outcome(id, side)["profile"]["projectLocales"]["requestedLocales"]
                .as_array()
                .unwrap()
                .iter()
                .map(|locale| locale.as_str().unwrap().to_owned())
                .collect::<Vec<_>>();
            let mut expected = EXTENDED
                .iter()
                .map(|spelling| if *spelling == "EN" { "en" } else { spelling })
                .map(str::to_owned)
                .collect::<Vec<_>>();
            expected.sort_unstable();
            assert_eq!(requested, expected, "{side}");
        }
    }

    /// The valid forms spell each kind of form the case names: a language
    /// alone, `und` alone, a script, a region, a script with a region, the
    /// pseudo regions, a user-assigned region, the unknown region, and `-u-`
    /// and `-t-` extensions.
    #[test]
    fn the_valid_forms_spell_each_kind_of_form() {
        let forms = EXTENDED
            .iter()
            .map(|form| form.split('-').collect::<Vec<_>>())
            .collect::<Vec<_>>();
        let any = |kind: &dyn Fn(&[&str]) -> bool| forms.iter().any(|form| kind(form));
        let script =
            |tag: &str| tag.len() == 4 && tag.bytes().all(|byte| byte.is_ascii_alphabetic());
        let region =
            |tag: &str| tag.len() == 2 && tag.bytes().all(|byte| byte.is_ascii_uppercase());
        assert!(
            any(&|form| form.len() == 1 && form[0] != "und"),
            "a language"
        );
        assert!(any(&|form| form == ["und"]), "und");
        assert!(any(&|form| form.len() == 2 && script(form[1])), "a script");
        assert!(any(&|form| form.len() == 2 && region(form[1])), "a region");
        assert!(
            any(&|form| form.len() == 3 && script(form[1]) && region(form[2])),
            "a script with a region"
        );
        for (kind, regions) in [
            ("a pseudo region", &["XA", "XB"][..]),
            ("a user-assigned region", &["XK"][..]),
            ("the unknown region", &["ZZ"][..]),
        ] {
            assert!(
                any(&|form| form.len() == 2 && regions.contains(&form[1])),
                "{kind}"
            );
        }
        assert!(any(&|form| form.contains(&"u")), "a -u- extension");
        assert!(any(&|form| form.contains(&"t")), "a -t- extension");
    }

    /// The forms that are no valid locale include a wildcard, a range, and a
    /// protocol token.
    #[test]
    fn the_invalid_forms_include_a_wildcard_a_range_and_a_protocol_token() {
        assert!(INVALID.contains(&"*"), "a wildcard");
        assert!(
            INVALID
                .iter()
                .any(|form| form.len() > 2 && form.ends_with("-*")),
            "a range"
        );
        assert!(
            INVALID.iter().any(|form| form.contains(";q=")),
            "a protocol token"
        );
    }

    /// Each alias key whose canonical form is another warns once with that
    /// form, the one already canonical not at all, and the profile names
    /// each key canonically; spelled canonically, no key warns and the
    /// profile is the same.
    #[test]
    fn each_alias_key_suggests_its_canonical_form() {
        let warned = ALIAS_KEYS
            .iter()
            .filter(|(spelled, canonical, _)| spelled != canonical)
            .map(|(spelled, canonical, _)| (alias_at(spelled), json!(canonical)))
            .collect::<BTreeMap<_, _>>();
        assert_eq!(warned.len(), 8);
        Spelling::NonCanonical.assert_each_reported(
            NON_CANONICAL_KEYS,
            "locale.alias-key.canonical",
            &warned,
        );
        let canonical = "015-locale-alias-keys-canonical-forms";
        for side in ["file", "programmatic"] {
            assert!(findings(outcome(canonical, side)).is_empty(), "{side}");
            let aliases =
                &outcome(NON_CANONICAL_KEYS, side)["profile"]["localeNegotiation"]["aliases"];
            assert_eq!(
                aliases,
                &outcome(canonical, side)["profile"]["localeNegotiation"]["aliases"]
            );
            for (_, key, destination) in ALIAS_KEYS {
                assert_eq!(aliases[key], destination, "{side} {key}");
            }
        }
    }

    /// Each form that is no valid locale is refused on its own at its
    /// position, none repaired into a valid locale.
    #[test]
    fn each_invalid_form_is_refused_on_its_own() {
        let refused = (0..INVALID.len())
            .map(|at| (requested_at(at + 2), Value::Null))
            .collect::<BTreeMap<_, _>>();
        Spelling::Invalid.assert_each_reported(
            "015-locale-requested-invalid-forms",
            "locale.requested.canonical",
            &refused,
        );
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

    /// Two spellings of one locale are one duplicate, beside the warning of
    /// the deprecated one, and the requested set's bound counts the locale
    /// once; every raw occurrence counts toward the occurrence bound, which
    /// a requested locale named three times passes before any
    /// canonicalization.
    #[test]
    fn a_locale_named_twice_is_counted_as_it_is_spelled() {
        for side in ["file", "programmatic"] {
            let collision = outcome("015-locale-requested-alias-collision", side);
            assert_eq!(collision["outcome"], "blocked", "{side}");
            assert_eq!(
                reported(collision),
                [
                    (json!("project-profile-locale-non-canonical"), Value::Null),
                    (json!("project-profile-locale-duplicate"), Value::Null),
                ],
                "{side}"
            );
            let heavy = outcome("015-locale-occurrences-duplicate-heavy", side);
            let finding = findings(heavy);
            assert_eq!(finding.len(), 1, "{side}");
            let details = &finding[0]["details"];
            assert_eq!(
                finding[0]["key"]["check"],
                "locale.occurrences.within-bound"
            );
            assert_eq!(details["bound"], "maxLocaleOccurrences", "{side}");
            assert_eq!(details["limit"], "16", "{side}");
            assert_eq!(details["actual"], "17", "{side}");
            assert_eq!(details["actualRelation"], "exact", "{side}");
        }
    }

    /// A project of one requested locale is checked with that locale alone,
    /// and without its default it is refused for the missing default; a
    /// worker whose one locale is not the project's default is refused for
    /// the default it inherits; neither infers the one locale it has.
    #[test]
    fn one_locale_is_never_taken_for_a_default() {
        for side in ["file", "programmatic"] {
            let profile = &outcome(SINGLE, side)["profile"];
            assert_eq!(profile["projectLocales"]["requestedLocales"], json!(["en"]));
            assert_eq!(
                profile["coverage"]["decisions"]
                    .as_object()
                    .unwrap()
                    .keys()
                    .collect::<Vec<_>>(),
                ["en"]
            );
            let missing = outcome("015-locale-single-requested-default-missing", side);
            assert!(findings(missing)
                .iter()
                .any(|finding| finding["details"]["field"] == json!(["defaultRequestedLocale"])));
            let inherited = outcome("015-target-default-not-inherited", side);
            assert_eq!(
                reported(inherited),
                [(
                    json!("project-profile-target-default-locale-not-supported"),
                    json!("inherited-project-default")
                )],
                "{side}"
            );
        }
    }

    /// A direction spelled in upper case gives the canonical locale none, so
    /// the worker's `zh` still has no direction.
    #[test]
    fn an_upper_case_direction_gives_no_direction() {
        for side in ["file", "programmatic"] {
            assert_eq!(
                reported(outcome("015-target-direction-non-canonical", side)),
                [(
                    json!("project-profile-target-locale-direction-missing"),
                    Value::Null
                )],
                "{side}"
            );
        }
    }

    /// The aliases a case adds keep the storefront's and add each key as
    /// spelled, to its destination; a requested set and a bound are set where
    /// the cases set them.
    #[test]
    fn each_storefront_spells_what_its_case_names() {
        for (spelled, at) in [(aliased(|key| key.0), 0), (aliased(|key| key.1), 1)] {
            let aliases = spelled.config["profiles"][SELECTED]["localeNegotiation"]["aliases"]
                .as_object()
                .unwrap();
            assert_eq!(aliases.len(), ALIAS_KEYS.len() + 1);
            assert_eq!(aliases["de"], "en");
            for key in &ALIAS_KEYS {
                let name = if at == 0 { key.0 } else { key.1 };
                assert_eq!(aliases[name], key.2, "{name}");
            }
        }
        let requested = requesting(&["en"]);
        assert_eq!(
            requested.config["profiles"][SELECTED]["requestedLocales"],
            json!(["en"])
        );
        let bounded = requesting_under(&["en"], Group::LocaleResolution, "maxRequestedLocales", 3);
        assert_eq!(
            bounded.config["profiles"][SELECTED]["requestedLocales"],
            json!(["en"])
        );
        assert_eq!(
            bounded.capability["policyComparable"]["localeResolution"]["maxRequestedLocales"],
            "3"
        );
    }

    /// The project of one requested locale requests `en` alone in the
    /// project and both targets, keeps only the coverage rule without
    /// locales, and maps no fallback sequence; leaving out its default
    /// removes that member alone.
    #[test]
    fn the_single_locale_project_keeps_one_locale() {
        let single = single();
        let app = &single.config["profiles"][SELECTED];
        assert_eq!(app["requestedLocales"], json!(["en"]));
        for target in ["browser", "server"] {
            assert_eq!(
                app["targetProfiles"][target]["requestedLocales"],
                json!(["en"])
            );
        }
        assert_eq!(app["messageFallback"], json!({}));
        assert_eq!(
            app["coverage"]["rules"],
            json!([{ "intentSurfaceClasses": ["checkout"], "mode": "direct-required" }])
        );
        let missing = without(single, "/defaultRequestedLocale");
        let app = &missing.config["profiles"][SELECTED];
        assert!(app.get("defaultRequestedLocale").is_none());
        assert_eq!(app["requestedLocales"], json!(["en"]));
    }

    #[test]
    #[should_panic(expected = "the declaration has the member")]
    fn leaving_out_a_member_the_declaration_lacks_is_refused() {
        without(Storefront::new(), "/coverage/nowhere");
    }

    /// Leaving out a member below the declaration's top level removes that
    /// member alone.
    #[test]
    fn leaving_out_a_nested_member_removes_it_alone() {
        let storefront = Storefront::new();
        let before = storefront.config["profiles"][SELECTED]["coverage"].clone();
        let left = without(storefront, "/coverage/defaultMode");
        let coverage = &left.config["profiles"][SELECTED]["coverage"];
        assert!(coverage.get("defaultMode").is_none());
        assert_eq!(coverage["rules"], before["rules"]);
    }

    /// The collision's set bound counts its two spellings of one locale
    /// once: the bound is the number of locales its spellings name, one
    /// below the number of its spellings, which a bound that counted each
    /// spelling would refuse.
    #[test]
    fn the_collision_s_set_bound_counts_one_locale_once() {
        use crate::construction::resolver::committed;
        use crate::resolver::origin::SafeOriginKind;
        let cases = super::super::all(committed());
        let case = cases
            .iter()
            .find(|case| case.id == "015-locale-requested-alias-collision")
            .unwrap();
        let capability =
            &case.common[SafeOriginKind::ImplementationCapability.id()]["input"]["json"];
        let bound = capability["policyComparable"]["localeResolution"]["maxRequestedLocales"]
            .as_str()
            .unwrap()
            .parse::<usize>()
            .unwrap();
        let super::super::Side::Paired(file) = &case.file else {
            panic!("the collision pairs its file entry")
        };
        let bytes = crate::conformance::fixture::decode(
            file["configuration-file"]["input"]["bytes"]["bytes"]
                .as_str()
                .unwrap(),
        );
        let config: Value = serde_json::from_slice(&bytes).unwrap();
        let spelled = config["profiles"][SELECTED]["requestedLocales"]
            .as_array()
            .unwrap()
            .iter()
            .map(|locale| locale.as_str().unwrap())
            .collect::<Vec<_>>();
        let named = spelled
            .iter()
            .map(|spelling| {
                ALIAS_KEYS
                    .iter()
                    .find(|(key, _, _)| key == spelling)
                    .map_or(*spelling, |(_, canonical, _)| canonical)
            })
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(bound, named.len());
        assert_eq!(bound + 1, spelled.len());
    }

    /// Spelling the alias keys canonically declares, to the case that spells
    /// them otherwise, each relation kind that holds on both sides, and no
    /// other.
    #[test]
    fn the_canonical_keys_declare_each_kind_that_holds() {
        use crate::conformance::case::RelationKind;
        use crate::conformance::resolution::related;
        use crate::construction::resolver::committed;
        let (case, later) = run_of("015-locale-alias-keys-canonical-forms");
        let (_, earlier) = run_of(NON_CANONICAL_KEYS);
        assert!(case
            .relations
            .iter()
            .all(|relation| relation.case == NON_CANONICAL_KEYS));
        let declared = case
            .relations
            .iter()
            .map(|relation| relation.kind)
            .collect::<Vec<_>>();
        for kind in RelationKind::ALL {
            let holds = later
                .iter()
                .zip(earlier)
                .all(|((_, later), (_, earlier))| related(kind, earlier, later, committed()));
            assert_eq!(declared.contains(&kind), holds, "{}", kind.id());
        }
    }

    /// The upper-case direction stands first in the worker's Target Profile,
    /// in byte order, beside the sample's directions, and the project
    /// requests `zh`.
    #[test]
    fn the_upper_case_direction_stands_in_byte_order() {
        use super::super::{reference_value, tuple_of};
        let storefront = upper_case_direction();
        let app = &storefront.config["profiles"][SELECTED];
        assert_eq!(app["requestedLocales"], json!(["ja", "en", "zh"]));
        let reference = &app["targetProfiles"][JOBS.1]["profile"];
        let member = storefront
            .members
            .iter()
            .find(|member| reference_value(&tuple_of(member)) == *reference)
            .unwrap();
        let directions = member["body"]["content"]["locale"]["directions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|direction| direction["locale"].as_str().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(directions, ["ZH", "de", "en", "fr-FR", "ja"]);
    }
}
