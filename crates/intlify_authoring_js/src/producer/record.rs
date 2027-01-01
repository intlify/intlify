// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! What one unit established, whatever host syntax it was read from.

use std::collections::BTreeSet;

use intlify_authoring::{
    AuthoringBasis, ByteRange, DeclarationFacts, Diagnostic, Exclusion, ReferenceFacts,
    SourceSnapshot, UnitOutcome,
};

use super::failure::ProducerFailure;
use super::report::Reporter;
use crate::profile::JsAuthoringProfile;

/// What analyzing one unit established, apart from what reading its host
/// syntax took.
///
/// Nothing in it borrows a workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UnitRecord {
    pub(crate) source: SourceSnapshot,
    pub(crate) outcome: UnitOutcome,
    pub(crate) facts: UnitFacts,
    /// Where each explicit form of the unit is written, whether it was
    /// established or refused.
    pub(crate) forms: Box<[ByteRange]>,
    /// Where each comment of the unit is, in source order.
    pub(crate) comments: Box<[ByteRange]>,
    /// Where each value is that is written to a place that shows it, in source
    /// order.
    pub(crate) shown: Box<[ByteRange]>,
    pub(crate) kept: Keeps,
    pub(crate) unasked: Unasked,
    pub(crate) covered: Covered,
    pub(crate) diagnostics: Box<[Diagnostic]>,
    /// Those of its diagnostics that its caller puts off, in reporting order.
    pub(crate) put_off: Box<[Diagnostic]>,
    /// Whether a declaration or a use of the unit was refused, so that its
    /// facts are not all there is, whatever its caller puts off.
    pub(crate) refused: bool,
    /// What the unit was read under, so that an inventory is never assembled
    /// from units read under different contexts or profiles.
    pub(crate) basis: AuthoringBasis,
    pub(crate) profile: JsAuthoringProfile,
}

impl UnitRecord {
    /// Return whether the unit was read under this context basis and
    /// profile.
    pub(crate) fn read_under(&self, basis: &AuthoringBasis, profile: &JsAuthoringProfile) -> bool {
        self.basis == *basis && self.profile == *profile
    }

    /// Go on reporting for the unit, under a `budget` of diagnostics that
    /// those it has count against.
    pub(crate) fn report<T>(
        &mut self,
        budget: u64,
        report: impl FnOnce(&mut Reporter) -> Result<T, ProducerFailure>,
    ) -> Result<T, ProducerFailure> {
        let diagnostics = std::mem::take(&mut self.diagnostics).into_vec();
        let mut reporter = Reporter::resume(self.source.clone(), budget, diagnostics);
        let reported = report(&mut reporter)?;
        self.diagnostics = reporter.into_diagnostics();
        Ok(reported)
    }

    /// Where the unit's author decided about the text there, in source order:
    /// each explicit form, each string an annotation keeps, and each text that
    /// an element of markup does.
    pub(crate) fn settled(&self) -> Vec<ByteRange> {
        let strings = self.kept.strings.iter().flat_map(KeptStrings::strings);
        let kept = strings.chain(&self.kept.translate);
        let mut settled: Vec<ByteRange> = self.forms.iter().chain(kept).copied().collect();
        settled.sort_unstable();
        settled
    }

    /// Set aside the diagnostics at `places` in the list of them. The unit is
    /// checked once none that is left blocks it, if it was read and none of its
    /// declarations and uses was refused.
    pub(crate) fn put_off(&mut self, places: &BTreeSet<usize>) {
        let all = std::mem::take(&mut self.diagnostics).into_vec();
        let all = all.into_iter().enumerate();
        let (put_off, left): (Vec<_>, Vec<_>) = all.partition(|(at, _)| places.contains(at));
        let each = |list: Vec<(usize, Diagnostic)>| list.into_iter().map(|(_, one)| one).collect();
        self.put_off = each(put_off);
        self.diagnostics = each(left);
        let is_stopped = self.refused || self.diagnostics.iter().any(Diagnostic::is_blocking);
        if !is_stopped {
            self.outcome = UnitOutcome::Checked;
        }
    }
}

/// What assembly reads from one unit's analysis.
pub(crate) trait Analyzed {
    /// Borrow the unit's record.
    fn record(&self) -> &UnitRecord;
}

impl Analyzed for UnitRecord {
    fn record(&self) -> &UnitRecord {
        self
    }
}

/// What a unit keeps as written.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Keeps {
    /// What each annotation keeps, in source order.
    pub(crate) strings: Box<[KeptStrings]>,
    /// Each whole text kept, by an annotation or in `noIntent()`.
    pub(crate) texts: Box<[KeptText]>,
    /// Where each text of its markup is that an element marked
    /// `translate="no"` keeps, in source order.
    pub(crate) translate: Box<[ByteRange]>,
}

