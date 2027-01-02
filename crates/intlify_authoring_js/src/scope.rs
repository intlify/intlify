// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! One scope's inventory: assembled from the analyses a caller ran, or read
//! in one call by a caller with nothing to do between the steps.

use std::collections::BTreeSet;

use intlify_authoring::{
    AuthoringContext, AuthoringLimitKind, ByteRange, Completeness, DeclarationFacts, Diagnostic,
    Occurrence, SourceSnapshot, UnitOutcome,
};

use crate::analysis::{analyze_linked_unit, UnitAnalysis};
use crate::limits::JsAuthoringLimits;
use crate::linked::{linked, Linked, Resolve};
use crate::producer::assembly::{assemble, AssembledInventory};
use crate::producer::failure::ProducerFailure;
use crate::producer::hand_over::{established_facts, settle_uses, warn_unassembled, Outputs};
use crate::producer::record::UnitRecord;
use crate::producer::unit::{admit_units, SourceUnit, UnitMember};
use crate::profile::JsAuthoringProfile;
use crate::workspace::JsAnalysisWorkspace;

/// Merge the analyses of one invocation's units into a sealed inventory.
///
/// `membership` and `completeness` are the scope the units were admitted for,
/// and `scope` names it in the inventory. The analyses may be given in any
/// order. Checks run before any fact is copied, in unit order, so the same
/// inputs report the same failure however they were supplied.
pub fn assemble_inventory(
    context: &dyn AuthoringContext,
    profile: &JsAuthoringProfile,
    scope: &str,
    completeness: Completeness,
    membership: &[UnitMember],
    analyses: &[UnitAnalysis],
    limits: &JsAuthoringLimits,
) -> Result<AssembledInventory, ProducerFailure> {
    assemble(
        context,
        profile,
        scope,
        completeness,
        membership,
        analyses,
        limits,
    )
}

/// Read one scope: admit its units, analyze each in unit order with one
/// workspace, and assemble what they hold into one inventory.
///
/// The arguments mean what they mean to [`admit_units`] and
/// [`assemble_inventory`], and the first step that fails stops the run with
/// its failure. Nothing cancels the run; a caller that cancels, or that does
/// its own work between the steps, runs the steps itself.
pub fn analyze_scope(
    context: &dyn AuthoringContext,
    profile: &JsAuthoringProfile,
    scope: &str,
    completeness: Completeness,
    membership: &[UnitMember],
    units: &[SourceUnit<'_>],
    limits: &JsAuthoringLimits,
) -> Result<AssembledInventory, ProducerFailure> {
    analyze_linked_scope(
        context,
        profile,
        &ScopeUnits {
            scope,
            completeness,
            membership,
            units,
        },
        limits,
        &|_, _| None,
        &|_| BTreeSet::new(),
    )
}

/// All that is reported of one unit, for a caller that may put some of it off.
#[derive(Debug, Clone, Copy)]
pub struct Reported<'r> {
    source: &'r SourceSnapshot,
    diagnostics: &'r [Diagnostic],
    settled: &'r [ByteRange],
    forms: &'r [ByteRange],
    covered: &'r [ByteRange],
    shown: &'r [ByteRange],
    comments: &'r [ByteRange],
}

impl<'r> Reported<'r> {
    /// Borrow the unit.
    #[must_use]
    pub const fn source(&self) -> &'r SourceSnapshot {
        self.source
    }

    /// Borrow its diagnostics, in reporting order.
    #[must_use]
    pub const fn diagnostics(&self) -> &'r [Diagnostic] {
        self.diagnostics
    }

    /// Borrow where its author decided about the text there, in source order:
    /// each call of an intrinsic and each `mf2` tag, established or refused,
    /// each string an annotation keeps, and each text that an element marked
    /// `translate="no"` does. One may be in another.
    #[must_use]
    pub const fn settled(&self) -> &'r [ByteRange] {
        self.settled
    }

    /// Borrow where each call of an intrinsic and each `mf2` tag is, in source
    /// order, established or refused: those of [`Self::settled`] whose text is
    /// Intlify's to show.
    #[must_use]
    pub const fn forms(&self) -> &'r [ByteRange] {
        self.forms
    }

    /// Borrow where each string is, in source order, that nothing decides about
    /// and that is in a value a diagnostic is about: it is told of there, and
    /// of none of them on its own, whether one would be asked about anywhere
    /// else or reads as a name. None where the profile asks about none.
    #[must_use]
    pub const fn covered(&self) -> &'r [ByteRange] {
        self.covered
    }

    /// Borrow where each value is, in source order, that is written to a place
    /// that shows it. Of two parts of one that are left as written, its
    /// diagnostics may be about the first alone. One may be in another.
    #[must_use]
    pub const fn shown(&self) -> &'r [ByteRange] {
        self.shown
    }

    /// Borrow where each of its comments is, in source order.
    #[must_use]
    pub const fn comments(&self) -> &'r [ByteRange] {
        self.comments
    }
}

/// Given what is reported of a unit, the places in its list of diagnostics of
/// those the caller puts off.
pub type PutOff<'p> = dyn Fn(&Reported<'_>) -> BTreeSet<usize> + 'p;

/// The units of one scope: the scope, whether it is complete, its members,
/// and their source units, as [`admit_units`] and [`assemble_inventory`]
/// take them.
#[derive(Debug, Clone, Copy)]
pub struct ScopeUnits<'s> {
    /// The scope's identity.
    pub scope: &'s str,
    /// Whether the units are the whole scope.
    pub completeness: Completeness,
    /// The scope's members.
    pub membership: &'s [UnitMember],
    /// The members' source units.
    pub units: &'s [SourceUnit<'s>],
}

/// Read one scope as [`analyze_scope`] does, with the imports between its
/// units that `resolve` resolves: given an importing unit's identity and a
/// specifier, the identity of the unit the caller resolves it to. A value at
/// a sink is then traced through the names a unit imports from another, as
/// that unit exports them, and a use may name an `mf2` declaration another
/// unit exports, which stays that unit's one declaration.
///
/// `put_off` is asked of each unit that could be read, once all that is
/// reported of it is known. What it names is set aside, and blocks its unit no
/// more, if that is about a text, or a value, which is shown as it is written.
/// Anything else that blocks a unit tells of what the unit then lacks, such as a
/// message, or a use of one, so the unit stays blocked by it.
pub fn analyze_linked_scope(
    context: &dyn AuthoringContext,
    profile: &JsAuthoringProfile,
    units: &ScopeUnits<'_>,
    limits: &JsAuthoringLimits,
    resolve: &Resolve<'_>,
    put_off: &PutOff<'_>,
) -> Result<AssembledInventory, ProducerFailure> {
    let admitted = admit_units(
        context,
        profile,
        units.completeness,
        units.membership,
        units.units,
        limits,
    )?;
    let linked = linked(profile, &admitted, limits, resolve)?;
    let none = Linked::default();
    let mut workspace = JsAnalysisWorkspace::new();
    let mut analyses = Vec::with_capacity(admitted.len());
    for unit in &admitted {
        let name = unit.snapshot().unit();
        let linked = linked.get(name.as_str()).unwrap_or(&none);
        let analysis = analyze_linked_unit(
            context,
            profile,
            unit,
            linked,
            limits,
            &mut workspace,
            &|| false,
        );
        analyses.push(analysis.map_err(|failure| failure.in_unit(name))?);
    }
    settle_across(&mut analyses, limits)?;
    warn_undecided(&mut analyses, limits)?;
    for UnitAnalysis { record, .. } in &mut analyses {
        if record.outcome == UnitOutcome::Failed {
            continue;
        }
        let places = put_off(&Reported {
            source: &record.source,
            diagnostics: &record.diagnostics,
            settled: &record.settled(),
            forms: &record.forms,
            covered: &record.covered.all(),
            shown: &record.shown,
            comments: &record.comments,
        });
        record.put_off(&places);
    }
    assemble_inventory(
        context,
        profile,
        units.scope,
        units.completeness,
        units.membership,
        &analyses,
        limits,
    )
}

