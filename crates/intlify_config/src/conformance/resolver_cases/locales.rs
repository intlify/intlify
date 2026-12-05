// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The Resolver Cases of locale resolution, Phase 7, which canonicalizes
//! every locale spelling of the selected declaration but a fallback
//! candidate and a coverage selector, checks the project's and each
//! target's requested set for a locale named twice, and applies the bounds
//! that protect these checks.
//!
//! Each of the eight places a spelling sits has its canonical check: a
//! spelling that is no valid locale is `project-profile-locale-invalid`,
//! one that canonicalizes to another spelling is
//! `project-profile-locale-non-canonical`, a warning that suggests the
//! canonical spelling, and one longer than
//! `maxLocaleIdentifierBytes` is `project-profile-resource-limit-exceeded`.
//! An invalid spelling and a non-canonical one are also the
//! negative and the positive case of the valid Unicode BCP 47 domain, the
//! conformance layer that wraps ICU4X, the forms outside the domain, and
//! the layer's pipeline, and
//! an invalid source default of a present default's check.
//! A case of each puts, in place of the storefront's spelling
//! there, `en_US`, that spelling in upper case, or the three-byte `fil`
//! under a limit of two bytes, which every storefront spelling meets, so
//! the storefront under that limit is the bound's exact-bound case. Past the
//! bound, a single field's spelling reports its exact length, and a
//! spelling in a set or a map, whose subject other spellings of its locale
//! share, the first-over witness.
//!
//! A locale named twice in the project's or a target's requested set is a
//! duplicate. Each counting bound, `maxLocaleOccurrences`,
//! `maxRequestedLocales`, `maxTargetProfiles`, and `maxTargetIdBytes`, is
//! set in the policy and the capability alike, one below and at what the
//! storefront counts;
//! the generator reads each count from the Findings a limit of one reports.
//! The longest Target ID, `browser`, is also a group member and a
//! hydration endpoint, which the same bound protects, so its first-over case
//! is refused at all three, the endpoint with the first-over witness.
//!
//! Each case changes the configuration both entries spell, or the bounds,
//! a common input, so each is paired.

#[cfg(test)]
use std::collections::BTreeMap;

use serde_json::{json, Map, Value};

use crate::construction::resolver::ConstructedResolver;
use crate::resolver::limits::{Group, ResolutionLimits};

use super::super::resolution::resolved;
use super::{bound_at, data_bodies, identity, paired, Case, Storefront, SELECTED};

/// The identifier bound every storefront spelling meets, and a valid
/// spelling one byte past it.
const IDENTIFIER_BYTES: u64 = 2;
const LONGER: &str = "fil";

/// Where a spelling sits in the selected declaration.
#[derive(Clone, Copy)]
enum Place {
    Requested,
    DefaultSource,
    DefaultRequested,
    AliasKey,
    AliasDestination,
    FallbackKey,
    TargetRequested,
    TargetDefaultRequested,
}

impl Place {
    /// The storefront's spelling at this place, which a case replaces.
    const fn kept(self) -> &'static str {
        match self {
            Self::AliasKey => "de",
            Self::FallbackKey => "ja",
            _ => "en",
        }
    }

    /// Spell `spelling` at this place of the selected declaration `app`, in
    /// place of the storefront's, the browser's for a target's.
    fn put(self, app: &mut Value, spelling: &str) {
        match self {
            Self::Requested => app["requestedLocales"] = json!(["ja", spelling]),
            Self::DefaultSource => app["defaultSourceLocale"] = json!(spelling),
            Self::DefaultRequested => app["defaultRequestedLocale"] = json!(spelling),
            Self::AliasKey => app["localeNegotiation"]["aliases"] = keyed(spelling, json!("en")),
            Self::AliasDestination => app["localeNegotiation"]["aliases"]["de"] = json!(spelling),
            Self::FallbackKey => {
                let sequence = app["messageFallback"]["ja"].take();
                app["messageFallback"] = keyed(spelling, sequence);
            }
            Self::TargetRequested => {
                app["targetProfiles"]["browser"]["requestedLocales"] = json!(["ja", spelling]);
            }
            Self::TargetDefaultRequested => {
                app["targetProfiles"]["browser"]["defaultRequestedLocale"] = json!(spelling);
            }
        }
    }
}