/// The strings of a unit that nothing decides about and that are not asked
/// about, each list in source order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Unasked {
    /// Where each is that reads as a name.
    pub(crate) names: Box<[ByteRange]>,
    /// Where each is that is read as markup: the texts in it are asked about,
    /// if it has any.
    pub(crate) markup: Box<[ByteRange]>,
}

impl Unasked {
    pub(crate) fn is_empty(&self) -> bool {
        self.names.is_empty() && self.markup.is_empty()
    }
}

/// The strings of a unit that nothing decides about and that are in a value
/// the unit reports, each list in source order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Covered {
    /// Where each is that would be asked about anywhere else.
    pub(crate) asked: Box<[ByteRange]>,
    /// Where each other is: one that reads as a name, or as markup.
    pub(crate) others: Box<[ByteRange]>,
}

impl Covered {
    pub(crate) fn is_empty(&self) -> bool {
        self.asked.is_empty() && self.others.is_empty()
    }

    /// Where each of them is, in source order.
    pub(crate) fn all(&self) -> Vec<ByteRange> {
        let mut all = [&*self.asked, &*self.others].concat();
        all.sort_unstable();
        all
    }
}

/// The text of one string that is kept as written, by an annotation or in
/// `noIntent()`: a whole one, and so none that is joined to something else.
///
/// It is for finding the same text where it is localized.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeptText {
    pub(crate) text: Box<str>,
    pub(crate) source: SourceSnapshot,
    pub(crate) range: ByteRange,
}

impl KeptText {
    /// Borrow the text, as the program holds it.
    #[must_use]
    pub const fn text(&self) -> &str {
        &self.text
    }

    /// Borrow the source it is in.
    #[must_use]
    pub const fn source(&self) -> &SourceSnapshot {
        &self.source
    }

    /// The range of what is listed as kept: the string, or the call of
    /// `noIntent()` that keeps it.
    #[must_use]
    pub const fn range(&self) -> ByteRange {
        self.range
    }
}

/// The strings an annotation keeps as written: those of one statement's own.
///
/// They are no part of an inventory, which holds what is localized and what
/// `noIntent()` keeps where it is shown. They are for a reader who checks
/// what is kept. There is none of them where the statement has no string that
/// is asked about, such as one without a letter alone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeptStrings {
    pub(crate) source: SourceSnapshot,
    pub(crate) strings: Box<[ByteRange]>,
    pub(crate) covered: Box<[ByteRange]>,
    pub(crate) reason: Box<str>,
}

impl KeptStrings {
    /// Borrow the unit they are written in.
    #[must_use]
    pub const fn source(&self) -> &SourceSnapshot {
        &self.source
    }

    /// Borrow where each of them is, in source order.
    #[must_use]
    pub const fn strings(&self) -> &[ByteRange] {
        &self.strings
    }

    /// Borrow where each string of the statement is that is in a value the unit
    /// reports, in source order. The annotation keeps the string, and does not
    /// decide about the value.
    #[must_use]
    pub const fn covered(&self) -> &[ByteRange] {
        &self.covered
    }

    /// Borrow the author's reason.
    #[must_use]
    pub const fn reason(&self) -> &str {
        &self.reason
    }
}

/// The texts of one unit's markup that an element marked `translate="no"`
/// keeps as written. They are for a reader who checks what is kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeptMarkup {
    pub(crate) source: SourceSnapshot,
    pub(crate) texts: Box<[ByteRange]>,
}

impl KeptMarkup {
    /// Borrow the unit they are written in.
    #[must_use]
    pub const fn source(&self) -> &SourceSnapshot {
        &self.source
    }

    /// Borrow where each of them is, in source order.
    #[must_use]
    pub const fn texts(&self) -> &[ByteRange] {
        &self.texts
    }
}

/// The strings of one unit that nothing decides about and that are not asked
/// about.
///
/// A reader may see one all the same, such as `none`. They are for one who
/// checks that, and for what looks for a text that is a message no more.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnaskedStrings {
    pub(crate) source: SourceSnapshot,
    pub(crate) unasked: Unasked,
}

impl UnaskedStrings {
    /// Borrow the unit they are written in.
    #[must_use]
    pub const fn source(&self) -> &SourceSnapshot {
        &self.source
    }

    /// Borrow where each is that reads as a name, in source order: it is in
    /// ASCII, with no space in it, no capital begins it, and it is no markup.
    #[must_use]
    pub const fn strings(&self) -> &[ByteRange] {
        &self.unasked.names
    }