/// Settle the uses each unit left to the scope, now that every unit's
/// declarations are known: compare each with the declarations it names,
/// report at the use, in its own unit, and add the references that hold.
///
/// Then each declaration of every unit whose markup a use shows as text,
/// and no use of any unit assembles, is warned of. No unit warns of it
/// before, so a warning a use of another unit would lift takes nothing of
/// the unit's budget of diagnostics.
fn settle_across(
    analyses: &mut [UnitAnalysis],
    limits: &JsAuthoringLimits,
) -> Result<(), ProducerFailure> {
    let budget = limits.authoring.diagnostics;
    let mut across = Outputs::new();
    if analyses
        .iter()
        .any(|analysis| !analysis.deferred.is_empty())
    {
        let mut established: Vec<DeclarationFacts> = analyses
            .iter()
            .flat_map(|analysis| analysis.record.facts.declarations().iter().cloned())
            .collect();
        established.sort_by(|left, right| left.occurrence().canonical_cmp(right.occurrence()));
        let facts_of = |occurrence: &Occurrence| established_facts(&established, occurrence);
        let blocking = |record: &UnitRecord| {
            let reported = record.diagnostics.iter();
            reported.filter(|one| one.is_blocking()).count()
        };
        for analysis in analyses.iter_mut() {
            let deferred = std::mem::take(&mut analysis.deferred);
            if deferred.is_empty() {
                continue;
            }
            let record = &mut analysis.record;
            let before = blocking(record);
            let settled = record.report(budget, |reporter| {
                settle_uses(deferred, facts_of, reporter, &|| false)
            });
            let (references, outputs) =
                settled.map_err(|failure| failure.in_unit(record.source.unit()))?;
            if blocking(record) > before {
                record.outcome = UnitOutcome::Blocked;
            }
            record.facts.add_references(references);
            for (declaration, shown) in outputs {
                let all = across.entry(declaration).or_default();
                all.text |= shown.text;
                all.parts |= shown.parts;
            }
        }
    }
    // Only now is every use of each declaration known, in whichever unit.
    for analysis in analyses.iter_mut() {
        let record = &mut analysis.record;
        warn_unassembled(record, &analysis.outputs, &across, budget)
            .map_err(|failure| failure.in_unit(record.source.unit()))?;
    }
    Ok(())
}

