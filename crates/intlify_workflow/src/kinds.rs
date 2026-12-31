// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The diagnostics of a project by kind, as a reader is told of them: what
//! each kind means and how to fix it once, then each place it is reported at.

use std::collections::HashMap;
use std::fmt::{self, Write as _};

use crate::identity::{About, Reported, Warning};
use crate::place::Place;

/// One kind of diagnostic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kind {
    /// Its code; or a sentence, for a diagnostic reported as one rather than a
    /// code.
    pub reason: String,
    /// What the code means and how to fix it, when it is a code.
    pub means: Option<Means>,
    /// Each place it is reported at.
    pub places: Vec<Told>,
}

/// What a diagnostic's code means.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Means {
    /// What happened, in one sentence.
    pub meaning: String,
    /// What to do about it, in one sentence.
    pub fix: String,
}

/// One place a diagnostic is reported at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Told {
    /// Where it is, with the text there.
    pub place: Place,
    /// What the diagnostic is about besides its place.
    pub about: Option<About>,
}

impl Kind {
    /// What a reader is told of the kind before its places: its code and what
    /// it means, then, on a line of its own, how to fix it, if `fixes`; or the
    /// sentence.
    #[must_use]
    pub fn said(&self, fixes: bool) -> String {
        match &self.means {
            Some(Means { meaning, fix }) if fixes => {
                format!("{}: {meaning}\nfix: {fix}", self.reason)
            }
            Some(Means { meaning, .. }) => format!("{}: {meaning}", self.reason),
            None => self.reason.clone(),
        }
    }

    /// The same, then each place on a line of its own, indented by two spaces.
    pub(crate) fn listed(&self, fixes: bool) -> String {
        let mut out = self.said(fixes);
        for place in &self.places {
            let _ = write!(out, "\n  {}", place.shown());
        }
        out
    }
}

impl fmt::Display for Kind {
    /// What it says once, how to fix it too, then each place on a line of its
    /// own, indented by two spaces.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.listed(true))
    }
}

impl Told {
    /// The place, with what the diagnostic is about, when it is about more,
    /// and the text there.
    #[must_use]
    pub fn shown(&self) -> String {
        let about = self.about.as_ref().map(ToString::to_string);
        self.line(&self.place.location(), about.as_deref())
    }

    /// The same without the lines and the columns, so that a reader who was
    /// told of it is not told again when an edit elsewhere in a file moves
    /// it.
    #[must_use]
    pub fn subject(&self) -> String {
        let about = self.about.as_ref().map(About::subject);
        self.line(&self.place.path, about.as_deref())
    }

    /// The text at the place after `at`, and after what the diagnostic is
    /// about.
    fn line(&self, at: &str, about: Option<&str>) -> String {
        let text = &self.place.text;
        let line = match about {
            Some(about) => format!("{at}  ({about})  {text}"),
            None => format!("{at}  {text}"),
        };
        line.trim_end().to_owned()
    }
}

/// Each kind of diagnostic of `items`, in the order of their first place, each
/// with its places in the order given. The same code with another meaning is
/// another kind.
pub fn kinds<'a, T: Reported + 'a>(items: impl IntoIterator<Item = &'a T>) -> Vec<Kind> {
    type Said<'k> = (&'k str, Option<(&'k str, &'k str)>);
    let mut kinds: Vec<Kind> = Vec::new();
    let mut seen: HashMap<Said<'a>, usize> = HashMap::new();
    for item in items {
        let explained = item.explained();
        let (reason, means) = (
            item.reason(),
            explained.map(|explained| (explained.meaning.as_str(), explained.fix.as_str())),
        );
        let index = *seen.entry((reason, means)).or_insert(kinds.len());
        if index == kinds.len() {
            kinds.push(Kind {
                reason: reason.to_owned(),
                means: means.map(|(meaning, fix)| Means {
                    meaning: meaning.to_owned(),
                    fix: fix.to_owned(),
                }),
                places: Vec::new(),
            });
        }
        kinds[index].places.push(Told {
            place: item.place().clone(),
            about: explained.and_then(|explained| explained.about.clone()),
        });
    }
    kinds
}

