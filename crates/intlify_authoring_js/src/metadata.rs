// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! `@intlify` metadata annotations.
//!
//! An annotation is a block comment whose text starts with `@intlify`,
//! followed by one JSON object. It supplies a declaration's source locale,
//! surface class and description without adding an argument to any authoring
//! form, so the same comment means the same thing above ordinary UI text, an
//! `intent()` message and an `mf2` declaration.
//!
//! Reading one has two halves, and each reports its own mistakes. The comment
//! is first checked on its own: it has to fit its bound, and its text has to
//! say what annotation text may say.
//!
//! Then it is placed. An annotation belongs to the statement right after it
//! in the same statement list, and that statement has to declare exactly one
//! message of its own. A declaration is a statement's own when that statement
//! is the innermost list member around it and no function or class lies in
//! between. So an annotation never describes a whole function or block, and
//! never looks past the next statement for something to describe. An
//! annotation that cannot be placed, or one of two before the same
//! statement, describes nothing.
//!
//! A reported annotation that does belong to one declaration keeps that
//! declaration from being established. What the author wrote about it is not
//! known, and a default is no stand-in for it.
//!
//! An annotation with `noIntent` keeps the strings of the statement's own as
//! written, and needs no message there: the same nearest statement owns them
//! as would own a declaration. It keeps no text the statement shows, which is
//! localized where it is shown, so one before such a statement is reported,
//! as is one that has no string to keep.
//!
//! An annotation at the end of a line that ends another statement is that
//! line's, not the next one's, and is reported too. A `;` that starts a line,
//! as code without semicolons writes it before `[` and `(`, is no statement
//! and ends none.

use std::collections::{BTreeMap, BTreeSet};

use intlify_authoring::{Detail, Occurrence, OccurrenceRole, ReasonFamily};
use oxc_allocator::Vec as ArenaVec;
use oxc_ast::ast::{
    ArrowFunctionExpression, BlockStatement, Class, Directive, Function, FunctionBody,
    ImportDeclaration, Program, Statement, StaticBlock, SwitchCase, TSModuleBlock,
    TSModuleDeclaration, TSType,
};
use oxc_ast::{AstKind, Comment};
use oxc_ast_visit::{walk, Visit};
use oxc_semantic::ScopeFlags;
use oxc_span::{GetSpan, Span};

use crate::detail;
use crate::limits::{JsAuthoringLimits, JsLimitKind};
use crate::parse::Parsed;
use crate::producer::annotation::{marked, values, Annotation, Values};
use crate::producer::candidate::Recognized;
use crate::producer::failure::ProducerFailure;
use crate::producer::report::Reporter;
use crate::span::{Ranges, SpanReporter};

/// How many nodes the walk enters between two cancellation probes.
const PROBE_INTERVAL: u32 = 1024;

pub(crate) type Key = (u32, u32);

pub(crate) const fn key(span: Span) -> Key {
    (span.start, span.end)
}

/// What one comment is to this profile.
#[derive(Debug, PartialEq, Eq)]
enum Reading<'t> {
    /// An annotation, with the text that has to be one JSON object.
    Annotation(&'t str),
    /// A comment naming `@intlify` in a form this profile does not read.
    Misspelled,
    Ordinary,
}

/// Classify a comment by its text between the delimiters.
///
/// Only a block comment starting with the marker is an annotation. A line
/// comment or a documentation comment that would be one once its `//` or
/// leading `*` were removed is a misspelling, which is reported rather than
/// lost.
fn classify(content: &str, block: bool) -> Reading<'_> {
    if block {
        if let Some(rest) = marked(content.trim_start()) {
            return Reading::Annotation(rest);
        }
    }
    let unadorned = content.trim_start_matches(|c: char| c.is_whitespace() || c == '*' || c == '/');
    if marked(unadorned).is_some() {
        Reading::Misspelled
    } else {
        Reading::Ordinary
    }
}

fn read<'t>(comment: &Comment, text: &'t str) -> Reading<'t> {
    let content = comment.content_span();
    classify(
        &text[content.start as usize..content.end as usize],
        comment.is_block(),
    )
}

