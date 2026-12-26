// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The members of a profile that say what may meet the requirements of each
//! requested locale: `messageFallback`, the locales to try in its place, in
//! order, and `coverage`, whether they may be tried at all.
//!
//! The two are separate policies. An order changes nothing until `coverage`
//! allows the locale to fall back, and a locale allowed to fall back needs
//! an order to have anywhere to fall back to; what is written of one without
//! the other is reported as unused. Leaving both out requires a translation
//! of every message into every requested locale.
//!
//! An order names requested locales and the source locale, the only ones a
//! message can have a definition in. A rule of `coverage` applies to the
//! requested locales it names. Where several apply to one locale, a rule
//! whose locales are all among another's is the narrower and wins; rules
//! that disagree with none narrower are refused, never settled by the order
//! they are written in.

use std::collections::{BTreeMap, BTreeSet};

use intlify_planning::Coverage;
use serde_json::{Map, Value};

use crate::config::{quoted, Problem};
use crate::identity::{About, Explained};

/// The candidate that stands for the locale each message is written in.
const SOURCE_KIND: &str = "intent-source-locale";

/// What the two members of a profile declare.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Declared {
    /// What may meet the requirements of each requested locale, in the
    /// order of the requested locales.
    pub(crate) coverage: Vec<Coverage>,
    /// What is written and changes nothing.
    pub(crate) unused: Vec<Unused>,
}

/// A part of a profile that changes nothing a build does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Unused {
    /// The key it is about, as the names from the profile down to it.
    pub(crate) path: Vec<String>,
    /// What it is about, why it changes nothing, and what to do.
    pub(crate) explained: Explained,
}

/// Whether a locale may fall back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    DirectRequired,
    FallbackAllowed,
}

impl Mode {
    fn of(value: &Value) -> Option<Self> {
        match value.as_str()? {
            "direct-required" => Some(Self::DirectRequired),
            "fallback-allowed" => Some(Self::FallbackAllowed),
            _ => None,
        }
    }
}

/// How a mode is spelled.
const MODES: &str = "\"direct-required\" or \"fallback-allowed\"";

/// One rule of `coverage`.
struct Rule {
    /// Its position among the rules, as written.
    index: usize,
    /// The requested locales it applies to.
    locales: BTreeSet<String>,
    mode: Mode,
}

impl Rule {
    /// Whether every locale of this rule is among `other`'s, which has more.
    fn narrower_than(&self, other: &Self) -> bool {
        self.locales.len() < other.locales.len() && self.locales.is_subset(&other.locales)
    }
}

/// Read the two members from `declaration`, the profile `id`, for its
/// `requested` locales and the locale its messages are written in, adding
/// every problem they have to `problems`. What it returns means something
/// only when it adds none.
pub(crate) fn read(
    id: &str,
    declaration: &Map<String, Value>,
    requested: &[String],
    source_locale: &str,
    problems: &mut Vec<Problem>,
) -> Declared {
    let mut reader = Reader {
        id,
        requested,
        source_locale,
        problems,
    };
    let orders = declaration
        .get("messageFallback")
        .map_or_else(BTreeMap::new, |value| reader.orders(value));
    let (default, rules) = declaration
        .get("coverage")
        .map_or((None, Vec::new()), |value| reader.rules(value));
    let decided = reader.decide(default, &rules);
    let coverage = requested
        .iter()
        .map(|locale| match decided.get(locale.as_str()) {
            Some((Mode::FallbackAllowed, _)) => {
                Coverage::FallbackAllowed(orders.get(locale).cloned().unwrap_or_default())
            }
            _ => Coverage::DirectRequired,
        })
        .collect();
    Declared {
        coverage,
        unused: reader.unused(&orders, &decided),
    }
}

/// The mode of each requested locale, and whether a rule gave it rather than
/// the default.
type Decided<'a> = BTreeMap<&'a str, (Mode, bool)>;

struct Reader<'a> {
    id: &'a str,
    requested: &'a [String],
    source_locale: &'a str,
    problems: &'a mut Vec<Problem>,
}

impl<'a> Reader<'a> {
    /// Add the problem `said` of the member at `path`, the names from the
    /// profile down to it.
    fn problem(&mut self, path: &str, said: &str) {
        self.problems.push(Problem {
            field: format!("profiles.{}.{path}", self.id),
            message: format!("profile `{}`: {said}", self.id),
        });
    }

