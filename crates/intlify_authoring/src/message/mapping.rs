// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Composing the host's own decoding map with this crate's extraction map.
//!
//! Two decodings sit between host source and the MF2 a parser sees. The host
//! decodes its own escapes to produce message text, and this crate encodes
//! displayed text as MF2. Each step records where its output bytes came from,
//! and a reader that wants to point at source needs the composition of both.
//!
//! Neither map claims more than it knows. A run whose two sides have equal
//! length asserts a positional correspondence, so it can be sliced at any
//! offset; a run whose sides differ in length asserts only that the whole
//! emitted run came from the whole source run, so it is never subdivided. That
//! distinction is what keeps composition from manufacturing byte-for-byte
//! correspondence out of two coincidental lengths.
//!
//! A host that cannot assert a positional correspondence for an equal-length
//! run must split that run into separate segments. This is the host's
//! declaration about its own decoding, not an inference made here.

use super::literal::ExtractionSegment;
use crate::diagnostic::MessageRange;
use crate::limits::{AuthoringLimitKind, AuthoringLimits};
use crate::primitives::{ByteRange, Occurrence};

/// One contiguous correspondence between decoded text and host source.
///
/// The input side is a range in the text the host handed to this crate; the
/// source side is a range in the host's own source unit.
///
/// # What a run asserts
///
/// A run whose two sides have the same length asserts a positional
/// correspondence: decoded byte `k` of this run is source byte `k` of it.
/// Composition relies on that and cuts such a run at any offset, so a host
/// that cannot assert it must split the run instead. Carriage return becoming
/// a line feed is still positional, because one byte answers for one byte; an
/// escape is not, because several source bytes produced one decoded byte.
///
/// A run whose sides differ in length asserts only that the whole decoded run
/// came from the whole source run. It is never subdivided, so an offset inside
/// it resolves to the run as a whole.
///
/// Decoded-side boundaries must fall between Unicode scalars of the supplied
/// text. A boundary inside one would be carried into the emitted map, where a
/// consumer slicing the analyzed MF2 at that offset panics;
/// [`compose_extraction_map`] refuses such a map rather than propagating it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InputSegment {
    input: ByteRange,
    source: ByteRange,
}

impl InputSegment {
    /// Retain one correspondence the host establishes.
    ///
    /// The host is asserting what its own decoding did. See
    /// [What a run asserts](Self#what-a-run-asserts) for what the two lengths
    /// mean, because equal lengths are read as a positional claim rather than
    /// as a coincidence.
    #[must_use]
    pub const fn new(input: ByteRange, source: ByteRange) -> Self {
        Self { input, source }
    }

    /// Return the covered range of decoded text.
    #[must_use]
    pub const fn input(self) -> ByteRange {
        self.input
    }

    /// Return the host source bytes this run came from.
    #[must_use]
    pub const fn source(self) -> ByteRange {
        self.source
    }

    /// Return whether this run asserts a positional correspondence.
    ///
    /// Equal lengths are the host's way of saying that decoded byte `k` of
    /// this run is source byte `k` of it. A host that means something weaker
    /// splits the run instead.
    const fn positional(self) -> bool {
        self.input.len() == self.source.len()
    }

    /// Map one offset inside this run onto host source.
    const fn at(self, offset: u64) -> u64 {
        if self.positional() {
            self.source.start() + (offset - self.input.start())
        } else {
            // A replacement has no interior positions to address, so any
            // offset inside it resolves to where the replacement begins.
            self.source.start()
        }
    }

    /// Map one decoded sub-range of this run onto host source.
    ///
    /// A positional run answers for the exact bytes asked about. A replacement
    /// answers for the whole of itself, because it has no interior: asking
    /// which source byte produced the second byte of a decoded escape has no
    /// answer finer than the escape.
    const fn span(self, low: u64, high: u64) -> ByteRange {
        if self.positional() {
            ByteRange::assume(self.at(low), self.at(high))
        } else {
            self.source
        }
    }
}