/// Read the unit's annotations and attach each to the declaration it
/// describes, and return the statements whose own strings one keeps as
/// written, each with the reason.
///
/// It runs after every recognizer, since an annotation describes what they
/// declared. When the statement after an annotation declares nothing because
/// what it holds was already reported, no second record says so.
pub(crate) fn attach<C>(
    parsed: &Parsed<'_>,
    text: &str,
    recognized: &mut Recognized,
    limits: &JsAuthoringLimits,
    reporter: &mut Reporter,
    cancelled: &C,
) -> Result<BTreeMap<Key, String>, ProducerFailure>
where
    C: Fn() -> bool + ?Sized,
{
    let mut kept = BTreeMap::new();
    let reported = reporter.ranges();
    let annotations = find(parsed, text, reporter)?;
    if annotations.is_empty() {
        return Ok(kept);
    }
    let mut checked = check(&annotations, limits, reporter)?;
    let placement = place(parsed, text, recognized, cancelled)?;
    let before = statements_after(&annotations, &placement.gaps, reporter)?;
    let own = own_declarations(&placement.declared_in);
    let using: BTreeSet<Key> = placement.used_in.into_iter().collect();
    for (statement, group) in before {
        let candidates = own.get(&statement).map_or(&[][..], Vec::as_slice);
        let [index] = group[..] else {
            reject_repeated(&group, &annotations, candidates, recognized, reporter)?;
            continue;
        };
        // One that was refused says nothing more until it is mended.
        let Some(values) = checked[index].take() else {
            reject(candidates, recognized);
            continue;
        };
        if let Some(reason) = values.no_intent.clone() {
            let shown = candidates.iter().any(|&candidate| {
                recognized.declarations[candidate].occurrence.role() == OccurrenceRole::UiLiteral
            });
            let refused = if shown {
                Some(detail::metadata_keeps_message())
            } else if placement.holding.contains(&statement) {
                None
            } else {
                Some(detail::metadata_keeps_nothing())
            };
            if let Some(detail) = refused {
                reporter.at(
                    ReasonFamily::AuthoringMetadataInvalid,
                    detail,
                    annotations[index].0,
                )?;
                reject(candidates, recognized);
                continue;
            }
            // What it keeps does not hang on what it describes, which may
            // still be refused below.
            kept.insert(statement, reason);
        }
        if values.only_keeps() {
            continue;
        }
        match target(candidates, statement, &using, &reported) {
            Ok(Some(only)) => {
                recognized.declarations[only].annotation = Annotation::Valid(values);
            }
            Ok(None) => {}
            Err(detail) => reporter.at(
                ReasonFamily::AuthoringMetadataInvalid,
                detail,
                annotations[index].0,
            )?,
        }
    }
    Ok(kept)
}

/// Keep the one declaration of `candidates`, a statement's own, from being
/// established: what its annotation says about it is not known.
fn reject(candidates: &[usize], recognized: &mut Recognized) {
    if let [only] = candidates {
        recognized.declarations[*only].annotation = Annotation::Rejected;
    }
}

/// Find the unit's annotations, each with its comment's span and the text
/// after the marker, and report each comment that names the marker in a form
/// this profile does not read.
fn find<'t>(
    parsed: &Parsed<'_>,
    text: &'t str,
    reporter: &mut Reporter,
) -> Result<Vec<(Span, &'t str)>, ProducerFailure> {
    let mut annotations = Vec::new();
    for comment in &parsed.program.comments {
        match read(comment, text) {
            Reading::Ordinary => {}
            Reading::Misspelled => reporter.at(
                ReasonFamily::AuthoringMetadataInvalid,
                detail::metadata_comment_form(),
                comment.span,
            )?,
            Reading::Annotation(json) => annotations.push((comment.span, json)),
        }
    }
    Ok(annotations)
}

/// Check each annotation on its own, its size first and then its values.
/// A reported annotation is `None`, at its own position.
fn check(
    annotations: &[(Span, &str)],
    limits: &JsAuthoringLimits,
    reporter: &mut Reporter,
) -> Result<Vec<Option<Values>>, ProducerFailure> {
    let mut checked = Vec::with_capacity(annotations.len());
    for &(span, json) in annotations {
        if u64::from(span.size()) > limits.annotation_bytes {
            reporter.at(
                ReasonFamily::AuthoringResourceLimit,
                detail::limit(JsLimitKind::AnnotationBytes),
                span,
            )?;
            checked.push(None);
            continue;
        }
        match values(json) {
            Ok(values) => checked.push(Some(values)),
            Err(detail) => {
                reporter.at(ReasonFamily::AuthoringMetadataInvalid, detail, span)?;
                checked.push(None);
            }
        }
    }
    Ok(checked)
}

