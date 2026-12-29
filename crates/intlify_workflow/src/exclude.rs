// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The patterns of the files under the source directory that are no source
//! units, such as tests.
//!
//! A pattern is matched against a path below the project root, such as
//! `src/app.test.ts`, segment by segment. `*` matches any run of characters
//! within a segment, and `**`, written as a whole segment, matches any
//! number of segments, none included. Every other character matches itself,
//! in the case it is written, however a letter with a mark is spelled. A
//! pattern that matches a directory matches all it holds. Characters other
//! tools read as a pattern of another kind, such as `?`, `[`, `{` and a
//! leading `!`, are refused rather than read differently from them, as are a
//! pattern that leaves the project and one that names no file.

use std::fmt;

use crate::names::composed;

/// One pattern, as written, read into its segments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pattern {
    written: String,
    segments: Vec<Segment>,
}

/// One segment of a pattern.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Segment {
    /// `**`: any number of segments.
    Any,
    /// A segment's name, with `*` matching any run of characters.
    Name(String),
}

/// Why a pattern cannot be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PatternError {
    /// It is empty.
    Empty,
    /// It starts with `/`.
    Absolute,
    /// It has an empty segment, as `a//b` or a trailing `/` does.
    EmptySegment,
    /// It has a `.` or a `..` segment.
    Relative,
    /// It holds `**` within a segment, as `a**` does.
    PartialAny,
    /// It holds a character that another kind of pattern reads.
    Reserved(char),
}

impl fmt::Display for PatternError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("it is empty"),
            Self::Absolute => {
                f.write_str("it starts with `/`; write the path from the project root, such as \"src/**/*.test.ts\"")
            }
            Self::EmptySegment => f.write_str("it has an empty segment, as `a//b` or a trailing `/` has"),
            Self::Relative => f.write_str("it has a `.` or `..` segment; write the path from the project root"),
            Self::PartialAny => f.write_str("it holds `**` within a segment; write `**` as a segment of its own, such as \"**/fixtures/**\""),
            Self::Reserved(character) => write!(
                f,
                "it holds `{character}`, which is no part of a pattern here: only `*` and `**` match more than themselves"
            ),
        }
    }
}

impl Pattern {
    /// Read `written` as a pattern.
    ///
    /// # Errors
    ///
    /// Returns why `written` cannot be read.
    pub fn parse(written: &str) -> Result<Self, PatternError> {
        if written.is_empty() {
            return Err(PatternError::Empty);
        }
        if written.starts_with('/') {
            return Err(PatternError::Absolute);
        }
        if written.starts_with('!') {
            return Err(PatternError::Reserved('!'));
        }
        if let Some(reserved) = written
            .chars()
            .find(|character| matches!(character, '?' | '[' | ']' | '{' | '}' | '\\'))
        {
            return Err(PatternError::Reserved(reserved));
        }
        let segments = composed(written)
            .split('/')
            .map(|segment| match segment {
                "" => Err(PatternError::EmptySegment),
                "." | ".." => Err(PatternError::Relative),
                "**" => Ok(Segment::Any),
                name if name.contains("**") => Err(PatternError::PartialAny),
                name => Ok(Segment::Name(name.to_owned())),
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self {
            written: written.to_owned(),
            segments,
        })
    }

    /// The pattern as written.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.written
    }

    /// Whether the pattern matches `path`, a path below the project root
    /// with `/` separators, or a directory it is in.
    #[must_use]
    pub fn matches(&self, path: &str) -> bool {
        let path = composed(path);
        let names: Vec<&str> = path.split('/').collect();
        // `reach[j]`: whether the segments read so far match the first `j`
        // names exactly.
        let mut reach = vec![false; names.len() + 1];
        reach[0] = true;
        for segment in &self.segments {
            let mut next = vec![false; names.len() + 1];
            match segment {
                Segment::Any => {
                    let mut reached = false;
                    for (j, slot) in next.iter_mut().enumerate() {
                        reached |= reach[j];
                        *slot = reached;
                    }
                }
                Segment::Name(pattern) => {
                    for (j, name) in names.iter().enumerate() {
                        next[j + 1] = reach[j] && matches_name(pattern, name);
                    }
                }
            }
            reach = next;
        }
        reach.contains(&true)
    }
}

