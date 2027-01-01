// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Decoding a host literal into the text a message is read from.
//!
//! 016 reads a message from the host's cooked value: JavaScript escapes are
//! decoded before MF2 sees the text, so `intent('a\nb')` and a `mf2` template
//! spelling the same escape both hand MF2 a line feed. The parser computes
//! that value, but not where each decoded byte came from, and a diagnostic
//! inside a message has to point back into host source.
//!
//! This module decodes the literal again from its source bytes, recording an
//! [`InputSegment`] per run as it goes, and requires its text to equal the
//! parser's cooked value byte for byte. The two decoders are independent, so
//! agreement is evidence that neither misread the literal, and a disagreement
//! stops the invocation rather than choosing one of them.
//!
//! What the profile does not accept is decided here, from the source bytes:
//!
//! - a surrogate that does not pair as two adjacent `\uXXXX` escapes;
//! - an escape a tagged template keeps without a cooked value;
//! - a legacy octal escape, or `\8` or `\9`, which only sloppy code admits.
//!
//! JavaScript also pairs surrogates spelled other ways, such as
//! `\uD83D\u{DE00}`, or two escapes on either side of a line continuation. The
//! pinned parser does not, and the profile does not accept a spelling its
//! parser reads differently from the language.
//!
//! Runs split wherever a source byte stops answering for exactly one decoded
//! byte. Verbatim text is one positional run, and so is a lone carriage return
//! a template reads as a line feed, because one byte still answers for one
//! byte. An escape, a CRLF a template reads as one line feed, and a line
//! continuation are each a run of their own: several source bytes produced
//! fewer decoded ones, and no byte inside them answers for a byte of output.

use intlify_authoring::{ByteRange, Detail, InputSegment, LimitScope, ReasonFamily};
use oxc_ast::ast::{StringLiteral, TemplateElement};
use oxc_span::Span;

use crate::detail;
use crate::limits::{JsAuthoringLimits, JsLimitKind};
use crate::producer::failure::ProducerFailure;
use crate::producer::report::Reporter;
use crate::span::SpanReporter;
use crate::syntax::StaticLiteral;

/// One decoded literal and where each run of its text came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Cooked {
    /// The decoded text, equal to the parser's cooked value.
    pub(crate) text: String,
    /// Runs from decoded text to host source, covering the text exactly.
    pub(crate) input_map: Vec<InputSegment>,
}

/// A literal form the profile does not accept as message source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unsupported {
    /// A surrogate that does not pair as two adjacent `\uXXXX` escapes.
    SurrogateEscape,
    /// An escape a tagged template keeps without a cooked value.
    TemplateEscapeInvalid,
    /// A legacy octal escape, or `\8` or `\9`.
    LegacyEscape,
}

impl Unsupported {
    /// Return the detail a diagnostic about this form carries.
    pub(crate) fn detail(self) -> Detail {
        match self {
            Self::SurrogateEscape => detail::surrogate_escape(),
            Self::TemplateEscapeInvalid => detail::template_escape_invalid(),
            Self::LegacyEscape => detail::legacy_escape(),
        }
    }
}

/// Why a literal could not be decoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CookFailure {
    /// The literal uses a form the profile does not accept, at this escape.
    ///
    /// The author can fix this, so it becomes a diagnostic at the escape.
    Unsupported(Unsupported, ByteRange),
    /// Decoding needs more input segments than the invocation allows.
    Limit(JsLimitKind),
    /// This decoder and the parser read the literal differently.
    ///
    /// Neither reading can be trusted over the other, so this is operational.
    Disagreement,
}

/// Settle a decoding for a recognizer.
///
/// A form the profile does not accept becomes a diagnostic at the escape
/// responsible, and the literal yields nothing. A bound on the literal becomes
/// a diagnostic at `literal`, the source the literal would have declared, and
/// it yields nothing either. A disagreement with the parser stops the
/// analysis.
pub(crate) fn settle(
    result: Result<Cooked, CookFailure>,
    literal: Span,
    reporter: &mut Reporter,
) -> Result<Option<Cooked>, ProducerFailure> {
    match result {
        Ok(cooked) => Ok(Some(cooked)),
        Err(CookFailure::Unsupported(form, range)) => {
            reporter.at_range(ReasonFamily::AuthoringFormUnsupported, form.detail(), range)?;
            Ok(None)
        }
        Err(CookFailure::Limit(kind)) if kind.scope() == LimitScope::Declaration => {
            reporter.at(
                ReasonFamily::AuthoringResourceLimit,
                detail::limit(kind),
                literal,
            )?;
            Ok(None)
        }
        Err(CookFailure::Limit(kind)) => Err(ProducerFailure::Limit(kind)),
        Err(CookFailure::Disagreement) => Err(ProducerFailure::DecoderDisagreement {
            unit: reporter.source().unit().clone(),
        }),
    }
}

/// Which literal syntax is being decoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    String,
    Template,
}

/// Decode one string literal and check the result against the parser's.
pub(crate) fn cook_string(
    source: &str,
    literal: &StringLiteral<'_>,
    limits: &JsAuthoringLimits,
) -> Result<Cooked, CookFailure> {
    let start = literal.span.start as usize;
    let end = literal.span.end as usize;
    let token = source
        .get(start..end)
        .ok_or(CookFailure::Disagreement)?
        .as_bytes();
    // The span has to be the whole quoted token for its interior to be the
    // literal's content.
    let quoted =
        token.len() >= 2 && matches!(token[0], b'\'' | b'"') && token[token.len() - 1] == token[0];
    if !quoted {
        return Err(CookFailure::Disagreement);
    }
    let cooked = decode(
        source,
        start + 1,
        end - 1,
        Kind::String,
        limits.input_segments,
    )?;
    if literal.lone_surrogates || literal.value.as_str() != cooked.text {
        return Err(CookFailure::Disagreement);
    }
    Ok(cooked)
}