/// Where annotations can be, and which statement owns each declaration and
/// each use of a shared declaration.
struct Placement {
    /// Each place an annotation can be, in source order.
    gaps: Vec<(u32, u32, Key)>,
    /// The statement that owns each declaration, if any does.
    declared_in: Vec<Option<Key>>,
    /// The statements that own a use of a shared declaration.
    used_in: Vec<Key>,
    /// The statements that own a string that is no message.
    holding: BTreeSet<Key>,
}

/// Walk the unit for the statements an annotation can describe.
fn place<C>(
    parsed: &Parsed<'_>,
    text: &str,
    recognized: &Recognized,
    cancelled: &C,
) -> Result<Placement, ProducerFailure>
where
    C: Fn() -> bool + ?Sized,
{
    let declarations = by_range(
        recognized
            .declarations
            .iter()
            .map(|declared| &declared.occurrence),
    );
    // Only a use of a shared declaration is a use of something declared
    // elsewhere; an inline use is its own declaration's.
    let shared = by_range(
        recognized
            .uses
            .iter()
            .filter(|used| used.shared)
            .map(|used| &used.occurrence),
    );
    let mut placer = Placer {
        text,
        comments: &parsed.program.comments,
        openings: Vec::new(),
        frames: Vec::new(),
        gaps: Vec::new(),
        declarations: &declarations,
        shared: &shared,
        declared_in: vec![None; recognized.declarations.len()],
        used_in: Vec::new(),
        strings: Vec::new(),
        visited: 0,
        cancelled,
        failure: None,
    };
    placer.visit_program(parsed.program);
    if let Some(failure) = placer.failure {
        return Err(failure);
    }
    let mut gaps = placer.gaps;
    gaps.sort_unstable();
    let messages = Ranges::new(
        recognized
            .declarations
            .iter()
            .map(|declared| {
                let range = declared.occurrence.range();
                (range.start(), range.end())
            })
            .collect(),
    );
    Ok(Placement {
        gaps,
        declared_in: placer.declared_in,
        used_in: placer.used_in,
        holding: placer
            .strings
            .into_iter()
            .filter(|&(string, _)| !messages.hold(string))
            .map(|(_, statement)| statement)
            .collect(),
    })
}

/// Put each annotation before the statement whose gap holds it, by index, and
/// report one that no gap holds.
fn statements_after(
    annotations: &[(Span, &str)],
    gaps: &[(u32, u32, Key)],
    reporter: &mut Reporter,
) -> Result<BTreeMap<Key, Vec<usize>>, ProducerFailure> {
    let mut before: BTreeMap<Key, Vec<usize>> = BTreeMap::new();
    for (index, &(span, _)) in annotations.iter().enumerate() {
        let gap = gaps
            .partition_point(|gap| gap.0 <= span.start)
            .checked_sub(1)
            .map(|at| gaps[at])
            .filter(|gap| span.end <= gap.1);
        match gap {
            Some((_, _, statement)) => before.entry(statement).or_default().push(index),
            None => reporter.at(
                ReasonFamily::AuthoringMetadataInvalid,
                detail::metadata_misplaced(),
                span,
            )?,
        }
    }
    Ok(before)
}

/// Group the declarations, by index, under the statement that owns them.
fn own_declarations(declared_in: &[Option<Key>]) -> BTreeMap<Key, Vec<usize>> {
    let mut own: BTreeMap<Key, Vec<usize>> = BTreeMap::new();
    for (index, statement) in declared_in.iter().enumerate() {
        if let Some(statement) = statement {
            own.entry(*statement).or_default().push(index);
        }
    }
    own
}

/// Return what the one annotation before `statement` describes: the one
/// declaration the statement owns, nothing when what the statement holds was
/// already reported, or why it describes nothing.
fn target(
    candidates: &[usize],
    statement: Key,
    using: &BTreeSet<Key>,
    reported: &[(u64, u64)],
) -> Result<Option<usize>, Detail> {
    match candidates {
        [] if using.contains(&statement) => Err(detail::metadata_target_reference()),
        [] if reported_within(reported, statement) => Ok(None),
        [] => Err(detail::metadata_target_absent()),
        [only] => Ok(Some(*only)),
        _ => Err(detail::metadata_target_ambiguous()),
    }
}

/// Report every annotation of a group before one statement, and keep the
/// declaration the statement owns from being established.
fn reject_repeated(
    group: &[usize],
    annotations: &[(Span, &str)],
    candidates: &[usize],
    recognized: &mut Recognized,
    reporter: &mut Reporter,
) -> Result<(), ProducerFailure> {
    for &index in group {
        reporter.at(
            ReasonFamily::AuthoringMetadataInvalid,
            detail::metadata_repeated(),
            annotations[index].0,
        )?;
    }
    reject(candidates, recognized);
    Ok(())
}