/// Whether `name` is matched by `pattern`, a segment in which `*` matches any
/// run of characters.
fn matches_name(pattern: &str, name: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let name: Vec<char> = name.chars().collect();
    let (mut p, mut n) = (0, 0);
    // Where the last `*` was, and where in `name` its run ends so far.
    let mut star: Option<(usize, usize)> = None;
    while n < name.len() {
        if p < pattern.len() && pattern[p] == '*' {
            star = Some((p, n));
            p += 1;
        } else if p < pattern.len() && pattern[p] == name[n] {
            p += 1;
            n += 1;
        } else if let Some((at, run)) = star {
            p = at + 1;
            n = run + 1;
            star = Some((at, run + 1));
        } else {
            return false;
        }
    }
    pattern[p..].iter().all(|character| *character == '*')
}

/// The patterns of the files under the source directory that are no source
/// units.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Exclude {
    patterns: Vec<Pattern>,
}

impl Exclude {
    /// The patterns `patterns`.
    #[must_use]
    pub fn new(patterns: Vec<Pattern>) -> Self {
        Self { patterns }
    }

    /// The patterns, in the order they are written.
    #[must_use]
    pub fn patterns(&self) -> &[Pattern] {
        &self.patterns
    }

    /// The first pattern that matches `path`, a path below the project root,
    /// or a directory it is in.
    #[must_use]
    pub fn excluded_by(&self, path: &str) -> Option<&Pattern> {
        self.patterns.iter().find(|pattern| pattern.matches(path))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pattern(written: &str) -> Pattern {
        Pattern::parse(written).unwrap()
    }

    #[test]
    fn a_star_matches_within_a_segment_and_two_stars_across_them() {
        for (written, path, matched) in [
            ("**/*.test.*", "src/app.test.ts", true),
            ("**/*.test.*", "src/deep/er/app.test.mjs", true),
            ("**/*.test.*", "src/app.ts", false),
            ("**/*.test.*", "src/test.ts", false),
            ("**/*.spec.*", "src/app.spec.js", true),
            ("**/__tests__/**", "src/__tests__/app.ts", true),
            ("**/__tests__/**", "src/a/__tests__/b/c.ts", true),
            ("**/__tests__/**", "src/__tests__x/app.ts", false),
            ("**/__mocks__/**", "src/__mocks__/fetch.ts", true),
            ("src/*.ts", "src/app.ts", true),
            ("src/*.ts", "src/lib/app.ts", false),
            ("src/**/*.ts", "src/app.ts", true),
            ("src/**/*.ts", "src/lib/deep/app.ts", true),
            ("src/fixtures/**", "src/fixtures/a/b.ts", true),
            ("src/fixtures/**", "src/fixture/a.ts", false),
            ("**", "src/app.ts", true),
            ("src/app.ts", "src/app.ts", true),
            ("src/app.ts", "src/App.ts", false),
            ("src/a*b*c.ts", "src/axxbyyc.ts", true),
            ("src/a*b*c.ts", "src/axxbyy.ts", false),
            // A star at the end matches nothing as well.
            ("src/app*", "src/app", true),
            ("src/app*.ts", "src/app.ts", true),
            ("src/*.d.ts", "src/types.d.ts", true),
        ] {
            assert_eq!(pattern(written).matches(path), matched, "{written} {path}");
        }
    }

    #[test]
    fn two_stars_match_no_segment_too() {
        assert!(pattern("src/**/app.ts").matches("src/app.ts"));
        assert!(pattern("**/app.ts").matches("app.ts"));
        assert!(pattern("src/**").matches("src"));
    }

    #[test]
    fn a_letter_with_a_mark_is_matched_however_it_is_spelled() {
        for written in ["src/caf\u{e9}/**", "src/cafe\u{301}/**"] {
            let pattern = pattern(written);
            assert!(pattern.matches("src/caf\u{e9}/app.ts"));
            assert!(pattern.matches("src/cafe\u{301}/app.ts"));
            assert!(!pattern.matches("src/cafe/app.ts"));
            // It is told as it is written.
            assert_eq!(pattern.as_str(), written);
        }
    }

    #[test]
    fn a_pattern_that_matches_a_directory_matches_all_it_holds() {
        for (written, path, matched) in [
            ("src/legacy", "src/legacy/deep/app.ts", true),
            ("src/legacy", "src/legacy.ts", false),
            ("src/legacy", "src/legacyer/app.ts", false),
            ("src/leg*", "src/legacy/app.ts", true),
            ("**/legacy", "src/a/legacy/app.ts", true),
            ("**/*.spec.*", "src/player.spec.parts/app.ts", true),
            ("src/*", "src/lib/app.ts", true),
            ("src/*/*.ts", "src/lib/deep/app.ts", false),
            ("src", "src/app.ts", true),
            ("*", "src/app.ts", true),
            ("**/__tests__/**", "src/__tests__", true),
            // The directory itself is no reason for what it is in.
            ("src/legacy", "src", false),
        ] {
            assert_eq!(pattern(written).matches(path), matched, "{written} {path}");
        }
    }

    #[test]
    fn what_no_pattern_here_reads_is_refused_by_name() {
        for (written, error) in [
            ("", PatternError::Empty),
            ("/src/*.ts", PatternError::Absolute),
            ("src//a.ts", PatternError::EmptySegment),
            ("src/", PatternError::EmptySegment),
            ("./src/*.ts", PatternError::Relative),
            ("src/../lib/*.ts", PatternError::Relative),
            ("src/a**/b.ts", PatternError::PartialAny),
            ("**.ts", PatternError::PartialAny),
            ("src/?.ts", PatternError::Reserved('?')),
            ("src/[ab].ts", PatternError::Reserved('[')),
            ("src/*.{ts,js}", PatternError::Reserved('{')),
            ("!src/app.ts", PatternError::Reserved('!')),
            ("src\\app.ts", PatternError::Reserved('\\')),
        ] {
            assert_eq!(Pattern::parse(written), Err(error), "{written}");
        }
    }

    #[test]
    fn each_reason_says_what_to_write() {
        for error in [
            PatternError::Empty,
            PatternError::Absolute,
            PatternError::EmptySegment,
            PatternError::Relative,
            PatternError::PartialAny,
            PatternError::Reserved('?'),
        ] {
            assert!(!error.to_string().is_empty());
        }
        assert!(PatternError::Reserved('{').to_string().contains("`{`"));
    }

    #[test]
    fn a_path_is_excluded_by_any_of_the_patterns() {
        let exclude = Exclude::new(vec![pattern("**/*.test.*"), pattern("**/__mocks__/**")]);
        let by = |path: &str| exclude.excluded_by(path).map(Pattern::as_str);
        assert_eq!(by("src/app.test.ts"), Some("**/*.test.*"));
        assert_eq!(by("src/__mocks__/a.ts"), Some("**/__mocks__/**"));
        // The first that matches is named.
        assert_eq!(by("src/__mocks__/a.test.ts"), Some("**/*.test.*"));
        assert_eq!(by("src/app.ts"), None);
        assert_eq!(by("src/lib"), None);
        assert_eq!(Exclude::default().excluded_by("src/app.test.ts"), None);
        assert_eq!(exclude.patterns()[1].as_str(), "**/__mocks__/**");
    }

    #[test]
    fn a_long_path_and_many_stars_are_matched_without_backtracking_far() {
        let deep = vec!["d"; 200].join("/") + "/app.test.ts";
        assert!(pattern("**/**/**/**/*.test.*").matches(&deep));
        let name = "a".repeat(2000);
        assert!(!pattern(&format!("{}b", "*a".repeat(30))).matches(&name));
    }
}
