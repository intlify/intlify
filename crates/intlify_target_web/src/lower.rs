// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Lowering one application module: the declarations that need a Localizer
//! move into a factory that receives a locale-bound formatting binding, and
//! everything else stays as written.
//!
//! [`map`] reads what each top-level statement declares and reads, and
//! decides which need a Localizer, given what the units the module imports
//! from say. A declaration needs one when it holds a site that formats or
//! declares a message, or reads a name that needs one. Only those
//! declarations move, in the forms whose evaluation runs no application
//! code, and the factory returns the module's exports among them; the
//! module's other imports, declarations, statements, and exports stay where
//! they are written and are evaluated once, with the module. An import of a
//! name that needs a Localizer is read from the instance of its module for
//! the same Localizer. A statement that runs with the module and reads such
//! a name is refused, as is any declaration that would have to move in
//! another form.
//!
//! Each recognized site is replaced in place: a UI literal and an inline
//! `intent()` call become a call of the binding's `format` with the
//! message's handle and the use's number, `intent(declaration, ...)` keeps
//! the read of its declaration, an `mf2` tag becomes the handle, and
//! `noIntent(value, reason)` becomes the parenthesized value, or, in a
//! development build, a call that records the value and gives it back. A site
//! inside another, as the tag of `intent(mf2`...`)` is, is replaced inside
//! its parent's replacement. The intrinsic imports are removed. Parameter
//! objects and receivers stay where they were, so they evaluate once and in
//! their original order.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{self, Write as _};
use std::ops::Range;

use oxc_allocator::Allocator;
use oxc_ast::ast::{
    Argument, ArrowFunctionExpression, CallExpression, Expression, ImportDeclaration,
    ImportDeclarationSpecifier, Program, Statement,
};
use oxc_ast::AstKind;
use oxc_ast_visit::{walk, Visit};
use oxc_parser::Parser;
use oxc_semantic::Scoping;
use oxc_span::{GetSpan, SourceType, Span};

use self::edit::{apply_ranges, check_nesting, Edit, Part};
use self::map::{Links, UnitMap};
use self::split::{Placement, Split, FACTORY};

mod boundary;
mod edit;
pub mod map;
pub mod named;
mod split;
mod taken;
mod top;

/// One recognized site of the module, by byte range.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Site {
    /// A literal assigned to a UI text property: the literal is replaced.
    UiLiteral {
        /// The literal.
        range: Range<usize>,
        /// The message's handle.
        handle: usize,
        /// The use's number.
        use_index: usize,
    },
    /// An `intent()` call with an inline literal, or an `intentNodes()`
    /// call when it `assembles`: the call is replaced.
    InlineIntent {
        /// The call.
        call: Range<usize>,
        /// The message's handle.
        handle: usize,
        /// The use's number.
        use_index: usize,
        /// Whether the use assembles the message into DOM nodes.
        assembles: bool,
    },
    /// An `intent()` call naming a local `mf2` declaration, or an
    /// `intentNodes()` call when it `assembles`: the call is replaced and
    /// the read of the declaration kept.
    DeclarationUse {
        /// The call.
        call: Range<usize>,
        /// The use's number.
        use_index: usize,
        /// Whether the use assembles the message into DOM nodes.
        assembles: bool,
    },
    /// An `mf2` tagged template: replaced with the message's handle.
    Mf2Declaration {
        /// The tagged template.
        range: Range<usize>,
        /// The message's handle.
        handle: usize,
    },
    /// A `noIntent(value, reason)` call: replaced with the value, recorded
    /// in a development build.
    Exclusion {
        /// The call.
        call: Range<usize>,
    },
}

/// Why a module was not lowered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoweringFailure {
    /// The byte offset the failure is about.
    pub at: usize,
    /// What is wrong.
    pub reason: String,
}

impl fmt::Display for LoweringFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} (at byte {})", self.reason, self.at)
    }
}

/// Lower `source`, whose intrinsics are imported from `modules`, knowing
/// of the units it imports from what `links` says.
///
/// # Errors
///
/// When `source` does not parse, a site is not where it is said to be, or
/// the module needs a Localizer in a form lowering does not take.
pub fn lower_module(
    source: &str,
    source_type: SourceType,
    modules: &[&str],
    sites: &[Site],
    links: &Links,
) -> Result<String, LoweringFailure> {
    lower(source, source_type, modules, sites, links, Build::Plain)
}

/// Lower a unit as [`lower_module`] does, for a development build: each
/// value that `noIntent(value, reason)` keeps as written is passed through
/// `kept`, a function of the module `record`, which gives the value back, so
/// that a page can tell what it shows on purpose from what no one wrote for
/// a reader. `kept` is told, too, when the value is a string written in the
/// source, since a page is given only as many of those as the source holds.
/// A unit without such a call imports nothing.
pub fn lower_module_recording(
    source: &str,
    source_type: SourceType,
    modules: &[&str],
    sites: &[Site],
    links: &Links,
    record: &str,
) -> Result<String, LoweringFailure> {
    lower(
        source,
        source_type,
        modules,
        sites,
        links,
        Build::Recording(record),
    )
}

/// What a lowered unit of a production build asks a Localizer to admit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Admission<'a> {
    /// The link identity of the build.
    pub release: &'a str,
    /// The unit's path below the project root, for a refusal to name it.
    pub unit: &'a str,
}

/// Lower a unit as [`lower_module`] does, for a production build: the
/// factory first asks the binding it is given to admit the build's link
/// identity, so that a Localizer of another build refuses the unit rather
/// than formatting another build's messages by handle.
pub fn lower_module_for_release(
    source: &str,
    source_type: SourceType,
    modules: &[&str],
    sites: &[Site],
    links: &Links,
    admission: Admission<'_>,
) -> Result<String, LoweringFailure> {
    lower(
        source,
        source_type,
        modules,
        sites,
        links,
        Build::Release(admission),
    )
}

/// What a unit is lowered for, which decides what it adds to its own code.
#[derive(Clone, Copy)]
enum Build<'a> {
    /// Nothing.
    Plain,
    /// A development build, which records what stays as written through this
    /// module.
    Recording(&'a str),
    /// A production build, whose link identity the unit asks its binding to
    /// admit.
    Release(Admission<'a>),
}

fn lower(
    source: &str,
    source_type: SourceType,
    modules: &[&str],
    sites: &[Site],
    links: &Links,
    build: Build<'_>,
) -> Result<String, LoweringFailure> {
    let (record, admission) = match build {
        Build::Plain => (None, None),
        Build::Recording(record) => (Some(record), None),
        Build::Release(admission) => (None, Some(admission)),
    };
    let allocator = Allocator::default();
    let program = parse(&allocator, source, source_type)?;
    let semantic = map::semantic(&program);
    let map = UnitMap::read(&program, &semantic, sites);
    let mut calls = Calls::default();
    calls.visit_program(&program);
    let mut names = Names::new(source, semantic.scoping());
    let (binding, handles) = (names.fresh("binding"), names.fresh("handles"));
    // The unit may use the name for something else.
    let factory = names.fresh(FACTORY);
    // Each of the binding's entries is bound only where a use calls it: the
    // formatting entry where a use formats to text, and the assembling one
    // where a use assembles.
    let used = |assembling: bool| {
        sites.iter().any(|site| match site {
            Site::UiLiteral { .. } => !assembling,
            Site::InlineIntent { assembles, .. } | Site::DeclarationUse { assembles, .. } => {
                *assembles == assembling
            }
            Site::Mf2Declaration { .. } | Site::Exclusion { .. } => false,
        })
    };
    let format = used(false).then(|| names.fresh("format"));
    let nodes = used(true).then(|| names.fresh("nodes"));
    let recorded = record
        .filter(|_| {
            sites
                .iter()
                .any(|site| matches!(site, Site::Exclusion { .. }))
        })
        .map(|record| (names.fresh("kept"), record));
    let called = Called {
        format: format.as_deref().unwrap_or_default(),
        nodes: nodes.as_deref().unwrap_or_default(),
        kept: recorded.as_ref().map_or("", |(kept, _)| kept.as_str()),
        handles: &handles,
    };
    let unit = split::Unit {
        source,
        program: &program,
        semantic: &semantic,
        map: &map,
        links,
        modules,
        sites,
        calls: &calls,
    };
    let Split {
        placements,
        mut edits,
        returned,
        bound,
    } = split::split(&unit, &binding, &mut names)?;
    for site in sites {
        edits.push(site_edit(site, &calls, &called)?);
    }
    // A site may lie inside another, as the tag of `intent(mf2`...`)` does,
    // but two sites never cross.
    check_nesting(&mut edits).map_err(|at| failure(at as u32, "two sites overlap"))?;
    boundary::keep_apart(&mut edits, &boundary::statement_starts(&program));
    let mut opening = prologue(
        &factory,
        &binding,
        format.as_deref(),
        nodes.as_deref(),
        &handles,
        admission,
    );
    // A declaration of another unit is this instance's handle of it.
    for (local, handle) in &bound {
        let _ = writeln!(opening, "  const {local} = {handles}[{handle}]");
    }
    let mut lowered = assemble(
        source,
        &map,
        &placements,
        &edits,
        &factory,
        &opening,
        &returned,
    )?;
    if let Some((kept, record)) = recorded {
        // At the end, so that every line before it keeps its number.
        if !lowered.ends_with('\n') {
            lowered.push('\n');
        }
        let _ = writeln!(
            lowered,
            "import {{ kept as {kept} }} from {}",
            quoted(record)
        );
    }
    Ok(lowered)
}

/// The module with every edit applied: what stays, in its order, and then
/// the factory `name`, which opens with `prologue`, holds what moves, in
/// its order, and returns `returned`. A statement's leading text, from the
/// end of the line of the one before, goes with it, except the first
/// statement's, which is the module's own. Without anything that moves or
/// is returned, the module has no factory.
fn assemble(
    source: &str,
    map: &UnitMap,
    placements: &[Placement],
    edits: &[Edit],
    name: &str,
    prologue: &str,
    returned: &[String],
) -> Result<String, LoweringFailure> {
    let mut ranges = Vec::with_capacity(map.statements.len() * 2 + 1);
    let mut previous = 0;
    for (statement, placement) in map.statements.iter().zip(placements) {
        let end = after_newline(source, statement.range.end);
        ranges.push(previous..statement.range.start);
        if *placement != Placement::Remove {
            ranges.push(statement.range.start..end);
        }
        previous = end;
    }
    ranges.push(previous..source.len());
    let written = apply_ranges(source, edits, &ranges).map_err(|at| {
        failure(
            at as u32,
            "a site lies inside text that another site replaces",
        )
    })?;
    let mut texts = written.into_iter();
    let mut out = String::with_capacity(source.len() + 256);
    let mut factory = String::new();
    for (index, placement) in placements.iter().enumerate() {
        let lead = texts.next().expect("a range for each lead");
        let body = if *placement == Placement::Remove {
            String::new()
        } else {
            let body = texts.next().expect("a range for each body");
            // What moves leaves the statements around it side by side, and
            // the factory opens with statements of its own.
            if boundary::continues(&body) {
                format!(";{body}")
            } else {
                body
            }
        };
        match placement {
            Placement::Stay => {
                out.push_str(&lead);
                out.push_str(&body);
            }
            Placement::Move => {
                if index == 0 {
                    out.push_str(&lead);
                } else {
                    factory.push_str(&lead);
                }
                factory.push_str(&body);
                if !factory.ends_with('\n') {
                    factory.push('\n');
                }
            }
            Placement::Remove => out.push_str(&lead),
        }
    }
    out.push_str(&texts.next().expect("a range for the rest"));
    if factory.is_empty() && returned.is_empty() {
        return Ok(out);
    }
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(prologue);
    out.push_str(&factory);
    let _ = write!(out, "  return {{ {} }}\n}}\n", returned.join(", "));
    if name != FACTORY {
        let _ = writeln!(out, "export {{ {name} as {FACTORY} }}");
    }
    Ok(out)
}

/// The names the lowered module calls the binding's members by.
struct Called<'n> {
    format: &'n str,
    nodes: &'n str,
    /// What records a value that stays as written, empty where nothing does.
    kept: &'n str,
    handles: &'n str,
}