/// Each line of each of `kinds`, indented by two spaces, after a line break.
fn listed(f: &mut impl fmt::Write, kinds: &[Kind]) -> fmt::Result {
    for kind in kinds {
        for line in kind.to_string().lines() {
            write!(f, "\n  {line}")?;
        }
    }
    Ok(())
}

/// Each kind of diagnostic of `items`, below the line before.
pub(crate) fn listed_as_kinds<'a, T: Reported + 'a>(
    f: &mut impl fmt::Write,
    items: impl IntoIterator<Item = &'a T>,
) -> fmt::Result {
    listed(f, &kinds(items))
}

/// After why something stopped, the project's `warnings`, when it has any.
pub(crate) fn also_warned(f: &mut impl fmt::Write, warnings: &[Warning]) -> fmt::Result {
    if warnings.is_empty() {
        return Ok(());
    }
    write!(
        f,
        "\nwarning: the project also has {} warning(s):",
        warnings.len()
    )?;
    listed_as_kinds(f, warnings)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identity::Explained;

    /// The place of `'a'` in `src/app.ts`, at `line`.
    fn place(line: usize) -> Place {
        Place {
            path: "src/app.ts".to_owned(),
            line,
            column: 3,
            text: "'a'".to_owned(),
        }
    }

    fn explained(meaning: &str) -> Explained {
        Explained {
            about: None,
            meaning: meaning.to_owned(),
            fix: "Fix it.".to_owned(),
        }
    }

    /// Each kind of `warnings` as the text a reader sees.
    fn shown(warnings: &[Warning]) -> Vec<String> {
        kinds(warnings).iter().map(ToString::to_string).collect()
    }

    #[test]
    fn diagnostics_of_one_kind_are_listed_once_under_it_with_every_place() {
        let warning = |line, reason: &str, explained: Option<Explained>| Warning {
            place: place(line),
            reason: reason.to_owned(),
            explained,
        };
        let mut about = Some(explained("It is extra."));
        if let Some(explained) = about.as_mut() {
            explained.about = Some(About::Name("$size".to_owned()));
        }
        let unit = Warning {
            place: Place {
                path: "src/b.ts".to_owned(),
                line: 0,
                column: 0,
                text: String::new(),
            },
            reason: "code-b".to_owned(),
            explained: Some(explained("It is b.")),
        };
        assert_eq!(
            shown(&[
                warning(9, "code-a", Some(explained("It is a."))),
                warning(2, "parameter-extra", about),
                warning(4, "code-a", Some(explained("It is a."))),
                // The same code with another meaning is another kind.
                warning(5, "code-a", Some(explained("It is a, for ja."))),
                warning(6, "a sentence", None),
                unit,
            ]),
            [
                "code-a: It is a.\nfix: Fix it.\n  src/app.ts:9:3  'a'\n  src/app.ts:4:3  'a'",
                "parameter-extra: It is extra.\nfix: Fix it.\n  src/app.ts:2:3  ($size)  'a'",
                "code-a: It is a, for ja.\nfix: Fix it.\n  src/app.ts:5:3  'a'",
                "a sentence\n  src/app.ts:6:3  'a'",
                "code-b: It is b.\nfix: Fix it.\n  src/b.ts:0:0",
            ]
        );
        assert!(kinds::<Warning>(&[]).is_empty());
    }

    #[test]
    fn a_kind_is_listed_with_its_fix_or_without() {
        let kind = |means| Kind {
            reason: "code-a".to_owned(),
            means,
            places: vec![Told {
                place: place(1),
                about: None,
            }],
        };
        let coded = kind(Some(Means {
            meaning: "It is a.".to_owned(),
            fix: "Fix it.".to_owned(),
        }));
        assert_eq!(
            coded.listed(true),
            "code-a: It is a.\nfix: Fix it.\n  src/app.ts:1:3  'a'"
        );
        assert_eq!(
            coded.listed(false),
            "code-a: It is a.\n  src/app.ts:1:3  'a'"
        );
        // A sentence has none.
        for fixes in [true, false] {
            assert_eq!(kind(None).listed(fixes), "code-a\n  src/app.ts:1:3  'a'");
        }
    }

    #[test]
    fn a_kind_keeps_its_code_its_meaning_its_fix_and_each_place() {
        let found = [
            Warning {
                place: place(9),
                reason: "code-a".to_owned(),
                explained: Some(Explained {
                    about: Some(About::Name("$x".to_owned())),
                    ..explained("It is a.")
                }),
            },
            Warning {
                place: place(2),
                reason: "a sentence".to_owned(),
                explained: None,
            },
        ];
        assert_eq!(
            kinds(&found),
            [
                Kind {
                    reason: "code-a".to_owned(),
                    means: Some(Means {
                        meaning: "It is a.".to_owned(),
                        fix: "Fix it.".to_owned(),
                    }),
                    places: vec![Told {
                        place: place(9),
                        about: Some(About::Name("$x".to_owned())),
                    }],
                },
                Kind {
                    reason: "a sentence".to_owned(),
                    means: None,
                    places: vec![Told {
                        place: place(2),
                        about: None,
                    }],
                },
            ]
        );
    }

    #[test]
    fn a_place_is_the_same_subject_wherever_its_line_is() {
        let told = |line, about: Option<&str>| {
            let told = Told {
                place: place(line),
                about: about.map(|name| About::Name(name.to_owned())),
            };
            (told.shown(), told.subject())
        };
        let same = |shown: &str, subject: &str| (shown.to_owned(), subject.to_owned());
        assert_eq!(
            told(9, None),
            same("src/app.ts:9:3  'a'", "src/app.ts  'a'")
        );
        assert_eq!(
            told(12, None),
            same("src/app.ts:12:3  'a'", "src/app.ts  'a'")
        );
        assert_eq!(
            told(2, Some("$x")),
            same("src/app.ts:2:3  ($x)  'a'", "src/app.ts  ($x)  'a'")
        );
    }

    #[test]
    fn a_place_names_three_of_those_it_is_about_and_counts_the_others() {
        let places = (1..=5).map(|line| format!("src/b.ts:{line}:1"));
        let told = Told {
            place: place(9),
            about: Some(About::Places("also at".into(), places.collect())),
        };
        assert_eq!(
            told.shown(),
            "src/app.ts:9:3  (also at src/b.ts:1:1, src/b.ts:2:1, src/b.ts:3:1, and 2 more places)  'a'"
        );
    }

    #[test]
    fn a_place_is_the_same_subject_wherever_the_places_it_is_about_are() {
        let told = |line, places: &[&str]| Told {
            place: place(line),
            about: Some(About::Places(
                "also at".into(),
                places.iter().map(|&place| place.to_owned()).collect(),
            )),
        };
        let places = [
            told(9, &["src/app.ts:10:3", "src/a:b.ts:1:20"]),
            told(12, &["src/app.ts:13:3", "src/a:b.ts:7:1"]),
            told(12, &["src/app.ts:13:3"]),
        ];
        assert_eq!(
            places[0].shown(),
            "src/app.ts:9:3  (also at src/app.ts:10:3 and src/a:b.ts:1:20)  'a'"
        );
        assert_eq!(
            places.each_ref().map(Told::subject),
            [
                "src/app.ts  (also at src/app.ts and src/a:b.ts)  'a'",
                "src/app.ts  (also at src/app.ts and src/a:b.ts)  'a'",
                "src/app.ts  (also at src/app.ts)  'a'",
            ]
        );
    }
}
