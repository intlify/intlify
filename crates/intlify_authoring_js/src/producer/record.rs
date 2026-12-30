// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! What one unit established, whatever host syntax it was read from.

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
    pub(crate) kept: Keeps,
    /// Where each string is that nothing decides about and that is not asked
    /// about.
    pub(crate) unasked: Box<[ByteRange]>,
    pub(crate) diagnostics: Box<[Diagnostic]>,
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

    /// Borrow the author's reason.
    #[must_use]
    pub const fn reason(&self) -> &str {
        &self.reason
    }
}

/// The strings of one unit that nothing decides about and that are not asked
/// about, as each reads as a name: it is in ASCII, with no space and no markup
/// in it, and no capital begins it.
///
/// A reader may see one all the same, such as `none`. They are for one who
/// checks that, and for what looks for a text that is a message no more.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnaskedStrings {
    pub(crate) source: SourceSnapshot,
    pub(crate) strings: Box<[ByteRange]>,
}

impl UnaskedStrings {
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
            kept: Keeps::default(),
            unasked: Box::default(),
            diagnostics: Box::default(),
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