/// Warn of the strings nothing decides about, in unit order, with the
/// records that all else reported leaves of those the scope may have. One
/// is kept for each unit that has such strings, to stand for those of them
/// that are not listed.
fn warn_undecided(
    analyses: &mut [UnitAnalysis],
    limits: &JsAuthoringLimits,
) -> Result<(), ProducerFailure> {
    let reported = |analysis: &UnitAnalysis| analysis.diagnostics().len() as u64;
    let others: u64 = analyses.iter().map(reported).sum();
    let mut asking: Vec<_> = analyses
        .iter_mut()
        .filter(|analysis| !analysis.undecided.is_empty())
        .collect();
    let mut later = asking.len() as u64;
    let (found, most) = (others + later, limits.authoring.diagnostics);
    if found > most {
        let kind = AuthoringLimitKind::Diagnostics;
        return Err(ProducerFailure::ScopeLimit { kind, found });
    }
    let mut room = most - others;
    for analysis in &mut asking {
        later -= 1;
        let before = reported(analysis);
        analysis.warn_undecided(room.saturating_sub(later))?;
        room -= reported(analysis) - before;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::analysis::analyze_unit;
    use intlify_authoring::AuthoringFailure;

    use super::*;
    use crate::grammar::Grammar;
    use crate::limits::tests::generous;
    use crate::limits::JsLimitKind;
    use crate::test_support::{
        context, nodes_profile, profile, snapshot, unit_name, NODES_PRELUDE, PRELUDE,
    };
    use intlify_authoring::{Location, Outcome, ReferenceOutput};

    const SCOPE: &str = "storefront-web";

    fn members(units: &[&str]) -> Vec<UnitMember> {
        units
            .iter()
            .map(|unit| UnitMember::new(unit, "1").expect("checked member"))
            .collect()
    }

    fn supplied<'b>(units: &[(&str, &'b str)]) -> Vec<SourceUnit<'b>> {
        supplied_as(Grammar::JsModule, units)
    }

    fn supplied_as<'b>(grammar: Grammar, units: &[(&str, &'b str)]) -> Vec<SourceUnit<'b>> {
        units
            .iter()
            .map(|(unit, text)| {
                SourceUnit::new(snapshot(unit, grammar, text.as_bytes()), text.as_bytes())
            })
            .collect()
    }

    fn run(
        completeness: Completeness,
        membership: &[UnitMember],
        units: &[SourceUnit<'_>],
        limits: &JsAuthoringLimits,
    ) -> Result<AssembledInventory, ProducerFailure> {
        analyze_scope(
            &context(),
            &profile(),
            SCOPE,
            completeness,
            membership,
            units,
            limits,
        )
    }

    /// The same run, one step at a time.
    fn by_steps(
        completeness: Completeness,
        membership: &[UnitMember],
        units: &[SourceUnit<'_>],
    ) -> AssembledInventory {
        let (context, profile, limits) = (context(), profile(), generous());
        let admitted = admit_units(&context, &profile, completeness, membership, units, &limits)
            .expect("admitted units");
        let mut workspace = JsAnalysisWorkspace::new();
        let analyses: Vec<_> = admitted
            .iter()
            .map(|unit| {
                analyze_unit(&context, &profile, unit, &limits, &mut workspace)
                    .expect("the analysis runs")
            })
            .collect();
        assemble_inventory(
            &context,
            &profile,
            SCOPE,
            completeness,
            membership,
            &analyses,
            &limits,
        )
        .expect("assembled")
    }

    fn text(source: &str) -> String {
        format!("{PRELUDE}{source}\n")
    }

    #[test]
    fn a_scope_reads_as_its_steps_do() {
        let (a, b) = (text("intent('A')"), text("intent('B')"));
        // Supplied out of unit order.
        let units = supplied(&[("b", &b), ("a", &a)]);
        let membership = members(&["a", "b"]);
        assert_eq!(
            run(Completeness::Complete, &membership, &units, &generous()),
            Ok(by_steps(Completeness::Complete, &membership, &units))
        );
    }

    #[test]
    fn the_strings_a_unit_lists_leave_a_record_for_each_unit_after_it() {
        // Each unit holds six strings nothing decides about, and lists four
        // of them at most. One record is kept for each unit after it, to
        // stand for its strings that are not listed.
        for (records, counts) in [
            (15, [(4, 1), (4, 1), (4, 1)]),
            (12, [(4, 1), (4, 1), (1, 1)]),
            (6, [(3, 1), (0, 1), (0, 1)]),
            (3, [(0, 1), (0, 1), (0, 1)]),
        ] {
            assert_eq!(listed(&["a", "b", "c"], records), counts, "{records}");
        }
    }

    /// For each of the units `names`, each holding six strings nothing
    /// decides about, how many of them it lists and how many records stand
    /// for the others, where the scope may have `records`.
    fn listed(names: &[&str], records: u64) -> Vec<(usize, usize)> {
        let words = "export const WORDS = ['A', 'B', 'C', 'D', 'E', 'F']\n";
        let units = supplied(&names.iter().map(|name| (*name, words)).collect::<Vec<_>>());
        let membership = members(names);
        let mut limits = generous();
        limits.undecided_strings = 4;
        limits.authoring.diagnostics = records;
        let assembled = analyze_scope(
            &context(),
            &profile()
                .with_dom_globals([crate::profile::DomGlobal::Document])
                .with_text_check(true),
            SCOPE,
            Completeness::Complete,
            &membership,
            &units,
            &limits,
        )
        .expect("no scope fails for what it is asked about");
        assert_eq!(assembled.outcome(), Outcome::Checked);
        let mut listed = std::collections::BTreeMap::<String, (usize, usize)>::new();
        for (unit, detail) in reported(&assembled) {
            let unit = listed.entry(unit).or_default();
            match detail.as_str() {
                "text-undecided" => unit.0 += 1,
                "text-undecided-rest" => unit.1 += 1,
                other => panic!("{other}"),
            }
        }
        listed.into_values().collect()
    }

    #[test]
    fn the_strings_a_scope_is_asked_about_come_after_what_its_units_report_together() {
        // The use of another unit's message is settled once each unit is
        // read, and reports eight parameters the message lacks.
        let app = text(
            "import { greeting } from './messages'\n\
             intent(greeting, { name, a, b, c, d, e, f, g, h })",
        );
        let words = "export const WORDS = ['A', 'B', 'C', 'D', 'E', 'F']\n";
        let units = [
            ("app", app.as_str()),
            ("messages", MESSAGES),
            ("a-words", words),
        ];
        let membership = members(&["a-words", "app", "messages"]);
        let asked = |records: u64| {
            let mut limits = generous();
            limits.authoring.diagnostics = records;
            let assembled = analyze_linked_scope(
                &context(),
                &profile().with_text_check(true),
                &ScopeUnits {
                    scope: SCOPE,
                    completeness: Completeness::Complete,
                    membership: &membership,
                    units: &supplied(&units),
                },
                &limits,
                &|_, specifier| specifier.strip_prefix("./").map(str::to_owned),
                &|_| BTreeSet::new(),
            )?;
            let mut asked: Vec<String> = Vec::new();
            for (unit, detail) in reported(&assembled) {
                if unit == "a-words" {
                    asked.push(detail);
                } else {
                    assert_eq!(detail, "parameter-extra");
                }
            }
            assert_eq!(assembled.diagnostics().len(), 8 + asked.len());
            Ok(asked)
        };
        assert_eq!(asked(14), Ok(vec!["text-undecided".to_owned(); 6]));
        assert_eq!(
            asked(10),
            Ok(vec![
                "text-undecided".to_owned(),
                "text-undecided-rest".to_owned()
            ])
        );
        assert_eq!(asked(9), Ok(vec!["text-undecided-rest".to_owned()]));
        // One is left for the unit that asks, which is one more than there may
        // be.
        assert_eq!(
            asked(8),
            Err(ProducerFailure::ScopeLimit {
                kind: AuthoringLimitKind::Diagnostics,
                found: 9
            })
        );
    }

    #[test]
    fn a_partial_scope_stays_partial() {
        let a = text("intent('A')");
        let units = supplied(&[("a", &a)]);
        let membership = members(&["a", "b"]);
        let assembled =
            run(Completeness::Partial, &membership, &units, &generous()).expect("assembled");
        assert_eq!(
            assembled,
            by_steps(Completeness::Partial, &membership, &units)
        );
        assert_eq!(
            assembled.inspection_inventory().body().completeness(),
            Completeness::Partial
        );
    }

    #[test]
    fn a_refused_admission_stops_the_run() {
        let a = text("intent('A')");
        assert_eq!(
            run(
                Completeness::Complete,
                &members(&["a", "b"]),
                &supplied(&[("a", &a)]),
                &generous()
            ),
            Err(ProducerFailure::MissingMember {
                unit: unit_name("b")
            })
        );
    }

    #[test]
    fn a_failed_analysis_stops_the_run() {
        let a = text("intent('A')");
        let mut limits = generous();
        limits.ast_nodes = 1;
        assert_eq!(
            run(
                Completeness::Complete,
                &members(&["a"]),
                &supplied(&[("a", &a)]),
                &limits
            ),
            Err(ProducerFailure::Limit(JsLimitKind::AstNodes).in_unit(&unit_name("a")))
        );
    }

    #[test]
    fn a_unit_that_exhausts_a_bound_is_named() {
        // The second has the more syntax, and a value its message does not take.
        let more = "intent('B', { extra: 1 })".to_owned() + &";".repeat(100);
        let (a, b) = (text("intent('A')"), text(&more));
        let after = |limits: &JsAuthoringLimits| {
            let units = supplied(&[("a", &a), ("b", &b)]);
            run(
                Completeness::Complete,
                &members(&["a", "b"]),
                &units,
                limits,
            )
            .unwrap_err()
        };
        let mut small = generous();
        small.ast_nodes = 100;
        let mut quiet = generous();
        quiet.authoring.diagnostics = 0;
        let mut mute = generous();
        mute.authoring.declarations = 0;
        let limit = |kind| ProducerFailure::Authoring(AuthoringFailure::Limit(kind));
        for (limits, unit, failure) in [
            (small, "b", ProducerFailure::Limit(JsLimitKind::AstNodes)),
            (quiet, "b", limit(AuthoringLimitKind::Diagnostics)),
            (mute, "a", limit(AuthoringLimitKind::Declarations)),
        ] {
            assert_eq!(
                after(&limits),
                ProducerFailure::UnitLimit {
                    unit: unit_name(unit),
                    failure: Box::new(failure)
                }
            );
        }
    }

    #[test]
    fn the_first_of_the_units_that_exhaust_a_bound_is_named() {
        let more = ";".repeat(100);
        let importing = |unit: &str| format!("import {{ x }} from './{unit}'\n{more}");
        let mut small = generous();
        small.ast_nodes = 100;
        // Whichever of the two imports from the other.
        for (a, b) in [
            (importing("b"), more.clone()),
            (more.clone(), importing("a")),
        ] {
            let units = [("b", b.as_str()), ("a", a.as_str())];
            let failure = analyze_linked_scope(
                &context(),
                &profile(),
                &ScopeUnits {
                    scope: SCOPE,
                    completeness: Completeness::Complete,
                    membership: &members(&["a", "b"]),
                    units: &supplied(&units),
                },
                &small,
                &|_, specifier| specifier.strip_prefix("./").map(str::to_owned),
                &|_| BTreeSet::new(),
            );
            assert_eq!(
                failure,
                Err(ProducerFailure::Limit(JsLimitKind::AstNodes).in_unit(&unit_name("a")))
            );
        }
    }

    #[test]
    fn a_refused_assembly_stops_the_run() {
        // Each unit declares one message, within the bound on its own; the
        // scope declares two.
        let (a, b) = (text("intent('A')"), text("intent('B')"));
        let mut limits = generous();
        limits.authoring.declarations = 1;
        assert_eq!(
            run(
                Completeness::Complete,
                &members(&["a", "b"]),
                &supplied(&[("a", &a), ("b", &b)]),
                &limits
            ),
            Err(ProducerFailure::ScopeLimit {
                kind: AuthoringLimitKind::Declarations,
                found: 2
            })
        );
    }

    /// Read `units`, which import each other by `./name`, as one complete
    /// scope under `profile`.
    fn linked_with(profile: &JsAuthoringProfile, units: &[(&str, &str)]) -> AssembledInventory {
        putting_off(profile, units, &|_| BTreeSet::new())
    }

    /// Read `units` as [`linked_with`] does, but for the diagnostics that
    /// `put_off` names.
    fn putting_off(
        profile: &JsAuthoringProfile,
        units: &[(&str, &str)],
        put_off: &PutOff<'_>,
    ) -> AssembledInventory {
        putting_off_as(Grammar::JsModule, profile, units, put_off)
    }

    fn putting_off_as(
        grammar: Grammar,
        profile: &JsAuthoringProfile,
        units: &[(&str, &str)],
        put_off: &PutOff<'_>,
    ) -> AssembledInventory {
        let names: Vec<&str> = units.iter().map(|(unit, _)| *unit).collect();
        let membership = members(&names);
        let supplied = supplied_as(grammar, units);
        analyze_linked_scope(
            &context(),
            profile,
            &ScopeUnits {
                scope: SCOPE,
                completeness: Completeness::Complete,
                membership: &membership,
                units: &supplied,
            },
            &generous(),
            &|_, specifier| specifier.strip_prefix("./").map(str::to_owned),
            put_off,
        )
        .expect("the scope is read")
    }

    fn linked(units: &[(&str, &str)]) -> AssembledInventory {
        linked_with(&profile(), units)
    }

    /// The unit and the text at an occurrence of `units`.
    fn seen<'t>(units: &[(&str, &'t str)], occurrence: &Occurrence) -> (String, &'t str) {
        let unit = occurrence.source().unit().as_str();
        let text = units
            .iter()
            .find(|(name, _)| *name == unit)
            .map(|(_, text)| *text)
            .expect("a unit of the scope");
        let range = occurrence.range();
        (
            unit.to_owned(),
            &text[range.start() as usize..range.end() as usize],
        )
    }

    /// Each diagnostic's unit and detail.
    fn reported(assembled: &AssembledInventory) -> Vec<(String, String)> {
        assembled
            .diagnostics()
            .iter()
            .map(|diagnostic| {
                let unit = match diagnostic.location() {
                    Location::Occurrence(occurrence) => occurrence.source().unit(),
                    Location::Region(region) => region.source().unit(),
                    Location::Unit(source) => source.unit(),
                };
                (
                    unit.as_str().to_owned(),
                    diagnostic
                        .detail()
                        .map(|detail| detail.as_str().to_owned())
                        .unwrap_or_default(),
                )
            })
            .collect()
    }

    #[test]
    fn the_strings_not_asked_about_are_given_by_the_unit_they_are_in() {
        let units = [
            ("modes", "export const MODES = ['dark', 'light']\n"),
            ("app", "export const LABELS = ['Primary']\n"),
            ("card", "export const card = '<b>Primary</b>'\n"),
            ("tabs", "export const tab = (id) => `tab-${id}`\n"),
        ];
        let assembled = linked_with(&profile().with_text_check(true), &units);
        let unasked: Vec<(&str, usize)> = assembled
            .unasked()
            .iter()
            .map(|unit| (unit.source().unit().as_str(), unit.strings().len()))
            .collect();
        // One without any is not listed, and one with markup is, whose texts
        // are asked about, and which is not itself.
        assert_eq!(unasked, [("card", 0), ("modes", 2), ("tabs", 1)]);
        assert_eq!(linked(&units).unasked(), []);
    }

    const MESSAGES: &str = "import { intent, mf2, noIntent } from 'fixture-authoring'\n\
                            export const greeting = mf2`Hello {$name}!`\n";

    #[test]
    fn a_use_names_the_declaration_another_unit_exports() {
        let app =
            text("import { greeting as hello } from './messages'\nintent(hello, { name: 'Ada' })");
        let units = [("messages", MESSAGES), ("app", app.as_str())];
        let assembled = linked(&units);
        assert_eq!(
            assembled.outcome(),
            Outcome::Checked,
            "{:?}",
            reported(&assembled)
        );
        let inventory = assembled.inspection_inventory().body();
        assert_eq!(inventory.declarations().len(), 1);
        let [reference] = inventory.references() else {
            panic!("one reference");
        };
        assert_eq!(
            seen(&units, reference.occurrence()),
            ("app".to_owned(), "intent(hello, { name: 'Ada' })")
        );
        let targets: Vec<_> = reference
            .declarations()
            .iter()
            .map(|target| seen(&units, target))
            .collect();
        assert_eq!(targets, [("messages".to_owned(), "mf2`Hello {$name}!`")]);
        assert_eq!(reference.output(), ReferenceOutput::Text);
    }

    #[test]
    fn a_use_of_an_imported_declaration_is_compared_with_it_in_its_own_unit() {
        let app = text("import { greeting } from './messages'\nintent(greeting, { nom: 'Ada' })");
        let units = [("messages", MESSAGES), ("app", app.as_str())];
        let assembled = linked(&units);
        assert_eq!(assembled.outcome(), Outcome::Blocked);
        let inventory = assembled.inspection_inventory().body();
        assert!(inventory.references().is_empty());
        let outcomes: Vec<_> = inventory
            .units()
            .iter()
            .map(|unit| (unit.source().unit().as_str(), unit.outcome()))
            .collect();
        assert_eq!(
            outcomes,
            [
                ("app", UnitOutcome::Blocked),
                ("messages", UnitOutcome::Checked)
            ]
        );
        let units: Vec<String> = reported(&assembled)
            .into_iter()
            .map(|(unit, _)| unit)
            .collect();
        assert!(
            !units.is_empty() && units.iter().all(|unit| unit == "app"),
            "{units:?}"
        );
    }

    #[test]
    fn a_declaration_chosen_as_its_own_and_through_an_import_of_it_is_one_target() {
        let app = text(
            "import { again } from './index'\n\
             export const greeting = mf2`Hello {$name}!`\n\
             intent(ok ? greeting : again, { name: 'Ada' })",
        );
        let units = [
            ("app", app.as_str()),
            ("index", "export { greeting as again } from './app'\n"),
        ];
        let assembled = linked(&units);
        assert_eq!(
            assembled.outcome(),
            Outcome::Checked,
            "{:?}",
            reported(&assembled)
        );
        let inventory = assembled.inspection_inventory().body();
        let [reference] = inventory.references() else {
            panic!("one reference");
        };
        let targets: Vec<_> = reference
            .declarations()
            .iter()
            .map(|target| seen(&units, target))
            .collect();
        assert_eq!(targets, [("app".to_owned(), "mf2`Hello {$name}!`")]);
    }

    #[test]
    fn a_conditional_may_choose_between_an_own_and_an_imported_declaration() {
        let app = text(
            "import { greeting } from './messages'\nconst bye = mf2`Bye {$name}!`\nintent(ok ? greeting : bye, { name: 'Ada' })",
        );
        let units = [("messages", MESSAGES), ("app", app.as_str())];
        let assembled = linked(&units);
        assert_eq!(
            assembled.outcome(),
            Outcome::Checked,
            "{:?}",
            reported(&assembled)
        );
        let inventory = assembled.inspection_inventory().body();
        let [reference] = inventory.references() else {
            panic!("one reference");
        };
        let mut targets: Vec<_> = reference
            .declarations()
            .iter()
            .map(|target| seen(&units, target))
            .collect();
        targets.sort();
        assert_eq!(
            targets,
            [
                ("app".to_owned(), "mf2`Bye {$name}!`"),
                ("messages".to_owned(), "mf2`Hello {$name}!`")
            ]
        );
    }

    #[test]
    fn an_import_that_names_no_declaration_is_a_module_reference() {
        for (app, details) in [
            // Not resolved by the caller.
            (
                "import { greeting } from 'messages'\nintent(greeting)",
                &["module-reference"][..],
            ),
            // Resolved, but not a declaration there.
            (
                "import { other } from './messages'\nintent(other)",
                &["module-reference"][..],
            ),
            // A declaration, read as a value to rename it.
            (
                "import { greeting } from './messages'\nconst hi = greeting\nintent(hi, { name: 'Ada' })",
                &["declaration-read", "declaration-alias"][..],
            ),
        ] {
            let app = text(app);
            let units = [("messages", MESSAGES), ("app", app.as_str())];
            let assembled = linked(&units);
            let expected: Vec<(String, String)> = details
                .iter()
                .map(|detail| ("app".to_owned(), (*detail).to_owned()))
                .collect();
            assert_eq!(reported(&assembled), expected, "{app}");
        }
    }

    const HELP: &str = "import { intent, mf2 } from 'fixture-authoring'\n\
                        export const help = mf2`Read {#link}the docs{/link}.`\n";

    #[test]
    fn a_value_another_unit_formats_is_warned_of_where_a_message_is_given_it() {
        let format = "export const price = (n) => n.toFixed(2)\nexport const unit = 'pcs'\nexport default { price, unit }\n";
        for (import, price, unit) in [
            ("{ price, unit }", "price(1)", "unit"),
            ("* as fmt", "fmt.price(1)", "fmt.unit"),
            ("fmt", "fmt.price(1)", "fmt.unit"),
        ] {
            let app = text(&format!(
                "import {import} from './format'\nintent('{{$total}}', {{ total: {price} }})\nintent('{{$unit}}', {{ unit: {unit} }})",
            ));
            let units = [("app", app.as_str()), ("format", format)];
            assert_eq!(
                reported(&linked(&units)),
                [("app".to_owned(), "value-preformatted".to_owned())],
                "{import}"
            );
        }
    }

    #[test]
    fn what_a_method_another_unit_has_of_its_own_gives_is_not_warned_of() {
        let app = text("intent('{$total}', { total: money.toFixed(2) })");
        let warnings = |money: &str| {
            let units = [("app", app.as_str()), ("money", money)];
            reported(&linked(&units)).len()
        };
        assert_eq!(warnings("export class Money {}\n"), 1);
        assert_eq!(
            warnings("export class Money { toFixed() { return this.name } }\n"),
            0
        );
    }

    #[test]
    fn markup_a_use_of_another_unit_assembles_is_not_warned_of() {
        let help = format!("{HELP}intent(help)\n");
        let page = format!(
            "{NODES_PRELUDE}import {{ help }} from './help'\nintentNodes(help, {{ link: () => a() }})\n"
        );
        let units = [("help", help.as_str()), ("page", page.as_str())];
        // Alone, the unit's text use warns.
        assert_eq!(
            reported(&linked_with(&nodes_profile(), &units[..1])),
            [("help".to_owned(), "markup-not-assembled".to_owned())]
        );
        assert_eq!(reported(&linked_with(&nodes_profile(), &units)), []);
    }

    #[test]
    fn markup_a_use_of_another_unit_assembles_takes_none_of_the_diagnostic_budget() {
        let help = format!("{HELP}intent(help)\n");
        let page = format!(
            "{NODES_PRELUDE}import {{ help }} from './help'\nintentNodes(help, {{ link: () => a() }})\n"
        );
        let units = [("help", help.as_str()), ("page", page.as_str())];
        let names: Vec<&str> = units.iter().map(|(unit, _)| *unit).collect();
        let membership = members(&names);
        let supplied = supplied(&units);
        let mut limits = generous();
        limits.authoring.diagnostics = 0;
        let assembled = analyze_linked_scope(
            &context(),
            &nodes_profile(),
            &ScopeUnits {
                scope: SCOPE,
                completeness: Completeness::Complete,
                membership: &membership,
                units: &supplied,
            },
            &limits,
            &|_, specifier| specifier.strip_prefix("./").map(str::to_owned),
            &|_| BTreeSet::new(),
        )
        .expect("the scope warns of nothing");
        assert_eq!(reported(&assembled), []);
    }

    #[test]
    fn markup_only_another_unit_shows_as_text_is_warned_of_at_its_declaration() {
        let page = text("import { help } from './help'\nintent(help)");
        let units = [("help", HELP), ("page", page.as_str())];
        let assembled = linked_with(&nodes_profile(), &units);
        assert_eq!(
            reported(&assembled),
            [("help".to_owned(), "markup-not-assembled".to_owned())]
        );
        assert_eq!(assembled.outcome(), Outcome::Checked);
    }

    const ELEMENTS: &str = "export const elements = { link: () => a(), strong: () => b() }\n";

    fn assembling(extra: &str) -> String {
        format!(
            "{NODES_PRELUDE}import {{ elements }} from './elements'\n\
             const help = mf2`Read {{#link}}the docs{{/link}} or {{#strong}}ask{{/strong}}.`\n\
             intentNodes(help, elements)\n{extra}"
        )
    }

    #[test]
    fn an_assembling_use_may_take_an_object_another_unit_exports() {
        let help = assembling("");
        let units = [("elements", ELEMENTS), ("help", help.as_str())];
        let assembled = linked_with(&nodes_profile(), &units);
        assert_eq!(
            assembled.outcome(),
            Outcome::Checked,
            "{:?}",
            reported(&assembled)
        );
        let inventory = assembled.inspection_inventory().body();
        let [reference] = inventory.references() else {
            panic!("one reference");
        };
        assert_eq!(reference.output(), ReferenceOutput::Parts);
        // An object without a name the message's markup needs fails the use.
        let units = [
            ("elements", "export const elements = { link: () => a() }\n"),
            ("help", help.as_str()),
        ];
        let assembled = linked_with(&nodes_profile(), &units);
        assert_eq!(assembled.outcome(), Outcome::Blocked);
        let units: Vec<String> = reported(&assembled)
            .into_iter()
            .map(|(unit, _)| unit)
            .collect();
        assert!(
            !units.is_empty() && units.iter().all(|unit| unit == "help"),
            "{units:?}"
        );
    }

    #[test]
    fn a_write_of_an_object_some_unit_assembles_with_stops_in_any_unit() {
        let written = |units: &[(&str, &str)]| reported(&linked_with(&nodes_profile(), units));
        let help = assembling("");
        // The unit that declares it.
        let elements = format!("{ELEMENTS}elements.link = () => c()\n");
        assert_eq!(
            written(&[("elements", &elements), ("help", &help)]),
            [("elements".to_owned(), "elements-written".to_owned())]
        );
        // The unit that assembles with it.
        let writing = assembling("elements.strong = x\n");
        assert_eq!(
            written(&[("elements", ELEMENTS), ("help", &writing)]),
            [("help".to_owned(), "elements-written".to_owned())]
        );
        // A unit that only imports it.
        let other = "import { elements } from './elements'\ndelete elements.link\n";
        assert_eq!(
            written(&[("elements", ELEMENTS), ("help", &help), ("other", other)]),
            [("other".to_owned(), "elements-written".to_owned())]
        );
        // An object no use takes as its mapping may be written.
        assert_eq!(written(&[("elements", &elements), ("other", other)]), []);
    }

    #[test]
    fn a_write_through_a_const_that_renames_an_imported_object_stops() {
        let written = |units: &[(&str, &str)]| reported(&linked_with(&nodes_profile(), units));
        let help = assembling("");
        let middle = "import { elements } from './elements'\nexport const alias = elements\n";
        // A unit that imports the renaming from the unit that renames it.
        let other = "import { alias } from './middle'\nalias.link = null\n";
        assert_eq!(
            written(&[
                ("elements", ELEMENTS),
                ("help", &help),
                ("middle", middle),
                ("other", other)
            ]),
            [("other".to_owned(), "elements-written".to_owned())]
        );
    }

    #[test]
    fn a_write_of_an_object_its_own_unit_assembles_with_stops_in_a_unit_that_imports_it() {
        let elements = format!(
            "{NODES_PRELUDE}export const elements = {{ link: () => a() }}\n\
             const help = mf2`Read {{#link}}the docs{{/link}}.`\n\
             intentNodes(help, elements)\n"
        );
        let other = "import { elements } from './elements'\ndelete elements.link\n";
        assert_eq!(
            reported(&linked_with(
                &nodes_profile(),
                &[("elements", &elements), ("other", other)]
            )),
            [("other".to_owned(), "elements-written".to_owned())]
        );
    }

    #[test]
    fn a_write_of_an_object_its_own_unit_assembles_with_is_reported_once() {
        let elements = format!(
            "{NODES_PRELUDE}export const elements = {{ link: () => a(), strong: () => b() }}\n\
             const local = mf2`Read {{#link}}the docs{{/link}}.`\n\
             intentNodes(local, elements)\n\
             elements.link = () => c()\n"
        );
        let help = assembling("");
        assert_eq!(
            reported(&linked_with(
                &nodes_profile(),
                &[("elements", &elements), ("help", &help)]
            )),
            [("elements".to_owned(), "elements-written".to_owned())]
        );
    }

    #[test]
    fn only_an_object_some_use_takes_as_its_mapping_stops_a_write() {
        let elements = "export const elements = { link: () => a(), strong: () => b() }\n\
                        export const spare = { em: () => c() }\n\
                        spare.em = () => d()\n";
        let help = assembling("");
        let other = "import { elements, spare } from './elements'\ndelete spare.em\n";
        assert_eq!(
            reported(&linked_with(
                &nodes_profile(),
                &[("elements", elements), ("help", &help), ("other", other)]
            )),
            []
        );
    }

    #[test]
    fn a_use_whose_imported_mapping_its_unit_writes_makes_no_reference() {
        let help = assembling("elements.strong = x\n");
        let assembled = linked_with(&nodes_profile(), &[("elements", ELEMENTS), ("help", &help)]);
        assert!(assembled
            .inspection_inventory()
            .body()
            .references()
            .is_empty());
    }

    #[test]
    fn a_const_that_shadows_an_imported_declaration_is_no_declaration() {
        let app = text(
            "import { greeting } from './messages'\n\
             function shown() { const greeting = 1; return show(greeting) }\n\
             intent(greeting, { name: 'Ada' })",
        );
        let units = [("messages", MESSAGES), ("app", app.as_str())];
        assert_eq!(reported(&linked(&units)), []);
    }

    /// What is reported of the unit `m`, which is `text` in TypeScript and is
    /// read with the unit `other`, which is `words`.
    fn beside(other: &str, words: &str, text: &str) -> Vec<String> {
        let units = [(other, words), ("m", text)];
        let read = putting_off_as(Grammar::TsModule, &asking(), &units, &|_| BTreeSet::new());
        let reported = reported(&read).into_iter();
        let reported = reported.filter(|(unit, _)| unit == "m");
        reported.map(|(_, detail)| detail).collect()
    }

    #[test]
    fn a_name_its_unit_declares_a_value_by_is_not_what_it_imports() {
        let words = text("export function label() { return intent('Hi') }");
        let plain = text("export function label() { return Math.random() }");
        // Whichever of the two units is read first.
        for other in ["a", "z"] {
            let shown = |words: &str, declared: &str| {
                let text = format!(
                    "import {{ label }} from './{other}'\n{declared}\ndocument.title = label()"
                );
                beside(other, words, &self::text(&text))
            };
            for declared in ["", "interface label {}", "type label = () => string"] {
                assert_eq!(shown(&words, declared), [""; 0], "{declared}");
                assert_eq!(shown(&plain, declared), ["text-unfollowed"], "{declared}");
            }
            for words in [&words, &plain] {
                for (declared, details) in [
                    ("function label() { return intent('Bye') }", &[][..]),
                    ("export const label = () => intent('Bye')", &[]),
                    (
                        "function label() { return Math.random() }",
                        &["text-unfollowed"],
                    ),
                    ("let label = () => intent('Bye')", &["text-unfollowed"]),
                    ("const label = label", &["text-unfollowed"]),
                ] {
                    assert_eq!(shown(words, declared), details, "{other}: {declared}");
                }
            }
        }
    }

    #[test]
    fn a_message_by_the_name_of_an_import_is_the_one_its_unit_declares() {
        let used = |declared: &str| {
            let text = format!(
                "import {{ greeting }} from './messages'\n{declared}\n\
                 intent(greeting, {{ name }})\nshow(greeting)"
            );
            beside("messages", MESSAGES, &self::text(&text))
        };
        // It is the import's, which is read as a value too.
        assert_eq!(used(""), ["declaration-read"]);
        assert_eq!(used("interface greeting {}"), ["declaration-read"]);
        // It is a message of the unit, which has no parameter.
        assert_eq!(
            used("const greeting = mf2`Bye`"),
            ["declaration-read", "parameter-extra"]
        );
        // It is no message.
        assert_eq!(used("function greeting() {}"), ["message-dynamic"]);
    }

    #[test]
    fn markup_its_own_unit_assembles_is_not_warned_of_when_another_shows_it_as_text() {
        let help = format!("{NODES_PRELUDE}export const help = mf2`Read {{#link}}the docs{{/link}}.`\nintentNodes(help, {{ link: () => a() }})\n");
        let page = text("import { help } from './help'\nintent(help)");
        assert_eq!(
            reported(&linked_with(
                &nodes_profile(),
                &[("help", &help), ("page", &page)]
            )),
            []
        );
    }

    #[test]
    fn markup_shown_as_text_by_its_own_unit_and_another_is_warned_of_once() {
        let help = format!("{HELP}intent(help)\n");
        let page = text("import { help } from './help'\nintent(help)");
        assert_eq!(
            reported(&linked_with(
                &nodes_profile(),
                &[("help", &help), ("page", &page)]
            )),
            [("help".to_owned(), "markup-not-assembled".to_owned())]
        );
    }

    #[test]
    fn markup_one_unit_assembles_is_not_warned_of_for_a_later_unit_that_shows_it_as_text() {
        let assembles = format!(
            "{NODES_PRELUDE}import {{ help }} from './help'\nintentNodes(help, {{ link: () => a() }})\n"
        );
        let shows = text("import { help } from './help'\nintent(help)");
        // The units are read in the order of their names.
        assert_eq!(
            reported(&linked_with(
                &nodes_profile(),
                &[("a-page", &assembles), ("help", HELP), ("z-page", &shows)]
            )),
            []
        );
    }

    #[test]
    fn a_use_settled_across_units_counts_against_its_units_diagnostics() {
        // The use's three mismatches pass the budget of two. The scope also
        // has one declaration more than its bound, which assembling it would
        // report first, had the use not stopped where it is settled.
        let app = text(
            "import { greeting } from './messages'\n\
             export const farewell = mf2`Bye`\n\
             intent(greeting, { nom: 'Ada', other: 1 })",
        );
        let units = [("messages", MESSAGES), ("app", app.as_str())];
        let names: Vec<&str> = units.iter().map(|(unit, _)| *unit).collect();
        let membership = members(&names);
        let supplied = supplied(&units);
        let mut limits = generous();
        limits.authoring.diagnostics = 2;
        limits.authoring.declarations = 1;
        let result = analyze_linked_scope(
            &context(),
            &profile(),
            &ScopeUnits {
                scope: SCOPE,
                completeness: Completeness::Complete,
                membership: &membership,
                units: &supplied,
            },
            &limits,
            &|_, specifier| specifier.strip_prefix("./").map(str::to_owned),
            &|_| BTreeSet::new(),
        );
        let exhausted = AuthoringFailure::Limit(AuthoringLimitKind::Diagnostics);
        assert_eq!(
            result,
            Err(ProducerFailure::Authoring(exhausted).in_unit(&unit_name("app")))
        );
    }

    #[test]
    fn a_warning_of_markup_never_shown_counts_against_its_units_diagnostics() {
        let page = text("import { help } from './help'\nintent(help)");
        let units = [("help", HELP), ("page", page.as_str())];
        let names: Vec<&str> = units.iter().map(|(unit, _)| *unit).collect();
        let membership = members(&names);
        let supplied = supplied(&units);
        let mut limits = generous();
        limits.authoring.diagnostics = 0;
        let result = analyze_linked_scope(
            &context(),
            &nodes_profile(),
            &ScopeUnits {
                scope: SCOPE,
                completeness: Completeness::Complete,
                membership: &membership,
                units: &supplied,
            },
            &limits,
            &|_, specifier| specifier.strip_prefix("./").map(str::to_owned),
            &|_| BTreeSet::new(),
        );
        let exhausted = AuthoringFailure::Limit(AuthoringLimitKind::Diagnostics);
        assert_eq!(
            result,
            Err(ProducerFailure::Authoring(exhausted).in_unit(&unit_name("help")))
        );
    }

    #[test]
    fn an_imported_object_that_cannot_be_read_is_reported_where_it_is_written() {
        let help = assembling("");
        let units = [
            ("elements", "export const elements = { ...more }\n"),
            ("help", help.as_str()),
        ];
        let assembled = linked_with(&nodes_profile(), &units);
        assert_eq!(assembled.outcome(), Outcome::Blocked);
        let units: Vec<String> = reported(&assembled)
            .into_iter()
            .map(|(unit, _)| unit)
            .collect();
        assert!(
            !units.is_empty() && units.iter().all(|unit| unit == "elements"),
            "{units:?}"
        );
        assert!(assembled
            .inspection_inventory()
            .body()
            .references()
            .is_empty());
    }

    #[test]
    fn an_imported_declaration_is_read_only_as_a_message_or_in_an_export() {
        let app = text(
            "import { greeting } from './messages'\nintent(greeting, { name: 'Ada' })\nexport { greeting }\nshow(greeting)",
        );
        let units = [("messages", MESSAGES), ("app", app.as_str())];
        let assembled = linked(&units);
        assert_eq!(
            reported(&assembled),
            [("app".to_owned(), "declaration-read".to_owned())]
        );
        let read = assembled.diagnostics()[0].location();
        let Location::Region(region) = read else {
            panic!("a read is a region of the unit");
        };
        let start = app.find("show(greeting)").unwrap() as u64 + 5;
        assert_eq!(
            (region.range().start(), region.range().end()),
            (start, start + 8)
        );
    }

    /// A profile under which a value written where text is shown stops its
    /// unit, and a string nothing decides about is warned of.
    fn asking() -> JsAuthoringProfile {
        profile()
            .with_dom_globals([crate::profile::DomGlobal::Document])
            .with_text_check(true)
    }

    /// Read `units` under [`asking`], putting off each diagnostic whose detail
    /// is one of `details`.
    fn without(units: &[(&str, &str)], details: &[&str]) -> AssembledInventory {
        putting_off(&asking(), units, &|reported| {
            let diagnostics = reported.diagnostics().iter();
            let places = diagnostics.enumerate().filter(|(_, diagnostic)| {
                let detail = diagnostic.detail();
                detail.is_some_and(|detail| details.contains(&detail.as_str()))
            });
            places.map(|(place, _)| place).collect()
        })
    }

    /// The detail of each of `diagnostics`.
    fn details(diagnostics: &[Diagnostic]) -> Vec<&str> {
        let details = diagnostics.iter().filter_map(Diagnostic::detail);
        details.map(intlify_authoring::Detail::as_str).collect()
    }

    const SHOWS: &str = "document.querySelector('p').textContent = name\n";

    #[test]
    fn what_is_put_off_blocks_its_unit_no_more() {
        let units = [("app", SHOWS)];
        let blocked = without(&units, &[]);
        assert_eq!(blocked.outcome(), Outcome::Blocked);
        assert_eq!(details(blocked.diagnostics()), ["sink-value-dynamic"]);
        assert_eq!(blocked.put_off(), []);
        let assembled = without(&units, &["sink-value-dynamic"]);
        assert_eq!(assembled.outcome(), Outcome::Checked);
        assert!(assembled.checked_inventory().is_some());
        assert_eq!(assembled.diagnostics(), []);
        assert_eq!(assembled.put_off(), blocked.diagnostics());
    }

    #[test]
    fn a_unit_stays_blocked_by_what_is_not_put_off() {
        let app = format!("{SHOWS}alert(name)\n");
        let assembled = without(&[("app", &app)], &["sink-value-dynamic"]);
        assert_eq!(assembled.outcome(), Outcome::Blocked);
        assert_eq!(details(assembled.diagnostics()), ["text-unfollowed"]);
        assert_eq!(details(assembled.put_off()), ["sink-value-dynamic"]);
    }

    #[test]
    fn a_warning_that_is_put_off_is_set_aside() {
        let units = [("app", "export const LABELS = ['Primary', 'Secondary']\n")];
        let assembled = putting_off(&asking(), &units, &|_| BTreeSet::from([1]));
        assert_eq!(assembled.outcome(), Outcome::Checked);
        assert_eq!(details(assembled.diagnostics()), ["text-undecided"]);
        assert_eq!(details(assembled.put_off()), ["text-undecided"]);
        let place = |diagnostic: &Diagnostic| match diagnostic.location() {
            Location::Occurrence(at) => at.range().start(),
            Location::Region(at) => at.range().start(),
            Location::Unit(_) => panic!("a string is somewhere in its unit"),
        };
        assert!(place(&assembled.diagnostics()[0]) < place(&assembled.put_off()[0]));
    }

    #[test]
    fn what_is_put_off_is_given_in_reporting_order() {
        // The first unit has what is reported once all units are read.
        let app = text("intent('Read {#b}this{/b}')");
        let units = [("app", app.as_str()), ("show", SHOWS)];
        let all = |reported: &Reported<'_>| (0..reported.diagnostics().len()).collect();
        let order = ["sink-value-dynamic", "markup-not-assembled"];
        let reported = putting_off(&asking(), &units, &|_| BTreeSet::new());
        assert_eq!(details(reported.diagnostics()), order);
        let put_off = putting_off(&asking(), &units, &all);
        assert_eq!(put_off.put_off(), reported.diagnostics());
        assert_eq!(put_off.diagnostics(), []);
    }

    #[test]
    fn a_unit_with_a_refused_declaration_stays_blocked_whatever_is_put_off() {
        let app = text("intent('Hello {$name}!')");
        let units = [("app", app.as_str())];
        let refused = without(&units, &[]);
        assert_eq!(refused.outcome(), Outcome::Blocked);
        let assembled = putting_off(&asking(), &units, &|all| {
            (0..all.diagnostics().len()).collect()
        });
        assert_eq!(assembled.outcome(), Outcome::Blocked);
        assert_eq!(assembled.diagnostics(), []);
        assert_eq!(assembled.put_off(), refused.diagnostics());
    }

    #[test]
    fn a_unit_lacks_nothing_by_what_is_shown_as_it_is_written() {
        let module = Grammar::JsModule;
        for (detail, grammar, app) in [
            (
                "attribute-value-dynamic",
                module,
                "document.createElement('p').title = name",
            ),
            (
                "markup-text",
                module,
                "document.createElement('p').innerHTML = '<b>Save</b>'",
            ),
            (
                "markup-value",
                module,
                "document.createElement('p').innerHTML = `<b>${name}</b>`",
            ),
            (
                "origin-argument-unsupported",
                module,
                "document.createElement(tag).textContent = 'Save'",
            ),
            (
                "origin-scope-dynamic",
                Grammar::JsScript,
                "function show() {\n  eval(code)\n  document.createElement('p').textContent = 'Save'\n}",
            ),
            (
                "receiver-binding-unsupported",
                module,
                "let shown = document.createElement('p')\nshown.textContent = 'Save'",
            ),
            (
                "receiver-captured",
                module,
                "const shown = document.createElement('p')\nconst show = () => { shown.textContent = 'Save' }",
            ),
            (
                "receiver-evidence-invalidated",
                module,
                "const shown = document.createElement('p')\nrender(shown)\nshown.textContent = 'Save'",
            ),
            (
                "receiver-unproven",
                module,
                "const show = (row) => { row.textContent = 'Save' }",
            ),
            (
                "sink-compound-assignment",
                module,
                "document.createElement('p').textContent += name",
            ),
            (
                "sink-value-dynamic",
                module,
                "document.createElement('p').textContent = name",
            ),
            ("text-unfollowed", module, "alert(name)"),
        ] {
            let read = |put_off: &PutOff<'_>| {
                putting_off_as(grammar, &asking(), &[("app", app)], put_off)
            };
            let blocked = read(&|_| BTreeSet::new());
            assert_eq!(blocked.outcome(), Outcome::Blocked, "{detail}");
            assert_eq!(details(blocked.diagnostics()), [detail]);
            let assembled = read(&|_| BTreeSet::from([0]));
            assert_eq!(assembled.outcome(), Outcome::Checked, "{detail}");
            assert_eq!(assembled.put_off(), blocked.diagnostics());
        }
    }

    #[test]
    fn a_unit_stays_blocked_by_what_it_lacks_whatever_is_put_off() {
        for (app, detail) in [
            ("intent(name)", "message-dynamic"),
            (
                "// @intlify { \"description\": \"The button\" }\nintent('Save')",
                "metadata-comment-form",
            ),
            (
                "const greeting = mf2`Hello {$name}!`\nintent(greeting, { nom: 'Ada' })",
                "parameter-missing",
            ),
            (
                "document.createElement('p').textContent = mf2`Save`",
                "sink-descriptor",
            ),
            (
                "document.createElement('p').textContent = 'Save \\ud800'",
                "surrogate-escape",
            ),
        ] {
            let app = text(app);
            let units = [("app", app.as_str())];
            let refused = without(&units, &[]);
            assert_eq!(refused.outcome(), Outcome::Blocked, "{app}");
            let refusal = details(refused.diagnostics());
            assert!(refusal.contains(&detail), "{app}: {refusal:?}");
            let assembled = putting_off(&asking(), &units, &|all| {
                (0..all.diagnostics().len()).collect()
            });
            assert_eq!(assembled.outcome(), Outcome::Blocked, "{app}");
            assert_eq!(assembled.put_off(), refused.diagnostics(), "{app}");
        }
    }

    #[test]
    fn a_unit_with_a_refused_use_of_an_import_stays_blocked_whatever_is_put_off() {
        let app = text("import { greeting } from './messages'\nintent(greeting, { nom: 'Ada' })");
        let units = [("app", app.as_str()), ("messages", MESSAGES)];
        let assembled = putting_off(&asking(), &units, &|all| {
            (0..all.diagnostics().len()).collect()
        });
        assert_eq!(assembled.outcome(), Outcome::Blocked);
        assert_eq!(assembled.diagnostics(), []);
        assert!(!assembled.put_off().is_empty());
    }

    /// The text at each range that `ranges` gives of what is reported of `app`,
    /// the one unit of a scope read under `profile`.
    fn told_of(
        profile: &JsAuthoringProfile,
        app: &str,
        ranges: fn(&Reported<'_>) -> Vec<ByteRange>,
    ) -> Vec<String> {
        let told = std::cell::RefCell::new(Vec::new());
        putting_off(profile, &[("app", app)], &|reported| {
            told.borrow_mut().extend(ranges(reported));
            BTreeSet::new()
        });
        let told = told.into_inner().into_iter();
        told.map(|range| written_at(app, range)).collect()
    }

    /// The text of `app` at `range`.
    fn written_at(app: &str, range: ByteRange) -> String {
        let [start, end] = [range.start(), range.end()].map(|at| usize::try_from(at).unwrap());
        app[start..end].to_owned()
    }

    #[test]
    fn a_caller_is_told_where_the_author_decided_about_a_text() {
        // The call of `intent()` in the third is a part of what is kept, and
        // the fourth is refused. The name in the last text is a part of that.
        let app = text(concat!(
            "export const one = () => intent('Save')\n",
            "export const two = mf2`Hello`\n",
            "export const three = () => noIntent(pick(intent('Pick')), 'A name')\n",
            "export const four = () => intent(choose())\n",
            "/* @intlify { \"noIntent\": \"Names\" } */\n",
            "export const five = ['Ada', 'Grace', intent]\n",
            "export const six = ['Read more']\n",
            "export const seven = '<p translate=\"no\">Acme</p>'\n",
            "export const eight = '<p>Ask <b translate=\"no\">Bob</b> today</p>'\n",
            "export const nine = () => intent('Close')\n",
        ));
        assert_eq!(
            told_of(&asking(), &app, |reported| reported.settled().to_vec()),
            [
                "intent('Save')",
                "mf2`Hello`",
                "noIntent(pick(intent('Pick')), 'A name')",
                "intent('Pick')",
                "intent(choose())",
                "'Ada'",
                "'Grace'",
                "Acme",
                "intent('Close')",
            ]
        );
        // Of those, what an annotation or markup keeps is no form.
        assert_eq!(
            told_of(&asking(), &app, |reported| reported.forms().to_vec()),
            [
                "intent('Save')",
                "mf2`Hello`",
                "noIntent(pick(intent('Pick')), 'A name')",
                "intent('Pick')",
                "intent(choose())",
                "intent('Close')",
            ]
        );
        let none = "export const none = 1\n";
        let settled = told_of(&asking(), none, |reported| reported.settled().to_vec());
        assert_eq!(settled, Vec::<String>::new());
    }

    #[test]
    fn a_caller_is_told_where_each_value_that_is_shown_is() {
        let app = text(concat!(
            "const title = document.createElement('h1')\n",
            "title.textContent = (ok ? 'Saved' : name)\n",
            "title.setAttribute('aria-label', 'Title')\n",
            "title.title += kind\n",
            "title.innerHTML = `<b>${name}</b>`\n",
            "title.append('Less', name, intent('More'))\n",
            "document.title = noIntent(name, 'A name')\n",
            "title.id = 'title'\n",
            "log('Done')\n",
        ));
        let shown = |reported: &Reported<'_>| reported.shown().to_vec();
        // What is decided about by itself leaves nothing to tell of, and the
        // name may hold an element.
        let expected = [
            "(ok ? 'Saved' : name)",
            "'Title'",
            "kind",
            "`<b>${name}</b>`",
            "'Less'",
        ];
        assert_eq!(told_of(&asking(), &app, shown), expected);
        // So it is where nothing asks about strings.
        let silent = asking().with_text_check(false);
        assert_eq!(told_of(&silent, &app, shown), expected);
        assert_eq!(told_of(&asking(), "log('Done')\n", shown), [""; 0]);
    }

    /// A unit that shows a value which is reported, and that has other strings.
    fn with_strings_in_a_value() -> String {
        text(concat!(
            "export const LABELS = ['Primary']\n",
            "document.querySelector('p').textContent = [\n",
            "  busy ? 'Still copying' : kind ?? 'copied',\n",
            "  noIntent('Acme', 'A name'),\n",
            "  intent('Copied by {$name}', { name: name ?? 'Nobody' }),\n",
            "].join(' ')\n",
        ))
    }

    #[test]
    fn a_caller_is_told_of_each_string_in_a_value_that_is_reported() {
        let app = with_strings_in_a_value();
        let covered = |reported: &Reported<'_>| reported.covered().to_vec();
        // Neither a message nor what is kept is one. What reads as a name is,
        // as nothing else would say that it is there.
        assert_eq!(
            told_of(&asking(), &app, covered),
            ["'Still copying'", "'copied'", "'Nobody'"]
        );
        // Nothing is asked about, so nothing decides about none of them.
        let silent = asking().with_text_check(false);
        assert_eq!(told_of(&silent, &app, covered), Vec::<String>::new());
        // One that is a message there is none of them.
        let app = text(concat!(
            "document.querySelector('p').textContent = rows.map((row) => {\n",
            "  document.querySelector('h1').textContent = 'Title'\n",
            "  return row ? 'Is there' : 'Is not'\n",
            "}).join(' ')\n",
        ));
        assert_eq!(
            told_of(&asking(), &app, covered),
            ["'Is there'", "'Is not'"]
        );
    }

    #[test]
    fn the_strings_in_a_value_that_is_reported_are_given_by_the_unit_they_are_in() {
        let app = with_strings_in_a_value();
        let units = [
            ("app", app.as_str()),
            ("labels", "export const LABELS = ['Primary']\n"),
        ];
        let assembled = linked_with(&asking(), &units);
        let [covered] = assembled.covered() else {
            panic!("one unit has any: {:?}", assembled.covered());
        };
        assert_eq!(covered.source().unit().as_str(), "app");
        let strings = covered.strings().map(|range| written_at(&app, *range));
        // One that reads as a name is told of after those asked about.
        assert_eq!(
            strings.collect::<Vec<_>>(),
            ["'Still copying'", "'Nobody'", "'copied'"]
        );
    }

    /// Where it is shown, markup with a text that is a string of its own, one
    /// that an element keeps, and a message.
    const SHOWN_MARKUP: &str = concat!(
        "document.querySelector('p').innerHTML =\n",
        "  `<h1>${busy ? 'Still copying' : 'copied'}</h1>` +\n",
        "  `<b translate=\"no\">${busy ? 'Acme' : 'Bob'}</b><i>${intent('Hello')}</i>`\n",
    );

    #[test]
    fn the_strings_of_a_text_that_is_reported_in_markup_are_given() {
        let app = text(SHOWN_MARKUP);
        let assembled = linked_with(&asking(), &[("app", &app)]);
        assert_eq!(
            details(assembled.diagnostics()),
            ["markup-text", "markup-text"]
        );
        let [covered] = assembled.covered() else {
            panic!("one unit has any: {:?}", assembled.covered());
        };
        // So is the template that they are in, and nothing else of the markup.
        let strings = covered.strings().map(|range| written_at(&app, *range));
        assert_eq!(
            strings.collect::<Vec<_>>(),
            [
                "`<h1>${busy ? 'Still copying' : 'copied'}</h1>`",
                "'Still copying'",
                "'copied'",
            ]
        );
        // None of them is one that no diagnostic names.
        assert_eq!(assembled.unasked(), []);
    }

    #[test]
    fn a_string_of_a_text_in_markup_that_an_annotation_is_about_is_given_apart() {
        let app = text(&format!(
            "/* @intlify {{ \"noIntent\": \"Names\" }} */\n{SHOWN_MARKUP}"
        ));
        let assembled = linked_with(&asking(), &[("app", &app)]);
        let [kept] = assembled.kept() else {
            panic!("one annotation: {:?}", assembled.kept());
        };
        let of = |ranges: &[ByteRange]| -> Vec<String> {
            let ranges = ranges.iter();
            ranges.map(|range| written_at(&app, *range)).collect()
        };
        assert_eq!(of(kept.strings()), Vec::<String>::new());
        assert_eq!(
            of(kept.covered()),
            [
                "`<h1>${busy ? 'Still copying' : 'copied'}</h1>`",
                "'Still copying'",
                "'copied'"
            ]
        );
        assert_eq!(assembled.covered(), []);
    }

    #[test]
    fn a_string_an_annotation_keeps_in_a_value_that_is_reported_is_given_apart() {
        let app = text(concat!(
            "/* @intlify { \"noIntent\": \"Names\" } */\n",
            "const names = (document.querySelector('p').textContent = name ?? 'Ada', 'Grace')\n",
        ));
        let assembled = linked_with(&asking(), &[("app", &app)]);
        assert_eq!(details(assembled.diagnostics()), ["sink-value-dynamic"]);
        let [kept] = assembled.kept() else {
            panic!("one annotation: {:?}", assembled.kept());
        };
        let of = |ranges: &[ByteRange]| -> Vec<String> {
            let ranges = ranges.iter();
            ranges.map(|range| written_at(&app, *range)).collect()
        };
        assert_eq!(of(kept.strings()), ["'Grace'"]);
        assert_eq!(of(kept.covered()), ["'Ada'"]);
        // The annotation decides about it, so it is none of the others.
        assert_eq!(assembled.covered(), []);
    }

    #[test]
    fn a_caller_is_told_of_each_comment() {
        let app = text(concat!(
            "// One.\n",
            "export const none = [1 /* Two. */, '/* A string. */', `// ${1 /* Three. */}`]\n",
        ));
        assert_eq!(
            told_of(&asking(), &app, |reported| reported.comments().to_vec()),
            ["// One.", "/* Two. */", "/* Three. */"]
        );
    }

    #[test]
    fn nothing_is_put_off_of_a_unit_that_cannot_be_read() {
        let units = [("app", "let = ;\n"), ("other", "export const one = 1\n")];
        let asked = std::cell::RefCell::new(Vec::new());
        let assembled = putting_off(&asking(), &units, &|all| {
            let unit = all.source().unit().as_str().to_owned();
            asked.borrow_mut().push(unit);
            (0..all.diagnostics().len()).collect()
        });
        assert_eq!(asked.into_inner(), ["other"]);
        assert_eq!(assembled.outcome(), Outcome::Blocked);
        let units = assembled.inspection_inventory().body().units().iter();
        assert_eq!(
            units
                .map(intlify_authoring::UnitResult::outcome)
                .collect::<Vec<_>>(),
            [UnitOutcome::Failed, UnitOutcome::Checked]
        );
    }

    #[test]
    fn the_caller_is_asked_of_each_unit_with_all_that_is_reported_of_it() {
        // A use of an import, compared with its declaration once both units
        // are read, and a string nothing decides about.
        let app = text(
            "import { greeting } from './messages'\n\
             intent(greeting, { nom: 'Ada' })\n\
             export const LABELS = ['Primary']",
        );
        let units = [("app", app.as_str()), ("messages", MESSAGES)];
        let asked = std::cell::RefCell::new(Vec::new());
        let assembled = putting_off(&asking(), &units, &|reported| {
            let of = details(reported.diagnostics())
                .into_iter()
                .map(str::to_owned);
            let unit = reported.source().unit().as_str().to_owned();
            asked.borrow_mut().push((unit, of.collect::<Vec<_>>()));
            BTreeSet::new()
        });
        let of_app = details(assembled.diagnostics());
        assert!(of_app.contains(&"parameter-missing") && of_app.contains(&"text-undecided"));
        let of_app = of_app.into_iter().map(str::to_owned).collect();
        assert_eq!(
            asked.into_inner(),
            [("app".to_owned(), of_app), ("messages".to_owned(), vec![])]
        );
    }
}