    /// Borrow where each is that is read as markup, in source order: a warning
    /// names each text in it, and none names the string.
    #[must_use]
    pub const fn markup(&self) -> &[ByteRange] {
        &self.unasked.markup
    }
}

/// The strings of one unit that nothing decides about and that are in a value
/// the unit reports: a diagnostic names the value, and none names them.
///
/// They are for what looks for a text that is a message no more.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoveredStrings {
    pub(crate) source: SourceSnapshot,
    pub(crate) covered: Covered,
}

impl CoveredStrings {
    /// Borrow the unit they are written in.
    #[must_use]
    pub const fn source(&self) -> &SourceSnapshot {
        &self.source
    }

    /// Iterate over where each of them is: those that would be asked about
    /// anywhere else, then the others, each in source order.
    pub fn strings(&self) -> impl Iterator<Item = &ByteRange> {
        self.covered.asked.iter().chain(&self.covered.others)
    }
}

/// The facts one unit established, each list in canonical occurrence order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UnitFacts {
    pub(crate) declarations: Box<[DeclarationFacts]>,
    pub(crate) references: Box<[ReferenceFacts]>,
    pub(crate) exclusions: Box<[Exclusion]>,
}

impl UnitFacts {
    /// Borrow the declarations.
    #[must_use]
    pub fn declarations(&self) -> &[DeclarationFacts] {
        &self.declarations
    }

    /// Borrow the references.
    #[must_use]
    pub fn references(&self) -> &[ReferenceFacts] {
        &self.references
    }

    /// Borrow the exclusions.
    #[must_use]
    pub fn exclusions(&self) -> &[Exclusion] {
        &self.exclusions
    }

    /// Add `references`, keeping every reference in canonical order.
    pub(crate) fn add_references(&mut self, references: Vec<ReferenceFacts>) {
        if references.is_empty() {
            return;
        }
        let mut all = std::mem::take(&mut self.references).into_vec();
        all.extend(references);
        all.sort_by(|left, right| left.occurrence().canonical_cmp(right.occurrence()));
        self.references = all.into_boxed_slice();
    }
}

#[cfg(test)]
mod tests {
    use intlify_authoring::{AuthoringContext, ByteRange, Occurrence, OccurrenceRole};

    use super::*;
    use crate::grammar::Grammar;
    use crate::test_support::{context, profile, snapshot, UNIT};

    fn record() -> UnitRecord {
        UnitRecord {
            source: snapshot(UNIT, Grammar::JsModule, b"intent('Pay')\n"),
            outcome: UnitOutcome::Checked,
            facts: UnitFacts::default(),
            forms: Box::default(),
            comments: Box::default(),
            shown: Box::default(),
            kept: Keeps::default(),
            unasked: Unasked::default(),
            covered: Covered::default(),
            diagnostics: Box::default(),
            put_off: Box::default(),
            refused: false,
            basis: context().basis().clone(),
            profile: profile(),
        }
    }

    #[test]
    fn a_record_is_read_under_its_own_basis_and_profile_only() {
        let record = record();
        let basis = context().basis().clone();
        assert!(record.read_under(&basis, &profile()));
        // Another profile, under the same basis.
        assert!(!record.read_under(&basis, &JsAuthoringProfile::new()));
        // Another basis, under the same profile.
        let other = intlify_authoring::test_context::TestContext::builder(
            crate::test_support::owner(),
            intlify_authoring::SurfaceVocabulary::new(["nav"]).unwrap(),
        )
        .authoring_profile(profile().identity().clone())
        .build()
        .unwrap();
        assert_ne!(other.basis(), &basis);
        assert!(!record.read_under(other.basis(), &profile()));
    }

    #[test]
    fn a_record_is_its_own_analysis() {
        let record = record();
        assert_eq!(record.record(), &record);
    }

    #[test]
    fn added_references_join_the_others_in_canonical_order() {
        let source = snapshot(
            UNIT,
            Grammar::JsModule,
            b"intent(a)\nintent(b)\nintent(c)\n",
        );
        let reference = |start: u64| {
            let range = ByteRange::new(start, start + 9).expect("a range");
            let occurrence = Occurrence::new(source.clone(), range, OccurrenceRole::Reference)
                .expect("an occurrence in the unit");
            ReferenceFacts::new(occurrence, Vec::new(), Vec::new())
        };
        let mut facts = UnitFacts {
            references: vec![reference(10)].into_boxed_slice(),
            ..UnitFacts::default()
        };
        facts.add_references(vec![reference(0), reference(20)]);
        let starts: Vec<u64> = facts
            .references()
            .iter()
            .map(|reference| reference.occurrence().range().start())
            .collect();
        assert_eq!(starts, [0, 10, 20]);
    }
}