/// Decode one template element and check the result against the parser's.
///
/// An element's span is its content alone, without the backtick or the
/// substitution delimiters around it.
pub(crate) fn cook_template(
    source: &str,
    element: &TemplateElement<'_>,
    limits: &JsAuthoringLimits,
) -> Result<Cooked, CookFailure> {
    let start = element.span.start as usize;
    let end = element.span.end as usize;
    source.get(start..end).ok_or(CookFailure::Disagreement)?;
    let parsed = element.value.cooked.as_deref();
    match decode(source, start, end, Kind::Template, limits.input_segments) {
        Ok(cooked) => {
            if element.lone_surrogates || parsed != Some(cooked.text.as_str()) {
                return Err(CookFailure::Disagreement);
            }
            Ok(cooked)
        }
        // Only a tagged template keeps an escape like this, and the parser
        // then gives it no cooked value. An untagged one never parses.
        Err(failure @ CookFailure::Unsupported(Unsupported::TemplateEscapeInvalid, _)) => {
            if parsed.is_some() {
                Err(CookFailure::Disagreement)
            } else {
                Err(failure)
            }
        }
        Err(failure) => Err(failure),
    }
}

/// Decode a static literal and check the result against the parser's.
///
/// Returns `None` for a template the parser gave no element; each recognizer
/// keeps its own answer for that.
pub(crate) fn cook_static(
    source: &str,
    literal: StaticLiteral<'_, '_>,
    limits: &JsAuthoringLimits,
) -> Option<Result<Cooked, CookFailure>> {
    match literal {
        StaticLiteral::String(literal) => Some(cook_string(source, literal, limits)),
        StaticLiteral::Template(template) => template
            .quasis
            .first()
            .map(|element| cook_template(source, element, limits)),
    }
}

/// What a program reads from the source between `start` and `end`, which is what
/// a literal of `kind` spells or a part of it; none where that cannot be read.
pub(crate) fn read_part(source: &str, (start, end): (u64, u64), kind: Kind) -> Option<String> {
    let at = |offset: u64| usize::try_from(offset).ok();
    let cooked = decode(source, at(start)?, at(end)?, kind, u64::MAX).ok()?;
    Some(cooked.text)
}

/// Decode the content between `start` and `end` into `input_segments` at most.
fn decode(
    source: &str,
    start: usize,
    end: usize,
    kind: Kind,
    input_segments: u64,
) -> Result<Cooked, CookFailure> {
    let bytes = source.as_bytes();
    let mut output = Output {
        text: String::with_capacity(end - start),
        input_map: Vec::new(),
        limit: input_segments,
        run: None,
    };
    let mut at = start;
    while at < end {
        // Everything before the next byte that can change meaning is copied as
        // it is. Both such bytes are ASCII, so the cut is a scalar boundary.
        let special = |byte: &u8| *byte == b'\\' || (kind == Kind::Template && *byte == b'\r');
        let stop = bytes[at..end]
            .iter()
            .position(special)
            .map_or(end, |offset| at + offset);
        if stop > at {
            output.verbatim(&source[at..stop], at);
            at = stop;
            continue;
        }
        at = match bytes[at] {
            b'\\' => escape(source, at, end, kind, &mut output)?,
            // Only a template stops at a carriage return, and it reads both a
            // CRLF and a lone CR as one line feed.
            _ if at + 1 < end && bytes[at + 1] == b'\n' => replace(&mut output, "\n", at, at + 2)?,
            _ => {
                // A lone carriage return still answers for exactly one byte,
                // so the positional run continues through it.
                output.verbatim("\n", at);
                at + 1
            }
        };
    }
    output.finish(start)
}

/// Decode the escape whose backslash is at `at`, returning where it ends.
fn escape(
    source: &str,
    at: usize,
    end: usize,
    kind: Kind,
    output: &mut Output,
) -> Result<usize, CookFailure> {
    let bytes = source.as_bytes();
    let next = at + 1;
    // A backslash cannot end a literal's content: it would have escaped the
    // closing delimiter instead.
    if next >= end {
        return Err(CookFailure::Disagreement);
    }
    match bytes[next] {
        b'\n' => replace(output, "", at, next + 1),
        b'\r' => {
            let stop = if next + 1 < end && bytes[next + 1] == b'\n' {
                next + 2
            } else {
                next + 1
            };
            replace(output, "", at, stop)
        }
        b'b' => replace(output, "\u{8}", at, next + 1),
        b'f' => replace(output, "\u{c}", at, next + 1),
        b'n' => replace(output, "\n", at, next + 1),
        b'r' => replace(output, "\r", at, next + 1),
        b't' => replace(output, "\t", at, next + 1),
        b'v' => replace(output, "\u{b}", at, next + 1),
        b'0' if !(next + 1 < end && bytes[next + 1].is_ascii_digit()) => {
            replace(output, "\0", at, next + 1)
        }
        digit @ b'0'..=b'9' => Err(match kind {
            Kind::String => CookFailure::Unsupported(
                Unsupported::LegacyEscape,
                range(at, legacy_end(bytes, next, end))?,
            ),
            // A template has no legacy escapes; a digit escape there is one
            // it keeps without a cooked value.
            Kind::Template => CookFailure::Unsupported(
                Unsupported::TemplateEscapeInvalid,
                range(at, if digit == b'0' { next + 2 } else { next + 1 })?,
            ),
        }),
        b'x' => match (hex(bytes, next + 1, end), hex(bytes, next + 2, end)) {
            (Some(high), Some(low)) => {
                let character = char::from_u32(high * 16 + low).ok_or(CookFailure::Disagreement)?;
                replace(output, character.encode_utf8(&mut [0; 4]), at, next + 3)
            }
            (Some(_), None) => invalid(kind, at, next + 2),
            (None, _) => invalid(kind, at, next + 1),
        },
        b'u' => unicode(bytes, at, end, kind, output),
        _ => {
            let character = source[next..]
                .chars()
                .next()
                .ok_or(CookFailure::Disagreement)?;
            let stop = next + character.len_utf8();
            if stop > end {
                return Err(CookFailure::Disagreement);
            }
            if matches!(character, '\u{2028}' | '\u{2029}') {
                // A line continuation: the terminator is part of the escape.
                replace(output, "", at, stop)
            } else {
                replace(output, character.encode_utf8(&mut [0; 4]), at, stop)
            }
        }
    }
}

