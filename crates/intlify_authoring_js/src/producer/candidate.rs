// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! What the recognizers found in one unit, before any of it reaches
//! `intlify_authoring`.

use intlify_authoring::{Exclusion, InputSegment, Occurrence, ParameterBinding};

use super::annotation::Annotation;

/// What a declaration's text is written in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Source {
    /// MF2, as `intent()` sources and `mf2` tags are.
    Authored,
    /// Displayed text, as a literal assigned to a proven sink is. Its braces
    /// are characters, and it carries the usage of the sink that displays it.
    Displayed { usage: &'static str },
}

/// One declaration found in the unit, ready for the shared crate.
#[derive(Debug)]
pub(crate) struct Declared {
    pub(crate) occurrence: Occurrence,
    pub(crate) source: Source,
    pub(crate) text: String,
    pub(crate) input_map: Vec<InputSegment>,
    /// What the declaration's own use site supplied, when it is used where it
    /// is declared and that use site could be read.
    pub(crate) parameters: Option<Vec<ParameterBinding>>,
    /// What an `@intlify` annotation says about it, once annotations are read.
    pub(crate) annotation: Annotation,
}

/// A declaration a use names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Target {
    /// A declaration of the use's own unit, by index.
    Local(usize),
    /// A declaration another unit exports, by its occurrence there.
    Imported(Occurrence),
}

/// One use site found in the unit.
#[derive(Debug)]
pub(crate) struct Used {
    pub(crate) occurrence: Occurrence,
    /// The declarations it may use: one, or each alternative a condition
    /// chooses among.
    pub(crate) declarations: Vec<Target>,
    /// Whether the declaration is shared, so this use site's parameters are
    /// compared on their own rather than as the declaration's.
    pub(crate) shared: bool,
    pub(crate) parameters: Vec<ParameterBinding>,
    /// The names of the mapping a use that assembles its declarations into
    /// DOM nodes gives, or `None` for a use that formats them to text.
    pub(crate) elements: Option<Vec<String>>,
}

/// Everything recognized in one unit.
#[derive(Debug, Default)]
pub(crate) struct Recognized {
    pub(crate) declarations: Vec<Declared>,
    pub(crate) uses: Vec<Used>,
    pub(crate) exclusions: Vec<Exclusion>,
}

/// Return whether two declarations claim overlapping source.
///
/// Declarations that only touch, one ending where the next begins, do not
/// overlap.
pub(crate) fn overlapping(declarations: &[Declared]) -> bool {
    let mut ranges: Vec<_> = declarations
        .iter()
        .map(|declared| declared.occurrence.range())
        .collect();
    ranges.sort_unstable();
    ranges
        .windows(2)
        .any(|pair| pair[1].start() < pair[0].end())
}

#[cfg(test)]
mod tests {
    use intlify_authoring::{ByteRange, OccurrenceRole};

    use super::*;
    use crate::grammar::Grammar;
    use crate::test_support::{snapshot, UNIT};

    fn declared(start: u64, end: u64) -> Declared {
        Declared {
            occurrence: Occurrence::new(
                snapshot(UNIT, Grammar::JsModule, b"0123456789"),
                ByteRange::new(start, end).unwrap(),
                OccurrenceRole::IntentLiteral,
            )
            .unwrap(),
            source: Source::Authored,
            text: String::new(),
            input_map: Vec::new(),
            parameters: None,
            annotation: Annotation::Absent,
        }
    }

    #[test]
    fn declarations_overlap_when_they_share_a_byte_in_any_order() {
        assert!(!overlapping(&[]));
        assert!(!overlapping(&[declared(0, 4)]));
        // Touching is not overlapping.
        assert!(!overlapping(&[declared(0, 4), declared(4, 9)]));
        assert!(!overlapping(&[declared(4, 9), declared(0, 4)]));
        assert!(overlapping(&[declared(0, 9), declared(2, 4)]));
        assert!(overlapping(&[declared(2, 4), declared(2, 4)]));
        assert!(overlapping(&[declared(5, 9), declared(0, 6)]));
        assert!(overlapping(&[
            declared(7, 9),
            declared(0, 2),
            declared(1, 3)
        ]));
    }
}