/// An object of one member, `key` holding `value`.
fn keyed(key: &str, value: Value) -> Value {
    Value::Object(Map::from_iter([(key.to_owned(), value)]))
}

/// What a case spells at its place.
#[derive(Clone, Copy)]
pub(super) enum Spelling {
    /// `en_US`, which is no valid locale.
    Invalid,
    /// The storefront's spelling in upper case, which canonicalizes back to
    /// it.
    NonCanonical,
    /// `fil`, one byte past the identifier bound the case sets.
    Exceeded,
}

impl Spelling {
    /// Each spelling, in the order of a place's cases.
    pub(super) const ALL: [Self; 3] = [Self::Invalid, Self::NonCanonical, Self::Exceeded];

    /// What the case spells in place of the storefront's `kept`.
    pub(super) fn at(self, kept: &str) -> String {
        match self {
            Self::Invalid => "en_US".to_owned(),
            Self::NonCanonical => kept.to_uppercase(),
            Self::Exceeded => LONGER.to_owned(),
        }
    }

    /// The storefront the case changes: for `fil`, the one under the
    /// two-byte identifier bound, and otherwise the storefront itself.
    pub(super) fn storefront(self) -> Storefront {
        match self {
            Self::Exceeded => Storefront::at(identifier_bound()),
            Self::Invalid | Self::NonCanonical => Storefront::new(),
        }
    }
}

/// The limits that set `maxLocaleIdentifierBytes` to two bytes.
fn identifier_bound() -> ResolutionLimits {
    bound_at(
        Group::LocaleResolution,
        "maxLocaleIdentifierBytes",
        IDENTIFIER_BYTES,
    )
}

/// Each place, its canonical check, and its cases' IDs in the order of
/// [`Spelling::ALL`].
static PLACES: [(Place, &str, [&str; 3]); 8] = [
    (
        Place::Requested,
        "locale.requested.canonical",
        [
            "015-locale-requested-invalid",
            "015-locale-requested-non-canonical",
            "015-locale-requested-identifier-exceeded",
        ],
    ),
    (
        Place::DefaultSource,
        "locale.default-source.canonical",
        [
            "015-locale-default-source-invalid",
            "015-locale-default-source-non-canonical",
            "015-locale-default-source-identifier-exceeded",
        ],
    ),
    (
        Place::DefaultRequested,
        "locale.default-requested.canonical",
        [
            "015-locale-default-requested-invalid",
            "015-locale-default-requested-non-canonical",
            "015-locale-default-requested-identifier-exceeded",
        ],
    ),
    (
        Place::AliasKey,
        "locale.alias-key.canonical",
        [
            "015-locale-alias-key-invalid",
            "015-locale-alias-key-non-canonical",
            "015-locale-alias-key-identifier-exceeded",
        ],
    ),
    (
        Place::AliasDestination,
        "locale.alias-destination.canonical",
        [
            "015-locale-alias-destination-invalid",
            "015-locale-alias-destination-non-canonical",
            "015-locale-alias-destination-identifier-exceeded",
        ],
    ),
    (
        Place::FallbackKey,
        "locale.fallback-key.canonical",
        [
            "015-locale-fallback-key-invalid",
            "015-locale-fallback-key-non-canonical",
            "015-locale-fallback-key-identifier-exceeded",
        ],
    ),
    (
        Place::TargetRequested,
        "locale.target-requested.canonical",
        [
            "015-locale-target-requested-invalid",
            "015-locale-target-requested-non-canonical",
            "015-locale-target-requested-identifier-exceeded",
        ],
    ),
    (
        Place::TargetDefaultRequested,
        "locale.target-default-requested.canonical",
        [
            "015-locale-target-default-requested-invalid",
            "015-locale-target-default-requested-non-canonical",
            "015-locale-target-default-requested-identifier-exceeded",
        ],
    ),
];

