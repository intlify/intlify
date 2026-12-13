// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Rewriting a source by edits that may nest but never cross.
//!
//! An edit replaces a range of the source with text and with ranges of the
//! source copied in turn, so an edit inside a copied range is written
//! inside its parent's replacement.

use std::cmp::Reverse;
use std::ops::Range;

/// What replaces a range of the module: text, and ranges of the source that
/// are copied with the sites inside them replaced in turn.
pub(super) struct Edit {
    pub(super) range: Range<usize>,
    pub(super) parts: Vec<Part>,
}

impl Edit {
    pub(super) fn removal(range: Range<usize>) -> Self {
        Self {
            range,
            parts: Vec::new(),
        }
    }
}

pub(super) enum Part {
    Text(String),
    Source(Range<usize>),
}

/// Writes edits, each nested one inside the source its parent copies.
struct Writer<'a> {
    source: &'a str,
    edits: &'a [Edit],
    written: Vec<bool>,
}

impl Writer<'_> {
    /// The edits within `range`, other than `parent`, that no other such edit
    /// contains, in source order.
    fn outermost(&self, range: &Range<usize>, parent: Option<usize>) -> Vec<usize> {
        let mut found: Vec<usize> = Vec::new();
        for (index, edit) in self.edits.iter().enumerate() {
            let within = range.start <= edit.range.start && edit.range.end <= range.end;
            let nested = found
                .last()
                .is_some_and(|&last| edit.range.start < self.edits[last].range.end);
            if within && Some(index) != parent && !nested {
                found.push(index);
            }
        }
        found
    }

    fn write(&mut self, index: usize, out: &mut String) {
        self.written[index] = true;
        let edits = self.edits;
        for part in &edits[index].parts {
            match part {
                Part::Text(text) => out.push_str(text),
                Part::Source(range) => {
                    let mut position = range.start;
                    for child in self.outermost(range, Some(index)) {
                        out.push_str(&self.source[position..edits[child].range.start]);
                        self.write(child, out);
                        position = edits[child].range.end;
                    }
                    out.push_str(&self.source[position..range.end]);
                }
            }
        }
    }
}

/// Put the edits in source order, an outer edit before the edits inside
/// it, and check that no two cross: each lies inside another or after it.
/// A crossing edit is returned by its start.
pub(super) fn check_nesting(edits: &mut [Edit]) -> Result<(), usize> {
    edits.sort_by_key(|edit| (edit.range.start, Reverse(edit.range.end)));
    let mut enclosing: Vec<usize> = Vec::new();
    for edit in edits.iter() {
        while enclosing.last().is_some_and(|&end| end <= edit.range.start) {
            enclosing.pop();
        }
        if enclosing.last().is_some_and(|&end| end < edit.range.end) {
            return Err(edit.range.start);
        }
        enclosing.push(edit.range.end);
    }
    Ok(())
}