/// Why an input map cannot be composed.
///
/// Every variant but [`MappingError::Limit`] is a host-integration failure
/// rather than an authoring mistake: no edit to the analyzed source could fix
/// a map that does not describe it. A limit is different in kind, because the
/// map may describe the text exactly and still need more segments than the
/// caller allowed. That is the caller's own policy answering back, so it
/// leaves this crate as the named bound it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MappingError {
    /// The map has no segments.
    ///
    /// A present map must describe the text, including an empty one. Having no
    /// map at all is expressed by omitting it, which keeps the extraction map
    /// in decoded coordinates instead of claiming an unknown source position.
    Empty,
    /// A segment does not begin where the previous one ended.
    Discontinuous,
    /// The segments do not cover the supplied text exactly.
    Coverage,
    /// A boundary falls inside a Unicode scalar of the supplied text.
    ScalarBoundary,
    /// A source range falls outside the occurrence it claims to come from.
    SourceOutsideOccurrence,
    /// An extraction segment addresses text the input map does not describe.
    Uncovered,
    /// The composed map needs more segments than the invocation allows.
    Limit(AuthoringLimitKind),
}

/// Compose an extraction map with the host's input map.
///
/// The result addresses the same emitted MF2 bytes as `extraction`, so its
/// ordering, non-overlap, and coverage follow from that map. Only the source
/// side changes: it moves from decoded-text coordinates into the host's own
/// source unit.
///
/// A composed segment may be finer than its extraction segment. Where both
/// sides are positional, the extraction segment is split at the host's own run
/// boundaries so that a diagnostic resolves to the bytes it means rather than
/// to the whole literal.
pub fn compose_extraction_map(
    extraction: &[ExtractionSegment],
    input_map: &[InputSegment],
    text: &str,
    occurrence: &Occurrence,
    limits: &AuthoringLimits,
) -> Result<Vec<ExtractionSegment>, MappingError> {
    validate(input_map, text, occurrence)?;

    let mut composed: Vec<ExtractionSegment> = Vec::new();
    for segment in extraction {
        let decoded = segment.source();
        if decoded.is_empty() {
            let position = zero_width(input_map, decoded.start(), text.len() as u64)?;
            push(
                &mut composed,
                limits,
                segment.extracted(),
                range(position, position)?,
            )?;
            continue;
        }

        // A run that produced no decoded byte is not the origin of any byte in
        // a nonempty range, so the empties are dropped here rather than at the
        // edges of the window: one can also sit strictly inside the range,
        // between two runs that did produce bytes.
        let window = overlapping(input_map, decoded);
        let contributing = || window.iter().filter(|run| !run.input.is_empty());
        if contributing().next().is_none() {
            return Err(MappingError::Uncovered);
        }

        // An extraction segment whose two sides have equal length carries the
        // same positional assertion as a host run, so it can be cut where the
        // host's own runs change. An escape cannot: its emitted bytes have no
        // individual sources, so it stays one segment over the whole span.
        let spans = contributing().map(|run| {
            let low = run.input.start().max(decoded.start());
            let high = run.input.end().min(decoded.end());
            (low, high, run.span(low, high))
        });

        if segment.extracted().len() == decoded.len() {
            for (low, high, source) in spans {
                let extracted = range(
                    segment.extracted().start() + (low - decoded.start()),
                    segment.extracted().start() + (high - decoded.start()),
                )?;
                push(&mut composed, limits, extracted, source)?;
            }
        } else {
            // The emitted bytes have no individual sources, so the whole run
            // answers for the whole of what the decoded bytes came from. The
            // hull is taken over the mapped spans rather than over the host
            // runs themselves, so an escape inside a long verbatim run
            // resolves to the character it escaped and not to the run.
            let mut start = u64::MAX;
            let mut end = 0_u64;
            for (_, _, source) in spans {
                start = start.min(source.start());
                end = end.max(source.end());
            }
            push(
                &mut composed,
                limits,
                segment.extracted(),
                range(start, end)?,
            )?;
        }
    }
    Ok(composed)
}