/// The two requested sets with `en` named twice: the project's and the
/// browser's, each by its ID, its check, and the set's path in the selected
/// declaration.
static DUPLICATES: [(&str, &str, &[&str]); 2] = [
    (
        "015-locale-requested-duplicate",
        "locale.requested.unique",
        &["requestedLocales"],
    ),
    (
        "015-locale-target-requested-duplicate",
        "locale.target-requested.unique",
        &["targetProfiles", "browser", "requestedLocales"],
    ),
];

/// One counting bound: its group and name, its first-over and exact-bound
/// cases' IDs, and the checks the first-over case is refused for.
type Counted = (
    Group,
    &'static str,
    &'static str,
    &'static str,
    &'static [&'static str],
);

/// The counting bounds, in the order of their checks.
static COUNTED: [Counted; 4] = [
    (
        Group::LocaleResolution,
        "maxLocaleOccurrences",
        "015-locale-occurrences-exceeded",
        "015-locale-occurrences-at-bound",
        &["locale.occurrences.within-bound"],
    ),
    (
        Group::LocaleResolution,
        "maxRequestedLocales",
        "015-locale-requested-set-exceeded",
        "015-locale-requested-set-at-bound",
        &["locale.requested-set.within-bound"],
    ),
    (
        Group::TargetGrouping,
        "maxTargetProfiles",
        "015-locale-target-profiles-exceeded",
        "015-locale-target-profiles-at-bound",
        &["locale.target-profiles.within-bound"],
    ),
    (
        Group::TargetGrouping,
        "maxTargetIdBytes",
        "015-locale-target-id-exceeded",
        "015-locale-target-id-at-bound",
        &[
            "group.member.within-bound",
            "hydration.endpoint.within-bound",
            "locale.target-id.within-bound",
        ],
    ),
];

/// What `probe`, which sets the bound `name` of `group` to one, counts
/// under that bound: the largest count a Finding of the bound reports.
pub(super) fn count(
    constructed: &ConstructedResolver,
    probe: &Storefront,
    group: Group,
    name: &str,
) -> u64 {
    let outcome = resolved(
        &probe.common(constructed),
        &probe.file(),
        &data_bodies(),
        constructed,
        &identity(constructed),
    )
    .expect("the probe runs")
    .outcome;
    outcome["resolutionEvidence"]["shared"]["findings"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|row| &row["record"]["details"])
        .filter(|details| details["resourceGroup"] == group.path() && details["bound"] == name)
        .filter_map(|details| details["actual"].as_str()?.parse().ok())
        .max()
        .expect("the probe reports the bound's count")
}

/// The locale resolution cases on the resolver `constructed`: each place's
/// three spellings, the identifier bound's exact-bound case, the two
/// duplicates, and each counting bound's first-over and exact-bound cases.
pub(super) fn cases(constructed: &ConstructedResolver) -> Vec<Case> {
    let mut cases = Vec::new();
    for (place, check, ids) in &PLACES {
        for (spelling, &id) in Spelling::ALL.into_iter().zip(ids) {
            let mut storefront = spelling.storefront();
            place.put(
                &mut storefront.config["profiles"][SELECTED],
                &spelling.at(place.kept()),
            );
            cases.push(paired(
                constructed,
                id,
                &storefront,
                std::slice::from_ref(check),
            ));
        }
    }
    cases.push(paired(
        constructed,
        "015-locale-identifier-at-bound",
        &Storefront::at(identifier_bound()),
        &[],
    ));
    for (id, check, path) in &DUPLICATES {
        let mut storefront = Storefront::new();
        let set = path.iter().fold(
            &mut storefront.config["profiles"][SELECTED],
            |value, name| &mut value[*name],
        );
        *set = json!(["ja", "en", "en"]);
        cases.push(paired(
            constructed,
            id,
            &storefront,
            std::slice::from_ref(check),
        ));
    }
    for &(group, name, exceeded, at_bound, checks) in &COUNTED {
        let at = |limit| Storefront::at(bound_at(group, name, limit));
        let count = count(constructed, &at(1), group, name);
        let over = at(count - 1);
        cases.push(paired(constructed, exceeded, &over, checks));
        cases.push(paired(constructed, at_bound, &at(count), &[]));
    }
    cases
}

