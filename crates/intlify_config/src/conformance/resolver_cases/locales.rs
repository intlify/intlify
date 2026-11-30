// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The Resolver Cases of locale resolution, Phase 7, which canonicalizes
//! every locale spelling of the selected declaration but a fallback
//! candidate and a coverage selector, checks the project's and each
//! target's requested set for a locale named twice, and applies the bounds
//! that protect these checks (D15:2136).
//!
//! Each of the eight places a spelling sits has its canonical check: a
//! spelling that is no valid locale is `project-profile-locale-invalid`
//! (Decision 015-012), one that canonicalizes to another spelling is
//! `project-profile-locale-non-canonical`, a warning that suggests the
//! canonical spelling (Decisions 015-023, 015-180), and one longer than
//! `maxLocaleIdentifierBytes` is `project-profile-resource-limit-exceeded`
//! (D15:1896). A case of each puts, in place of the storefront's spelling
//! there, `en_US`, that spelling in upper case, or the three-byte `fil`
//! under a limit of two bytes, which every storefront spelling meets, so
//! the storefront under that limit is the bound's exact-bound case. Past the
//! bound, a single field's spelling reports its exact length, and a
//! spelling in a set or a map, whose subject other spellings of its locale
//! share, the first-over witness (D15:2204).
//!
//! A locale named twice in the project's or a target's requested set is a
//! duplicate (Decision 015-023). Each counting bound, `maxLocaleOccurrences`,
//! `maxRequestedLocales`, `maxTargetProfiles`, and `maxTargetIdBytes`, is
//! set in the policy and the capability alike, one below and at what the
//! storefront counts (D15:1897-1898, 1931-1932, 3406, Decision 015-162);
//! the generator reads each count from the Findings a limit of one reports.
//! The longest Target ID, `browser`, is also a group member and a
//! hydration endpoint, which the same bound protects, so its first-over case
//! is refused at all three, the endpoint with the first-over witness.
//!
//! Each case changes the configuration both entries spell, or the bounds,
//! a common input, so each is paired.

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
enum Spelling {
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
    const ALL: [Self; 3] = [Self::Invalid, Self::NonCanonical, Self::Exceeded];

    /// What the case spells at `place`.
    fn at(self, place: Place) -> String {
        match self {
            Self::Invalid => "en_US".to_owned(),
            Self::NonCanonical => place.kept().to_uppercase(),
            Self::Exceeded => LONGER.to_owned(),
        }
    }

    /// The storefront the case changes: for `fil`, the one under the
    /// two-byte identifier bound, and otherwise the storefront itself.
    fn storefront(self) -> Storefront {
        match self {
            Self::Exceeded => Storefront::at(identifier_bound()),
            Self::Invalid | Self::NonCanonical => Storefront::new(),
        }
    }

    /// The decisions the case shows.
    const fn decisions(self) -> &'static [&'static str] {
        match self {
            Self::Invalid => &["015-012"],
            Self::NonCanonical => &["015-012", "015-023", "015-180"],
            Self::Exceeded => &["015-162"],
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

/// What the storefront counts under the bound `name` of `group`: the
/// largest count a Finding of the bound reports past a limit of one.
fn count(constructed: &ConstructedResolver, group: Group, name: &str) -> u64 {
    let probe = Storefront::at(bound_at(group, name, 1));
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
                &spelling.at(*place),
            );
            cases.push(paired(
                constructed,
                id,
                &storefront,
                spelling.decisions(),
                std::slice::from_ref(check),
            ));
        }
    }
    cases.push(paired(
        constructed,
        "015-locale-identifier-at-bound",
        &Storefront::at(identifier_bound()),
        Spelling::Exceeded.decisions(),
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
            &["015-023"],
            std::slice::from_ref(check),
        ));
    }
    for &(group, name, exceeded, at_bound, checks) in &COUNTED {
        let count = count(constructed, group, name);
        let over = Storefront::at(bound_at(group, name, count - 1));
        cases.push(paired(constructed, exceeded, &over, &["015-162"], checks));
        let at = Storefront::at(bound_at(group, name, count));
        cases.push(paired(constructed, at_bound, &at, &["015-162"], &[]));
    }
    cases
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

    /// Each canonical case reports its place's one check on both sides:
    /// `en_US` as an invalid locale, blocked; the upper-case spelling as a
    /// non-canonical one, a warning that suggests the storefront's spelling,
    /// the profile checked; and `fil` one byte past the bound, blocked, with
    /// a single field's exact length or a set's or a map's first-over
    /// witness. The storefront under the bound is checked (D15:1896, 2204,
    /// 3406, Decisions 015-012, 015-023, 015-180).
    #[test]
    fn each_canonical_case_reports_its_place_s_spelling() {
        for (place, check, ids) in &PLACES {
            for (spelling, id) in Spelling::ALL.into_iter().zip(ids) {
                let (_, done) = run_of(id);
                assert_eq!(done.len(), 2, "{id}");
                for (side, done) in done {
                    let reported = findings(&done.outcome);
                    assert_eq!(reported.len(), 1, "{id}/{side}");
                    let finding = reported[0];
                    assert_eq!(finding["key"]["check"], *check, "{id}/{side}");
                    let (outcome, code) = match spelling {
                        Spelling::Invalid => ("blocked", "project-profile-locale-invalid"),
                        Spelling::NonCanonical => {
                            ("checked", "project-profile-locale-non-canonical")
                        }
                        Spelling::Exceeded => {
                            ("blocked", "project-profile-resource-limit-exceeded")
                        }
                    };
                    assert_eq!(done.outcome["outcome"], outcome, "{id}/{side}");
                    assert_eq!(finding["key"]["code"], code, "{id}/{side}");
                    match spelling {
                        Spelling::Invalid => {}
                        Spelling::NonCanonical => assert_eq!(
                            finding["suggestion"],
                            json!({ "canonical-locale-replacement": place.kept() }),
                            "{id}/{side}"
                        ),
                        Spelling::Exceeded => {
                            let details = &finding["details"];
                            assert_eq!(details["resourceGroup"], "localeResolution");
                            assert_eq!(details["bound"], "maxLocaleIdentifierBytes");
                            assert_eq!(details["limit"], IDENTIFIER_BYTES.to_string());
                            assert_eq!(details["actual"], LONGER.len().to_string());
                            let relation = if single(*place) { "exact" } else { "at-least" };
                            assert_eq!(details["actualRelation"], relation, "{id}/{side}");
                        }
                    }
                }
            }
        }
        let (_, done) = run_of("015-locale-identifier-at-bound");
        for (side, done) in done {
            assert_eq!(done.outcome["outcome"], "checked", "at bound/{side}");
        }
    }

    /// A locale named twice in the project's or the browser's requested set
    /// is refused as a duplicate on both sides (Decision 015-023).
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
    /// and its exact-bound case is checked
    /// (D15:1897-1898, 1931-1932, 2204, 3406).
    #[test]
    fn each_counting_case_reports_its_bound_one_past_the_limit() {
        for &(group, name, exceeded, at_bound, checks) in &COUNTED {
            let count = count(committed(), group, name);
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