/// Check that an input map describes exactly the supplied text.
///
/// A caller validates before it knows whether it will compose, because a map
/// that does not describe the text is the host's mistake either way. Leaving
/// the check inside composition would report that mistake only for the
/// declarations that happened to be otherwise clean.
pub fn validate_input_map(
    input_map: &[InputSegment],
    text: &str,
    occurrence: &Occurrence,
) -> Result<(), MappingError> {
    validate(input_map, text, occurrence)
}

/// Resolve one range inside a message into the host source it came from.
///
/// A range in emitted MF2 passes through the extraction map into the supplied
/// text and then through the host's input map; a range in the supplied text
/// needs only the second. Each step answers the way composition does: a
/// positional run for exactly the bytes asked about, a replacement for the
/// whole of itself, and an insertion point for an insertion point. The result
/// is the smallest span covering every answer, so it never claims a finer
/// correspondence than the two maps assert.
///
/// Resolving one range builds no composed map, so no bound on the composed
/// map applies to it. That is what lets a blocked declaration, which never
/// composes its map, still say where in source its message failed.
pub(crate) fn resolve_message_range(
    range: MessageRange,
    extraction: &[ExtractionSegment],
    emitted_len: u64,
    input_map: &[InputSegment],
    text_len: u64,
) -> Result<ByteRange, MappingError> {
    let supplied = match range {
        MessageRange::Supplied(range) => range,
        MessageRange::Emitted(range) => {
            // An extraction segment reads like a host run: from emitted MF2
            // back into the supplied text, positional where its two sides have
            // equal length, exactly as composition treats it.
            let runs: Vec<InputSegment> = extraction
                .iter()
                .map(|segment| InputSegment::new(segment.extracted(), segment.source()))
                .collect();
            resolve(&runs, emitted_len, range)?
        }
    };
    resolve(input_map, text_len, supplied)
}

/// Resolve one range through runs that cover `0..len` without gaps.
fn resolve(runs: &[InputSegment], len: u64, wanted: ByteRange) -> Result<ByteRange, MappingError> {
    if wanted.end() > len {
        return Err(MappingError::Uncovered);
    }
    if wanted.is_empty() {
        let position = zero_width(runs, wanted.start(), len)?;
        return range(position, position);
    }
    // As in composition, a run that produced no byte is not where any byte of
    // a nonempty range came from.
    let mut answers = overlapping(runs, wanted)
        .iter()
        .filter(|run| !run.input.is_empty())
        .map(|run| {
            let low = run.input.start().max(wanted.start());
            let high = run.input.end().min(wanted.end());
            run.span(low, high)
        });
    let first = answers.next().ok_or(MappingError::Uncovered)?;
    let (start, end) = answers.fold((first.start(), first.end()), |(start, end), span| {
        (start.min(span.start()), end.max(span.end()))
    });
    range(start, end)
}

/// Check that an input map describes exactly the supplied text.
///
/// The decoded side is checked against the text itself, not only against its
/// length. A boundary inside a Unicode scalar would be sliced by the composer
/// and would put mid-scalar offsets into the emitted map, and a consumer
/// slicing the analyzed MF2 at one of those offsets panics.
///
/// The source side cannot be checked here and is not meant to be: this crate
/// never holds the host's bytes. [`crate::SourceSnapshot::verify`] is the seam
/// where a caller that does hold them establishes that much.
fn validate(
    input_map: &[InputSegment],
    text: &str,
    occurrence: &Occurrence,
) -> Result<(), MappingError> {
    let Some(first) = input_map.first() else {
        return Err(MappingError::Empty);
    };
    if first.input.start() != 0 {
        return Err(MappingError::Coverage);
    }
    let mut covered = 0_u64;
    for segment in input_map {
        if segment.input.start() != covered {
            return Err(MappingError::Discontinuous);
        }
        if segment.input.end() > text.len() as u64 {
            return Err(MappingError::Coverage);
        }
        if !text.is_char_boundary(segment.input.start() as usize)
            || !text.is_char_boundary(segment.input.end() as usize)
        {
            return Err(MappingError::ScalarBoundary);
        }
        covered = segment.input.end();
        // The decoded text comes from inside the declaration's own syntax, so
        // a source range outside it is describing something else.
        if segment.source.start() < occurrence.range().start()
            || segment.source.end() > occurrence.range().end()
        {
            return Err(MappingError::SourceOutsideOccurrence);
        }
    }
    if covered != text.len() as u64 {
        return Err(MappingError::Coverage);
    }
    Ok(())
}