#[cfg(test)]
impl Spelling {
    /// The outcome a case of this spelling alone expects, and the code it
    /// reports: an invalid locale blocks, a non-canonical spelling warns, and
    /// one past the identifier bound blocks.
    const fn reported(self) -> (&'static str, &'static str) {
        match self {
            Self::Invalid => ("blocked", "project-profile-locale-invalid"),
            Self::NonCanonical => ("checked", "project-profile-locale-non-canonical"),
            Self::Exceeded => ("blocked", "project-profile-resource-limit-exceeded"),
        }
    }

    /// Assert that the case `id` reports at `check`, on both sides, each
    /// spelling `spelled` names by its occurrence's pointer once, with this
    /// spelling's code and, beside the pointer, the canonical replacement a
    /// non-canonical spelling suggests, and no other spelling at that check,
    /// the outcome the one spelling's case expects.
    pub(super) fn assert_each_reported(
        self,
        id: &str,
        check: &str,
        spelled: &BTreeMap<String, Value>,
    ) {
        let (_, done) = super::tests::run_of(id);
        assert_eq!(done.len(), 2, "{id}");
        let (outcome, code) = self.reported();
        for (side, done) in done {
            assert_eq!(done.outcome["outcome"], outcome, "{id}/{side}");
            let findings = super::tests::findings(&done.outcome);
            let reported = done.outcome["resolutionEvidence"]["entry"]["occurrences"]
                .as_array()
                .expect("an expected outcome lists its occurrences")
                .iter()
                .map(|row| &row["record"])
                .filter(|record| record["finding"]["check"] == check)
                .map(|record| {
                    let finding = findings
                        .iter()
                        .find(|finding| finding["key"] == record["finding"])
                        .expect("an occurrence's Finding is reported");
                    assert_eq!(finding["key"]["code"], code, "{id}/{side}");
                    let pointer = record["primary"]["value"]["exact-json-pointer"]
                        .as_str()
                        .expect("a spelling's pointer is exact")
                        .to_owned();
                    (
                        pointer,
                        finding["suggestion"]["canonical-locale-replacement"].clone(),
                    )
                })
                .collect::<BTreeMap<_, _>>();
            assert_eq!(reported, *spelled, "{id}/{side}");
        }
    }