/// Parse `source`, which has to parse without a diagnostic.
fn parse<'a>(
    allocator: &'a Allocator,
    source: &'a str,
    source_type: SourceType,
) -> Result<Program<'a>, LoweringFailure> {
    let parsed = Parser::new(allocator, source, source_type).parse();
    if parsed.panicked || !parsed.diagnostics.is_empty() {
        let at = parsed
            .diagnostics
            .first()
            .and_then(|diagnostic| diagnostic.labels.as_ref().first())
            .map_or(0, oxc_diagnostics::LabeledSpan::offset);
        return Err(failure(at, "the module does not parse"));
    }
    Ok(parsed.program)
}

/// Whether `arrow` reads `arguments` where it takes it from the code around
/// it: anywhere but inside a function in it that is not an arrow, which has
/// its own. Inside the factory it would read the factory's arguments, where
/// the module's top level has none. `this` reads the same once moved, since
/// the factory is called as a plain function and `this` is `undefined` at a
/// module's top level too. A class's fields and static blocks count as
/// reading it, which can only refuse more.
fn reads_arguments(arrow: &ArrowFunctionExpression<'_>) -> bool {
    let mut context = Context::default();
    context.visit_arrow_function_expression(arrow);
    context.reads
}

#[derive(Default)]
struct Context {
    /// How many functions that are not arrows enclose the node visited.
    depth: usize,
    reads: bool,
}

impl<'a> Visit<'a> for Context {
    fn enter_node(&mut self, kind: AstKind<'a>) {
        match kind {
            AstKind::Function(_) => self.depth += 1,
            AstKind::IdentifierReference(identifier) if identifier.name == "arguments" => {
                self.reads |= self.depth == 0;
            }
            _ => {}
        }
    }

    fn leave_node(&mut self, kind: AstKind<'a>) {
        if matches!(kind, AstKind::Function(_)) {
            self.depth -= 1;
        }
    }
}

/// `expression` seen through parentheses and TypeScript's assertions, none
/// of which changes its value.
fn unwrapped<'x, 'a>(expression: &'x Expression<'a>) -> &'x Expression<'a> {
    match expression {
        Expression::ParenthesizedExpression(inner) => unwrapped(&inner.expression),
        Expression::TSAsExpression(inner) => unwrapped(&inner.expression),
        Expression::TSSatisfiesExpression(inner) => unwrapped(&inner.expression),
        Expression::TSNonNullExpression(inner) => unwrapped(&inner.expression),
        Expression::TSTypeAssertion(inner) => unwrapped(&inner.expression),
        _ => expression,
    }
}

/// Whether the value of `expression` is made of the strings written in the
/// source alone, whichever of them a condition picks.
fn is_literal(expression: &Expression<'_>) -> bool {
    match unwrapped(expression) {
        Expression::StringLiteral(_) => true,
        Expression::TemplateLiteral(template) => template.expressions.is_empty(),
        Expression::ConditionalExpression(chosen) => {
            is_literal(&chosen.consequent) && is_literal(&chosen.alternate)
        }
        Expression::BinaryExpression(joined) => {
            is_literal(&joined.left) && is_literal(&joined.right)
        }
        _ => false,
    }
}

/// The edit that replaces one site.
fn site_edit(site: &Site, calls: &Calls, called: &Called<'_>) -> Result<Edit, LoweringFailure> {
    let Called {
        format,
        nodes,
        kept,
        handles,
    } = *called;
    // What follows the message and the use's number: the parameter object,
    // or for an assembling use the mapping and then the parameter object,
    // each as written, so each is evaluated once and in its order.
    let rest = |arguments: &[Range<usize>], assembles: bool| {
        let mut parts = Vec::new();
        for argument in arguments.iter().skip(1).take(if assembles { 2 } else { 1 }) {
            parts.push(Part::Text(", ".to_owned()));
            parts.push(Part::Source(argument.clone()));
        }
        parts
    };
    Ok(match site {
        Site::UiLiteral {
            range,
            handle,
            use_index,
        } => Edit {
            range: range.clone(),
            parts: vec![Part::Text(format!(
                "{format}({handles}[{handle}], {use_index})"
            ))],
        },
        Site::InlineIntent {
            call,
            handle,
            use_index,
            assembles,
        } => {
            let arguments = calls.arguments(call)?;
            let callee = if *assembles { nodes } else { format };
            let mut parts = vec![Part::Text(format!(
                "{callee}({handles}[{handle}], {use_index}"
            ))];
            parts.extend(rest(arguments, *assembles));
            parts.push(Part::Text(")".to_owned()));
            Edit {
                range: call.clone(),
                parts,
            }
        }
        Site::DeclarationUse {
            call,
            use_index,
            assembles,
        } => {
            let arguments = calls.arguments(call)?;
            let declaration = arguments
                .first()
                .ok_or_else(|| failure(call.start as u32, "`intent()` names no declaration"))?;
            let callee = if *assembles { nodes } else { format };
            let mut parts = vec![
                Part::Text(format!("{callee}(")),
                Part::Source(declaration.clone()),
                Part::Text(format!(", {use_index}")),
            ];
            parts.extend(rest(arguments, *assembles));
            parts.push(Part::Text(")".to_owned()));
            Edit {
                range: call.clone(),
                parts,
            }
        }
        Site::Mf2Declaration { range, handle } => Edit {
            range: range.clone(),
            parts: vec![Part::Text(format!("{handles}[{handle}]"))],
        },
        Site::Exclusion { call } => {
            let arguments = calls.arguments(call)?;
            let value = arguments
                .first()
                .ok_or_else(|| failure(call.start as u32, "`noIntent()` has no value"))?;
            let end = if !kept.is_empty() && calls.is_literal(call) {
                ", true)"
            } else {
                ")"
            };
            Edit {
                range: call.clone(),
                parts: vec![
                    Part::Text(format!("{kept}(")),
                    Part::Source(value.clone()),
                    Part::Text(end.to_owned()),
                ],
            }
        }
    })
}

/// Whether `source` imports values from `module`. Such a module is lowered
/// even when it uses no intrinsic, so that the import never reaches the
/// runtime. An import that names only types, with `import type` or with
/// `type` on each of its names, is left to the TypeScript compiler.
pub fn imports_values_from(source: &str, source_type: SourceType, module: &str) -> bool {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, source, source_type).parse();
    parsed.program.body.iter().any(|statement| {
        matches!(
            statement,
            Statement::ImportDeclaration(import)
                if import.source.value == module && imports_a_value(import)
        )
    })
}

/// Whether an import binds a value or runs its module: a side-effect or an
/// empty import does, and so does a list of names unless each is a type.
fn imports_a_value(import: &ImportDeclaration<'_>) -> bool {
    import.import_kind.is_value()
        && import.specifiers.as_ref().is_none_or(|specifiers| {
            specifiers.is_empty()
                || specifiers.iter().any(|specifier| match specifier {
                    ImportDeclarationSpecifier::ImportSpecifier(named) => {
                        named.import_kind.is_value()
                    }
                    ImportDeclarationSpecifier::ImportDefaultSpecifier(_)
                    | ImportDeclarationSpecifier::ImportNamespaceSpecifier(_) => true,
                })
        })
}

/// How the factory `name` opens, which is exported where it is declared if it
/// has the name it is exported by.
fn prologue(
    name: &str,
    binding: &str,
    format: Option<&str>,
    nodes: Option<&str>,
    handles: &str,
    admission: Option<Admission<'_>>,
) -> String {
    let entry = |name: Option<&str>, member: &str| {
        name.map_or_else(String::new, |name| {
            format!("  const {name} = {binding}.{member}\n")
        })
    };
    let admitted = admission.map_or_else(String::new, |admission| {
        format!(
            "  {binding}.admit({}, {})\n",
            quoted(admission.release),
            quoted(admission.unit)
        )
    });
    let export = if name == FACTORY { "export " } else { "" };
    format!(
        "{export}function {name}({binding}) {{\n{admitted}{}{}  const {handles} = {binding}.handles\n",
        entry(format, "format"),
        entry(nodes, "nodes")
    )
}

/// `text` as a string literal.
fn quoted(text: &str) -> String {
    serde_json::to_string(text).expect("a string serializes")
}

fn failure(at: u32, reason: &str) -> LoweringFailure {
    LoweringFailure {
        at: at as usize,
        reason: reason.to_owned(),
    }
}

/// The offset after the line break that ends at or after `end`, when only
/// spaces lie between.
fn after_newline(source: &str, end: usize) -> usize {
    let rest = &source[end..];
    let trimmed = rest.trim_start_matches([' ', '\t']);
    if let Some(after) = trimmed.strip_prefix("\r\n") {
        source.len() - after.len()
    } else if let Some(after) = trimmed.strip_prefix('\n') {
        source.len() - after.len()
    } else {
        end
    }
}

/// Every call in the module, by its range, with its arguments' ranges and
/// the name of each argument that is an identifier.
#[derive(Default)]
struct Calls {
    by_range: BTreeMap<(usize, usize), Vec<Range<usize>>>,
    names: BTreeMap<(usize, usize), Vec<Option<String>>>,
    /// Those whose first argument is a string written in the source.
    literal: BTreeSet<(usize, usize)>,
}

impl Calls {
    fn arguments(&self, call: &Range<usize>) -> Result<&[Range<usize>], LoweringFailure> {
        self.by_range
            .get(&(call.start, call.end))
            .map(Vec::as_slice)
            .ok_or_else(|| failure(call.start as u32, "no call is at the recognized site"))
    }

    fn is_literal(&self, call: &Range<usize>) -> bool {
        self.literal.contains(&(call.start, call.end))
    }
}

impl<'a> Visit<'a> for Calls {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        let Span { start, end, .. } = call.span;
        let arguments = call
            .arguments
            .iter()
            .map(|argument| {
                let span = argument.span();
                span.start as usize..span.end as usize
            })
            .collect();
        self.by_range
            .insert((start as usize, end as usize), arguments);
        let names = call
            .arguments
            .iter()
            .map(|argument| match argument.as_expression().map(unwrapped) {
                Some(Expression::Identifier(identifier)) => Some(identifier.name.to_string()),
                _ => None,
            })
            .collect();
        self.names.insert((start as usize, end as usize), names);
        let value = call.arguments.first().and_then(Argument::as_expression);
        if value.is_some_and(is_literal) {
            self.literal.insert((start as usize, end as usize));
        }
        walk::walk_call_expression(self, call);
    }
}

/// Every identifier-like word of the source, and every name it binds or reads,
/// to pick names that capture nothing.
struct Names {
    words: BTreeSet<String>,
}

impl Names {
    fn new(source: &str, scoping: &Scoping) -> Self {
        let mut words = BTreeSet::new();
        let mut current = String::new();
        for character in source.chars() {
            if character == '_' || character == '$' || character.is_alphanumeric() {
                current.push(character);
            } else if !current.is_empty() {
                words.insert(std::mem::take(&mut current));
            }
        }
        if !current.is_empty() {
            words.insert(current);
        }
        // One written with an escape, as `\u{6b}ept` is, is no word of it.
        let read = scoping.root_unresolved_references().keys();
        words.extend(scoping.symbol_names().map(str::to_owned));
        words.extend(read.map(ToString::to_string));
        Self { words }
    }