/// Decode a `\u` escape whose backslash is at `at`.
fn unicode(
    bytes: &[u8],
    at: usize,
    end: usize,
    kind: Kind,
    output: &mut Output,
) -> Result<usize, CookFailure> {
    let marker = at + 1;
    if marker + 1 < end && bytes[marker + 1] == b'{' {
        let first = marker + 2;
        let mut stop = first;
        let mut value = 0_u32;
        while let Some(digit) = hex(bytes, stop, end) {
            value = value.saturating_mul(16).saturating_add(digit);
            stop += 1;
        }
        if stop == first {
            return invalid(kind, at, first);
        }
        if value > 0x0010_FFFF || stop >= end || bytes[stop] != b'}' {
            return invalid(kind, at, stop);
        }
        let close = stop + 1;
        if (0xD800..=0xDFFF).contains(&value) {
            return Err(CookFailure::Unsupported(
                Unsupported::SurrogateEscape,
                range(at, close)?,
            ));
        }
        let character = char::from_u32(value).ok_or(CookFailure::Disagreement)?;
        return replace(output, character.encode_utf8(&mut [0; 4]), at, close);
    }

    let Some(unit) = four_hex(bytes, marker + 1, end) else {
        let digits = (marker + 1..end)
            .take(4)
            .take_while(|&index| hex(bytes, index, end).is_some())
            .count();
        return invalid(kind, at, marker + 1 + digits);
    };
    let stop = marker + 5;
    match unit {
        0xD800..=0xDBFF => {
            // A high surrogate pairs only with a low one spelled as the very
            // next escape, in the same four-digit form.
            let spelled_next = stop + 1 < end && bytes[stop] == b'\\' && bytes[stop + 1] == b'u';
            let low = spelled_next
                .then(|| four_hex(bytes, stop + 2, end))
                .flatten()
                .filter(|low| (0xDC00..=0xDFFF).contains(low));
            let Some(low) = low else {
                return Err(CookFailure::Unsupported(
                    Unsupported::SurrogateEscape,
                    range(at, stop)?,
                ));
            };
            let scalar = 0x1_0000 + ((unit - 0xD800) << 10) + (low - 0xDC00);
            let character = char::from_u32(scalar).ok_or(CookFailure::Disagreement)?;
            replace(output, character.encode_utf8(&mut [0; 4]), at, stop + 6)
        }
        0xDC00..=0xDFFF => Err(CookFailure::Unsupported(
            Unsupported::SurrogateEscape,
            range(at, stop)?,
        )),
        _ => {
            let character = char::from_u32(unit).ok_or(CookFailure::Disagreement)?;
            replace(output, character.encode_utf8(&mut [0; 4]), at, stop)
        }
    }
}

/// Report an escape the language does not define.
///
/// A string literal holding one never parses, so meeting one here means this
/// decoder and the parser disagree. A tagged template keeps it, and the
/// parser gives the template no cooked value.
fn invalid(kind: Kind, at: usize, stop: usize) -> Result<usize, CookFailure> {
    match kind {
        Kind::String => Err(CookFailure::Disagreement),
        Kind::Template => Err(CookFailure::Unsupported(
            Unsupported::TemplateEscapeInvalid,
            range(at, stop)?,
        )),
    }
}

/// Return where a legacy octal escape ends, following Annex B's grammar.
///
/// A digit from 0 to 3 takes up to two more octal digits, one from 4 to 7
/// takes one more, and `\8`, `\9` and a `\0` before 8 or 9 are one digit.
fn legacy_end(bytes: &[u8], first: usize, end: usize) -> usize {
    let octal = |index: usize| index < end && matches!(bytes[index], b'0'..=b'7');
    let longest = match bytes[first] {
        b'0'..=b'3' => 3,
        b'4'..=b'7' => 2,
        _ => 1,
    };
    let mut stop = first + 1;
    while stop - first < longest && octal(stop) {
        stop += 1;
    }
    stop
}

fn four_hex(bytes: &[u8], first: usize, end: usize) -> Option<u32> {
    (first..first + 4).try_fold(0_u32, |value, index| {
        Some(value * 16 + hex(bytes, index, end)?)
    })
}

fn hex(bytes: &[u8], index: usize, end: usize) -> Option<u32> {
    if index >= end {
        return None;
    }
    char::from(bytes[index]).to_digit(16)
}

fn range(start: usize, end: usize) -> Result<ByteRange, CookFailure> {
    ByteRange::new(start as u64, end as u64).map_err(|_| CookFailure::Disagreement)
}

fn replace(
    output: &mut Output,
    piece: &str,
    start: usize,
    end: usize,
) -> Result<usize, CookFailure> {
    output.replaced(piece, start, end)?;
    Ok(end)
}

/// Decoded text under construction, with its map.
struct Output {
    text: String,
    input_map: Vec<InputSegment>,
    limit: u64,
    /// Where the open positional run began, in decoded text and in source.
    run: Option<(usize, usize)>,
}