/// Return the host position for a zero-width decoded position.
///
/// A generated delimiter marks an insertion point, so it resolves to an
/// insertion point in source rather than to a span of bytes.
fn zero_width(
    input_map: &[InputSegment],
    position: u64,
    text_len: u64,
) -> Result<u64, MappingError> {
    if let Some(run) = input_map
        .iter()
        .find(|run| run.input.start() < position && position < run.input.end())
    {
        return Ok(run.at(position));
    }
    // A run that begins here is the more precise answer than one that merely
    // ends here: text the host dropped, such as a line continuation, sits
    // between them and is not part of the decoded content. Where a dropped run
    // and a content run both begin here, the same reasoning picks the content
    // run; otherwise an insertion point at the start of a message would
    // resolve to syntax the host had already discarded.
    if let Some(run) = input_map
        .iter()
        .find(|run| run.input.start() == position && !run.input.is_empty())
    {
        return Ok(run.source.start());
    }
    if let Some(run) = input_map.iter().find(|run| run.input.start() == position) {
        return Ok(run.source.start());
    }
    if position == text_len {
        return input_map
            .last()
            .map(|run| run.source.end())
            .ok_or(MappingError::Empty);
    }
    Err(MappingError::Uncovered)
}

/// Return the contiguous window of runs that overlaps `decoded`.
///
/// The window may contain runs that produced no decoded byte, including ones
/// strictly inside the range. Dropping those is the caller's job, because the
/// window has to stay a slice to be returned by reference.
fn overlapping(input_map: &[InputSegment], decoded: ByteRange) -> &[InputSegment] {
    // Both predicates are monotone across a contiguous map, because starts and
    // ends are each non-decreasing; that is what makes a binary search valid.
    let first = input_map.partition_point(|run| run.input.end() <= decoded.start());
    let rest = &input_map[first..];
    let count = rest.partition_point(|run| run.input.start() < decoded.end());
    &rest[..count]
}

fn push(
    composed: &mut Vec<ExtractionSegment>,
    limits: &AuthoringLimits,
    extracted: ByteRange,
    source: ByteRange,
) -> Result<(), MappingError> {
    if composed.len() as u64 >= limits.extraction_segments {
        return Err(MappingError::Limit(AuthoringLimitKind::ExtractionSegments));
    }
    composed.push(ExtractionSegment::new(extracted, source));
    Ok(())
}