/// Index occurrences by the span they were made from.
fn by_range<'o>(occurrences: impl Iterator<Item = &'o Occurrence>) -> BTreeMap<Key, usize> {
    occurrences
        .enumerate()
        .filter_map(|(index, occurrence)| {
            let range = occurrence.range();
            let start = u32::try_from(range.start()).ok()?;
            let end = u32::try_from(range.end()).ok()?;
            Some(((start, end), index))
        })
        .collect()
}

/// Return whether some earlier record points inside `statement`.
fn reported_within(reported: &[(u64, u64)], statement: Key) -> bool {
    reported
        .iter()
        .any(|&(start, end)| u64::from(statement.0) <= start && end <= u64::from(statement.1))
}

/// Where one statement list starts, and the directives it opens with.
struct Opening {
    start: u32,
    directives: Vec<Key>,
}

/// Whether `character` ends a line of source.
const fn ends_line(character: char) -> bool {
    matches!(character, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

/// Where an annotation of the statement that starts at `next` may start,
/// after code that ends at `end`: on a later line than that code, unless the
/// statement starts on the same one.
fn free_from(text: &str, end: u32, next: u32) -> u32 {
    let line = text[end as usize..next as usize].find(ends_line);
    line.and_then(|line| u32::try_from(line).ok())
        .map_or(end, |line| end + line)
}

/// Where the code of the statement or the directive at `at` ends.
///
/// The parser ends one with the `;` after it, on whatever line that is. A
/// `;` that starts a later line was written for the code after it.
fn code_end(text: &str, comments: &[Comment], at: Key) -> u32 {
    let (start, end) = (at.0 as usize, at.1 as usize);
    let Some(code) = text[start..end].strip_suffix(';') else {
        return at.1;
    };
    let mut code = code.trim_end();
    // Comments may come between the code and its `;`.
    while let Some(comment) = comments
        .partition_point(|comment| comment.span.end as usize <= start + code.len())
        .checked_sub(1)
        .map(|last| comments[last].span)
        .filter(|comment| comment.end as usize == start + code.len() && comment.start >= at.0)
    {
        code = text[start..comment.start as usize].trim_end();
    }
    if text[start + code.len()..end].contains(ends_line) {
        at.0 + u32::try_from(code.len()).unwrap_or(0)
    } else {
        at.1
    }
}

/// What the walk is inside of.
#[derive(Debug, Clone, Copy)]
enum Frame {
    /// A member of a statement list.
    Member(Key),
    /// A function, class or namespace, which is a scope of its own.
    Barrier,
}

/// Finds where annotations can be and which statement owns each
/// declaration.
struct Placer<'p, C: ?Sized> {
    text: &'p str,
    /// The unit's comments, in source order.
    comments: &'p [Comment],
    /// The opening of each statement list about to be read.
    ///
    /// An arrow's expression body is a list of one statement that spans the
    /// expression, so no annotation can come before it.
    openings: Vec<Opening>,
    frames: Vec<Frame>,
    /// Each place an annotation can be: the stretch of source before a list
    /// member, after the one before it, and that member.
    gaps: Vec<(u32, u32, Key)>,
    declarations: &'p BTreeMap<Key, usize>,
    shared: &'p BTreeMap<Key, usize>,
    /// The statement that owns each declaration, if any does.
    declared_in: Vec<Option<Key>>,
    /// The statements that own a use of a shared declaration.
    used_in: Vec<Key>,
    /// Each string literal and template a statement owns, and that statement.
    strings: Vec<(Span, Key)>,
    visited: u32,
    cancelled: &'p C,
    failure: Option<ProducerFailure>,
}

impl<C> Placer<'_, C>
where
    C: Fn() -> bool + ?Sized,
{
    fn open(&mut self, start: u32, directives: &[Directive<'_>]) {
        self.openings.push(Opening {
            start,
            directives: directives.iter().map(|found| key(found.span)).collect(),
        });
    }

    fn within(&mut self, walk: impl FnOnce(&mut Self)) {
        self.frames.push(Frame::Barrier);
        walk(self);
        self.frames.pop();
    }
}

impl<'a, C> Visit<'a> for Placer<'_, C>
where
    C: Fn() -> bool + ?Sized,
{
    fn enter_node(&mut self, kind: AstKind<'a>) {
        self.visited += 1;
        if self.visited.is_multiple_of(PROBE_INTERVAL)
            && self.failure.is_none()
            && (self.cancelled)()
        {
            self.failure = Some(ProducerFailure::Cancelled);
        }
        let at = key(kind.span());
        let owner = match self.frames.last() {
            Some(Frame::Member(statement)) => Some(*statement),
            _ => None,
        };
        if let (AstKind::StringLiteral(_) | AstKind::TemplateLiteral(_), Some(statement)) =
            (kind, owner)
        {
            self.strings.push((kind.span(), statement));
        }
        if let Some(&index) = self.declarations.get(&at) {
            self.declared_in[index] = owner;
        }
        if let (Some(_), Some(statement)) = (self.shared.get(&at), owner) {
            self.used_in.push(statement);
        }
    }

    fn visit_program(&mut self, program: &Program<'a>) {
        // No comment can come before a hashbang, so where the program starts
        // is where its first gap does.
        self.open(program.span.start, &program.directives);
        walk::walk_program(self, program);
    }

    fn visit_block_statement(&mut self, block: &BlockStatement<'a>) {
        self.open(block.span.start, &[]);
        walk::walk_block_statement(self, block);
    }

    fn visit_function_body(&mut self, body: &FunctionBody<'a>) {
        self.open(body.span.start, &body.directives);
        walk::walk_function_body(self, body);
    }

    fn visit_static_block(&mut self, block: &StaticBlock<'a>) {
        self.open(block.span.start, &[]);
        walk::walk_static_block(self, block);
    }

    fn visit_switch_case(&mut self, case: &SwitchCase<'a>) {
        let start = case
            .test
            .as_ref()
            .map_or(case.span.start, |test| test.span().end);
        self.open(start, &[]);
        walk::walk_switch_case(self, case);
    }

    fn visit_ts_module_block(&mut self, block: &TSModuleBlock<'a>) {
        self.open(block.span.start, &block.directives);
        walk::walk_ts_module_block(self, block);
    }

    fn visit_statements(&mut self, statements: &ArenaVec<'a, Statement<'a>>) {
        let Some(opening) = self.openings.pop() else {
            walk::walk_statements(self, statements);
            return;
        };
        // An annotation may follow what opens the list on its line.
        let mut previous = None;
        let mut free = |placer: &mut Self, at: Key| {
            let from = previous.map_or(opening.start, |end| free_from(placer.text, end, at.0));
            placer.gaps.push((from, at.0, at));
            previous = Some(code_end(placer.text, placer.comments, at));
        };
        for directive in opening.directives {
            free(self, directive);
        }
        for statement in statements {
            if self.failure.is_some() {
                return;
            }
            let at = key(statement.span());
            // A `;` alone is no statement an annotation can describe.
            if !matches!(statement, Statement::EmptyStatement(_)) {
                free(self, at);
            }
            self.frames.push(Frame::Member(at));
            self.visit_statement(statement);
            self.frames.pop();
        }
    }

    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        self.within(|placer| walk::walk_function(placer, function, flags));
    }

    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        self.within(|placer| walk::walk_arrow_function_expression(placer, arrow));
    }

    fn visit_class(&mut self, class: &Class<'a>) {
        self.within(|placer| walk::walk_class(placer, class));
    }

    fn visit_ts_module_declaration(&mut self, module: &TSModuleDeclaration<'a>) {
        self.within(|placer| walk::walk_ts_module_declaration(placer, module));
    }

    // A module's name and a type hold no message and no string to keep.
    fn visit_import_declaration(&mut self, _import: &ImportDeclaration<'a>) {}

    fn visit_ts_type(&mut self, _type: &TSType<'a>) {}
}

#[cfg(test)]
mod tests {
    use oxc_allocator::Allocator;

    use super::*;
    use crate::grammar::Grammar;
    use crate::limits::tests::generous;
    use crate::test_support::{parse, reporter};

    #[test]
    fn a_probe_asking_to_stop_stops_the_placement() {
        // Each empty statement is a node the walk enters, so it reaches a
        // probe long before the end.
        let text = format!("/* @intlify {{}} */\n{}", ";".repeat(2048));
        let allocator = Allocator::default();
        let parsed = parse(&allocator, &text, Grammar::JsModule);
        assert_eq!(
            attach(
                &parsed,
                &text,
                &mut Recognized::default(),
                &generous(),
                &mut reporter(&text),
                &|| true,
            ),
            Err(ProducerFailure::Cancelled)
        );
        // With no annotation there is nothing to place, and nothing is walked.
        let quiet = ";".repeat(2048);
        let parsed = parse(&allocator, &quiet, Grammar::JsModule);
        assert_eq!(
            attach(
                &parsed,
                &quiet,
                &mut Recognized::default(),
                &generous(),
                &mut reporter(&quiet),
                &|| true,
            ),
            Ok(BTreeMap::new())
        );
    }

    const STATEMENT: Key = (10, 30);

    fn none() -> BTreeSet<Key> {
        BTreeSet::new()
    }

    #[test]
    fn a_lone_annotation_describes_the_one_declaration_its_statement_owns() {
        assert_eq!(target(&[3], STATEMENT, &none(), &[]), Ok(Some(3)));
    }

    #[test]
    fn a_statement_that_declares_two_messages_is_no_target() {
        assert_eq!(
            target(&[3, 4], STATEMENT, &none(), &[]),
            Err(detail::metadata_target_ambiguous())
        );
    }

    #[test]
    fn a_statement_that_declares_nothing_is_no_target() {
        assert_eq!(
            target(&[], STATEMENT, &none(), &[]),
            Err(detail::metadata_target_absent())
        );
        // A record before or after the statement says nothing about it.
        assert_eq!(
            target(&[], STATEMENT, &none(), &[(5, 9), (31, 40)]),
            Err(detail::metadata_target_absent())
        );
    }

    #[test]
    fn a_statement_whose_content_was_reported_is_no_target_and_no_record() {
        assert_eq!(target(&[], STATEMENT, &none(), &[(12, 20)]), Ok(None));
        assert_eq!(target(&[], STATEMENT, &none(), &[(10, 30)]), Ok(None));
    }

    #[test]
    fn a_statement_that_only_uses_a_shared_declaration_is_no_target() {
        let using = BTreeSet::from([STATEMENT]);
        assert_eq!(
            target(&[], STATEMENT, &using, &[(12, 20)]),
            Err(detail::metadata_target_reference())
        );
    }

    #[test]
    fn declarations_are_grouped_under_the_statement_that_owns_them() {
        let (first, second) = ((0, 9), (10, 30));
        assert_eq!(
            own_declarations(&[Some(second), None, Some(first), Some(second)]),
            BTreeMap::from([(first, vec![2]), (second, vec![0, 3])])
        );
    }

    #[test]
    fn what_this_step_reports_does_not_count_as_reported_before_it() {
        // The documentation comment inside the statement is a misspelled
        // annotation, reported here. That record is not what the statement
        // held having been reported, so the annotation before the statement
        // is still reported for describing nothing.
        let text = "/* @intlify {} */\nconst total = /** @intlify {} */ 1\n";
        let allocator = Allocator::default();
        let parsed = parse(&allocator, text, Grammar::JsModule);
        let mut reporter = reporter(text);
        attach(
            &parsed,
            text,
            &mut Recognized::default(),
            &generous(),
            &mut reporter,
            &|| false,
        )
        .unwrap();
        let details: Vec<_> = reporter
            .into_diagnostics()
            .iter()
            .map(|record| record.detail().expect("a detail").as_str())
            .collect();
        assert_eq!(
            details,
            [
                detail::metadata_target_absent().as_str(),
                detail::metadata_comment_form().as_str()
            ]
        );
    }

    #[test]
    fn only_a_block_comment_starting_with_the_marker_is_an_annotation() {
        for (content, block, expected) in [
            (" @intlify {} ", true, Reading::Annotation(" {} ")),
            ("@intlify{}", true, Reading::Annotation("{}")),
            (
                "\n  @intlify\n  {}\n",
                true,
                Reading::Annotation("\n  {}\n"),
            ),
            (" @intlify", true, Reading::Annotation("")),
            (" @intlify {} ", false, Reading::Misspelled),
            ("/ @intlify {}", false, Reading::Misspelled),
            ("* @intlify {} ", true, Reading::Misspelled),
            ("*\n * @intlify {}\n ", true, Reading::Misspelled),
            (" @intlifyish {} ", true, Reading::Ordinary),
            (" see @intlify ", true, Reading::Ordinary),
            (" an ordinary note", false, Reading::Ordinary),
            ("", true, Reading::Ordinary),
        ] {
            assert_eq!(classify(content, block), expected, "{content:?}");
        }
    }
}
