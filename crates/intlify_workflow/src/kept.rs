// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The text a project keeps as written on purpose, with what says so.
//!
//! `noIntent()` keeps a value where it is shown, an annotation the strings
//! of a statement's own, and `translate="no"` the text of an element of the
//! page, or of markup the code writes. Each is a decision of its author, which
//! nothing checks: a string marked only to make a warning go away is shown as
//! written in every locale. So `intlify status` counts them, and lists them
//! for a reader to check.

use crate::analysis::Analysis;
use crate::place::{Place, Places};
use crate::sources::CapturedUnit;

/// What keeps a text as written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum KeptBy {
    /// A call of `noIntent()`, around the value it keeps.
    NoIntent,
    /// An annotation, before the statement whose strings it keeps.
    Annotation,
    /// `translate="no"` on the text's element, or on one it is in.
    Translate,
}

impl KeptBy {
    /// The name a JSON document gives it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NoIntent => "noIntent",
            Self::Annotation => "annotation",
            Self::Translate => "translate",
        }
    }

    /// What a table says keeps the text.
    #[must_use]
    pub const fn shown(self) -> &'static str {
        match self {
            Self::NoIntent => "noIntent()",
            Self::Annotation => "annotation",
            Self::Translate => "translate=\"no\"",
        }
    }
}

/// One decision to keep text as written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kept {
    /// What keeps it.
    pub by: KeptBy,
    /// Where it is: the call, the first string of the statement, or the text
    /// of the element. Its text is whole, as that of each of [`Self::others`]: a
    /// call may keep a template of many lines, and text a reader would want
    /// in their own language may be on any of them.
    pub place: Place,
    /// Where each other string an annotation keeps is, in source order.
    pub others: Vec<Place>,
    /// The author's reason; an element gives none.
    pub reason: Option<String>,
}

impl Kept {
    /// Where each text it keeps is, in source order.
    pub fn places(&self) -> impl Iterator<Item = &Place> {
        std::iter::once(&self.place).chain(&self.others)
    }
}

/// What the units, which `analysis` is of, keep: the calls of `noIntent()`,
/// and what the annotations and the elements of markup keep.
pub(crate) fn of_units(units: &[CapturedUnit], analysis: &Analysis) -> Vec<Kept> {
    let places = Places::new(units);
    let calls = analysis.inventory.inventory().exclusions();
    let calls = calls.iter().map(|exclusion| Kept {
        by: KeptBy::NoIntent,
        place: places.whole(
            exclusion.occurrence().source(),
            exclusion.occurrence().range(),
        ),
        others: Vec::new(),
        reason: Some(exclusion.reason().to_owned()),
    });
    let statements = analysis.kept.iter().filter_map(|kept| {
        let strings = kept.strings().iter();
        let mut strings = strings.map(|range| places.whole(kept.source(), *range));
        Some(Kept {
            by: KeptBy::Annotation,
            place: strings.next()?,
            others: strings.collect(),
            reason: Some(kept.reason().to_owned()),
        })
    });
    let texts = analysis.kept_markup.iter().flat_map(|kept| {
        let texts = kept.texts().iter();
        texts.map(|range| Kept {
            by: KeptBy::Translate,
            place: places.whole(kept.source(), *range),
            others: Vec::new(),
            reason: None,
        })
    });
    calls.chain(statements).chain(texts).collect()
}

/// How much is kept, by what keeps it, in one line for a reader; `None`
/// when nothing is.
pub(crate) fn counted(kept: &[Kept]) -> Option<String> {
    let parts: Vec<String> = [
        (KeptBy::NoIntent, "value", "values", "with noIntent()"),
        (
            KeptBy::Annotation,
            "statement",
            "statements",
            "with an annotation",
        ),
        (KeptBy::Translate, "text", "texts", "with translate=\"no\""),
    ]
    .into_iter()
    .filter_map(|(by, one, many, how)| {
        let count = kept.iter().filter(|kept| kept.by == by).count();
        (count > 0).then(|| format!("{} {how}", crate::text::count(count, one, many)))
    })
    .collect();
    match parts.as_slice() {
        [] => None,
        [first, second, third] => Some(format!("{first}, {second}, and {third}")),
        parts => Some(parts.join(" and ")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kept(by: KeptBy) -> Kept {
        Kept {
            by,
            place: Place {
                path: "src/app.ts".to_owned(),
                line: 1,
                column: 1,
                text: "'a'".to_owned(),
            },
            others: Vec::new(),
            reason: None,
        }
    }

    #[test]
    fn what_is_kept_is_counted_by_what_keeps_it() {
        use KeptBy::{Annotation, NoIntent, Translate};
        for (by, said) in [
            (vec![], None),
            (vec![NoIntent], Some("1 value with noIntent()")),
            (
                vec![Annotation, NoIntent, NoIntent],
                Some("2 values with noIntent() and 1 statement with an annotation"),
            ),
            (
                vec![Translate, Annotation, NoIntent, Translate, Annotation],
                Some("1 value with noIntent(), 2 statements with an annotation, and 2 texts with translate=\"no\""),
            ),
        ] {
            let all: Vec<Kept> = by.iter().copied().map(kept).collect();
            assert_eq!(counted(&all).as_deref(), said, "{by:?}");
        }
    }

    #[test]
    fn each_thing_that_keeps_text_has_its_own_names() {
        for (by, name, shown) in [
            (KeptBy::NoIntent, "noIntent", "noIntent()"),
            (KeptBy::Annotation, "annotation", "annotation"),
            (KeptBy::Translate, "translate", "translate=\"no\""),
        ] {
            assert_eq!((by.as_str(), by.shown()), (name, shown));
        }
    }
}
