// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! How a copy of a source is kept in its file: with marks in it.
//!
//! A registry is kept in the repository its sources are in, and Git merges
//! both. Of a file that is gone and one that is new, it takes the two for one
//! that was moved where what they hold is alike. A source and an exact copy of
//! it are. So where a branch moves a source, and its copy with it, Git may take
//! the new copy for the place the source went to. What another branch changed
//! in the source is then merged into the copy, and is gone from the source with
//! no conflict told.
//!
//! Git compares a file line by line, and a long line by blocks of 64 bytes from
//! its start. With a mark before each line, and in each block of a long one, the
//! two are no longer alike.

/// What a copy has and its source has not.
const MARK: u8 = b'|';

/// The most bytes of a line Git compares as one.
const BLOCK: usize = 64;

/// The copy of `source`.
pub(super) fn marked(source: &[u8]) -> Vec<u8> {
    let mut copy = Vec::with_capacity(source.len() + source.len() / 16);
    for line in source.split_inclusive(|&byte| byte == b'\n') {
        let start = copy.len();
        let mut rest = line;
        while !rest.is_empty() {
            copy.push(MARK);
            let (block, after) = rest.split_at(block_length(rest, copy.len() - start));
            copy.extend_from_slice(block);
            rest = after;
        }
    }
    // Two empty files are alike as well.
    if copy.is_empty() {
        copy.push(MARK);
    }
    copy
}

/// The source `copy` was made of, or nothing where a mark is not in its place.
pub(super) fn unmarked(copy: &[u8]) -> Option<Vec<u8>> {
    let mut source = Vec::with_capacity(copy.len());
    for line in copy.split_inclusive(|&byte| byte == b'\n') {
        let mut rest = line;
        while !rest.is_empty() {
            rest = rest.strip_prefix(&[MARK])?;
            let (block, after) = rest.split_at(block_length(rest, line.len() - rest.len()));
            source.extend_from_slice(block);
            rest = after;
        }
    }
    Some(source)
}

/// How much of `rest`, which begins `at` bytes into a line of a copy, comes
/// before the next mark: up to where the next block begins, and what is left of
/// a character there.
fn block_length(rest: &[u8], at: usize) -> usize {
    let least = (BLOCK - at % BLOCK).min(rest.len());
    let continues = |&&byte: &&u8| byte & 0b1100_0000 == 0b1000_0000;
    least + rest[least..].iter().take_while(continues).count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_line_has_a_mark_and_is_read_without_it() {
        for (source, copy) in [
            ("a = 'Save'\n", "|a = 'Save'\n"),
            ("a\n\n  b\n", "|a\n|\n|  b\n"),
            // The last line may have no end, and an end may be another.
            ("a\nb", "|a\n|b"),
            ("a\r\nb\r\n", "|a\r\n|b\r\n"),
            // A line of a source may begin as if it had a mark.
            ("type A =\n| 'a'\n| 'b'\n", "|type A =\n|| 'a'\n|| 'b'\n"),
            // A copy is never what an empty source is.
            ("", "|"),
        ] {
            assert_eq!(marked(source.as_bytes()), copy.as_bytes(), "{source:?}");
            assert_eq!(
                unmarked(copy.as_bytes()).as_deref(),
                Some(source.as_bytes()),
                "{copy:?}"
            );
        }
    }

    #[test]
    fn a_long_line_has_a_mark_in_each_block_that_git_compares() {
        // Characters of one byte to four, after what puts them across the
        // blocks of 64 bytes in every way.
        for character in ['a', 'é', 'あ', '😀', '|'] {
            for before in 0..4 {
                for length in 0..200 {
                    let line: String = "b"
                        .repeat(before)
                        .chars()
                        .chain(std::iter::repeat_n(character, length))
                        .collect();
                    let source = format!("{line}\n{line}\r\n{line}");
                    let copy = String::from_utf8(marked(source.as_bytes())).unwrap();
                    for line in copy.split_inclusive('\n') {
                        let mut blocks = line.as_bytes().chunks(64);
                        // What is left of a character is no block to speak of.
                        assert!(
                            blocks.all(|block| block.len() < 4 || block[..4].contains(&MARK)),
                            "{line:?}"
                        );
                    }
                    assert_eq!(
                        unmarked(copy.as_bytes()).as_deref(),
                        Some(source.as_bytes())
                    );
                }
            }
        }
    }

    #[test]
    fn what_has_no_mark_in_its_place_is_no_copy() {
        let long = format!("|{}\n", "a".repeat(BLOCK));
        for other in ["a\n", "\n", "|a\nb\n", "|a\n\n", "|a\nb", &long] {
            assert_eq!(unmarked(other.as_bytes()), None, "{other:?}");
        }
    }
}