    /// Assert that the case `id`, which spells this in place of the
    /// storefront's `kept`, reports it at `check` on both sides: `en_US` as
    /// an invalid locale, blocked; the upper-case spelling as a
    /// non-canonical one, a warning that suggests `kept`, the profile
    /// checked; and `fil` one byte past the bound, blocked, with its length
    /// by `relation`, `exact` for a single field's spelling and `at-least`,
    /// the first-over witness, for one whose subject can group distinct raw
    /// spellings.
    pub(super) fn assert_reported(self, id: &str, check: &str, kept: &str, relation: &str) {
        let (_, done) = super::tests::run_of(id);
        assert_eq!(done.len(), 2, "{id}");
        for (side, done) in done {
            let reported = super::tests::findings(&done.outcome);
            assert_eq!(reported.len(), 1, "{id}/{side}");
            let finding = reported[0];
            assert_eq!(finding["key"]["check"], check, "{id}/{side}");
            let (outcome, code) = self.reported();
            assert_eq!(done.outcome["outcome"], outcome, "{id}/{side}");
            assert_eq!(finding["key"]["code"], code, "{id}/{side}");
            match self {
                Self::Invalid => {}
                Self::NonCanonical => assert_eq!(
                    finding["suggestion"],
                    json!({ "canonical-locale-replacement": kept }),
                    "{id}/{side}"
                ),
                Self::Exceeded => {
                    let details = &finding["details"];
                    assert_eq!(details["resourceGroup"], "localeResolution");
                    assert_eq!(details["bound"], "maxLocaleIdentifierBytes");
                    assert_eq!(details["limit"], IDENTIFIER_BYTES.to_string());
                    assert_eq!(details["actual"], LONGER.len().to_string());
                    assert_eq!(details["actualRelation"], relation, "{id}/{side}");
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{findings, run_of};
    use super::*;
    use crate::construction::resolver::committed;

    /// Whether `place` is a single field, whose spelling is the only one of
    /// its subject.
    const fn single(place: Place) -> bool {
        matches!(
            place,
            Place::DefaultSource | Place::DefaultRequested | Place::TargetDefaultRequested
        )
    }

    /// Each canonical case reports its place's spelling at its check, past
    /// the bound with a single field's exact length or the first-over witness
    /// of a spelling in a set or a map, and the storefront under the bound is
    /// checked.
    #[test]
    fn each_canonical_case_reports_its_place_s_spelling() {
        for (place, check, ids) in &PLACES {
            let relation = if single(*place) { "exact" } else { "at-least" };
            for (spelling, id) in Spelling::ALL.into_iter().zip(ids) {
                spelling.assert_reported(id, check, place.kept(), relation);
            }
        }
        let (_, done) = run_of("015-locale-identifier-at-bound");
        for (side, done) in done {
            assert_eq!(done.outcome["outcome"], "checked", "at bound/{side}");
        }
    }

    /// A locale named twice in the project's or the browser's requested set
    /// is refused as a duplicate on both sides.
    #[test]
    fn each_duplicate_case_reports_the_repeated_locale() {
        for (id, check, _) in &DUPLICATES {
            let (_, done) = run_of(id);
            assert_eq!(done.len(), 2, "{id}");
            for (side, done) in done {
                assert_eq!(done.outcome["outcome"], "blocked", "{id}/{side}");
                let reported = findings(&done.outcome);
                assert_eq!(reported.len(), 1, "{id}/{side}");
                assert_eq!(reported[0]["key"]["check"], *check, "{id}/{side}");
                assert_eq!(
                    reported[0]["key"]["code"], "project-profile-locale-duplicate",
                    "{id}/{side}"
                );
            }
        }
    }

    /// Each counting bound's first-over case is refused for its bound one
    /// past the limit, counted exactly but at a hydration endpoint, whose key
    /// can stand for several values and so reports the first-over witness,
    /// and its exact-bound case is checked.
    #[test]
    fn each_counting_case_reports_its_bound_one_past_the_limit() {
        for &(group, name, exceeded, at_bound, checks) in &COUNTED {
            let probe = Storefront::at(bound_at(group, name, 1));
            let count = count(committed(), &probe, group, name);
            let (_, done) = run_of(exceeded);
            assert_eq!(done.len(), 2, "{exceeded}");
            for (side, done) in done {
                assert_eq!(done.outcome["outcome"], "blocked", "{exceeded}/{side}");
                let reported = findings(&done.outcome);
                let mut named: Vec<&str> = reported
                    .iter()
                    .filter_map(|finding| finding["key"]["check"].as_str())
                    .collect();
                named.sort_unstable();
                assert_eq!(named, checks, "{exceeded}/{side}");
                for finding in reported {
                    let details = &finding["details"];
                    assert_eq!(details["resourceGroup"], group.path(), "{exceeded}");
                    assert_eq!(details["bound"], name, "{exceeded}");
                    assert_eq!(details["limit"], (count - 1).to_string(), "{exceeded}");
                    assert_eq!(details["actual"], count.to_string(), "{exceeded}");
                    let relation = if finding["key"]["check"] == "hydration.endpoint.within-bound" {
                        "at-least"
                    } else {
                        "exact"
                    };
                    assert_eq!(details["actualRelation"], relation, "{exceeded}");
                }
            }
            let (_, done) = run_of(at_bound);
            for (side, done) in done {
                assert_eq!(done.outcome["outcome"], "checked", "{at_bound}/{side}");
            }
        }
    }
}