/// `source` with every edit applied, in the order `check_nesting` leaves
/// them, and `insertion` written at `insert_at`. An edit inside text that
/// another edit replaces is never written, and is returned by its start.
pub(super) fn apply(
    source: &str,
    edits: &[Edit],
    insert_at: usize,
    insertion: &str,
) -> Result<String, usize> {
    let mut writer = Writer {
        source,
        edits,
        written: vec![false; edits.len()],
    };
    let mut out = String::with_capacity(source.len() + 256);
    let mut position = 0;
    let mut inserted = false;
    for index in writer.outermost(&(0..source.len()), None) {
        let range = edits[index].range.clone();
        if !inserted && range.start >= insert_at {
            out.push_str(&source[position..insert_at.max(position)]);
            position = position.max(insert_at);
            out.push_str(insertion);
            inserted = true;
        }
        out.push_str(&source[position..range.start]);
        writer.write(index, &mut out);
        position = range.end;
        if !inserted && position == insert_at {
            out.push_str(insertion);
            inserted = true;
        }
    }
    if !inserted {
        out.push_str(&source[position..insert_at.max(position)]);
        position = position.max(insert_at);
        out.push_str(insertion);
    }
    out.push_str(&source[position..]);
    if let Some(index) = writer.written.iter().position(|written| !written) {
        return Err(edits[index].range.start);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCE: &str = "let a = f(b, c)\n";

    fn text(range: Range<usize>, text: &str) -> Edit {
        Edit {
            range,
            parts: vec![Part::Text(text.to_owned())],
        }
    }

    #[test]
    fn without_an_edit_the_source_is_written_with_the_insertion() {
        assert_eq!(apply(SOURCE, &[], 0, "> "), Ok(format!("> {SOURCE}")));
        assert_eq!(
            apply(SOURCE, &[], SOURCE.len(), "<\n"),
            Ok(format!("{SOURCE}<\n"))
        );
    }

    #[test]
    fn an_edit_replaces_its_range_and_a_removal_drops_it() {
        let mut edits = vec![text(8..9, "g"), Edit::removal(0..4)];
        assert_eq!(check_nesting(&mut edits), Ok(()));
        assert_eq!(apply(SOURCE, &edits, 0, ""), Ok("a = g(b, c)\n".to_owned()));
    }

    #[test]
    fn an_edit_inside_a_copied_range_is_written_inside_its_parent() {
        // `f(b, c)` becomes `[b, c]`, with `c` replaced inside it.
        let mut edits = vec![
            text(13..14, "d"),
            Edit {
                range: 8..15,
                parts: vec![
                    Part::Text("[".to_owned()),
                    Part::Source(10..14),
                    Part::Text("]".to_owned()),
                ],
            },
        ];
        assert_eq!(check_nesting(&mut edits), Ok(()));
        assert_eq!(edits[0].range, 8..15, "the outer edit comes first");
        assert_eq!(
            apply(SOURCE, &edits, 0, ""),
            Ok("let a = [b, d]\n".to_owned())
        );
    }

    #[test]
    fn an_edit_that_starts_with_its_parent_comes_after_it() {
        // `f(b, c)` becomes `[g(b, c]`: the inner edit shares the start.
        let mut edits = vec![
            text(8..9, "g"),
            Edit {
                range: 8..15,
                parts: vec![
                    Part::Text("[".to_owned()),
                    Part::Source(8..14),
                    Part::Text("]".to_owned()),
                ],
            },
        ];
        assert_eq!(check_nesting(&mut edits), Ok(()));
        assert_eq!(edits[0].range, 8..15);
        assert_eq!(
            apply(SOURCE, &edits, 0, ""),
            Ok("let a = [g(b, c]\n".to_owned())
        );
    }

    #[test]
    fn edits_that_cross_are_refused_by_the_later_start() {
        let mut edits = vec![text(8..12, "x"), text(10..15, "y")];
        assert_eq!(check_nesting(&mut edits), Err(10));
        // Touching is not crossing.
        let mut edits = vec![text(8..10, "x"), text(10..15, "y")];
        assert_eq!(check_nesting(&mut edits), Ok(()));
    }

    #[test]
    fn an_edit_inside_replaced_text_is_never_written() {
        let mut edits = vec![text(8..15, "g()"), text(10..11, "z")];
        assert_eq!(check_nesting(&mut edits), Ok(()));
        assert_eq!(apply(SOURCE, &edits, 0, ""), Err(10));
    }

    #[test]
    fn the_insertion_goes_before_the_first_edit_at_or_after_it() {
        let mut edits = vec![text(8..9, "g")];
        assert_eq!(check_nesting(&mut edits), Ok(()));
        assert_eq!(
            apply(SOURCE, &edits, 4, "{ "),
            Ok("let { a = g(b, c)\n".to_owned())
        );
        // An edit starting where the insertion goes comes after it.
        let edits = [text(4..5, "b")];
        assert_eq!(
            apply(SOURCE, &edits, 4, "{ "),
            Ok("let { b = f(b, c)\n".to_owned())
        );
        // An edit ending where the insertion goes puts it right after.
        let edits = [Edit::removal(0..4)];
        assert_eq!(
            apply(SOURCE, &edits, 4, "{ "),
            Ok("{ a = f(b, c)\n".to_owned())
        );
    }
}