fn range(start: u64, end: u64) -> Result<ByteRange, MappingError> {
    ByteRange::new(start, end).map_err(|_| MappingError::Uncovered)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::limits::tests::generous;
    use crate::message::literal;
    use crate::primitives::{OccurrenceRole, OwnerIdentity, OwnerKind, SourceSnapshot};
    use intlify_shared_json::token::VersionedIdentity;

    /// A declaration occupying `range` inside a 64-byte unit.
    fn occurrence(start: u64, end: u64) -> Occurrence {
        let source = SourceSnapshot::new(
            OwnerIdentity::new(OwnerKind::Application, "storefront").unwrap(),
            "checkout",
            "1",
            VersionedIdentity::literal("intlify-js-grammar", "0"),
            64,
            &format!("sha256:{}", "0".repeat(64)),
        )
        .unwrap();
        Occurrence::new(
            source,
            ByteRange::new(start, end).unwrap(),
            OccurrenceRole::UiLiteral,
        )
        .unwrap()
    }

    fn segment(input: (u64, u64), source: (u64, u64)) -> InputSegment {
        InputSegment::new(
            ByteRange::new(input.0, input.1).unwrap(),
            ByteRange::new(source.0, source.1).unwrap(),
        )
    }

    /// Encode `text` as a literal and compose the result with `input_map`.
    fn compose(
        text: &str,
        input_map: &[InputSegment],
        at: (u64, u64),
    ) -> Vec<(u64, u64, u64, u64)> {
        let mut extraction = Vec::new();
        literal::encode(text, &generous(), &mut extraction).unwrap();
        let composed = compose_extraction_map(
            &extraction,
            input_map,
            text,
            &occurrence(at.0, at.1),
            &generous(),
        )
        .unwrap();
        // Composition must not disturb the emitted side: ordered, adjacent,
        // and covering every emitted byte.
        let mut covered = 0;
        for piece in &composed {
            assert_eq!(
                piece.extracted().start(),
                covered,
                "emitted side stays whole"
            );
            covered = piece.extracted().end();
        }
        composed
            .iter()
            .map(|piece| {
                (
                    piece.extracted().start(),
                    piece.extracted().end(),
                    piece.source().start(),
                    piece.source().end(),
                )
            })
            .collect()
    }

    #[test]
    fn a_verbatim_run_slices_and_the_generated_delimiters_become_insertion_points() {
        // `'Pay now'` occupying [10, 19), its content at [11, 18).
        let composed = compose("Pay now", &[segment((0, 7), (11, 18))], (10, 19));
        assert_eq!(
            composed,
            [(0, 2, 11, 11), (2, 9, 11, 18), (9, 11, 18, 18),],
            "the delimiters mark where content begins and ends, not bytes of it"
        );
    }

    #[test]
    fn a_host_escape_keeps_its_own_span_and_splits_the_run_around_it() {
        // `'a\nb'` with content at [11, 15): `a`, `\`, `n`, `b`. The escape is
        // two source bytes producing one decoded byte, so it is not sliceable.
        let map = [
            segment((0, 1), (11, 12)),
            segment((1, 2), (12, 14)),
            segment((2, 3), (14, 15)),
        ];
        let composed = compose("a\nb", &map, (10, 16));
        assert_eq!(
            composed,
            [
                (0, 2, 11, 11),
                (2, 3, 11, 12),
                (3, 4, 12, 14),
                (4, 5, 14, 15),
                (5, 7, 15, 15),
            ],
            "one emitted run splits at the host's own boundaries"
        );
    }

    #[test]
    fn an_mf2_escape_inside_a_verbatim_run_resolves_to_the_character_it_escaped() {
        // A brace in displayed text is escaped on the way out, so two emitted
        // bytes come from one source byte. Answering with the whole literal
        // would make every diagnostic about a brace point at the whole string.
        let composed = compose("a{b", &[segment((0, 3), (11, 14))], (10, 15));
        assert_eq!(
            composed,
            [
                (0, 2, 11, 11),
                (2, 3, 11, 12),
                (3, 5, 12, 13),
                (5, 6, 13, 14),
                (6, 8, 14, 14),
            ]
        );
    }

    #[test]
    fn multibyte_text_composes_on_scalar_boundaries() {
        // Two three-byte scalars around an escaped brace.
        let text = "日{本";
        assert_eq!(text.len(), 7);
        let composed = compose(text, &[segment((0, 7), (11, 18))], (10, 19));
        assert_eq!(
            composed,
            [
                (0, 2, 11, 11),
                (2, 5, 11, 14),
                (5, 7, 14, 15),
                (7, 10, 15, 18),
                (10, 12, 18, 18),
            ]
        );
        for piece in &composed {
            assert!(text.is_char_boundary((piece.2 - 11) as usize));
            assert!(text.is_char_boundary((piece.3 - 11) as usize));
        }
    }

    #[test]
    fn a_crlf_the_host_normalized_answers_for_both_of_its_bytes() {
        // A template literal carrying CR LF hands over one line feed. The pair
        // is what produced it, and saying so is not the same as claiming the
        // line feed is the CR.
        let map = [
            segment((0, 1), (11, 12)),
            segment((1, 2), (12, 14)),
            segment((2, 3), (14, 15)),
        ];
        let composed = compose("a\nb", &map, (10, 16));
        assert_eq!(composed[2], (3, 4, 12, 14));
    }

    #[test]
    fn text_the_host_dropped_is_not_part_of_the_content_it_surrounds() {
        // A line continuation produces no decoded byte. The closing delimiter
        // marks where content ended, which is before the continuation.
        let map = [segment((0, 3), (11, 14)), segment((3, 3), (14, 16))];
        let composed = compose("abc", &map, (10, 17));
        assert_eq!(
            composed,
            [(0, 2, 11, 11), (2, 5, 11, 14), (5, 7, 14, 14)],
            "the dropped bytes are neither content nor the end of it"
        );
    }

    #[test]
    fn empty_text_still_has_a_position_in_source() {
        // Both generated delimiters mark the same insertion point, which is
        // the only honest answer for a string with no bytes.
        let composed = compose("", &[segment((0, 0), (11, 11))], (10, 12));
        assert_eq!(composed, [(0, 2, 11, 11), (2, 4, 11, 11)]);
    }

    #[test]
    fn a_declaration_ending_at_the_unit_boundary_composes() {
        // The occurrence runs to the last byte of the unit, so the closing
        // delimiter resolves to the end of the source itself.
        let composed = compose("ok", &[segment((0, 2), (62, 64))], (61, 64));
        assert_eq!(composed, [(0, 2, 62, 62), (2, 4, 62, 64), (4, 6, 64, 64)]);
    }

    #[test]
    fn authored_mf2_composes_through_its_identity_segment() {
        let source = "Hello {$name}!";
        let mut extraction = vec![literal::identity_segment(source.len() as u64).unwrap()];
        let map = [
            segment((0, 6), (11, 17)),
            segment((6, 7), (17, 19)),
            segment((7, 14), (19, 26)),
        ];
        let composed =
            compose_extraction_map(&extraction, &map, source, &occurrence(10, 27), &generous())
                .unwrap();
        extraction.clear();
        assert_eq!(
            composed.len(),
            3,
            "one identity segment splits where the host decoded"
        );
        assert_eq!(composed[0].extracted(), ByteRange::new(0, 6).unwrap());
        assert_eq!(composed[1].source(), ByteRange::new(17, 19).unwrap());
        assert_eq!(composed[2].source(), ByteRange::new(19, 26).unwrap());
    }

    #[test]
    fn dropped_text_in_the_middle_of_a_run_contributes_no_segment_of_its_own() {
        // A line continuation between two content runs produces no decoded
        // byte. Keeping it would spend a segment on a range that addresses no
        // emitted byte, and would put two segments at one extracted offset —
        // a shape nothing else in this crate produces.
        let map = [
            segment((0, 2), (11, 13)),
            segment((2, 2), (13, 15)),
            segment((2, 4), (15, 17)),
        ];
        let composed = compose("abcd", &map, (10, 18));
        assert_eq!(
            composed,
            [
                (0, 2, 11, 11),
                (2, 4, 11, 13),
                (4, 6, 15, 17),
                (6, 8, 17, 17)
            ]
        );
        assert!(
            composed.iter().all(|piece| piece.0 < piece.1),
            "no segment addresses an empty run of emitted bytes"
        );
    }

    #[test]
    fn dropped_text_before_the_content_is_not_where_the_content_begins() {
        // A line continuation immediately after the opening quote drops source
        // bytes that precede every decoded byte. The opening delimiter marks
        // where content begins, so it must skip them, exactly as the closing
        // delimiter skips a trailing continuation.
        let map = [segment((0, 0), (11, 13)), segment((0, 3), (13, 16))];
        let composed = compose("abc", &map, (10, 17));
        assert_eq!(composed, [(0, 2, 13, 13), (2, 5, 13, 16), (5, 7, 16, 16)]);
    }

    #[test]
    fn a_boundary_inside_a_scalar_is_refused_rather_than_sliced() {
        // A host escape scanner that mistracks a boundary would otherwise have
        // its error carried into the emitted map, where a consumer slicing the
        // analyzed MF2 at that offset panics.
        let text = "日";
        assert_eq!(text.len(), 3);
        let mut extraction = Vec::new();
        literal::encode(text, &generous(), &mut extraction).unwrap();
        assert_eq!(
            compose_extraction_map(
                &extraction,
                &[segment((0, 1), (11, 12)), segment((1, 3), (12, 14))],
                text,
                &occurrence(10, 15),
                &generous(),
            ),
            Err(MappingError::ScalarBoundary)
        );
        // The same text split only on its real boundary composes.
        assert!(compose_extraction_map(
            &extraction,
            &[segment((0, 3), (11, 14))],
            text,
            &occurrence(10, 15),
            &generous(),
        )
        .is_ok());
    }

    #[test]
    fn a_map_that_does_not_describe_the_text_is_refused_for_the_reason_it_fails() {
        let mut extraction = Vec::new();
        literal::encode("abc", &generous(), &mut extraction).unwrap();
        let check = |map: &[InputSegment]| {
            compose_extraction_map(&extraction, map, "abc", &occurrence(10, 16), &generous())
                .unwrap_err()
        };

        assert_eq!(
            check(&[]),
            MappingError::Empty,
            "absence is expressed by omitting the map"
        );
        assert_eq!(
            check(&[segment((0, 1), (11, 12)), segment((2, 3), (13, 14))]),
            MappingError::Discontinuous
        );
        assert_eq!(check(&[segment((0, 2), (11, 13))]), MappingError::Coverage);
        assert_eq!(check(&[segment((0, 4), (11, 15))]), MappingError::Coverage);
        assert_eq!(
            check(&[segment((1, 3), (12, 14))]),
            MappingError::Coverage,
            "a map that does not start at the first byte describes something else"
        );
        assert_eq!(
            check(&[segment((0, 3), (2, 5))]),
            MappingError::SourceOutsideOccurrence,
            "the decoded text comes from inside the declaration's own syntax"
        );
    }

    #[test]
    fn the_composed_map_is_bounded_by_the_invocation() {
        let mut extraction = Vec::new();
        literal::encode("abc", &generous(), &mut extraction).unwrap();
        let map = [
            segment((0, 1), (11, 12)),
            segment((1, 2), (12, 13)),
            segment((2, 3), (13, 14)),
        ];
        // Splitting produces more segments than either input map has, so the
        // bound has to be checked against the composed result rather than
        // against the two maps that went into it.
        assert_eq!(extraction.len(), 3);
        assert_eq!(map.len(), 3);

        let mut limits = generous();
        limits.extraction_segments = 5;
        let exact = compose_extraction_map(&extraction, &map, "abc", &occurrence(10, 15), &limits);
        assert_eq!(
            exact.map(|composed| composed.len()),
            Ok(5),
            "the exact bound is admitted"
        );

        limits.extraction_segments = 4;
        assert_eq!(
            compose_extraction_map(&extraction, &map, "abc", &occurrence(10, 15), &limits),
            Err(MappingError::Limit(AuthoringLimitKind::ExtractionSegments)),
            "one segment short of what this map needs is a refusal, not a shorter map"
        );
    }

    /// Resolve `range`, given in the supplied text, through `map`.
    fn supplied(map: &[InputSegment], text_len: u64, range: (u64, u64)) -> (u64, u64) {
        let resolved = resolve_message_range(
            MessageRange::Supplied(ByteRange::new(range.0, range.1).unwrap()),
            &[],
            0,
            map,
            text_len,
        )
        .unwrap();
        (resolved.start(), resolved.end())
    }

    #[test]
    fn one_range_resolves_through_positional_runs_to_exactly_its_bytes() {
        // `'Pay now'` with its content at [11, 18): `now` is [15, 18).
        assert_eq!(supplied(&[segment((0, 7), (11, 18))], 7, (4, 7)), (15, 18));

        // Authored MF2 is its own extraction, so a parser's range passes
        // through the identity segment unchanged before the host map.
        let identity = [literal::identity_segment(7).unwrap()];
        let resolved = resolve_message_range(
            MessageRange::Emitted(ByteRange::new(4, 7).unwrap()),
            &identity,
            7,
            &[segment((0, 7), (11, 18))],
            7,
        )
        .unwrap();
        assert_eq!((resolved.start(), resolved.end()), (15, 18));

        // Two three-byte scalars: the second is [14, 17).
        let text = "日本";
        assert_eq!(text.len(), 6);
        assert_eq!(supplied(&[segment((0, 6), (11, 17))], 6, (3, 6)), (14, 17));
    }

    #[test]
    fn one_range_touching_an_escape_answers_with_the_whole_escape() {
        // `'a\nb'` with its content at [11, 15): the escape is two source
        // bytes for one decoded byte, so it has no interior to point into.
        let map = [
            segment((0, 1), (11, 12)),
            segment((1, 2), (12, 14)),
            segment((2, 3), (14, 15)),
        ];
        assert_eq!(supplied(&map, 3, (1, 2)), (12, 14));
        assert_eq!(supplied(&map, 3, (1, 3)), (12, 15));
        assert_eq!(
            supplied(&map, 3, (0, 1)),
            (11, 12),
            "a range beside the escape does not grow into it"
        );
    }

    #[test]
    fn an_emitted_range_passes_through_the_extraction_map_before_the_host_map() {
        // Displayed `a{b` at [11, 14) is emitted as `{{a\{b}}`: the escaped
        // brace is emitted [3, 5) and came from the one source byte at 12.
        let mut extraction = Vec::new();
        literal::encode("a{b", &generous(), &mut extraction).unwrap();
        let map = [segment((0, 3), (11, 14))];
        let emitted = |start, end| {
            let resolved = resolve_message_range(
                MessageRange::Emitted(ByteRange::new(start, end).unwrap()),
                &extraction,
                8,
                &map,
                3,
            )
            .unwrap();
            (resolved.start(), resolved.end())
        };
        assert_eq!(emitted(3, 5), (12, 13));
        assert_eq!(
            emitted(0, 2),
            (11, 11),
            "a generated delimiter is where the content begins, not a byte of it"
        );
        assert_eq!(emitted(0, 8), (11, 14));
    }

    #[test]
    fn an_insertion_point_resolves_to_an_insertion_point() {
        // A line continuation after `abc` decodes to nothing. The end of the
        // text is where the content ended, before the continuation.
        let map = [segment((0, 3), (11, 14)), segment((3, 3), (14, 16))];
        assert_eq!(supplied(&map, 3, (3, 3)), (14, 14));
        assert_eq!(supplied(&map, 3, (1, 1)), (12, 12));
        // A string with no bytes still has a position.
        assert_eq!(supplied(&[segment((0, 0), (11, 11))], 0, (0, 0)), (11, 11));
    }

    #[test]
    fn a_range_the_map_does_not_describe_is_refused() {
        let map = [segment((0, 3), (11, 14))];
        let past = resolve_message_range(
            MessageRange::Supplied(ByteRange::new(2, 5).unwrap()),
            &[],
            0,
            &map,
            3,
        );
        assert_eq!(past, Err(MappingError::Uncovered));
    }
}