impl Output {
    /// Extend the open positional run, opening one if none is open.
    fn verbatim(&mut self, piece: &str, source_at: usize) {
        let (decoded, origin) = *self.run.get_or_insert((self.text.len(), source_at));
        debug_assert_eq!(
            source_at - origin,
            self.text.len() - decoded,
            "a positional run is contiguous on both sides"
        );
        self.text.push_str(piece);
    }

    /// Close the open run and record `piece` as a run of its own.
    fn replaced(&mut self, piece: &str, start: usize, end: usize) -> Result<(), CookFailure> {
        self.close()?;
        // Equal lengths would be read as a positional claim, which a
        // replacement never makes. No escape can produce one: the backslash
        // alone makes the source side longer.
        debug_assert_ne!(
            piece.len(),
            end - start,
            "a replacement never looks positional"
        );
        let decoded = self.text.len();
        self.text.push_str(piece);
        self.segment(decoded, self.text.len(), start, end)
    }

    fn close(&mut self) -> Result<(), CookFailure> {
        if let Some((decoded, origin)) = self.run.take() {
            let length = self.text.len() - decoded;
            self.segment(decoded, self.text.len(), origin, origin + length)?;
        }
        Ok(())
    }

    fn segment(
        &mut self,
        decoded_start: usize,
        decoded_end: usize,
        source_start: usize,
        source_end: usize,
    ) -> Result<(), CookFailure> {
        if self.input_map.len() as u64 >= self.limit {
            return Err(CookFailure::Limit(JsLimitKind::InputSegments));
        }
        self.input_map.push(InputSegment::new(
            range(decoded_start, decoded_end)?,
            range(source_start, source_end)?,
        ));
        Ok(())
    }

    fn finish(mut self, start: usize) -> Result<Cooked, CookFailure> {
        self.close()?;
        // An empty literal still has to say where its text came from, and a
        // present map has to describe the text even when the text is empty.
        if self.input_map.is_empty() {
            self.segment(0, 0, start, start)?;
        }
        Ok(Cooked {
            text: self.text,
            input_map: self.input_map,
        })
    }
}

#[cfg(test)]
mod tests {
    use intlify_authoring::{
        validate_input_map, AuthoringFailure, AuthoringLimitKind, ByteRange, InputSegment,
        IntegrityDigest, Location, Occurrence, OccurrenceRole, OwnerIdentity, OwnerKind,
        SourceSnapshot, VersionedIdentity,
    };
    use intlify_shared_json::encoding::digest_bytes;
    use oxc_allocator::Allocator;
    use oxc_ast::ast::{StringLiteral, TemplateElement};
    use oxc_ast_visit::Visit;
    use oxc_parser::Parser;
    use serde::Deserialize;

    use super::*;
    use crate::grammar::Grammar;
    use crate::limits::tests::generous;
    use crate::syntax::static_literal;
    use crate::test_support::{reporter, snapshot, unit_name, UNIT};

    /// One literal found in a source, and what cooking it gave.
    #[derive(Debug)]
    struct Found {
        span: (u32, u32),
        result: Result<Cooked, CookFailure>,
        parser_lone_surrogates: bool,
    }