    /// The locales to try in the place of each requested locale that
    /// `value`, the member `messageFallback`, gives an order.
    fn orders(&mut self, value: &Value) -> BTreeMap<String, Vec<String>> {
        let Some(members) = value.as_object() else {
            self.problem(
                "messageFallback",
                "`messageFallback` is not an object: write the locales to try, in order, for each requested locale that may fall back, such as { \"fr-CA\": [\"fr\"] }",
            );
            return BTreeMap::new();
        };
        let mut orders = BTreeMap::new();
        for (locale, value) in members {
            if !self.requested.contains(locale) {
                let said = format!(
                    "`messageFallback` gives an order to `{locale}`, which is not one of `requestedLocales`: write one of {}",
                    quoted(self.requested)
                );
                self.problem(&format!("messageFallback.{locale}"), &said);
                continue;
            }
            if let Some(order) = self.order(locale, value) {
                orders.insert(locale.clone(), order);
            }
        }
        orders
    }

    /// The locales `value` says to try in the place of `locale`, each once,
    /// or `None` after its problems are added.
    fn order(&mut self, locale: &str, value: &Value) -> Option<Vec<String>> {
        let path = format!("messageFallback.{locale}");
        let Some(items) = value.as_array().filter(|items| !items.is_empty()) else {
            self.problem(
                &path,
                &format!(
                    "`{path}` is not a non-empty array: write the locales to try, in order, such as [\"fr\", {{ \"kind\": \"{SOURCE_KIND}\" }}]"
                ),
            );
            return None;
        };
        let before = self.problems.len();
        let mut seen: BTreeSet<Option<&str>> = BTreeSet::new();
        let mut order: Vec<String> = Vec::new();
        for item in items {
            let candidate = match item {
                Value::String(name) => Some(name.as_str()),
                Value::Object(members)
                    if members.len() == 1
                        && members.get("kind").and_then(Value::as_str) == Some(SOURCE_KIND) =>
                {
                    None
                }
                _ => {
                    self.problem(
                        &path,
                        &format!(
                            "`{path}` holds {item}, which is neither a locale nor {{ \"kind\": \"{SOURCE_KIND}\" }}"
                        ),
                    );
                    continue;
                }
            };
            if let Some(name) = candidate {
                if name == locale {
                    self.problem(
                        &path,
                        &format!(
                            "`{path}` names `{name}` itself, which always comes first: name other locales only"
                        ),
                    );
                    continue;
                }
                if name != self.source_locale && !self.requested.iter().any(|other| other == name) {
                    let said = format!(
                        "`{path}` names `{name}`, which is not one of `requestedLocales`, and this version has translations into those only: add `{name}` to `requestedLocales`, or name another locale"
                    );
                    self.problem(&path, &said);
                    continue;
                }
            }
            if !seen.insert(candidate) {
                self.problem(
                    &path,
                    &format!("`{path}` holds {item} twice: name each locale once"),
                );
                continue;
            }
            // The source locale may be named both ways; it is tried once.
            let name = candidate.unwrap_or(self.source_locale);
            if !order.iter().any(|other| other == name) {
                order.push(name.to_owned());
            }
        }
        (self.problems.len() == before).then_some(order)
    }

    /// The default mode and the rules `value`, the member `coverage`,
    /// declares; the default is `None` when it is not written.
    fn rules(&mut self, value: &Value) -> (Option<Mode>, Vec<Rule>) {
        let Some(members) = value.as_object() else {
            self.problem(
                "coverage",
                "`coverage` is not an object: write { \"rules\": [{ \"requestedLocales\": [\"fr-CA\"], \"mode\": \"fallback-allowed\" }] } to let `fr-CA` fall back",
            );
            return (None, Vec::new());
        };
        for member in members
            .keys()
            .filter(|key| !matches!(key.as_str(), "defaultMode" | "rules"))
        {
            self.problem(
                &format!("coverage.{member}"),
                &format!(
                    "`coverage` has an unknown member `{member}`: it holds only `defaultMode` and `rules`"
                ),
            );
        }
        let default = members.get("defaultMode").and_then(|value| {
            let mode = Mode::of(value);
            if mode.is_none() {
                self.problem(
                    "coverage.defaultMode",
                    &format!("`coverage.defaultMode` is not a mode: write {MODES}"),
                );
            }
            mode
        });
        let Some(value) = members.get("rules") else {
            return (default, Vec::new());
        };
        let Some(items) = value.as_array() else {
            self.problem(
                "coverage.rules",
                "`coverage.rules` is not an array: write a rule for each set of requested locales, such as [{ \"requestedLocales\": [\"fr-CA\"], \"mode\": \"fallback-allowed\" }]",
            );
            return (default, Vec::new());
        };
        let rules: Vec<Rule> = items
            .iter()
            .enumerate()
            .filter_map(|(index, item)| self.rule(index, item))
            .collect();
        for (at, rule) in rules.iter().enumerate() {
            if let Some(first) = rules[..at]
                .iter()
                .find(|other| other.locales == rule.locales)
            {
                self.problem(
                    &format!("coverage.rules.{}", rule.index),
                    &format!(
                        "`coverage.rules[{}]` applies to the same locales as `coverage.rules[{}]`: write one rule for them",
                        rule.index, first.index
                    ),
                );
            }
        }
        (default, rules)
    }

