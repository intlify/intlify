// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Reporting at the host parser's spans.
//!
//! A span is the parser's claim about the source it read. One that is
//! reversed or runs past the unit is the parser failing, not the author, so it
//! stops the analysis.

use intlify_authoring::{ByteRange, Detail, Occurrence, OccurrenceRole, ReasonFamily};
use oxc_span::Span;

use crate::producer::failure::ProducerFailure;
use crate::producer::report::Reporter;

/// A reporter that takes the host parser's spans.
pub(crate) trait SpanReporter {
    /// Return the range a parser span addresses.
    fn range(&self, span: Span) -> Result<ByteRange, ProducerFailure>;

    /// Return the occurrence a span plays `role` at.
    fn occurrence(&self, span: Span, role: OccurrenceRole) -> Result<Occurrence, ProducerFailure>;

    /// Record one host diagnostic at the source a span addresses.
    fn at(
        &mut self,
        family: ReasonFamily,
        detail: Detail,
        span: Span,
    ) -> Result<(), ProducerFailure>;

    /// Record one host warning, which stops nothing, at the source a span
    /// addresses.
    fn warn(
        &mut self,
        family: ReasonFamily,
        detail: Detail,
        span: Span,
    ) -> Result<(), ProducerFailure>;
}

impl SpanReporter for Reporter {
    fn range(&self, span: Span) -> Result<ByteRange, ProducerFailure> {
        ByteRange::new(u64::from(span.start), u64::from(span.end)).map_err(|_| self.invariant())
    }

    fn occurrence(&self, span: Span, role: OccurrenceRole) -> Result<Occurrence, ProducerFailure> {
        Occurrence::new(self.source().clone(), self.range(span)?, role)
            .map_err(|_| self.invariant())
    }

    fn at(
        &mut self,
        family: ReasonFamily,
        detail: Detail,
        span: Span,
    ) -> Result<(), ProducerFailure> {
        let range = self.range(span)?;
        self.at_range(family, detail, range)
    }

    fn warn(
        &mut self,
        family: ReasonFamily,
        detail: Detail,
        span: Span,
    ) -> Result<(), ProducerFailure> {
        let range = self.range(span)?;
        self.warn_at_range(family, detail, range)
    }
}

/// Ranges of a unit, those that touch or overlap joined into one, in order.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Ranges(Vec<(u64, u64)>);

impl Ranges {
    pub(crate) fn new(mut ranges: Vec<(u64, u64)>) -> Self {
        ranges.sort_unstable();
        let mut joined: Vec<(u64, u64)> = Vec::with_capacity(ranges.len());
        for (start, end) in ranges {
            match joined.last_mut() {
                Some(last) if start <= last.1 => last.1 = last.1.max(end),
                _ => joined.push((start, end)),
            }
        }
        Self(joined)
    }

    /// Whether one of them holds the whole of `span`.
    pub(crate) fn hold(&self, span: Span) -> bool {
        let (start, end) = (u64::from(span.start), u64::from(span.end));
        let after = self.0.partition_point(|range| range.0 <= start);
        after > 0 && end <= self.0[after - 1].1
    }

    /// Whether one of them holds any of `span`.
    pub(crate) fn meet(&self, span: Span) -> bool {
        let (start, end) = (u64::from(span.start), u64::from(span.end));
        let next = self.0.partition_point(|range| range.1 <= start);
        self.0.get(next).is_some_and(|range| range.0 < end)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detail;
    use crate::grammar::Grammar;
    use crate::test_support::{snapshot, unit_name, UNIT};

    const TEXT: &str = "intent('Pay now')\n";

    fn reporter(budget: u64) -> Reporter {
        Reporter::new(snapshot(UNIT, Grammar::JsModule, TEXT.as_bytes()), budget)
    }

    fn span(start: u32, end: u32) -> Span {
        Span::new(start, end)
    }

    #[test]
    fn a_span_inside_the_unit_is_its_range_and_occurrence() {
        let reporter = reporter(1);
        assert_eq!(reporter.source().unit(), &unit_name(UNIT));
        let range = reporter.range(span(7, 16)).unwrap();
        assert_eq!((range.start(), range.end()), (7, 16));
        let occurrence = reporter
            .occurrence(span(7, 16), OccurrenceRole::IntentLiteral)
            .unwrap();
        assert_eq!(occurrence.role(), OccurrenceRole::IntentLiteral);
        assert_eq!(occurrence.range(), range);
        assert_eq!(occurrence.source(), reporter.source());
        // The whole unit, and an empty range at its end, are both inside it.
        assert!(reporter.range(span(0, 18)).is_ok());
        assert!(reporter
            .occurrence(span(18, 18), OccurrenceRole::Reference)
            .is_ok());
    }

    #[test]
    fn a_span_the_unit_cannot_hold_is_the_parser_failing() {
        let reporter = reporter(1);
        let invariant = ProducerFailure::ParserInvariant {
            unit: unit_name(UNIT),
        };
        assert_eq!(reporter.range(span(9, 7)), Err(invariant.clone()));
        assert_eq!(
            reporter.occurrence(span(9, 7), OccurrenceRole::Reference),
            Err(invariant.clone())
        );
        assert_eq!(
            reporter.occurrence(span(7, 19), OccurrenceRole::Reference),
            Err(invariant.clone()),
            "one byte past the unit"
        );
        let mut reporter = reporter;
        assert_eq!(
            reporter.at(
                ReasonFamily::AuthoringFormUnsupported,
                detail::intent_arguments(),
                span(17, 19)
            ),
            Err(invariant)
        );
        assert!(reporter.into_diagnostics().is_empty());
    }

    #[test]
    fn a_record_at_a_span_is_a_record_at_its_range() {
        let family = ReasonFamily::AuthoringSourceDynamic;
        let mut by_span = reporter(1);
        by_span
            .at(family, detail::message_dynamic(), span(7, 16))
            .unwrap();
        let mut by_range = reporter(1);
        by_range
            .at_range(
                family,
                detail::message_dynamic(),
                ByteRange::new(7, 16).unwrap(),
            )
            .unwrap();
        assert_eq!(by_span.into_diagnostics(), by_range.into_diagnostics());
    }

    #[test]
    fn ranges_that_touch_or_overlap_are_one() {
        let ranges = Ranges::new(vec![(8, 9), (0, 2), (2, 4), (3, 6), (12, 20), (13, 14)]);
        assert_eq!(ranges, Ranges(vec![(0, 6), (8, 9), (12, 20)]));
        assert_eq!(Ranges::new(Vec::new()), Ranges(Vec::new()));
    }

    #[test]
    fn a_range_holds_a_span_only_whole() {
        let ranges = Ranges::new(vec![(2, 6), (8, 10)]);
        for (start, end, held) in [
            (2, 6, true),
            (3, 5, true),
            (8, 10, true),
            (1, 3, false),
            (5, 7, false),
            (5, 9, false),
            (6, 8, false),
            (10, 11, false),
        ] {
            assert_eq!(ranges.hold(Span::new(start, end)), held, "{start}..{end}");
        }
    }

    #[test]
    fn a_range_meets_a_span_that_has_a_byte_of_it() {
        let ranges = Ranges::new(vec![(2, 6), (8, 10)]);
        for (start, end, met) in [
            (0, 2, false),
            (0, 3, true),
            (3, 5, true),
            (5, 7, true),
            (6, 8, false),
            (6, 9, true),
            (0, 20, true),
            (10, 11, false),
        ] {
            assert_eq!(ranges.meet(Span::new(start, end)), met, "{start}..{end}");
        }
    }
}