    /// `base`, or `base` with the smallest number, that no word of the
    /// source spells and no earlier call gave.
    fn fresh(&mut self, base: &str) -> String {
        let mut name = base.to_owned();
        let mut n = 1_usize;
        while self.words.contains(&name) {
            name = format!("{base}{n}");
            n += 1;
        }
        self.words.insert(name.clone());
        name
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const APP: &str = concat!(
        "import { intent, mf2, noIntent } from 'intlify'\n",
        "\n",
        "/* @intlify { \"description\": \"Greeting\" } */\n",
        "const greeting = mf2`Hello {$name}!`\n",
        "\n",
        "export function render(name: string): void {\n",
        "  const save = document.querySelector('#save')!\n",
        "  const first = document.querySelector('#first')!\n",
        "  save.textContent = 'Save'\n",
        "  save.title = intent('Welcome')\n",
        "  first.textContent = intent(greeting, { name })\n",
        "  first.title = noIntent('Intlify', 'Product name')\n",
        "}\n",
    );

    fn range(text: &str, needle: &str) -> Range<usize> {
        let start = text.find(needle).unwrap();
        start..start + needle.len()
    }

    fn sites() -> Vec<Site> {
        vec![
            Site::Mf2Declaration {
                range: range(APP, "mf2`Hello {$name}!`"),
                handle: 2,
            },
            Site::UiLiteral {
                range: range(APP, "'Save'"),
                handle: 0,
                use_index: 0,
            },
            Site::InlineIntent {
                call: range(APP, "intent('Welcome')"),
                handle: 1,
                use_index: 1,
                assembles: false,
            },
            Site::DeclarationUse {
                call: range(APP, "intent(greeting, { name })"),
                use_index: 2,
                assembles: false,
            },
            Site::Exclusion {
                call: range(APP, "noIntent('Intlify', 'Product name')"),
            },
        ]
    }

    #[test]
    fn a_unit_of_a_release_admits_the_release_before_it_reads_the_binding() {
        let plain = lower_module(
            APP,
            SourceType::ts(),
            &["intlify"],
            &sites(),
            &Links::default(),
        )
        .unwrap();
        let released = lower_module_for_release(
            APP,
            SourceType::ts(),
            &["intlify"],
            &sites(),
            &Links::default(),
            Admission {
                release: "sha256:00",
                unit: "src/app.ts",
            },
        )
        .unwrap();
        assert_eq!(
            released,
            plain.replace(
                "export function createApplication(binding) {\n",
                "export function createApplication(binding) {\n  binding.admit(\"sha256:00\", \"src/app.ts\")\n"
            )
        );
        assert!(!plain.contains("admit"), "{plain}");
    }

    /// `source` lowered for a development build that records with the module
    /// `virtual:record`.
    fn recording(source: &str, sites: &[Site]) -> String {
        lower_module_recording(
            source,
            SourceType::ts(),
            &["intlify"],
            sites,
            &Links::default(),
            "virtual:record",
        )
        .unwrap()
    }

    /// The site of the first `noIntent()` of `source`, written as `call`.
    fn keeping(source: &str, call: &str) -> [Site; 1] {
        [Site::Exclusion {
            call: range(source, call),
        }]
    }

    #[test]
    fn a_unit_of_a_development_build_records_what_it_keeps() {
        let plain = lower_module(
            APP,
            SourceType::ts(),
            &["intlify"],
            &sites(),
            &Links::default(),
        )
        .unwrap();
        let changed = plain.replace(" = ('Intlify')\n", " = kept('Intlify', true)\n");
        assert_ne!(changed, plain);
        assert_eq!(
            recording(APP, &sites()),
            format!("{changed}import {{ kept as kept }} from \"virtual:record\"\n")
        );
    }

    #[test]
    fn a_unit_that_keeps_nothing_records_nothing() {
        let source = "import { intent } from 'intlify'\nexport const save = () => intent('Save')\n";
        let sites = [Site::InlineIntent {
            call: range(source, "intent('Save')"),
            handle: 0,
            use_index: 0,
            assembles: false,
        }];
        let plain = lower_module(
            source,
            SourceType::ts(),
            &["intlify"],
            &sites,
            &Links::default(),
        )
        .unwrap();
        assert_eq!(recording(source, &sites), plain);
    }

    #[test]
    fn the_record_has_a_name_the_unit_does_not_use() {
        let source = "import { noIntent } from 'intlify'\nconst kept = noIntent('Ada', 'A name')\nexport { kept }\n";
        assert_eq!(
            recording(source, &keeping(source, "noIntent('Ada', 'A name')")),
            "const kept = kept1('Ada', true)\nexport { kept }\nimport { kept as kept1 } from \"virtual:record\"\n"
        );
    }

    #[test]
    fn the_record_has_no_name_the_unit_writes_with_an_escape() {
        for line in [
            "const \\u006bept = 1\n",
            // One of the page's own, which the unit only reads.
            "console.log(\\u{6b}ept)\n",
        ] {
            let source = format!(
                "import {{ noIntent }} from 'intlify'\n{line}export const brand = noIntent('Ada', 'A name')\n"
            );
            assert_eq!(
                recording(&source, &keeping(&source, "noIntent('Ada', 'A name')")),
                format!(
                    "{line}export const brand = kept1('Ada', true)\nimport {{ kept as kept1 }} from \"virtual:record\"\n"
                )
            );
        }
    }

    #[test]
    fn the_record_is_imported_after_a_last_line_without_a_line_break() {
        let source =
            "import { noIntent } from 'intlify'\nexport const brand = noIntent('Ada', 'A name')";
        assert_eq!(
            recording(source, &keeping(source, "noIntent('Ada', 'A name')")),
            "export const brand = kept('Ada', true)\nimport { kept as kept } from \"virtual:record\"\n"
        );
    }

    #[test]
    fn a_value_written_in_the_source_is_told_from_one_the_page_is_given() {
        let lowered = |value: &str| {
            let call = format!("noIntent({value}, 'Why')");
            let source =
                format!("import {{ noIntent }} from 'intlify'\nexport const shown = {call}\n");
            let lowered = recording(&source, &keeping(&source, &call));
            let line = lowered.lines().next().unwrap();
            line["export const shown = ".len()..].to_owned()
        };
        for value in [
            "'Ada'",
            "`Ada`",
            "('Ada')",
            "'Ada' as const",
            "early ? 'Ada' : `Bea`",
            "early ? 'Ada' : late ? 'Bea' : 'Cleo'",
            "'<b>' + 'Ada' + `</b>`",
        ] {
            assert_eq!(lowered(value), format!("kept({value}, true)"), "{value}");
        }
        for value in [
            "name",
            "`Ada ${name}`",
            "early ? 'Ada' : name",
            "early ? name : 'Ada'",
            "'Ada ' + name",
            "name + ' Ada'",
            "name || 'Ada'",
            "'Ada'.trim()",
        ] {
            assert_eq!(lowered(value), format!("kept({value})"), "{value}");
        }
    }

    #[test]
    fn a_module_without_a_final_line_break_closes_the_factory_on_its_own_line() {
        let source = APP.trim_end();
        let lowered = lower_module(
            source,
            SourceType::ts(),
            &["intlify"],
            &sites(),
            &Links::default(),
        )
        .unwrap();
        assert!(lowered.ends_with("  first.title = ('Intlify')\n}\n  return { render }\n}\n"));
    }

    #[test]
    fn the_module_becomes_a_factory_with_each_site_replaced() {
        assert_eq!(
            lower_module(
                APP,
                SourceType::ts(),
                &["intlify"],
                &sites(),
                &Links::default()
            )
            .unwrap(),
            concat!(
                "export function createApplication(binding) {\n",
                "  const format = binding.format\n",
                "  const handles = binding.handles\n",
                "\n",
                "/* @intlify { \"description\": \"Greeting\" } */\n",
                "const greeting = handles[2]\n",
                "\n",
                "function render(name: string): void {\n",
                "  const save = document.querySelector('#save')!\n",
                "  const first = document.querySelector('#first')!\n",
                "  save.textContent = format(handles[0], 0)\n",
                "  save.title = format(handles[1], 1)\n",
                "  first.textContent = format(greeting, 2, { name })\n",
                "  first.title = ('Intlify')\n",
                "}\n",
                "  return { render }\n",
                "}\n",
            )
        );
    }

    #[test]
    fn a_unit_has_its_own_by_the_name_of_the_factory() {
        let imported = "import { createApplication } from './app'\n";
        for own in [
            imported,
            "function createApplication() {}\n",
            // Its text says the name with an escape.
            "import { \\u0063reateApplication } from './app'\n",
        ] {
            let source = format!(
                "import {{ intent }} from 'intlify'\n{own}export function save() {{\n  return intent('Save')\n}}\n"
            );
            let sites = [Site::InlineIntent {
                call: range(&source, "intent('Save')"),
                handle: 0,
                use_index: 0,
                assembles: false,
            }];
            let ts = SourceType::ts();
            let lowered =
                lower_module(&source, ts, &["intlify"], &sites, &Links::default()).unwrap();
            assert_eq!(
                lowered,
                format!(
                    "{own}function createApplication1(binding) {{\n  const format = binding.format\n  const handles = binding.handles\nfunction save() {{\n  return format(handles[0], 0)\n}}\n  return {{ save }}\n}}\nexport {{ createApplication1 as createApplication }}\n"
                )
            );
        }
    }

    #[test]
    fn generated_names_capture_nothing_the_module_spells() {
        generated_names_capture_no("const format = 1");
    }

    #[test]
    fn generated_names_capture_nothing_the_module_spells_with_an_escape() {
        generated_names_capture_no("const f\\u006frmat = 1");
    }

    fn generated_names_capture_no(declared: &str) {
        let source = APP.replace("const first", &format!("{declared}\n  const first"));
        let sites: Vec<Site> = sites()
            .into_iter()
            .map(|site| shift(site, &source))
            .collect();
        let lowered = lower_module(
            &source,
            SourceType::ts(),
            &["intlify"],
            &sites,
            &Links::default(),
        )
        .unwrap();
        assert!(lowered.contains("const format1 = binding.format"));
        assert!(lowered.contains("save.textContent = format1(handles[0], 0)"));
    }

    fn shift(site: Site, source: &str) -> Site {
        let moved = |old: &Range<usize>| range(source, &APP[old.clone()]);
        match site {
            Site::Mf2Declaration { range: r, handle } => Site::Mf2Declaration {
                range: moved(&r),
                handle,
            },
            Site::UiLiteral {
                range: r,
                handle,
                use_index,
            } => Site::UiLiteral {
                range: moved(&r),
                handle,
                use_index,
            },
            Site::InlineIntent {
                call,
                handle,
                use_index,
                assembles,
            } => Site::InlineIntent {
                call: moved(&call),
                handle,
                use_index,
                assembles,
            },
            Site::DeclarationUse {
                call,
                use_index,
                assembles,
            } => Site::DeclarationUse {
                call: moved(&call),
                use_index,
                assembles,
            },
            Site::Exclusion { call } => Site::Exclusion { call: moved(&call) },
        }
    }

    /// The reason a top-level declaration that needs a Localizer is refused
    /// for a value it may not hold.
    const HOLDS_ONLY: &str = "a top-level declaration that needs a Localizer may hold only";
    /// The reason it is refused for a call.
    const CALLS: &str =
        "a top-level declaration that needs a Localizer may not call anything but `noIntent()`";
    /// The reason a class that needs a Localizer is refused.
    const CLASS: &str = "a top-level class that needs a Localizer";

    #[test]
    fn a_module_that_needs_a_localizer_where_lowering_cannot_move_it_is_refused() {
        // Each source holds one `intent('Hi')` or `mf2` tag, a site.
        for (label, source, reason) in [
            (
                "a statement that formats",
                "document.title = intent('Hi')\n",
                "this statement runs once, when the module is evaluated, and formats a message",
            ),
            (
                "a statement that reads a name that formats",
                "const label = () => intent('Hi')\nconsole.log(label())\n",
                "this statement runs once, when the module is evaluated, and reads `label`",
            ),
            (
                "a `let`",
                "let label = mf2`Hi`\n",
                "a `let` or `var` declaration that needs a Localizer",
            ),
            (
                "a call beside the message",
                "const label = { text: intent('Hi'), at: Date.now() }\n",
                "a top-level declaration that needs a Localizer may not call anything but `noIntent()`",
            ),
            (
                "a destructuring `const`",
                "const { a } = { a: intent('Hi') }\n",
                "a top-level `const` that needs a Localizer binds one name to a value",
            ),
            (
                "a static block",
                "class App { static { console.log(1) } render() { return intent('Hi') } }\n",
                "a top-level class that needs a Localizer",
            ),
            (
                "a computed key",
                "class App { ['render']() { return intent('Hi') } }\n",
                "a top-level class that needs a Localizer",
            ),
            (
                "a static field that calls",
                "class App { static at = Date.now(); render() { return intent('Hi') } }\n",
                "a top-level declaration that needs a Localizer may not call anything",
            ),
            (
                "an enum",
                "enum Label { Hi = intent('Hi') }\n",
                "only a function, a class, or a `const` may need a Localizer at the top level",
            ),
            (
                "a template with a placeholder",
                "const label = { a: `${x}`, b: intent('Hi') }\n",
                HOLDS_ONLY,
            ),
            (
                "a tagged template that is no message",
                "const greeting = mf2`Hi`\nconst label = { a: html`x`, b: greeting }\n",
                HOLDS_ONLY,
            ),
            (
                "a name declared after it",
                "const label = { a: later, b: intent('Hi') }\nconst later = 1\n",
                HOLDS_ONLY,
            ),
            (
                "a global",
                "const label = { a: location, b: intent('Hi') }\n",
                HOLDS_ONLY,
            ),
            (
                "a computed property name",
                "const label = { [key]: intent('Hi') }\n",
                HOLDS_ONLY,
            ),
            (
                "a spread",
                "const label = { ...rest, b: intent('Hi') }\n",
                HOLDS_ONLY,
            ),
            (
                "a member read",
                "const label = { a: Math.PI, b: intent('Hi') }\n",
                HOLDS_ONLY,
            ),
            (
                "an arrow that reads `arguments`",
                "const label = { a: () => arguments, b: intent('Hi') }\n",
                HOLDS_ONLY,
            ),
            (
                "an arrow that reads `arguments` after a function",
                "const label = { a: () => [function () {}, arguments], b: intent('Hi') }\n",
                HOLDS_ONLY,
            ),
            (
                "a call in an array",
                "const labels = [intent('Hi'), Date.now()]\n",
                CALLS,
            ),
            (
                "an exported `const` that calls",
                "export const label = { at: Date.now(), text: intent('Hi') }\n",
                CALLS,
            ),
            (
                "a default value that calls",
                "export default { at: Date.now(), text: intent('Hi') }\n",
                CALLS,
            ),
            (
                "an exported enum",
                "export enum Label { Hi = intent('Hi') }\n",
                "only a function, a class, or a `const` may need a Localizer at the top level",
            ),
            (
                "an exported class with a static block",
                "export class App { static { go() } render() { return intent('Hi') } }\n",
                CLASS,
            ),
            (
                "a default class with a static block",
                "export default class { static { go() } render() { return intent('Hi') } }\n",
                CLASS,
            ),
            (
                "a decorated class",
                "@sealed class App { render() { return intent('Hi') } }\n",
                CLASS,
            ),
            (
                "a class that extends a global",
                "class App extends HTMLElement { render() { return intent('Hi') } }\n",
                CLASS,
            ),
            (
                "a class that extends a call",
                "class App extends mixin(Base) { render() { return intent('Hi') } }\n",
                CLASS,
            ),
            (
                "a decorated method",
                "class App { @bound render() { return intent('Hi') } }\n",
                CLASS,
            ),
            (
                "a computed field",
                "class App { ['x'] = 1; render() { return intent('Hi') } }\n",
                CLASS,
            ),
            (
                "a decorated field",
                "class App { @tracked x = 1; render() { return intent('Hi') } }\n",
                CLASS,
            ),
            (
                "a computed accessor",
                "class App { accessor ['x'] = 1; render() { return intent('Hi') } }\n",
                CLASS,
            ),
            (
                "a decorated accessor",
                "class App { @tracked accessor x = 1; render() { return intent('Hi') } }\n",
                CLASS,
            ),
            (
                "a static accessor that calls",
                "class App { static accessor at = Date.now(); render() { return intent('Hi') } }\n",
                CALLS,
            ),
        ] {
            let site = if source.contains("mf2`Hi`") {
                Site::Mf2Declaration {
                    range: range(source, "mf2`Hi`"),
                    handle: 0,
                }
            } else {
                Site::InlineIntent {
                    call: range(source, "intent('Hi')"),
                    handle: 0,
                    use_index: 0,
                    assembles: false,
                }
            };
            let failure = lower_module(
                source,
                SourceType::ts(),
                &["intlify"],
                &[site],
                &Links::default(),
            )
            .unwrap_err();
            assert!(failure.reason.starts_with(reason), "{label}: {failure}");
        }
        assert!(lower_module(
            "export function render( {}\n",
            SourceType::ts(),
            &["intlify"],
            &[],
            &Links::default()
        )
        .is_err());
        let failure = lower_module(
            "export function createApplication() {}\n",
            SourceType::ts(),
            &["intlify"],
            &[],
            &Links::default(),
        )
        .unwrap_err();
        assert!(
            failure
                .reason
                .starts_with("`createApplication` is the name"),
            "{failure}"
        );
    }

    #[test]
    fn a_stop_that_asks_for_a_function_says_who_calls_it() {
        let inline = |source: &str, call: &str| Site::InlineIntent {
            call: range(source, call),
            handle: 0,
            use_index: 0,
            assembles: false,
        };
        for (label, source, call) in [
            (
                "a statement that formats",
                "document.title = intent('Hi')\n",
                "intent('Hi')",
            ),
            (
                "a statement that reads a name that formats",
                "const label = () => intent('Hi')\nconsole.log(label())\n",
                "intent('Hi')",
            ),
            (
                "a value that calls a function that formats",
                "const label = () => intent('Hi')\nconst shown = label()\n",
                "intent('Hi')",
            ),
            (
                "a value that spreads",
                "const labels = [intent('Hi'), ...[]]\n",
                "intent('Hi')",
            ),
            (
                "an `intent()` with a parameter object",
                "const label = intent('Hi {$n}', { n: 1 })\n",
                "intent('Hi {$n}', { n: 1 })",
            ),
            (
                "a custom element",
                "class Card extends HTMLElement {\n  label = intent('Hi')\n}\n",
                "intent('Hi')",
            ),
        ] {
            let failure = lower_module(
                source,
                SourceType::ts(),
                &["intlify"],
                &[inline(source, call)],
                &Links::default(),
            )
            .unwrap_err();
            assert!(
                failure.reason.ends_with(
                    " that another module calls through a Localizer, such as `localizer.instantiate(page).render()`"
                ),
                "{label}: {failure}"
            );
        }
    }

    #[test]
    fn a_top_level_const_that_needs_a_localizer_may_hold_each_admitted_value() {
        // Creating it runs no code of the application.
        let source = concat!(
            "import { LIMIT } from './limits'\n",
            "const before = 1\n",
            "const table = {\n",
            "  f: function () { return 1 },\n",
            "  a: () => [function () { return arguments }],\n",
            "  s: 's', n: 1, m: -1, b: 1n, c: -1n, t: true, z: null, r: /x/, q: `q`,\n",
            "  i: LIMIT, d: before, x: intent('Hi'),\n",
            "  o: { y: [1, , 2] },\n",
            "  get g() { return 1 },\n",
            "}\n",
            "export { table }\n",
        );
        let lowered = lower_linked(source, &[]).unwrap_or_else(|failure| panic!("{failure}"));
        assert!(lowered.ends_with("  return { table }\n}\n"), "{lowered}");
    }

    /// The lowering of `source`, whose `intent('Hi')` and each call of
    /// `noIntent()` are sites.
    fn lower_with_kept(source: &str) -> Result<String, LoweringFailure> {
        let hi = range(source, "intent('Hi')");
        let mut sites = vec![Site::InlineIntent {
            call: hi,
            handle: 0,
            use_index: 0,
            assembles: false,
        }];
        sites.extend(source.match_indices("noIntent(").map(|(start, _)| {
            let end = start + source[start..].find("'why')").unwrap() + "'why')".len();
            Site::Exclusion { call: start..end }
        }));
        lower_module(
            source,
            SourceType::ts(),
            &["intlify"],
            &sites,
            &Links::default(),
        )
    }

    #[test]
    fn a_top_level_declaration_may_hold_a_value_kept_as_written_beside_a_message() {
        for source in [
            "const tab = { id: noIntent('privacy', 'why'), title: intent('Hi') }\nexport { tab }\n",
            "const tabs = [noIntent(['a', -1], 'why'), intent('Hi')]\nexport { tabs }\n",
            "export class Panel {\n  static names = [noIntent('open', 'why')]\n  title() { return intent('Hi') }\n}\n",
        ] {
            let lowered = lower_with_kept(source).unwrap_or_else(|failure| panic!("{failure}"));
            assert!(!lowered.contains("why"), "{lowered}");
        }
    }

    #[test]
    fn a_value_kept_as_written_may_be_no_other_than_one_written_alone() {
        for (kept, reason) in [
            ("Date.now()", CALLS),
            ("location", HOLDS_ONLY),
            ("[later]", HOLDS_ONLY),
            ("-later", HOLDS_ONLY),
            ("~1", HOLDS_ONLY),
        ] {
            let source =
                format!("const tab = {{ id: noIntent({kept}, 'why'), title: intent('Hi') }}\n");
            let failure = lower_with_kept(&source).unwrap_err();
            assert!(failure.reason.starts_with(reason), "{kept}: {failure}");
        }
    }

    #[test]
    fn a_call_beside_a_value_kept_as_written_is_refused_as_any_other() {
        let failure = lower_with_kept(
            "const tab = { id: noIntent('a', 'why'), at: day(1), title: intent('Hi') }\n",
        )
        .unwrap_err();
        assert!(failure.reason.starts_with(CALLS), "{failure}");
    }

    #[test]
    fn a_top_level_const_may_hold_a_use_of_one_declaration_but_not_a_choice() {
        let lower = |source: &str, call: &str| {
            let sites = [
                Site::Mf2Declaration {
                    range: range(source, "mf2`A`"),
                    handle: 0,
                },
                Site::Mf2Declaration {
                    range: range(source, "mf2`B`"),
                    handle: 1,
                },
                Site::DeclarationUse {
                    call: range(source, call),
                    use_index: 0,
                    assembles: false,
                },
            ];
            lower_module(
                source,
                SourceType::ts(),
                &["intlify"],
                &sites,
                &Links::default(),
            )
        };
        let one = "const a = mf2`A`\nconst b = mf2`B`\nexport const label = intent(a)\n";
        assert!(lower(one, "intent(a)").is_ok());
        let choice =
            "const a = mf2`A`\nconst b = mf2`B`\nexport const label = intent(flag ? a : b)\n";
        let failure = lower(choice, "intent(flag ? a : b)").unwrap_err();
        assert!(
            failure.reason.starts_with(
                "an `intent()` with a parameter object, an `intent()` choosing among declarations"
            ),
            "{failure}"
        );
    }

    #[test]
    fn the_factory_starts_on_a_line_of_its_own() {
        let lowered = lower_linked(
            "export function show() { return intent('Hi') }\nconst LIMIT = 1",
            &[],
        )
        .unwrap();
        assert!(
            lowered.starts_with("const LIMIT = 1\nexport function createApplication"),
            "{lowered}"
        );
    }

    #[test]
    fn text_after_the_last_statement_stays() {
        let lowered = lower_linked(
            "export function show() { return intent('Hi') }\n// The end.\n",
            &[],
        )
        .unwrap();
        assert!(
            lowered.starts_with("// The end.\nexport function createApplication"),
            "{lowered}"
        );
    }

    #[test]
    fn an_imported_default_passed_on_by_an_export_list_is_read_from_its_instance() {
        let lowered = lower_linked(
            "import show from './inbox'\nexport { show }\n",
            &[("./inbox", &["default"])],
        )
        .unwrap();
        assert!(
            lowered.ends_with(
                "  return { get show() { return binding.instanceOf(unit).default } }\n}\n"
            ),
            "{lowered}"
        );
    }

    #[test]
    fn what_needs_no_localizer_stays_as_written_and_runs_once() {
        let source = concat!(
            "/* header */\n",
            "import { intent } from 'intlify'\n",
            "import { clamp } from './clamp'\n",
            "\n",
            "const LIMIT = 99\n",
            "let count = 0\n",
            "console.log('loaded')\n",
            "\n",
            "/** The label. */\n",
            "export function label(n: number): string {\n",
            "  count += 1\n",
            "  return intent('{$n} left', { n: clamp(n, LIMIT) })\n",
            "}\n",
            "\n",
            "export const MAX = LIMIT\n",
        );
        let sites = [Site::InlineIntent {
            call: range(source, "intent('{$n} left', { n: clamp(n, LIMIT) })"),
            handle: 3,
            use_index: 7,
            assembles: false,
        }];
        assert_eq!(
            lower_module(
                source,
                SourceType::ts(),
                &["intlify"],
                &sites,
                &Links::default()
            )
            .unwrap(),
            concat!(
                "/* header */\n",
                "import { clamp } from './clamp'\n",
                "\n",
                "const LIMIT = 99\n",
                "let count = 0\n",
                "console.log('loaded')\n",
                "\n",
                "export const MAX = LIMIT\n",
                "export function createApplication(binding) {\n",
                "  const format = binding.format\n",
                "  const handles = binding.handles\n",
                "\n",
                "/** The label. */\n",
                "function label(n: number): string {\n",
                "  count += 1\n",
                "  return format(handles[3], 7, { n: clamp(n, LIMIT) })\n",
                "}\n",
                "  return { label }\n",
                "}\n",
            )
        );
    }

    #[test]
    fn a_module_that_needs_no_localizer_has_no_factory() {
        let source = "import { noIntent } from 'intlify'\nexport const brand = noIntent('Intlify', 'Product name')\n";
        let sites = [Site::Exclusion {
            call: range(source, "noIntent('Intlify', 'Product name')"),
        }];
        assert_eq!(
            lower_module(
                source,
                SourceType::ts(),
                &["intlify"],
                &sites,
                &Links::default()
            )
            .unwrap(),
            "export const brand = ('Intlify')\n"
        );
    }

    #[test]
    fn a_top_level_table_of_messages_formats_once_for_each_instance() {
        let source = concat!(
            "import { intent, mf2 } from 'intlify'\n",
            "const saved = mf2`Saved`\n",
            "export const labels = { save: intent('Save'), saved: intent(saved), list: [intent('A')] }\n",
        );
        let sites = [
            Site::Mf2Declaration {
                range: range(source, "mf2`Saved`"),
                handle: 0,
            },
            Site::InlineIntent {
                call: range(source, "intent('Save')"),
                handle: 1,
                use_index: 0,
                assembles: false,
            },
            Site::DeclarationUse {
                call: range(source, "intent(saved)"),
                use_index: 1,
                assembles: false,
            },
            Site::InlineIntent {
                call: range(source, "intent('A')"),
                handle: 2,
                use_index: 2,
                assembles: false,
            },
        ];
        let lowered = lower_module(
            source,
            SourceType::ts(),
            &["intlify"],
            &sites,
            &Links::default(),
        )
        .unwrap();
        assert!(lowered.contains(
            "const labels = { save: format(handles[1], 0), saved: format(saved, 1), list: [format(handles[2], 2)] }\n"
        ));
        assert!(lowered.ends_with("  return { labels }\n}\n"), "{lowered}");
    }

    /// `source`, whose `intent('Hi')` is a site, lowered knowing that the
    /// units its specifiers name export `needing`.
    fn lower_linked(source: &str, needing: &[(&str, &[&str])]) -> Result<String, LoweringFailure> {
        let links = Links {
            needing: needing
                .iter()
                .map(|(specifier, names)| {
                    (
                        (*specifier).to_owned(),
                        names.iter().map(|name| (*name).to_owned()).collect(),
                    )
                })
                .collect(),
            declarations: BTreeMap::new(),
        };
        let sites: Vec<Site> = source
            .find("intent('Hi')")
            .map(|start| Site::InlineIntent {
                call: start..start + "intent('Hi')".len(),
                handle: 0,
                use_index: 0,
                assembles: false,
            })
            .into_iter()
            .collect();
        lower_module(source, SourceType::ts(), &["intlify"], &sites, &links)
    }

    #[test]
    fn an_imported_name_that_needs_a_localizer_is_read_from_its_units_instance() {
        let source = concat!(
            "import show, { label, LIMIT } from './inbox'\n",
            "export class App {\n",
            "  render(n: number) { return { label, text: label(n), max: LIMIT, again: show } }\n",
            "}\n",
        );
        assert_eq!(
            lower_linked(source, &[("./inbox", &["default", "label"])]).unwrap(),
            concat!(
                "import * as unit from './inbox'\n",
                "import { LIMIT } from './inbox'\n",
                "export function createApplication(binding) {\n",
                "  const handles = binding.handles\n",
                "class App {\n",
                "  render(n: number) { return { label: (0, binding.instanceOf(unit).label), text: (0, binding.instanceOf(unit).label)(n), max: LIMIT, again: (0, binding.instanceOf(unit).default) } }\n",
                "}\n",
                "  return { App }\n",
                "}\n",
            )
        );
    }

    #[test]
    fn an_import_of_only_names_that_need_a_localizer_becomes_its_namespace() {
        let source = "import { label } from './inbox'\nimport { other } from './inbox'\nexport function show() { return [label(), other()] }\n";
        let lowered = lower_linked(source, &[("./inbox", &["label", "other"])]).unwrap();
        assert!(
            lowered.starts_with(
                "import * as unit from './inbox'\n\nexport function createApplication"
            ),
            "{lowered}"
        );
        assert!(lowered.contains(
            "[(0, binding.instanceOf(unit).label)(), (0, binding.instanceOf(unit).other)()]"
        ));
        // A namespace the unit binds already is read through.
        let source = "import * as inbox from './inbox'\nimport { label } from './inbox'\nexport function show() { return label() }\n";
        let lowered = lower_linked(source, &[("./inbox", &["label"])]).unwrap();
        assert!(
            lowered.starts_with(
                "import * as inbox from './inbox'\n\nexport function createApplication"
            ),
            "{lowered}"
        );
        assert!(lowered.contains("return (0, binding.instanceOf(inbox).label)()"));
    }

    #[test]
    fn a_read_that_starts_a_statement_is_kept_apart_from_the_one_before() {
        // Without a semicolon, `(0, …)` would call what the line before
        // returns; after `)` of a head, or `=>`, nothing is continued.
        let source = concat!(
            "import { a, b } from './parts'\n",
            "export function show(flag: boolean) {\n",
            "  a()\n",
            "  b()\n",
            "  if (flag) a()\n",
            "  const later = () => b()\n",
            "  return later\n",
            "}\n",
        );
        let lowered = lower_linked(source, &[("./parts", &["a", "b"])]).unwrap();
        assert!(
            lowered.contains(concat!(
                "  ;(0, binding.instanceOf(unit).a)()\n",
                "  ;(0, binding.instanceOf(unit).b)()\n",
                "  if (flag) (0, binding.instanceOf(unit).a)()\n",
                "  const later = () => (0, binding.instanceOf(unit).b)()\n",
            )),
            "{lowered}"
        );
    }

    #[test]
    fn an_excluded_value_that_starts_a_statement_is_kept_apart_from_the_one_before() {
        let source = "import { noIntent } from 'intlify'\nexport function size(detail: string) {\n  let n = 0\n  noIntent(detail, 'Server text').length\n  return n\n}\n";
        let sites = [Site::Exclusion {
            call: range(source, "noIntent(detail, 'Server text')"),
        }];
        let lowered = lower_module(
            source,
            SourceType::ts(),
            &["intlify"],
            &sites,
            &Links::default(),
        )
        .unwrap();
        assert!(
            lowered.contains("  let n = 0\n  ;(detail).length\n"),
            "{lowered}"
        );
    }

    #[test]
    fn a_statement_that_what_moves_leaves_beside_another_is_kept_apart() {
        let source = concat!(
            "import { intent } from 'intlify'\n",
            "const parts = [1, 2]\n",
            "export function label() { return intent('Hi') }\n",
            "[3, 4].forEach(n => parts.push(n))\n",
        );
        let lowered = lower_linked(source, &[]).unwrap();
        assert!(
            lowered.starts_with(concat!(
                "const parts = [1, 2]\n",
                ";[3, 4].forEach(n => parts.push(n))\n",
                "export function createApplication(binding) {\n",
            )),
            "{lowered}"
        );
    }

    /// `source`, whose `intent(greeting, …)` is a use, lowered knowing that
    /// `./messages` exports the declaration `greeting` at handle 7 and the
    /// names `needing`.
    fn lower_declared(source: &str, needing: &[&str]) -> String {
        let call = source
            .find("intent(greeting")
            .map(|start| start..start + source[start..].find(')').unwrap() + 1)
            .unwrap();
        let links = Links {
            needing: BTreeMap::from([(
                "./messages".to_owned(),
                needing
                    .iter()
                    .map(|name| (*name).to_owned())
                    .chain(["greeting".to_owned()])
                    .collect(),
            )]),
            declarations: BTreeMap::from([("greeting".to_owned(), 7)]),
        };
        let sites = [Site::DeclarationUse {
            call,
            use_index: 0,
            assembles: false,
        }];
        lower_module(source, SourceType::ts(), &["intlify"], &sites, &links)
            .unwrap_or_else(|failure| panic!("{failure}\n{source}"))
    }

    #[test]
    fn an_imported_declaration_is_bound_to_its_handle_in_the_factory() {
        assert_eq!(
            lower_declared(
                "import { greeting } from './messages'\nexport function show() { return intent(greeting) }\n",
                &[],
            ),
            concat!(
                "import './messages'\n",
                "export function createApplication(binding) {\n",
                "  const format = binding.format\n",
                "  const handles = binding.handles\n",
                "  const greeting = handles[7]\n",
                "function show() { return format(greeting, 0) }\n",
                "  return { show }\n",
                "}\n",
            )
        );
    }

    #[test]
    fn an_imported_declaration_leaves_the_rest_of_its_import() {
        // Beside a name that needs a Localizer, read through the namespace.
        let lowered = lower_declared(
            "import { greeting, label } from './messages'\nexport function show() { return [intent(greeting), label()] }\n",
            &["label"],
        );
        assert!(
            lowered.starts_with(
                "import * as unit from './messages'\nexport function createApplication"
            ),
            "{lowered}"
        );
        assert!(
            lowered.contains("  const greeting = handles[7]\n"),
            "{lowered}"
        );
        assert!(
            lowered.contains("[format(greeting, 0), (0, binding.instanceOf(unit).label)()]"),
            "{lowered}"
        );
        // Beside a name that needs none, which stays imported.
        let lowered = lower_declared(
            "import { LIMIT, greeting } from './messages'\nexport function show() { return [LIMIT, intent(greeting)] }\n",
            &[],
        );
        assert!(
            lowered.starts_with("import { LIMIT } from './messages'\n"),
            "{lowered}"
        );
    }

    #[test]
    fn an_imported_declaration_the_unit_exports_is_returned_as_bound() {
        let lowered = lower_declared(
            "import { greeting } from './messages'\nexport { greeting as hello }\nexport function show() { return intent(greeting) }\n",
            &[],
        );
        assert!(
            lowered.contains("  return { hello: greeting, show }\n"),
            "{lowered}"
        );
    }

    #[test]
    fn an_imported_declaration_is_bound_by_its_local_name_however_it_is_imported() {
        for import in [
            "import greeting from './messages'",
            "import { welcome as greeting } from './messages'",
        ] {
            let lowered = lower_declared(
                &format!("{import}\nexport function show() {{ return intent(greeting) }}\n"),
                &["default", "welcome"],
            );
            assert!(
                lowered.starts_with("import './messages'\nexport function createApplication"),
                "{lowered}"
            );
            assert!(
                lowered.contains("  const greeting = handles[7]\n"),
                "{lowered}"
            );
        }
    }

    #[test]
    fn a_bound_declaration_reads_the_handles_by_their_fresh_name() {
        let lowered = lower_declared(
            "import { greeting } from './messages'\nexport function show(handles: unknown) { return [handles, intent(greeting)] }\n",
            &[],
        );
        assert!(
            lowered
                .contains("  const handles1 = binding.handles\n  const greeting = handles1[7]\n"),
            "{lowered}"
        );
    }

    #[test]
    fn exports_that_need_a_localizer_are_returned_by_the_factory() {
        let source = concat!(
            "import { label } from './inbox'\n",
            "const LIMIT = 1\n",
            "function local() { return intent('Hi') }\n",
            "export { local as shown, LIMIT, label }\n",
            "export { other as passed, kept } from './other'\n",
            "export * from './all'\n",
            "export const count = 1\n",
        );
        let lowered = lower_linked(
            source,
            &[
                ("./inbox", &["label"]),
                ("./other", &["other"]),
                ("./all", &["default", "count", "everything"]),
            ],
        )
        .unwrap();
        assert!(lowered.contains("export { LIMIT }\n"), "{lowered}");
        assert!(
            lowered.contains("import * as unit1 from './other'\nexport { kept } from './other'\n"),
            "{lowered}"
        );
        assert!(
            lowered.contains("import * as unit2 from './all'\nexport * from './all'\n"),
            "{lowered}"
        );
        assert!(
            lowered.ends_with(concat!(
                "  return { shown: local, get label() { return binding.instanceOf(unit).label }, ",
                "get passed() { return binding.instanceOf(unit1).other }, ",
                "get everything() { return binding.instanceOf(unit2).everything } }\n",
                "}\n",
            )),
            "{lowered}"
        );
    }

    #[test]
    fn a_default_export_that_needs_a_localizer_is_returned_as_default() {
        let lowered =
            lower_linked("export default function () { return intent('Hi') }\n", &[]).unwrap();
        assert!(
            lowered.contains("function defaultExport() { return format(handles[0], 0) }\n"),
            "{lowered}"
        );
        assert!(
            lowered.ends_with("  return { default: defaultExport }\n}\n"),
            "{lowered}"
        );
        let lowered = lower_linked(
            "export default class { render() { return intent('Hi') } }\n",
            &[],
        )
        .unwrap();
        assert!(
            lowered.contains("class defaultExport { render() { return format(handles[0], 0) } }\n"),
            "{lowered}"
        );
        assert!(
            lowered.ends_with("  return { default: defaultExport }\n}\n"),
            "{lowered}"
        );
        let lowered = lower_linked("export default { label: intent('Hi') }\n", &[]).unwrap();
        assert!(
            lowered.contains("const defaultExport = { label: format(handles[0], 0) }\n"),
            "{lowered}"
        );
        assert!(
            lowered.ends_with("  return { default: defaultExport }\n}\n"),
            "{lowered}"
        );
        // The name goes before the type parameters.
        let lowered = lower_linked(
            "export default function <T>(value: T) { return [value, intent('Hi')] }\n",
            &[],
        )
        .unwrap();
        assert!(
            lowered.contains("function defaultExport<T>(value: T) {"),
            "{lowered}"
        );
        let lowered = lower_linked(
            "function show() { return intent('Hi') }\nexport default show\n",
            &[],
        )
        .unwrap();
        assert!(!lowered.contains("export default"), "{lowered}");
        assert!(
            lowered.ends_with("  return { default: show }\n}\n"),
            "{lowered}"
        );
    }

    #[test]
    fn an_import_keeps_as_written_what_needs_no_localizer() {
        // An import of only such names, and a default or a namespace beside
        // a name that needs one.
        let source = concat!(
            "import { LIMIT } from './inbox'\n",
            "import show, { label } from './inbox'\n",
            "import other, * as all from './other'\n",
            "export function render() { return [label(), other(), all.x, LIMIT, show] }\n",
        );
        let lowered = lower_linked(
            source,
            &[("./inbox", &["label"]), ("./other", &["default"])],
        )
        .unwrap();
        assert!(
            lowered.starts_with(concat!(
                "import { LIMIT } from './inbox'\n",
                "import * as unit from './inbox'\nimport show from './inbox'\n",
                "import * as all from './other'\n",
            )),
            "{lowered}"
        );
        assert!(
            lowered.contains("(0, binding.instanceOf(all).default)()"),
            "{lowered}"
        );
    }

    #[test]
    fn a_unit_with_no_name_that_needs_a_localizer_is_imported_as_written() {
        // Its namespace may be read by a computed name.
        let source = "import * as config from './config'\nexport function show(key: string) { return [config[key], intent('Hi')] }\n";
        let lowered = lower_linked(source, &[("./config", &[])]).unwrap();
        assert!(
            lowered.starts_with(
                "import * as config from './config'\nexport function createApplication"
            ),
            "{lowered}"
        );
    }

    #[test]
    fn an_import_with_attributes_of_a_unit_with_names_that_need_a_localizer_is_refused() {
        let failure = lower_linked(
            "import { label } from './inbox' with { type: 'js' }\nexport function show() { return label() }\n",
            &[("./inbox", &["label"])],
        )
        .unwrap_err();
        assert!(
            failure
                .reason
                .starts_with("an import with attributes may not name a unit"),
            "{failure}"
        );
    }

    #[test]
    fn a_module_that_passes_on_the_name_of_the_factory_is_refused() {
        for source in [
            "export { other as createApplication } from './other'\n",
            "export * as createApplication from './other'\n",
        ] {
            let failure = lower_linked(source, &[]).unwrap_err();
            assert!(
                failure
                    .reason
                    .starts_with("`createApplication` is the name"),
                "{source}: {failure}"
            );
        }
    }

    #[test]
    fn a_name_that_is_no_identifier_is_quoted() {
        let source = concat!(
            "import { \"a-b\" as ab, $label } from './inbox'\n",
            "function local() { return [ab(), $label(), intent('Hi')] }\n",
            "export { local as \"1st\" }\n",
            "export { other as \"c d\" } from './other'\n",
        );
        let lowered = lower_linked(
            source,
            &[("./inbox", &["a-b", "$label"]), ("./other", &["other"])],
        )
        .unwrap();
        assert!(
            lowered.contains("(0, binding.instanceOf(unit)[\"a-b\"])()"),
            "{lowered}"
        );
        assert!(
            lowered.contains("(0, binding.instanceOf(unit).$label)()"),
            "{lowered}"
        );
        assert!(
            lowered.ends_with(
                "  return { \"1st\": local, get \"c d\"() { return binding.instanceOf(unit1).other } }\n}\n"
            ),
            "{lowered}"
        );
    }

    #[test]
    fn an_export_that_passes_on_nothing_that_needs_a_localizer_stays_as_written() {
        let source = concat!(
            "export {LIMIT} from './inbox'\n",
            "export * from './dflt'\n",
            "export * as space from './inbox'\n",
            "const local = 1\n",
            "export {local}\n",
            "export function show() { return intent('Hi') }\n",
        );
        let lowered =
            lower_linked(source, &[("./inbox", &["label"]), ("./dflt", &["default"])]).unwrap();
        assert!(
            lowered.starts_with(concat!(
                "export {LIMIT} from './inbox'\n",
                "export * from './dflt'\n",
                "export * as space from './inbox'\n",
                "const local = 1\n",
                "export {local}\n",
            )),
            "{lowered}"
        );
        assert!(lowered.ends_with("  return { show }\n}\n"), "{lowered}");
    }

    #[test]
    fn an_export_whose_every_name_needs_a_localizer_is_removed() {
        let source = concat!(
            "export { label } from './inbox'\n",
            "function show() { return intent('Hi') }\n",
            "export { show }\n",
        );
        let lowered = lower_linked(source, &[("./inbox", &["label"])]).unwrap();
        assert!(
            lowered
                .starts_with("import * as unit from './inbox'\nexport function createApplication"),
            "{lowered}"
        );
        assert!(
            lowered.ends_with(
                "  return { get label() { return binding.instanceOf(unit).label }, show }\n}\n"
            ),
            "{lowered}"
        );
    }

    #[test]
    fn a_name_export_all_passes_on_is_returned_once() {
        // Not again for a name the unit exports itself, nor for one a
        // second `export *` passes on.
        let source = concat!(
            "import { title } from './inbox'\n",
            "export { title }\n",
            "export { label } from './inbox'\n",
            "export * from './inbox'\n",
            "export * from './other'\n",
            "export * as count from './other'\n",
        );
        let lowered = lower_linked(
            source,
            &[
                ("./inbox", &["label", "title", "extra"]),
                ("./other", &["extra", "count", "default"]),
            ],
        )
        .unwrap();
        assert!(
            lowered.ends_with(concat!(
                "  return { get title() { return binding.instanceOf(unit).title }, ",
                "get label() { return binding.instanceOf(unit).label }, ",
                "get extra() { return binding.instanceOf(unit).extra } }\n",
                "}\n",
            )),
            "{lowered}"
        );
    }

    #[test]
    fn a_type_only_specifier_stays_as_written() {
        let source = concat!(
            "import { type label, other } from './inbox'\n",
            "export { type other as Other, label as shown } from './inbox'\n",
            "export function show() { return other() }\n",
            "export { type show as Show }\n",
        );
        let lowered = lower_linked(source, &[("./inbox", &["label", "other"])]).unwrap();
        assert!(
            lowered.starts_with(concat!(
                "import * as unit from './inbox'\nimport { type label } from './inbox'\n",
                "export { type other as Other } from './inbox'\n",
            )),
            "{lowered}"
        );
        assert!(
            lowered.contains("export { type show as Show }\n"),
            "{lowered}"
        );
    }

    #[test]
    fn a_type_that_names_an_imported_name_is_not_rewritten() {
        let source = "import { label } from './inbox'\nexport function show(): ReturnType<typeof label> { return label() }\n";
        let lowered = lower_linked(source, &[("./inbox", &["label"])]).unwrap();
        assert!(
            lowered.contains(
                "function show(): ReturnType<typeof label> { return (0, binding.instanceOf(unit).label)() }"
            ),
            "{lowered}"
        );
    }

    /// A function that runs `statement`, beside the namespace `inbox` of a unit
    /// whose `label`, default export, and `the label` need a Localizer.
    fn with_namespace(statement: &str) -> Result<String, LoweringFailure> {
        lower_linked(
            &format!(
                "import * as inbox from './inbox'\nexport async function show(name: string, other: any) {{\n  {statement}\n}}\n"
            ),
            &[("./inbox", &["label", "default", "the label"])],
        )
    }

    /// Each of `statements` is refused with `reason`, given the namespace.
    fn refused_with_namespace(statements: &[&str], reason: &str) {
        for statement in statements {
            let failure = with_namespace(statement).expect_err(statement);
            assert!(failure.reason.contains(reason), "{statement}: {failure}");
        }
    }

    const LABEL_BY_NAME: &str =
        "`label` needs a Localizer: import it by name, `import { label } from './inbox'`, ";

    #[test]
    fn a_name_that_needs_a_localizer_read_from_a_namespace_is_refused() {
        refused_with_namespace(
            &["return inbox.label()", "other(inbox.label)"],
            LABEL_BY_NAME,
        );
    }

    #[test]
    fn a_name_that_needs_a_localizer_taken_out_of_a_namespace_is_refused() {
        refused_with_namespace(
            &[
                "const { label } = inbox",
                "const { LIMIT, label: text } = inbox",
                "const { 'label': text } = inbox",
                "for (const { label } = inbox; ;) {}",
            ],
            LABEL_BY_NAME,
        );
    }

    #[test]
    fn a_name_taken_out_of_a_namespace_is_refused_where_it_is_written() {
        let before = "import * as inbox from './inbox'\nexport async function show(name: string, other: any) {\n  ";
        for (statement, written) in [
            ("const { LIMIT, label } = inbox", "const { LIMIT, "),
            (
                "({ LIMIT: other, label: other } = inbox)",
                "({ LIMIT: other, ",
            ),
            ("const { LIMIT, ...rest } = inbox", "const { LIMIT, "),
            ("({ LIMIT: other, ...other } = inbox)", "({ LIMIT: other, "),
            ("other((inbox as any).label)", "other(("),
            ("other({ LIMIT: 1, ...inbox })", "other({ LIMIT: 1, ..."),
        ] {
            let failure = with_namespace(statement).expect_err(statement);
            assert_eq!(failure.at, before.len() + written.len(), "{statement}");
        }
    }

    #[test]
    fn a_name_assigned_out_of_a_namespace_is_refused() {
        refused_with_namespace(
            &[
                "let label; ({ label } = inbox)",
                "({ LIMIT: other, label: other } = inbox)",
                "({ 'label': other } = inbox)",
                "other(({ LIMIT: other } = inbox).label)",
                "other((other = inbox).label)",
            ],
            LABEL_BY_NAME,
        );
    }

    #[test]
    fn a_name_a_default_takes_out_of_a_namespace_is_refused() {
        refused_with_namespace(
            &[
                "function open({ label } = inbox) { return label() }",
                "other(({ label } = inbox) => label())",
                "const { page: { label } = inbox } = other",
                "const [{ label } = inbox] = other",
                "({ page: { label: other } = inbox } = other)",
            ],
            LABEL_BY_NAME,
        );
    }

    #[test]
    fn a_name_that_needs_a_localizer_is_refused_through_what_gives_the_namespace_on() {
        refused_with_namespace(
            &[
                "inbox?.label()",
                "inbox!.label()",
                "(inbox).label()",
                "(inbox as any).label()",
                "(<any>inbox).label()",
                "(inbox satisfies object).label()",
                "(inbox ?? other).label()",
                "(name ? inbox : other).label()",
                "(0, inbox).label()",
                "(other && inbox).label()",
                "(inbox || other).label()",
                "(await inbox).label()",
                "const { label } = inbox as any",
                "const { label } = await inbox",
                "({ label: other } = inbox!)",
            ],
            LABEL_BY_NAME,
        );
    }

    #[test]
    fn what_a_namespace_is_only_asked_before_is_not_taken_out_of_it() {
        for statement in [
            "(inbox && other).label()",
            "(inbox ? other : name).label()",
            "(inbox, other).label()",
            "const { label } = inbox && other",
            "const all = { ...(inbox && other) }",
            "for (const name in other) other(inbox)",
        ] {
            assert!(with_namespace(statement).is_ok(), "{statement}");
        }
    }

    #[test]
    fn a_name_a_namespace_is_asked_for_is_refused() {
        refused_with_namespace(
            &[
                "return 'label' in inbox",
                "return `label` in (inbox as any)",
                "return ('label' as string) in inbox",
            ],
            LABEL_BY_NAME,
        );
        refused_with_namespace(
            &["return name in inbox", "return `${name}` in inbox"],
            "may not be read by a computed name",
        );
        for statement in [
            "return 'LIMIT' in inbox",
            "return inbox in other",
            "return other === inbox",
            "return other instanceof inbox",
        ] {
            assert!(with_namespace(statement).is_ok(), "{statement}");
        }
    }

    #[test]
    fn the_names_of_a_namespace_are_not_listed() {
        refused_with_namespace(
            &[
                "for (const key in inbox) other(key)",
                "for (other in inbox) other()",
            ],
            "may not be taken together",
        );
    }

    #[test]
    fn a_name_an_alias_takes_out_of_a_namespace_is_refused() {
        let aliased = |alias: &str| {
            lower_linked(
                &format!("import * as inbox from './inbox'\n{alias}\nexport const LIMIT = 1\n"),
                &[("./inbox", &["label"])],
            )
        };
        let failure = aliased("import label = inbox.label").unwrap_err();
        assert!(failure.reason.contains(LABEL_BY_NAME), "{failure}");
        for alias in [
            "import limit = inbox.LIMIT",
            "type Label = typeof inbox.label",
            "type Label = inbox.label",
        ] {
            assert!(aliased(alias).is_ok(), "{alias}");
        }
    }

    #[test]
    fn a_name_written_as_a_key_of_a_namespace_is_read_by_its_name() {
        refused_with_namespace(&["inbox['label']()", "inbox[`label`]()"], LABEL_BY_NAME);
        assert!(with_namespace("return inbox['LIMIT']").is_ok());
    }

    #[test]
    fn a_name_no_import_can_bind_is_imported_as_another() {
        refused_with_namespace(
            &["inbox.default()", "const { default: open } = inbox"],
            "`default` needs a Localizer: import it by name, `import name from './inbox'`, ",
        );
        refused_with_namespace(
            &["inbox['the label']()"],
            "by name, `import { \"the label\" as name } from './inbox'`, ",
        );
    }

    #[test]
    fn a_name_computed_in_what_takes_a_namespace_apart_is_refused() {
        refused_with_namespace(
            &[
                "inbox[name]()",
                "const { [name]: text } = inbox",
                "({ [name]: other } = inbox)",
            ],
            "`inbox` names a unit with names that need a Localizer, so its members may not be read by a computed name",
        );
    }

    #[test]
    fn the_other_names_of_a_namespace_are_not_taken_together() {
        refused_with_namespace(
            &[
                "const { LIMIT, ...rest } = inbox",
                "({ LIMIT: other, ...other } = inbox)",
                "const settings = { ...inbox }",
                "const settings = { ...(inbox as any) }",
            ],
            "`inbox` names a unit with names that need a Localizer, so its members may not be taken together: take each by its name",
        );
    }

    #[test]
    fn a_namespace_is_given_whole_and_a_name_that_needs_none_is_taken_out_of_it() {
        for statement in [
            "other(inbox)",
            "const pages = { inbox, others: [inbox] }",
            "const whole = inbox",
            "other[inbox]",
            "const { LIMIT } = inbox",
            "const { LIMIT: limit = 3 } = inbox",
            "({ LIMIT: other } = inbox)",
            "const [first] = other[inbox.LIMIT]",
            "return (inbox as any).LIMIT",
        ] {
            assert!(with_namespace(statement).is_ok(), "{statement}");
        }
    }

    #[test]
    fn a_site_that_is_not_a_call_is_refused() {
        let wrong = [Site::Exclusion {
            call: range(APP, "'Intlify'"),
        }];
        assert!(lower_module(
            APP,
            SourceType::ts(),
            &["intlify"],
            &wrong,
            &Links::default()
        )
        .is_err());
    }

    #[test]
    fn nested_sites_are_replaced_inside_their_parents_replacement() {
        let source = concat!(
            "import { intent, mf2 } from 'intlify'\n",
            "export function render(name: string): string[] {\n",
            "  return [\n",
            "    intent(mf2`Hello {$name}!`, { name: intent('Ada') }),\n",
            "    intent('Hi {$who}!', { who: intent('Grace') }),\n",
            "  ]\n",
            "}\n",
        );
        let sites = [
            Site::Mf2Declaration {
                range: range(source, "mf2`Hello {$name}!`"),
                handle: 0,
            },
            Site::DeclarationUse {
                call: range(
                    source,
                    "intent(mf2`Hello {$name}!`, { name: intent('Ada') })",
                ),
                use_index: 0,
                assembles: false,
            },
            Site::InlineIntent {
                call: range(source, "intent('Ada')"),
                handle: 1,
                use_index: 1,
                assembles: false,
            },
            Site::InlineIntent {
                call: range(source, "intent('Hi {$who}!', { who: intent('Grace') })"),
                handle: 2,
                use_index: 2,
                assembles: false,
            },
            Site::InlineIntent {
                call: range(source, "intent('Grace')"),
                handle: 3,
                use_index: 3,
                assembles: false,
            },
        ];
        assert_eq!(
            lower_module(
                source,
                SourceType::ts(),
                &["intlify"],
                &sites,
                &Links::default()
            )
            .unwrap(),
            concat!(
                "export function createApplication(binding) {\n",
                "  const format = binding.format\n",
                "  const handles = binding.handles\n",
                "function render(name: string): string[] {\n",
                "  return [\n",
                "    format(handles[0], 0, { name: format(handles[1], 1) }),\n",
                "    format(handles[2], 2, { who: format(handles[3], 3) }),\n",
                "  ]\n",
                "}\n",
                "  return { render }\n",
                "}\n",
            )
        );
    }

    #[test]
    fn every_statement_moves_into_the_factory_wherever_the_imports_stand() {
        // A directive above the first statement stays where it works.
        let source = concat!(
            "/// <reference types=\"vite/client\" />\n",
            "const greeting = mf2`Hello {$name}!`\n",
            "import { mf2 } from 'intlify'\n",
            "export function render(name: string): string {\n",
            "  return intent(greeting, { name })\n",
            "}\n",
            "import { intent } from 'intlify'\n",
        );
        let sites = [
            Site::Mf2Declaration {
                range: range(source, "mf2`Hello {$name}!`"),
                handle: 0,
            },
            Site::DeclarationUse {
                call: range(source, "intent(greeting, { name })"),
                use_index: 0,
                assembles: false,
            },
        ];
        assert_eq!(
            lower_module(
                source,
                SourceType::ts(),
                &["intlify"],
                &sites,
                &Links::default()
            )
            .unwrap(),
            concat!(
                "/// <reference types=\"vite/client\" />\n",
                "export function createApplication(binding) {\n",
                "  const format = binding.format\n",
                "  const handles = binding.handles\n",
                "const greeting = handles[0]\n",
                "function render(name: string): string {\n",
                "  return format(greeting, 0, { name })\n",
                "}\n",
                "  return { render }\n",
                "}\n",
            )
        );
    }

    #[test]
    fn crossing_sites_and_a_site_in_replaced_text_are_refused() {
        let tag = Site::Mf2Declaration {
            range: range(APP, "mf2`Hello {$name}!`"),
            handle: 2,
        };
        let crossing = [
            tag.clone(),
            Site::Exclusion {
                call: range(APP, "noIntent('Intlify', 'Product name')"),
            },
            Site::UiLiteral {
                range: range(APP, "'Product name')\n}"),
                handle: 0,
                use_index: 0,
            },
        ];
        assert_eq!(
            lower_module(
                APP,
                SourceType::ts(),
                &["intlify"],
                &crossing,
                &Links::default()
            )
            .unwrap_err()
            .reason,
            "two sites overlap"
        );
        // An inline `intent()` drops its literal, so a site there is lost.
        let dropped = [
            tag,
            Site::InlineIntent {
                call: range(APP, "intent('Welcome')"),
                handle: 1,
                use_index: 1,
                assembles: false,
            },
            Site::UiLiteral {
                range: range(APP, "'Welcome'"),
                handle: 0,
                use_index: 0,
            },
        ];
        assert_eq!(
            lower_module(
                APP,
                SourceType::ts(),
                &["intlify"],
                &dropped,
                &Links::default()
            )
            .unwrap_err()
            .reason,
            "a site lies inside text that another site replaces"
        );
    }

    #[test]
    fn only_a_value_import_from_the_module_counts_as_importing_it() {
        assert!(imports_values_from(
            "import { intent } from 'intlify'\n",
            SourceType::ts(),
            "intlify"
        ));
        assert!(imports_values_from(
            "import 'intlify'\n",
            SourceType::mjs(),
            "intlify"
        ));
        for source in [
            "import {} from 'intlify'\n",
            "import * as intrinsics from 'intlify'\n",
            "import { intent, type MessageParameters } from 'intlify'\n",
        ] {
            assert!(
                imports_values_from(source, SourceType::ts(), "intlify"),
                "{source}"
            );
        }
        for source in [
            "console.log('intlify')\n",
            "// import { intent } from 'intlify'\n",
            "const text = \"from 'intlify'\"\n",
            "import type { Intent } from 'intlify'\n",
            "import { type MessageParameters } from 'intlify'\n",
            "import { type MessageParameters, type MessageDeclaration } from 'intlify'\n",
            "import { createLocalizer } from 'intlify/runtime'\n",
        ] {
            assert!(
                !imports_values_from(source, SourceType::ts(), "intlify"),
                "{source}"
            );
        }
    }

    /// A module whose help sentence is assembled into DOM nodes twice: in
    /// place, and from its declaration with parameters.
    const NODES: &str = concat!(
        "import { intent, mf2 } from 'intlify'\n",
        "import { intentNodes } from 'intlify/dom'\n",
        "\n",
        "const help = mf2`Read the {#link}guide{/link}, {$name}.`\n",
        "\n",
        "export function render(name: string, nodes: number): void {\n",
        "  const link = () => document.createElement('a')\n",
        "  document.body.append(intentNodes('{#b}Hi{/b}', { b: link }))\n",
        "  document.body.append(intentNodes(help, { link }, { name }))\n",
        "  document.title = intent('Help')\n",
        "}\n",
    );

    fn assembling_sites() -> Vec<Site> {
        vec![
            Site::Mf2Declaration {
                range: range(NODES, "mf2`Read the {#link}guide{/link}, {$name}.`"),
                handle: 0,
            },
            Site::InlineIntent {
                call: range(NODES, "intentNodes('{#b}Hi{/b}', { b: link })"),
                handle: 1,
                use_index: 0,
                assembles: true,
            },
            Site::DeclarationUse {
                call: range(NODES, "intentNodes(help, { link }, { name })"),
                use_index: 1,
                assembles: true,
            },
            Site::InlineIntent {
                call: range(NODES, "intent('Help')"),
                handle: 2,
                use_index: 2,
                assembles: false,
            },
        ]
    }

    #[test]
    fn an_assembling_use_calls_the_bindings_nodes_with_its_mapping_and_parameters() {
        let lowered = lower_module(
            NODES,
            SourceType::ts(),
            &["intlify", "intlify/dom"],
            &assembling_sites(),
            &Links::default(),
        )
        .unwrap();
        assert_eq!(
            lowered,
            concat!(
                "export function createApplication(binding) {\n",
                "  const format = binding.format\n",
                "  const nodes1 = binding.nodes\n",
                "  const handles = binding.handles\n",
                "\n",
                "const help = handles[0]\n",
                "\n",
                "function render(name: string, nodes: number): void {\n",
                "  const link = () => document.createElement('a')\n",
                "  document.body.append(nodes1(handles[1], 0, { b: link }))\n",
                "  document.body.append(nodes1(help, 1, { link }, { name }))\n",
                "  document.title = format(handles[2], 2)\n",
                "}\n",
                "  return { render }\n",
                "}\n",
            )
        );
    }

    #[test]
    fn a_module_removes_only_the_imports_of_the_modules_it_is_given() {
        // Without the DOM entry, its import is application code, kept.
        let lowered = lower_module(
            NODES,
            SourceType::ts(),
            &["intlify"],
            &assembling_sites(),
            &Links::default(),
        )
        .unwrap();
        assert!(lowered.contains("from 'intlify/dom'"));
        // An import of another module stays as written.
        let source = "import { intent } from 'intlify'\nimport { helper } from './helper'\nexport function render() { return helper(intent('Hi')) }\n";
        let lowered = lower_module(
            source,
            SourceType::ts(),
            &["intlify", "intlify/dom"],
            &[Site::InlineIntent {
                call: range(source, "intent('Hi')"),
                handle: 0,
                use_index: 0,
                assembles: false,
            }],
            &Links::default(),
        )
        .unwrap();
        assert!(
            lowered.starts_with(
                "import { helper } from './helper'\nexport function createApplication"
            ),
            "{lowered}"
        );
        assert!(lowered.contains("return helper(format(handles[0], 0))"));
        // Without an assembling use, no name is bound for the entry.
        let text_only: Vec<Site> = assembling_sites()
            .into_iter()
            .filter(|site| {
                !matches!(
                    site,
                    Site::InlineIntent {
                        assembles: true,
                        ..
                    } | Site::DeclarationUse {
                        assembles: true,
                        ..
                    }
                )
            })
            .collect();
        let source = NODES
            .replace(
                "  document.body.append(intentNodes('{#b}Hi{/b}', { b: link }))\n",
                "",
            )
            .replace(
                "  document.body.append(intentNodes(help, { link }, { name }))\n",
                "",
            );
        let sites: Vec<Site> = text_only
            .into_iter()
            .map(|site| match site {
                Site::Mf2Declaration { handle, .. } => Site::Mf2Declaration {
                    range: range(&source, "mf2`Read the {#link}guide{/link}, {$name}.`"),
                    handle,
                },
                Site::InlineIntent {
                    handle, use_index, ..
                } => Site::InlineIntent {
                    call: range(&source, "intent('Help')"),
                    handle,
                    use_index,
                    assembles: false,
                },
                other => other,
            })
            .collect();
        let lowered = lower_module(
            &source,
            SourceType::ts(),
            &["intlify", "intlify/dom"],
            &sites,
            &Links::default(),
        )
        .unwrap();
        assert!(!lowered.contains("binding.nodes"));
        assert!(!lowered.contains("intlify/dom"));
    }

    #[test]
    fn a_module_binds_only_the_entries_its_uses_call() {
        let source = NODES.replace("  document.title = intent('Help')\n", "");
        let sites: Vec<Site> = assembling_sites()
            .into_iter()
            .filter(|site| {
                !matches!(
                    site,
                    Site::InlineIntent {
                        assembles: false,
                        ..
                    }
                )
            })
            .map(|site| match site {
                Site::Mf2Declaration { handle, .. } => Site::Mf2Declaration {
                    range: range(&source, "mf2`Read the {#link}guide{/link}, {$name}.`"),
                    handle,
                },
                Site::InlineIntent {
                    handle,
                    use_index,
                    assembles,
                    ..
                } => Site::InlineIntent {
                    call: range(&source, "intentNodes('{#b}Hi{/b}', { b: link })"),
                    handle,
                    use_index,
                    assembles,
                },
                Site::DeclarationUse {
                    use_index,
                    assembles,
                    ..
                } => Site::DeclarationUse {
                    call: range(&source, "intentNodes(help, { link }, { name })"),
                    use_index,
                    assembles,
                },
                other => other,
            })
            .collect();
        let lowered = lower_module(
            &source,
            SourceType::ts(),
            &["intlify", "intlify/dom"],
            &sites,
            &Links::default(),
        )
        .unwrap();
        assert!(lowered.starts_with(concat!(
            "export function createApplication(binding) {\n",
            "  const nodes1 = binding.nodes\n",
            "  const handles = binding.handles\n",
        )));
        assert!(!lowered.contains("binding.format"));
    }

    /// A module whose two sentences share one mapping at its top level, the
    /// second through a TypeScript assertion.
    fn shared(mapping: &str) -> String {
        [
            "import { mf2 } from 'intlify'\n",
            "import { intentNodes } from 'intlify/dom'\n",
            "\n",
            "const help = mf2`Read the {#link}guide{/link}.`\n",
            "const reply = mf2`We reply within {#strong}one day{/strong}.`\n",
            mapping,
            "\n",
            "export function render(): void {\n",
            "  document.body.append(intentNodes(help, elements))\n",
            "  document.body.append(intentNodes(reply, elements as Elements))\n",
            "}\n",
        ]
        .concat()
    }

    fn shared_sites(source: &str) -> Vec<Site> {
        vec![
            Site::Mf2Declaration {
                range: range(source, "mf2`Read the {#link}guide{/link}.`"),
                handle: 0,
            },
            Site::Mf2Declaration {
                range: range(source, "mf2`We reply within {#strong}one day{/strong}.`"),
                handle: 1,
            },
            Site::DeclarationUse {
                call: range(source, "intentNodes(help, elements)"),
                use_index: 0,
                assembles: true,
            },
            Site::DeclarationUse {
                call: range(source, "intentNodes(reply, elements as Elements)"),
                use_index: 1,
                assembles: true,
            },
        ]
    }

    fn lower_shared(mapping: &str) -> Result<String, LoweringFailure> {
        let source = shared(mapping);
        lower_module(
            &source,
            SourceType::ts(),
            &["intlify", "intlify/dom"],
            &shared_sites(&source),
            &Links::default(),
        )
    }

    #[test]
    fn a_mapping_that_formats_nothing_stays_at_the_top_level() {
        let mapping = concat!(
            "const elements = {\n",
            "  link: () => document.createElement('a'),\n",
            "  strong: function () { return document.createElement('strong') },\n",
            "}\n",
        );
        assert_eq!(
            lower_shared(mapping).unwrap(),
            [
                mapping,
                "export function createApplication(binding) {\n",
                "  const nodes = binding.nodes\n",
                "  const handles = binding.handles\n",
                "\n",
                "const help = handles[0]\n",
                "const reply = handles[1]\n",
                "\n",
                "function render(): void {\n",
                "  document.body.append(nodes(help, 0, elements))\n",
                "  document.body.append(nodes(reply, 1, elements as Elements))\n",
                "}\n",
                "  return { render }\n",
                "}\n",
            ]
            .concat()
        );
    }

    #[test]
    fn a_mapping_at_the_top_level_may_rename_one_declared_before_it() {
        for mapping in [
            "const shared = { link: () => a(), strong: () => b() }\nconst elements = shared\n",
            "const shared = { link: () => a() }\nconst elements = (shared as Elements)\n",
            // Identifiers of top-level declarations before it.
            "const elements = { b: help }\n",
            "const elements = { help, reply }\n",
            // A renaming of a renaming, in either order of their names.
            "const a0 = { link: () => a() }\nconst b1 = a0\nconst elements = b1\n",
            // A renaming seen through TypeScript's assertions.
            "const shared = { link: () => a() }\nconst elements = shared!\n",
            "const shared = { link: () => a() }\nconst elements = (shared satisfies Elements)\n",
            "const shared = { link: () => a() }\nconst elements = <Elements>shared\n",
        ] {
            assert!(lower_shared(mapping).is_ok(), "{mapping}");
        }
    }

    #[test]
    fn a_mapping_that_formats_nothing_may_take_any_form() {
        for mapping in [
            "const elements = { link: make() }\n",
            "const elements = { link: document.createElement }\n",
            "const elements = { ...more }\n",
            "const elements = { get link() { return a } }\n",
            "const elements = { [name]: () => a() }\n",
            "const elements = { link: later }\nconst later = { link: () => a() }\n",
            "let elements = { link: () => a() }\n",
            "const elements = { link: () => this.a }\n",
        ] {
            let lowered =
                lower_shared(mapping).unwrap_or_else(|failure| panic!("{failure}: {mapping}"));
            assert!(lowered.starts_with(mapping), "{mapping}");
        }
    }

    #[test]
    fn a_mapping_named_only_through_an_assertion_is_a_mapping() {
        let source = concat!(
            "import { mf2 } from 'intlify'\n",
            "import { intentNodes } from 'intlify/dom'\n",
            "\n",
            "const help = mf2`Read the {#link}guide{/link}.`\n",
            "const elements = { link: () => document.createElement('a') }\n",
            "\n",
            "export function render(): void {\n",
            "  document.body.append(intentNodes(help, (elements as Elements)))\n",
            "}\n",
        );
        let sites = [
            Site::Mf2Declaration {
                range: range(source, "mf2`Read the {#link}guide{/link}.`"),
                handle: 0,
            },
            Site::DeclarationUse {
                call: range(source, "intentNodes(help, (elements as Elements))"),
                use_index: 0,
                assembles: true,
            },
        ];
        let lowered = lower_module(
            source,
            SourceType::ts(),
            &["intlify", "intlify/dom"],
            &sites,
            &Links::default(),
        )
        .unwrap();
        assert!(lowered.contains("const elements = { link: () => document.createElement('a') }\n"));
    }

    #[test]
    fn a_top_level_arrow_that_formats_and_reads_the_modules_arguments_is_refused() {
        for source in [
            "const label = () => arguments[0] + intent('Hi')\n",
            "const labels = { hi: () => [function () {}, arguments, intent('Hi')] }\n",
            "const label = () => class { static x = arguments; y = intent('Hi') }\n",
        ] {
            let failure = lower_linked(source, &[]).unwrap_err();
            assert!(
                failure
                    .reason
                    .starts_with("a top-level declaration that needs a Localizer may hold only"),
                "{source}: {failure}"
            );
        }
        // `this` reads `undefined` at the top level and in the factory
        // alike, and a function that is not an arrow has its own
        // `arguments`, wherever it is.
        for source in [
            "const label = () => this?.prefix + intent('Hi')\n",
            "const label = function () { return arguments[0] + intent('Hi') }\n",
            "const label = () => function () { return arguments[0] + intent('Hi') }\n",
        ] {
            assert!(lower_linked(source, &[]).is_ok(), "{source}");
        }
    }

    /// A module whose top level holds the object `shared`, and whose `render`
    /// is `body`, which assembles `help` with `elements`.
    fn renamed_in_render(body: &str) -> (String, Vec<Site>) {
        let source = [
            "import { mf2 } from 'intlify'\n",
            "import { intentNodes } from 'intlify/dom'\n",
            "\n",
            "const help = mf2`Read the {#link}guide{/link}.`\n",
            "const shared = { link: () => document.createElement('a') }\n",
            "\n",
            "export function render(): void {\n",
            body,
            "}\n",
        ]
        .concat();
        let sites = vec![
            Site::Mf2Declaration {
                range: range(&source, "mf2`Read the {#link}guide{/link}.`"),
                handle: 0,
            },
            Site::DeclarationUse {
                call: range(&source, "intentNodes(help, elements)"),
                use_index: 0,
                assembles: true,
            },
        ];
        (source, sites)
    }

    #[test]
    fn a_mapping_a_declaration_inside_render_renames_may_stand_at_the_top_level() {
        for body in [
            "  const elements = shared\n  document.body.append(intentNodes(help, elements))\n",
            "  const elements = (shared as Elements)\n  document.body.append(intentNodes(help, elements))\n",
            "  const first = shared\n  const elements = first\n  document.body.append(intentNodes(help, elements))\n",
            // Inside a function that another declaration holds.
            "  const draw = () => {\n    const elements = shared\n    document.body.append(intentNodes(help, elements))\n  }\n  draw()\n",
            // A renaming no use names leaves it standing too.
            "  const other = shared\n  const elements = { link: () => a() }\n  document.body.append(intentNodes(help, elements))\n",
        ] {
            let (source, sites) = renamed_in_render(body);
            let lowered = lower_module(
                &source,
                SourceType::ts(),
                &["intlify", "intlify/dom"],
                &sites,
                &Links::default(),
            )
            .unwrap_or_else(|failure| panic!("{failure}: {body}"));
            assert!(
                lowered.starts_with("const shared = { link: () => document.createElement('a') }\n"),
                "{body}"
            );
        }
    }

    #[test]
    fn a_parameter_object_at_the_top_level_stays_as_written() {
        let source = concat!(
            "import { intent, mf2 } from 'intlify'\n",
            "\n",
            "const greeting = mf2`Hello {$name}!`\n",
            "const parameters = { name: () => 'Ada' }\n",
            "\n",
            "export function render(): void {\n",
            "  document.title = intent(greeting, parameters)\n",
            "}\n",
        );
        let sites = [
            Site::Mf2Declaration {
                range: range(source, "mf2`Hello {$name}!`"),
                handle: 0,
            },
            Site::DeclarationUse {
                call: range(source, "intent(greeting, parameters)"),
                use_index: 0,
                assembles: false,
            },
        ];
        let lowered = lower_module(
            source,
            SourceType::ts(),
            &["intlify"],
            &sites,
            &Links::default(),
        )
        .unwrap();
        assert!(
            lowered.starts_with("const parameters = { name: () => 'Ada' }\n"),
            "{lowered}"
        );
    }
}