    /// The rule at `index`, or `None` after its problems are added.
    fn rule(&mut self, index: usize, value: &Value) -> Option<Rule> {
        let path = format!("coverage.rules.{index}");
        let name = format!("coverage.rules[{index}]");
        let Some(members) = value.as_object() else {
            self.problem(
                &path,
                &format!(
                    "`{name}` is not an object: write {{ \"requestedLocales\": [\"fr-CA\"], \"mode\": \"fallback-allowed\" }}"
                ),
            );
            return None;
        };
        let before = self.problems.len();
        for member in members.keys() {
            match member.as_str() {
                "mode" | "requestedLocales" => {}
                "intentSurfaceClasses" => self.problem(
                    &format!("{path}.{member}"),
                    &format!(
                        "`{name}.{member}` is not read by this version, which gives every message the same surface class: remove it, and choose by `requestedLocales`"
                    ),
                ),
                _ => self.problem(
                    &format!("{path}.{member}"),
                    &format!(
                        "`{name}` has an unknown member `{member}`: it holds only `requestedLocales` and `mode`"
                    ),
                ),
            }
        }
        let mode = members.get("mode").and_then(Mode::of);
        if mode.is_none() {
            self.problem(
                &format!("{path}.mode"),
                &format!("`{name}` has no `mode` that is one: write {MODES}"),
            );
        }
        let locales = self.rule_locales(&path, &name, members.get("requestedLocales"));
        if self.problems.len() > before {
            return None;
        }
        Some(Rule {
            index,
            locales,
            mode: mode?,
        })
    }

    /// The requested locales the rule `name` at `path` applies to, adding
    /// what is wrong with them to the problems.
    fn rule_locales(&mut self, path: &str, name: &str, value: Option<&Value>) -> BTreeSet<String> {
        let path = format!("{path}.requestedLocales");
        let mut locales = BTreeSet::new();
        let Some(items) = value
            .and_then(Value::as_array)
            .filter(|items| !items.is_empty())
        else {
            self.problem(
                &path,
                &format!(
                    "`{name}` has no `requestedLocales` that is a non-empty array: write the requested locales it applies to, some of {}",
                    quoted(self.requested)
                ),
            );
            return locales;
        };
        for item in items {
            match item.as_str() {
                Some(locale) if self.requested.iter().any(|other| other == locale) => {
                    if !locales.insert(locale.to_owned()) {
                        self.problem(
                            &path,
                            &format!(
                                "`{name}.requestedLocales` holds {item} twice: name each locale once"
                            ),
                        );
                    }
                }
                _ => {
                    let said = format!(
                        "`{name}.requestedLocales` holds {item}, which is not one of `requestedLocales`: write some of {}",
                        quoted(self.requested)
                    );
                    self.problem(&path, &said);
                }
            }
        }
        locales
    }