    struct Collector<'s> {
        source: &'s str,
        limits: &'s JsAuthoringLimits,
        found: Vec<Found>,
    }

    impl<'a> Visit<'a> for Collector<'_> {
        fn visit_string_literal(&mut self, literal: &StringLiteral<'a>) {
            self.found.push(Found {
                span: (literal.span.start, literal.span.end),
                result: cook_string(self.source, literal, self.limits),
                parser_lone_surrogates: literal.lone_surrogates,
            });
        }

        fn visit_template_element(&mut self, element: &TemplateElement<'a>) {
            self.found.push(Found {
                span: (element.span.start, element.span.end),
                result: cook_template(self.source, element, self.limits),
                parser_lone_surrogates: element.lone_surrogates,
            });
        }
    }

    /// Cook every string literal and template element in `source`, in order.
    fn cook_all(source: &str, grammar: Grammar, limits: &JsAuthoringLimits) -> Vec<Found> {
        let allocator = Allocator::default();
        let parsed = Parser::new(&allocator, source, grammar.source_type()).parse();
        assert!(
            parsed.diagnostics.is_empty() && !parsed.panicked,
            "{source:?} parses under {grammar:?}"
        );
        let mut collector = Collector {
            source,
            limits,
            found: Vec::new(),
        };
        collector.visit_program(&parsed.program);
        collector.found.sort_by_key(|found| found.span);
        collector.found
    }

    /// Cook the only literal in `source`, which is read as a module.
    fn cook_one(source: &str) -> Result<Cooked, CookFailure> {
        cook_one_as(source, Grammar::JsModule)
    }

    fn cook_one_as(source: &str, grammar: Grammar) -> Result<Cooked, CookFailure> {
        let mut found = cook_all(source, grammar, &generous());
        let literal = found.pop().expect("one literal");
        assert!(found.is_empty(), "{source:?} holds exactly one literal");
        literal.result
    }

    fn runs(segments: &[(u64, u64, u64, u64)]) -> Vec<InputSegment> {
        segments
            .iter()
            .map(|&(decoded_start, decoded_end, source_start, source_end)| {
                InputSegment::new(
                    ByteRange::new(decoded_start, decoded_end).unwrap(),
                    ByteRange::new(source_start, source_end).unwrap(),
                )
            })
            .collect()
    }

    #[expect(
        clippy::unnecessary_wraps,
        reason = "it builds what a successful cook returns"
    )]
    fn cooked(text: &str, segments: &[(u64, u64, u64, u64)]) -> Result<Cooked, CookFailure> {
        Ok(Cooked {
            text: text.to_owned(),
            input_map: runs(segments),
        })
    }

    fn unsupported(form: Unsupported, start: u64, end: u64) -> Result<Cooked, CookFailure> {
        Err(CookFailure::Unsupported(
            form,
            ByteRange::new(start, end).unwrap(),
        ))
    }

    /// Check that a map is one `intlify_authoring` accepts for the literal.
    ///
    /// The shared crate is the map's consumer, so its own check is the one that
    /// decides whether the decoder produced something usable.
    fn assert_accepted(source: &str, span: (u32, u32), cooked: &Cooked) {
        let snapshot = SourceSnapshot::new(
            OwnerIdentity::new(OwnerKind::Application, "storefront").unwrap(),
            "checkout",
            "1",
            Grammar::JsModule.identity(),
            source.len() as u64,
            IntegrityDigest::from_hash(digest_bytes(source.as_bytes())).as_str(),
        )
        .unwrap();
        let occurrence = Occurrence::new(
            snapshot,
            ByteRange::new(u64::from(span.0), u64::from(span.1)).unwrap(),
            OccurrenceRole::IntentLiteral,
        )
        .unwrap();
        assert_eq!(
            validate_input_map(&cooked.input_map, &cooked.text, &occurrence),
            Ok(()),
            "the map for {span:?} in {source:?} describes its text"
        );
    }

    #[test]
    fn verbatim_text_is_one_positional_run() {
        assert_eq!(
            cook_one("f('Pay now')"),
            cooked("Pay now", &[(0, 7, 3, 10)])
        );
        assert_eq!(
            cook_one("f('日本語')"),
            cooked("日本語", &[(0, 9, 3, 12)]),
            "multi-byte text is still one byte for one byte"
        );
    }

    #[test]
    fn each_escape_is_a_run_of_its_own() {
        assert_eq!(
            cook_one("f('Hi\\tthere')"),
            cooked("Hi\tthere", &[(0, 2, 3, 5), (2, 3, 5, 7), (3, 8, 7, 12)])
        );
        // Every single-character escape, with the three that name themselves.
        let expected: Vec<(u64, u64, u64, u64)> =
            (0..10).map(|i| (i, i + 1, 3 + 2 * i, 5 + 2 * i)).collect();
        assert_eq!(
            cook_one(r#"f('\b\f\n\r\t\v\0\'\"\\')"#),
            cooked("\u{8}\u{c}\n\r\t\u{b}\0'\"\\", &expected)
        );
    }

    #[test]
    fn numeric_escapes_answer_for_their_whole_spelling() {
        assert_eq!(
            cook_one(r"f('\x41\u00e9')"),
            cooked("Aé", &[(0, 1, 3, 7), (1, 3, 7, 13)])
        );
        assert_eq!(cook_one(r"f('\u{1F600}')"), cooked("😀", &[(0, 4, 3, 12)]));
        assert_eq!(
            cook_one(r"f('\u{0000041}')"),
            cooked("A", &[(0, 1, 3, 14)]),
            "leading zeros are part of the escape"
        );
        assert_eq!(
            cook_one(r"f('\uD83D\uDE00')"),
            cooked("😀", &[(0, 4, 3, 15)]),
            "a pair is one scalar, answering for both escapes"
        );
    }

    #[test]
    fn an_escaped_ordinary_character_is_that_character() {
        assert_eq!(
            cook_one(r"f('\a\é')"),
            cooked("aé", &[(0, 1, 3, 5), (1, 3, 5, 8)])
        );
    }

    #[test]
    fn a_line_continuation_decodes_to_nothing_but_keeps_its_source() {
        assert_eq!(
            cook_one("f('a\\\nb')"),
            cooked("ab", &[(0, 1, 3, 4), (1, 1, 4, 6), (1, 2, 6, 7)])
        );
        assert_eq!(
            cook_one("f('a\\\r\nb')"),
            cooked("ab", &[(0, 1, 3, 4), (1, 1, 4, 7), (1, 2, 7, 8)])
        );
        assert_eq!(
            cook_one("f('a\\\rb')"),
            cooked("ab", &[(0, 1, 3, 4), (1, 1, 4, 6), (1, 2, 6, 7)])
        );
        assert_eq!(
            cook_one("f('a\\\u{2028}b')"),
            cooked("ab", &[(0, 1, 3, 4), (1, 1, 4, 8), (1, 2, 8, 9)]),
            "a line separator is a three-byte terminator"
        );
        assert_eq!(
            cook_one("f('\\\n')"),
            cooked("", &[(0, 0, 3, 5)]),
            "a literal holding only a continuation still maps its one run"
        );
    }

    #[test]
    fn a_template_reads_every_line_ending_as_a_line_feed() {
        assert_eq!(
            cook_one("f(`a\r\nb`)"),
            cooked("a\nb", &[(0, 1, 3, 4), (1, 2, 4, 6), (2, 3, 6, 7)]),
            "CRLF is two source bytes for one decoded byte"
        );
        assert_eq!(
            cook_one("f(`a\rb`)"),
            cooked("a\nb", &[(0, 3, 3, 6)]),
            "a lone CR still answers for one byte, so the run goes on"
        );
        assert_eq!(cook_one("f(`a\nb`)"), cooked("a\nb", &[(0, 3, 3, 6)]));
        assert_eq!(
            cook_one("f(`\r\r\n\n`)"),
            cooked("\n\n\n", &[(0, 1, 3, 4), (1, 2, 4, 6), (2, 3, 6, 7)]),
            "a CR before a CRLF is a lone CR"
        );
        assert_eq!(
            cook_one(r"f(`a\r\nb`)"),
            cooked(
                "a\r\nb",
                &[(0, 1, 3, 4), (1, 2, 4, 6), (2, 3, 6, 8), (3, 4, 8, 9)]
            ),
            "escaped line endings are not normalized"
        );
        assert_eq!(
            cook_one("f(`a\\\r\nb`)"),
            cooked("ab", &[(0, 1, 3, 4), (1, 1, 4, 7), (1, 2, 7, 8)])
        );
        assert_eq!(
            cook_one("f(`a\u{2028}b`)"),
            cooked("a\u{2028}b", &[(0, 5, 3, 8)]),
            "a line separator is not a line ending a template rewrites"
        );
    }

    #[test]
    fn template_delimiters_escape_to_themselves() {
        assert_eq!(
            cook_one(r"f(`\`\$`)"),
            cooked("`$", &[(0, 1, 3, 5), (1, 2, 5, 7)])
        );
    }

    #[test]
    fn each_template_element_is_decoded_on_its_own() {
        let found = cook_all("f(`a${x}b`)", Grammar::JsModule, &generous());
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].result, cooked("a", &[(0, 1, 3, 4)]));
        assert_eq!(found[1].result, cooked("b", &[(0, 1, 8, 9)]));
    }

    /// Decode the expression `text` as the static literal it is.
    fn cook_expression(text: &str) -> Option<Result<Cooked, CookFailure>> {
        let allocator = Allocator::default();
        let expression = Parser::new(&allocator, text, Grammar::JsModule.source_type())
            .parse_expression()
            .unwrap_or_else(|errors| panic!("{text:?} is an expression: {errors:?}"));
        let literal = static_literal(&expression).expect("a static literal");
        cook_static(text, literal, &generous())
    }

    #[test]
    fn a_static_string_is_decoded_as_a_string() {
        assert_eq!(
            cook_expression("'Hi\\tthere'"),
            Some(cooked(
                "Hi\tthere",
                &[(0, 2, 1, 3), (2, 3, 3, 5), (3, 8, 5, 10)]
            ))
        );
        assert_eq!(
            cook_expression(r"('\uD800')"),
            Some(unsupported(Unsupported::SurrogateEscape, 2, 8))
        );
    }

    #[test]
    fn a_static_template_is_decoded_as_its_element() {
        // The element starts after the backtick, as a string's content starts
        // after its quote.
        assert_eq!(
            cook_expression("`Hi\\tthere`"),
            Some(cooked(
                "Hi\tthere",
                &[(0, 2, 1, 3), (2, 3, 3, 5), (3, 8, 5, 10)]
            ))
        );
        assert_eq!(
            cook_expression("`a\r\nb`"),
            Some(cooked("a\nb", &[(0, 1, 1, 2), (1, 2, 2, 4), (2, 3, 4, 5)]))
        );
    }

    #[test]
    fn an_empty_literal_still_says_where_its_text_came_from() {
        assert_eq!(cook_one("f('')"), cooked("", &[(0, 0, 3, 3)]));
        assert_eq!(cook_one("f(``)"), cooked("", &[(0, 0, 3, 3)]));
    }

    #[test]
    fn a_surrogate_is_accepted_only_as_two_adjacent_four_digit_escapes() {
        for (source, start, end) in [
            (r"f('\uD800')", 3, 9),
            (r"f('\uDC00')", 3, 9),
            (r"f('x\uD83Dy')", 4, 10),
            (r"f('\uDE00\uD83D')", 3, 9),
            (r"f('\uD83D\uD83D\uDE00')", 3, 9),
            (r"f('\u{D83D}')", 3, 11),
            (r"f(`\uDC00`)", 3, 9),
        ] {
            assert_eq!(
                cook_one(source),
                unsupported(Unsupported::SurrogateEscape, start, end),
                "{source}"
            );
        }
    }

    #[test]
    fn the_parser_does_not_pair_the_spellings_the_profile_refuses() {
        // JavaScript pairs these, and the pinned parser does not. The profile
        // refuses them for that reason, so if a parser upgrade starts pairing
        // them this fails and the refusal is reconsidered rather than kept by
        // accident.
        for source in [
            r"f('\uD83D\u{DE00}')",
            r"f('\u{D83D}\uDE00')",
            "f('\\uD83D\\\n\\uDE00')",
        ] {
            let found = cook_all(source, Grammar::JsModule, &generous());
            assert_eq!(found.len(), 1);
            assert!(found[0].parser_lone_surrogates, "{source}");
            assert!(
                matches!(
                    found[0].result,
                    Err(CookFailure::Unsupported(Unsupported::SurrogateEscape, _))
                ),
                "{source}"
            );
        }
    }

    #[test]
    fn legacy_escapes_are_refused_where_sloppy_code_admits_them() {
        for (source, start, end) in [
            (r"f('\101')", 3, 7),
            (r"f('\12x')", 3, 6),
            (r"f('\1')", 3, 5),
            (r"f('\47')", 3, 6),
            (r"f('\400')", 3, 6),
            (r"f('\08')", 3, 5),
            (r"f('\8')", 3, 5),
            (r"f('\9')", 3, 5),
        ] {
            assert_eq!(
                cook_one_as(source, Grammar::JsScript),
                unsupported(Unsupported::LegacyEscape, start, end),
                "{source}"
            );
        }
        assert_eq!(
            cook_one_as(r"f('a\0b')", Grammar::JsScript),
            cooked("a\0b", &[(0, 1, 3, 4), (1, 2, 4, 6), (2, 3, 6, 7)]),
            "a null escape before a non-digit is not legacy"
        );
    }

    #[test]
    fn a_tagged_template_keeps_invalid_escapes_and_they_are_refused() {
        for (source, start, end) in [
            (r"t`\u{`", 2, 5),
            (r"t`\u{41`", 2, 7),
            (r"t`\u{110000}`", 2, 11),
            (r"t`\u12`", 2, 6),
            (r"t`\ux`", 2, 4),
            (r"t`\x4`", 2, 5),
            (r"t`\xg`", 2, 4),
            (r"t`\01`", 2, 5),
            (r"t`\1`", 2, 4),
        ] {
            assert_eq!(
                cook_one(source),
                unsupported(Unsupported::TemplateEscapeInvalid, start, end),
                "{source}"
            );
        }
    }

    #[test]
    fn the_first_refused_form_in_source_order_is_the_one_reported() {
        assert_eq!(
            cook_one_as(r"f('\101\uD800')", Grammar::JsScript),
            unsupported(Unsupported::LegacyEscape, 3, 7)
        );
    }

    #[test]
    fn input_segments_are_bounded_exactly() {
        // `a`, the escape, and `b` are three runs.
        let mut limits = generous();
        limits.input_segments = 3;
        let at_limit = cook_all("f('a\\nb')", Grammar::JsModule, &limits);
        assert!(at_limit[0].result.is_ok());
        limits.input_segments = 2;
        let over = cook_all("f('a\\nb')", Grammar::JsModule, &limits);
        assert_eq!(
            over[0].result,
            Err(CookFailure::Limit(JsLimitKind::InputSegments))
        );
        // The empty literal's one run counts too.
        limits.input_segments = 1;
        assert!(cook_all("f('')", Grammar::JsModule, &limits)[0]
            .result
            .is_ok());
    }

    /// Copies of every literal node, so a test can alter what the parser said.
    struct Nodes<'a> {
        strings: Vec<StringLiteral<'a>>,
        elements: Vec<TemplateElement<'a>>,
    }

    impl<'a> Visit<'a> for Nodes<'a> {
        fn visit_string_literal(&mut self, literal: &StringLiteral<'a>) {
            self.strings.push(literal.clone());
        }

        fn visit_template_element(&mut self, element: &TemplateElement<'a>) {
            self.elements.push(element.clone());
        }
    }

    #[test]
    fn a_disagreement_with_the_parser_stops_instead_of_choosing() {
        let allocator = Allocator::default();
        let source = "f('Pay now'); t`Pay now`; t`\\u{`";
        let parsed = Parser::new(&allocator, source, Grammar::JsModule.source_type()).parse();
        assert!(parsed.diagnostics.is_empty());

        let mut nodes = Nodes {
            strings: Vec::new(),
            elements: Vec::new(),
        };
        nodes.visit_program(&parsed.program);
        let limits = generous();
        let literal = &nodes.strings[0];
        assert!(cook_string(source, literal, &limits).is_ok());

        let mut tampered = literal.clone();
        tampered.value = "Pay later".into();
        assert_eq!(
            cook_string(source, &tampered, &limits),
            Err(CookFailure::Disagreement),
            "a different cooked value"
        );
        let mut tampered = literal.clone();
        tampered.lone_surrogates = true;
        assert_eq!(
            cook_string(source, &tampered, &limits),
            Err(CookFailure::Disagreement),
            "a lone surrogate the decoder did not find"
        );
        let mut tampered = literal.clone();
        tampered.span.start += 1;
        assert_eq!(
            cook_string(source, &tampered, &limits),
            Err(CookFailure::Disagreement),
            "a span that is not a whole quoted token"
        );
        // The same span over bytes a string cannot hold: a conforming parser
        // never accepts `\xg`, so meeting one is a disagreement, not a form.
        assert_eq!(
            cook_string("f('\\xg now')", literal, &limits),
            Err(CookFailure::Disagreement)
        );

        let element = &nodes.elements[0];
        assert!(cook_template(source, element, &limits).is_ok());
        let mut tampered = element.clone();
        tampered.value.cooked = None;
        assert_eq!(
            cook_template(source, &tampered, &limits),
            Err(CookFailure::Disagreement),
            "no cooked value for text the decoder could read"
        );
        let invalid = &nodes.elements[1];
        assert!(matches!(
            cook_template(source, invalid, &limits),
            Err(CookFailure::Unsupported(
                Unsupported::TemplateEscapeInvalid,
                _
            ))
        ));
        let mut tampered = invalid.clone();
        tampered.value.cooked = Some("u{".into());
        assert_eq!(
            cook_template(source, &tampered, &limits),
            Err(CookFailure::Disagreement),
            "a cooked value for an escape the language does not define"
        );
    }

    #[test]
    fn every_decoded_map_is_one_the_shared_crate_accepts() {
        for source in [
            "f('Pay now')",
            "f('a\\\r\nb')",
            "f(`\r\r\n\n`)",
            r"f('\x41\u00e9\uD83D\uDE00\u{1F600}')",
            "f('')",
            "f('\\\n')",
            "f(`a${x}b`)",
            "mf2`one\r\ntwo\rthree\nfour`",
        ] {
            for found in cook_all(source, Grammar::JsModule, &generous()) {
                let cooked = found.result.expect("a decodable literal");
                assert_accepted(source, found.span, &cooked);
            }
        }
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct Manifest {
        #[allow(dead_code)]
        note: String,
        cases: Vec<Case>,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct Case {
        id: String,
        file: String,
        grammar: String,
        byte_length: u64,
        utf8_digest: String,
        literals: Vec<Expected>,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct Expected {
        span: (u32, u32),
        text: Option<String>,
        input_map: Option<Vec<(u64, u64, u64, u64)>>,
        unsupported: Option<String>,
        at: Option<(u64, u64)>,
    }

    #[test]
    fn extraction_fixtures_decode_to_their_hand_derived_text_and_map() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/phase2");
        let manifest: Manifest = serde_json::from_str(
            &std::fs::read_to_string(root.join("extraction.json")).expect("the manifest"),
        )
        .expect("a well-formed manifest");
        assert!(!manifest.cases.is_empty());

        for case in manifest.cases {
            let bytes = std::fs::read(root.join(&case.file)).expect("the fixture file");
            let grammar =
                Grammar::from_identity(&VersionedIdentity::new(&case.grammar, "0").unwrap())
                    .expect("a registered grammar");
            // A rewritten line ending or byte order mark changes the digest, so
            // the case fails here instead of passing against other bytes.
            let snapshot = SourceSnapshot::new(
                OwnerIdentity::new(OwnerKind::Application, "storefront").unwrap(),
                &case.id,
                "1",
                grammar.identity(),
                case.byte_length,
                &case.utf8_digest,
            )
            .unwrap();
            let source = snapshot.verify(&bytes).unwrap_or_else(|mismatch| {
                panic!(
                    "{}: the file is not the declared bytes ({mismatch:?})",
                    case.id
                )
            });

            let found = cook_all(source, grammar, &generous());
            assert_eq!(
                found.len(),
                case.literals.len(),
                "{}: every literal is listed",
                case.id
            );
            for (found, expected) in found.iter().zip(&case.literals) {
                assert_eq!(found.span, expected.span, "{}: literals in order", case.id);
                let want = match (
                    &expected.text,
                    &expected.input_map,
                    &expected.unsupported,
                    expected.at,
                ) {
                    (Some(text), Some(map), None, None) => cooked(text, map),
                    (None, None, Some(form), Some((start, end))) => {
                        let form = [
                            Unsupported::SurrogateEscape,
                            Unsupported::TemplateEscapeInvalid,
                            Unsupported::LegacyEscape,
                        ]
                        .into_iter()
                        .find(|candidate| candidate.detail().as_str() == form)
                        .expect("a known form");
                        unsupported(form, start, end)
                    }
                    _ => panic!("{}: a literal is either decoded or refused", case.id),
                };
                assert_eq!(
                    found.result, want,
                    "{}: literal at {:?}",
                    case.id, found.span
                );
                if let Ok(cooked) = &found.result {
                    assert_accepted(source, found.span, cooked);
                }
            }
        }
    }

    #[test]
    fn each_refused_form_names_its_own_detail() {
        assert_eq!(
            Unsupported::SurrogateEscape.detail().as_str(),
            "surrogate-escape"
        );
        assert_eq!(
            Unsupported::TemplateEscapeInvalid.detail().as_str(),
            "template-escape-invalid"
        );
        assert_eq!(Unsupported::LegacyEscape.detail().as_str(), "legacy-escape");
    }

    /// A reporter for a unit holding `intent('Pay now')`.
    fn settling() -> (Reporter, Cooked) {
        let text = "intent('Pay now')\n";
        let reporter = reporter(text);
        let cooked = cook_one(text).expect("a decoded literal");
        (reporter, cooked)
    }

    /// The span of `'Pay now'` in the unit `settling` reports for.
    const LITERAL: oxc_span::Span = oxc_span::Span::new(7, 16);

    #[test]
    fn settling_a_decoded_literal_hands_it_over_and_reports_nothing() {
        let (mut reporter, cooked) = settling();
        assert_eq!(
            settle(Ok(cooked.clone()), LITERAL, &mut reporter),
            Ok(Some(cooked))
        );
        assert!(reporter.into_diagnostics().is_empty());
    }

    #[test]
    fn settling_a_refused_form_reports_it_at_the_escape_and_yields_nothing() {
        let (mut reporter, _) = settling();
        let escape = ByteRange::new(8, 14).unwrap();
        assert_eq!(
            settle(
                Err(CookFailure::Unsupported(
                    Unsupported::SurrogateEscape,
                    escape
                )),
                LITERAL,
                &mut reporter
            ),
            Ok(None)
        );
        let diagnostics = reporter.into_diagnostics();
        let [record] = &*diagnostics else {
            panic!("one record: {diagnostics:?}");
        };
        assert_eq!(record.origin().code(), "authoring-form-unsupported");
        assert_eq!(
            record.detail().map(Detail::as_str),
            Some("surrogate-escape")
        );
        let Location::Region(region) = record.location() else {
            panic!("the record points into the unit");
        };
        assert_eq!(region.range(), escape);
    }

    #[test]
    fn settling_a_literal_past_its_bound_reports_it_at_the_literal_and_yields_nothing() {
        let (mut reporter, _) = settling();
        assert_eq!(
            settle(
                Err(CookFailure::Limit(JsLimitKind::InputSegments)),
                LITERAL,
                &mut reporter
            ),
            Ok(None)
        );
        let diagnostics = reporter.into_diagnostics();
        let [record] = &*diagnostics else {
            panic!("one record: {diagnostics:?}");
        };
        // The bound belongs to this literal alone, so it blocks the declaration
        // the literal would have made and names the bound.
        assert_eq!(record.origin().code(), "authoring-resource-limit");
        assert_eq!(record.detail().map(Detail::as_str), Some("input-segments"));
        let Location::Region(region) = record.location() else {
            panic!("the record points into the unit");
        };
        assert_eq!((region.range().start(), region.range().end()), (7, 16));
    }

    #[test]
    fn settling_a_disagreement_stops_the_analysis_and_reports_nothing() {
        let (mut reporter, _) = settling();
        assert_eq!(
            settle(Err(CookFailure::Disagreement), LITERAL, &mut reporter),
            Err(ProducerFailure::DecoderDisagreement {
                unit: unit_name(UNIT)
            })
        );
        // This is not the author's to fix, so it is not reported to them.
        assert!(reporter.into_diagnostics().is_empty());
    }

    #[test]
    fn settling_a_refused_form_with_no_room_left_stops_the_analysis() {
        let text = "intent('Pay now')\n";
        let mut reporter = Reporter::new(snapshot(UNIT, Grammar::JsModule, text.as_bytes()), 0);
        assert_eq!(
            settle(
                Err(CookFailure::Unsupported(
                    Unsupported::LegacyEscape,
                    ByteRange::new(8, 10).unwrap()
                )),
                LITERAL,
                &mut reporter
            ),
            Err(ProducerFailure::Authoring(AuthoringFailure::Limit(
                AuthoringLimitKind::Diagnostics
            )))
        );
    }
}