    /// The mode of each requested locale, by the narrowest of `rules` that
    /// apply to it, or `default` where none does. Rules that disagree with
    /// none narrower are added to the problems, once for each two.
    fn decide(&mut self, default: Option<Mode>, rules: &[Rule]) -> Decided<'a> {
        let requested = self.requested;
        let mut decided = BTreeMap::new();
        let mut disagreeing: BTreeMap<(usize, usize), Vec<String>> = BTreeMap::new();
        for locale in requested {
            let applying: Vec<&Rule> = rules
                .iter()
                .filter(|rule| rule.locales.contains(locale))
                .collect();
            let narrowest: Vec<&Rule> = applying
                .iter()
                .copied()
                .filter(|rule| !applying.iter().any(|other| other.narrower_than(rule)))
                .collect();
            let Some(first) = narrowest.first() else {
                let mode = default.unwrap_or(Mode::DirectRequired);
                decided.insert(locale.as_str(), (mode, false));
                continue;
            };
            if let Some(other) = narrowest.iter().find(|rule| rule.mode != first.mode) {
                disagreeing
                    .entry((first.index, other.index))
                    .or_default()
                    .push(locale.clone());
            }
            decided.insert(locale.as_str(), (first.mode, true));
        }
        for ((first, other), locales) in disagreeing {
            let named = locales
                .iter()
                .map(|locale| format!("`{locale}`"))
                .collect::<Vec<_>>()
                .join(", ");
            self.problem(
                &format!("coverage.rules.{other}"),
                &format!(
                    "`coverage.rules[{first}]` and `coverage.rules[{other}]` give {named} different modes, and neither is the narrower: add a rule for {named} alone, or give both the same mode"
                ),
            );
        }
        decided
    }

    /// What of `orders` and the modes `decided` changes nothing.
    fn unused(&self, orders: &BTreeMap<String, Vec<String>>, decided: &Decided<'_>) -> Vec<Unused> {
        let mut unused = Vec::new();
        for locale in orders.keys() {
            let about = format!("messageFallback.{locale}");
            let (meaning, fix) = if locale == self.source_locale {
                (
                    format!("Messages are written in `{locale}`, so none falls back from it and this order is not used."),
                    format!("Remove `{about}`."),
                )
            } else if matches!(
                decided.get(locale.as_str()),
                Some((Mode::DirectRequired, _))
            ) {
                (
                    format!("`coverage` requires a translation of each message into `{locale}`, so this order is not used."),
                    format!("Let `{locale}` fall back with a rule of `coverage`, {{ \"requestedLocales\": [\"{locale}\"], \"mode\": \"fallback-allowed\" }}, or remove `{about}`."),
                )
            } else {
                continue;
            };
            unused.push(Unused {
                path: vec!["messageFallback".to_owned(), locale.clone()],
                explained: Explained {
                    about: Some(About::Name(about)),
                    meaning,
                    fix,
                },
            });
        }
        // The locales allowed to fall back that have nothing to fall back to.
        let without_order = |by_rule: bool| -> Vec<&str> {
            self.requested
                .iter()
                .map(String::as_str)
                .filter(|locale| {
                    *locale != self.source_locale
                        && !orders.contains_key(*locale)
                        && decided.get(locale) == Some(&(Mode::FallbackAllowed, by_rule))
                })
                .collect()
        };
        for locale in without_order(true) {
            unused.push(Unused {
                path: vec!["coverage".to_owned(), "rules".to_owned()],
                explained: Explained {
                    about: Some(About::Name("coverage.rules".to_owned())),
                    meaning: format!("A rule lets `{locale}` fall back, but `messageFallback` gives it no order, so a build still stops at a message it has no translation of."),
                    fix: format!("Give `{locale}` an order in `messageFallback`, such as \"{locale}\": [{{ \"kind\": \"{SOURCE_KIND}\" }}], or leave it out of the rule."),
                },
            });
        }
        // The default may be written for the locales that have an order; it
        // changes nothing when none of those it applies to has.
        let by_default = without_order(false);
        let used = self.requested.iter().any(|locale| {
            orders.contains_key(locale)
                && locale != self.source_locale
                && decided.get(locale.as_str()) == Some(&(Mode::FallbackAllowed, false))
        });
        if let (Some(locale), false) = (by_default.first(), used) {
            unused.push(Unused {
                path: vec!["coverage".to_owned(), "defaultMode".to_owned()],
                explained: Explained {
                    about: Some(About::Name("coverage.defaultMode".to_owned())),
                    meaning: "The default lets a requested locale fall back, but `messageFallback` gives no order to one it applies to, so a build still stops at a message without a translation.".to_owned(),
                    fix: format!("Give each locale that may fall back an order in `messageFallback`, such as \"{locale}\": [{{ \"kind\": \"{SOURCE_KIND}\" }}], or remove `coverage.defaultMode`."),
                },
            });
        }
        unused
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const REQUESTED: [&str; 5] = ["en", "fr", "fr-CA", "de", "ja"];

    /// What `members` of a profile that requests [`REQUESTED`] and writes
    /// its messages in `en` declare, and the problems they have.
    fn read_from(members: &Value) -> (Declared, Vec<Problem>) {
        let requested: Vec<String> = REQUESTED
            .iter()
            .map(|locale| (*locale).to_owned())
            .collect();
        let mut problems = Vec::new();
        let declared = read(
            "app",
            members.as_object().unwrap(),
            &requested,
            "en",
            &mut problems,
        );
        (declared, problems)
    }

    /// The coverage of each of [`REQUESTED`] that `members` declare without
    /// a problem: the locales it falls back to, or `None` where a
    /// translation is required.
    fn covered(members: &Value) -> Vec<(&'static str, Option<Vec<String>>)> {
        let (declared, problems) = read_from(members);
        assert_eq!(problems, [], "{members}");
        REQUESTED
            .into_iter()
            .zip(declared.coverage)
            .map(|(locale, coverage)| {
                (
                    locale,
                    match coverage {
                        Coverage::DirectRequired => None,
                        Coverage::FallbackAllowed(locales) => Some(locales),
                    },
                )
            })
            .collect()
    }

    /// The requested locales `members` let fall back, with where to.
    fn falling_back(members: &Value) -> Vec<(&'static str, Vec<String>)> {
        covered(members)
            .into_iter()
            .filter_map(|(locale, order)| order.map(|order| (locale, order)))
            .collect()
    }

    /// The problems of `members`, each by its field and what it says.
    fn problems(members: &Value) -> Vec<(String, String)> {
        read_from(members)
            .1
            .into_iter()
            .map(|problem| {
                (
                    problem
                        .field
                        .strip_prefix("profiles.app.")
                        .unwrap()
                        .to_owned(),
                    problem
                        .message
                        .strip_prefix("profile `app`: ")
                        .unwrap()
                        .to_owned(),
                )
            })
            .collect()
    }

    /// What `members` write that changes nothing, by what it is about.
    fn unused(members: &Value) -> Vec<String> {
        let (declared, problems) = read_from(members);
        assert_eq!(problems, [], "{members}");
        declared
            .unused
            .into_iter()
            .map(|unused| {
                let about = unused.explained.about.unwrap().whole();
                assert_eq!(unused.path.join("."), about);
                about
            })
            .collect()
    }

    fn allowing(locales: &[&str]) -> Value {
        json!({ "requestedLocales": locales, "mode": "fallback-allowed" })
    }

    fn requiring(locales: &[&str]) -> Value {
        json!({ "requestedLocales": locales, "mode": "direct-required" })
    }

    #[test]
    fn a_translation_is_required_where_neither_member_says_otherwise() {
        for members in [
            json!({}),
            json!({ "messageFallback": {}, "coverage": {} }),
            json!({ "coverage": { "defaultMode": "direct-required", "rules": [] } }),
        ] {
            assert_eq!(falling_back(&members), [], "{members}");
            assert!(unused(&members).is_empty(), "{members}");
        }
    }

    #[test]
    fn a_locale_a_rule_allows_falls_back_in_the_order_written() {
        let members = json!({
            "messageFallback": { "fr-CA": ["fr", "de", { "kind": "intent-source-locale" }] },
            "coverage": { "rules": [allowing(&["fr-CA"])] },
        });
        assert_eq!(
            falling_back(&members),
            [(
                "fr-CA",
                vec!["fr".to_owned(), "de".to_owned(), "en".to_owned()]
            )]
        );
        assert!(unused(&members).is_empty());
    }

    #[test]
    fn the_source_locale_is_tried_once_however_it_is_named() {
        let to = |order: Value| {
            falling_back(&json!({
                "messageFallback": { "fr-CA": order },
                "coverage": { "defaultMode": "fallback-allowed", "rules": [requiring(&["fr", "de", "ja"])] },
            }))
            .into_iter()
            .find(|(locale, _)| *locale == "fr-CA")
            .unwrap()
            .1
        };
        let source = json!({ "kind": "intent-source-locale" });
        assert_eq!(to(json!([source])), ["en"]);
        assert_eq!(to(json!(["en"])), ["en"]);
        assert_eq!(to(json!([source, "fr", "en"])), ["en", "fr"]);
    }

    #[test]
    fn the_default_applies_to_each_locale_no_rule_names() {
        let members = json!({
            "messageFallback": { "fr-CA": ["fr"], "fr": ["en"], "ja": ["en"] },
            "coverage": {
                "defaultMode": "fallback-allowed",
                "rules": [requiring(&["ja", "de"])],
            },
        });
        // The source locale is never without a definition, so what the
        // default says of it changes nothing.
        assert_eq!(
            falling_back(&members),
            [
                ("en", vec![]),
                ("fr", vec!["en".to_owned()]),
                ("fr-CA", vec!["fr".to_owned()]),
            ]
        );
    }

    #[test]
    fn the_narrower_rule_wins_whatever_the_order_they_are_written_in() {
        let wide = allowing(&["fr", "fr-CA", "de"]);
        let narrow = requiring(&["fr", "fr-CA"]);
        let narrowest = allowing(&["fr-CA"]);
        for rules in [
            json!([wide, narrow, narrowest]),
            json!([narrowest, narrow, wide]),
            json!([narrow, wide, narrowest]),
        ] {
            let members = json!({
                "messageFallback": { "fr-CA": ["fr"], "de": ["en"] },
                "coverage": { "rules": rules },
            });
            assert_eq!(
                falling_back(&members),
                [
                    ("fr-CA", vec!["fr".to_owned()]),
                    ("de", vec!["en".to_owned()]),
                ],
                "{rules}"
            );
        }
    }

    #[test]
    fn rules_that_disagree_are_refused_unless_a_narrower_one_settles_it() {
        let first = allowing(&["fr", "fr-CA", "ja"]);
        let second = requiring(&["fr-CA", "ja", "de"]);
        assert_eq!(
            problems(&json!({ "coverage": { "rules": [first, second] } })),
            [(
                "coverage.rules.1".to_owned(),
                "`coverage.rules[0]` and `coverage.rules[1]` give `fr-CA`, `ja` different modes, and neither is the narrower: add a rule for `fr-CA`, `ja` alone, or give both the same mode".to_owned()
            )]
        );
        // One rule for both settles it, and so does one for each.
        for settling in [
            vec![requiring(&["fr-CA", "ja"])],
            vec![requiring(&["fr-CA"]), allowing(&["ja"])],
        ] {
            let mut rules = vec![first.clone(), second.clone()];
            rules.extend(settling);
            assert!(problems(&json!({ "coverage": { "rules": rules } })).is_empty());
        }
        // A rule for fewer locales is no narrower when one of them is not
        // the other's.
        let fewer = json!({ "coverage": { "rules": [requiring(&["fr", "de"]), allowing(&["fr", "fr-CA", "ja"])] } });
        assert_eq!(problems(&fewer).len(), 1);
        // Rules that agree may overlap.
        let agreeing = json!({ "coverage": { "rules": [first, allowing(&["fr-CA", "de"])] } });
        assert!(problems(&agreeing).is_empty());
    }

    #[test]
    fn two_rules_for_the_same_locales_are_refused_even_when_they_agree() {
        let members = json!({ "coverage": { "rules": [
            allowing(&["fr", "fr-CA"]),
            requiring(&["de"]),
            allowing(&["fr-CA", "fr"]),
        ] } });
        assert_eq!(
            problems(&members),
            [(
                "coverage.rules.2".to_owned(),
                "`coverage.rules[2]` applies to the same locales as `coverage.rules[0]`: write one rule for them".to_owned()
            )]
        );
    }

    #[test]
    fn each_problem_of_an_order_names_what_to_write() {
        let said = |value: Value| problems(&json!({ "messageFallback": value }));
        assert_eq!(
            said(json!(["fr"])),
            [(
                "messageFallback".to_owned(),
                "`messageFallback` is not an object: write the locales to try, in order, for each requested locale that may fall back, such as { \"fr-CA\": [\"fr\"] }".to_owned()
            )]
        );
        assert_eq!(
            said(json!({ "pt": ["en"] })),
            [(
                "messageFallback.pt".to_owned(),
                "`messageFallback` gives an order to `pt`, which is not one of `requestedLocales`: write one of \"en\", \"fr\", \"fr-CA\", \"de\", \"ja\"".to_owned()
            )]
        );
        let empty = "`messageFallback.fr-CA` is not a non-empty array: write the locales to try, in order, such as [\"fr\", { \"kind\": \"intent-source-locale\" }]";
        for value in [json!([]), json!("fr"), json!(null)] {
            assert_eq!(
                said(json!({ "fr-CA": value })),
                [("messageFallback.fr-CA".to_owned(), empty.to_owned())]
            );
        }
        // Each item is checked on its own.
        assert_eq!(
            said(
                json!({ "fr-CA": ["fr-CA", 1, { "kind": "source" }, { "kind": "intent-source-locale", "of": 1 }, "fr", "fr"] })
            )
            .into_iter()
            .map(|(field, said)| {
                assert_eq!(field, "messageFallback.fr-CA");
                said
            })
            .collect::<Vec<_>>(),
            [
                "`messageFallback.fr-CA` names `fr-CA` itself, which always comes first: name other locales only",
                "`messageFallback.fr-CA` holds 1, which is neither a locale nor { \"kind\": \"intent-source-locale\" }",
                "`messageFallback.fr-CA` holds {\"kind\":\"source\"}, which is neither a locale nor { \"kind\": \"intent-source-locale\" }",
                "`messageFallback.fr-CA` holds {\"kind\":\"intent-source-locale\",\"of\":1}, which is neither a locale nor { \"kind\": \"intent-source-locale\" }",
                "`messageFallback.fr-CA` holds \"fr\" twice: name each locale once",
            ]
        );
        let source = json!({ "kind": "intent-source-locale" });
        assert_eq!(
            said(json!({ "fr-CA": [source, source] }))[0].1,
            "`messageFallback.fr-CA` holds {\"kind\":\"intent-source-locale\"} twice: name each locale once"
        );
    }

    #[test]
    fn a_locale_that_has_no_translations_cannot_stand_in() {
        assert_eq!(
            problems(&json!({ "messageFallback": { "fr-CA": ["fr-FR", "fr"] } })),
            [(
                "messageFallback.fr-CA".to_owned(),
                "`messageFallback.fr-CA` names `fr-FR`, which is not one of `requestedLocales`, and this version has translations into those only: add `fr-FR` to `requestedLocales`, or name another locale".to_owned()
            )]
        );
    }

    #[test]
    fn the_source_locale_may_stand_in_without_being_requested() {
        let mut found = Vec::new();
        let members = json!({
            "messageFallback": { "fr": ["en"] },
            "coverage": { "rules": [allowing(&["fr"])] },
        });
        let declared = read(
            "app",
            members.as_object().unwrap(),
            &["fr".to_owned()],
            "en",
            &mut found,
        );
        assert_eq!(found, []);
        assert_eq!(
            declared.coverage,
            [Coverage::FallbackAllowed(vec!["en".to_owned()])]
        );
    }

    #[test]
    fn each_problem_of_the_coverage_names_what_to_write() {
        let said = |value: Value| problems(&json!({ "coverage": value }));
        let one = |value: Value| {
            let found = said(value);
            assert_eq!(found.len(), 1, "{found:?}");
            found.into_iter().next().unwrap()
        };
        assert_eq!(
            one(json!("fallback-allowed")),
            (
                "coverage".to_owned(),
                "`coverage` is not an object: write { \"rules\": [{ \"requestedLocales\": [\"fr-CA\"], \"mode\": \"fallback-allowed\" }] } to let `fr-CA` fall back".to_owned()
            )
        );
        assert_eq!(
            one(json!({ "mode": "fallback-allowed" })),
            (
                "coverage.mode".to_owned(),
                "`coverage` has an unknown member `mode`: it holds only `defaultMode` and `rules`"
                    .to_owned()
            )
        );
        for mode in [json!("allowed"), json!(true)] {
            assert_eq!(
                one(json!({ "defaultMode": mode })),
                (
                    "coverage.defaultMode".to_owned(),
                    "`coverage.defaultMode` is not a mode: write \"direct-required\" or \"fallback-allowed\"".to_owned()
                )
            );
        }
        assert_eq!(
            one(json!({ "rules": allowing(&["fr-CA"]) })),
            (
                "coverage.rules".to_owned(),
                "`coverage.rules` is not an array: write a rule for each set of requested locales, such as [{ \"requestedLocales\": [\"fr-CA\"], \"mode\": \"fallback-allowed\" }]".to_owned()
            )
        );
        assert_eq!(
            one(json!({ "rules": ["fr-CA"] })),
            (
                "coverage.rules.0".to_owned(),
                "`coverage.rules[0]` is not an object: write { \"requestedLocales\": [\"fr-CA\"], \"mode\": \"fallback-allowed\" }".to_owned()
            )
        );
    }

    #[test]
    fn each_problem_of_a_rule_names_its_place_among_the_rules() {
        let found = problems(&json!({ "coverage": { "rules": [
            allowing(&["fr-CA"]),
            { "locales": ["fr"], "mode": "allowed" },
            { "requestedLocales": ["fr", "pt", 1, "fr"], "mode": "direct-required" },
            { "requestedLocales": [], "mode": "direct-required" },
        ] } }));
        let some = "\"en\", \"fr\", \"fr-CA\", \"de\", \"ja\"";
        assert_eq!(
            found,
            [
                (
                    "coverage.rules.1.locales".to_owned(),
                    "`coverage.rules[1]` has an unknown member `locales`: it holds only `requestedLocales` and `mode`".to_owned()
                ),
                (
                    "coverage.rules.1.mode".to_owned(),
                    "`coverage.rules[1]` has no `mode` that is one: write \"direct-required\" or \"fallback-allowed\"".to_owned()
                ),
                (
                    "coverage.rules.1.requestedLocales".to_owned(),
                    format!("`coverage.rules[1]` has no `requestedLocales` that is a non-empty array: write the requested locales it applies to, some of {some}")
                ),
                (
                    "coverage.rules.2.requestedLocales".to_owned(),
                    format!("`coverage.rules[2].requestedLocales` holds \"pt\", which is not one of `requestedLocales`: write some of {some}")
                ),
                (
                    "coverage.rules.2.requestedLocales".to_owned(),
                    format!("`coverage.rules[2].requestedLocales` holds 1, which is not one of `requestedLocales`: write some of {some}")
                ),
                (
                    "coverage.rules.2.requestedLocales".to_owned(),
                    "`coverage.rules[2].requestedLocales` holds \"fr\" twice: name each locale once".to_owned()
                ),
                (
                    "coverage.rules.3.requestedLocales".to_owned(),
                    format!("`coverage.rules[3]` has no `requestedLocales` that is a non-empty array: write the requested locales it applies to, some of {some}")
                ),
            ]
        );
    }

    #[test]
    fn a_rule_cannot_choose_by_surface_class_yet() {
        let members = json!({ "coverage": { "rules": [{
            "requestedLocales": ["fr-CA"],
            "intentSurfaceClasses": ["checkout"],
            "mode": "fallback-allowed",
        }] } });
        assert_eq!(
            problems(&members),
            [(
                "coverage.rules.0.intentSurfaceClasses".to_owned(),
                "`coverage.rules[0].intentSurfaceClasses` is not read by this version, which gives every message the same surface class: remove it, and choose by `requestedLocales`".to_owned()
            )]
        );
    }

    #[test]
    fn a_rule_with_a_problem_is_not_compared_with_the_others() {
        // Its problem says what to write; what it would then agree with is
        // not known yet.
        let members = json!({ "coverage": { "rules": [
            allowing(&["fr-CA"]),
            { "requestedLocales": ["fr-CA"], "mode": "direct-required", "locales": [] },
        ] } });
        let fields: Vec<String> = problems(&members)
            .into_iter()
            .map(|(field, _)| field)
            .collect();
        assert_eq!(fields, ["coverage.rules.1.locales"]);
    }

    #[test]
    fn an_order_for_a_locale_that_may_not_fall_back_is_unused() {
        let orders = json!({ "fr-CA": ["fr"], "en": ["fr"] });
        // Nothing is translated from the source locale, whatever its mode.
        assert_eq!(
            unused(&json!({ "messageFallback": orders })),
            ["messageFallback.en", "messageFallback.fr-CA"]
        );
        assert_eq!(
            unused(&json!({
                "messageFallback": orders,
                "coverage": { "rules": [allowing(&["fr-CA", "en"])] },
            })),
            ["messageFallback.en"]
        );
        let (declared, _) = read_from(&json!({ "messageFallback": orders }));
        assert_eq!(
            declared.unused[1].explained.fix,
            "Let `fr-CA` fall back with a rule of `coverage`, { \"requestedLocales\": [\"fr-CA\"], \"mode\": \"fallback-allowed\" }, or remove `messageFallback.fr-CA`."
        );
    }

    #[test]
    fn a_rule_that_lets_a_locale_without_an_order_fall_back_is_unused_for_it() {
        let members = json!({
            "messageFallback": { "fr-CA": ["fr"] },
            "coverage": { "rules": [allowing(&["fr-CA", "ja", "de", "en"])] },
        });
        assert_eq!(unused(&members), ["coverage.rules", "coverage.rules"]);
        let (declared, _) = read_from(&members);
        assert!(declared.unused[0]
            .explained
            .meaning
            .starts_with("A rule lets `de` fall back, "));
        assert!(declared.unused[1]
            .explained
            .meaning
            .starts_with("A rule lets `ja` fall back, "));
    }

    #[test]
    fn a_default_that_reaches_no_order_is_unused_once() {
        let default = json!({ "defaultMode": "fallback-allowed" });
        assert_eq!(
            unused(&json!({ "coverage": default })),
            ["coverage.defaultMode"]
        );
        // One locale it applies to has an order; the others may do without.
        assert!(unused(&json!({
            "messageFallback": { "fr-CA": ["fr"] },
            "coverage": default,
        }))
        .is_empty());
        // The only order belongs to a locale a rule decides, or to the
        // source locale.
        assert_eq!(
            unused(&json!({
                "messageFallback": { "fr-CA": ["fr"] },
                "coverage": {
                    "defaultMode": "fallback-allowed",
                    "rules": [allowing(&["fr-CA"])],
                },
            })),
            ["coverage.defaultMode"]
        );
        assert_eq!(
            unused(&json!({ "messageFallback": { "en": ["fr"] }, "coverage": default })),
            ["messageFallback.en", "coverage.defaultMode"]
        );
        // It applies to no locale that could fall back.
        assert!(unused(&json!({
            "coverage": {
                "defaultMode": "fallback-allowed",
                "rules": [requiring(&["fr", "fr-CA", "de", "ja"])],
            },
        }))
        .is_empty());
    }
}
