// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Lowering one bounded application module into a factory that receives a
//! locale-bound formatting binding.
//!
//! The module may hold only intrinsic imports, immutable `mf2` declarations,
//! `const` declarations of the mappings its assembling uses name, directly or
//! through declarations anywhere in the module that rename them, type
//! declarations and one exported `render` function. A mapping at the top level
//! holds only function expressions, arrow functions that read neither `this`
//! nor `arguments`, and identifiers that top-level declarations before it
//! bind, or renames such a mapping declared before it, so evaluating it has
//! no effect and moving it changes nothing: it reads no global, which could be
//! an accessor or be missing, and none of its arrows takes `this` or
//! `arguments` from the module, which the factory would replace with its own.
//! Each recognized site is replaced in place: a UI literal and an inline
//! `intent()` call become a
//! call of the binding's `format` with the message's handle and the use's
//! number, `intent(local, ...)` keeps the read of its local declaration, an
//! `mf2` tag becomes the handle, and `noIntent(value, reason)` becomes the
//! parenthesized value. A site inside another, as the tag of
//! `intent(mf2`...`)` is, is replaced inside its parent's replacement. The
//! intrinsic imports are removed, and every other statement moves into
//! `createApplication(binding)`, which returns `{ render }`, wherever the
//! imports stand. Parameter objects and receivers stay where they were, so
//! they evaluate once and in their original order. Anything else is refused
//! rather than rewritten.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::ops::Range;

use oxc_allocator::Allocator;
use oxc_ast::ast::{
    ArrowFunctionExpression, BindingPattern, CallExpression, Declaration, Expression,
    ImportDeclaration, ImportDeclarationSpecifier, ObjectPropertyKind, Program, PropertyKind,
    Statement, VariableDeclarationKind, VariableDeclarator,
};
use oxc_ast::AstKind;
use oxc_ast_visit::{walk, Visit};
use oxc_parser::Parser;
use oxc_span::{GetSpan, SourceType, Span};

use self::edit::{apply, check_nesting, Edit, Part};

mod edit;
pub mod map;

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
    /// A `noIntent(value, reason)` call: replaced with the value.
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

/// Lower `source`, whose intrinsics are imported from `modules`.
pub fn lower_module(
    source: &str,
    source_type: SourceType,
    modules: &[&str],
    sites: &[Site],
) -> Result<String, LoweringFailure> {
    let allocator = Allocator::default();
    let program = parse(&allocator, source, source_type)?;
    let mut calls = Calls::default();
    calls.visit_program(&program);
    let TopLevel {
        mut edits,
        insert_at,
    } = top_level(source, &program, modules, sites, &calls.mappings(sites))?;
    let names = Names::new(source);
    let (binding, handles) = (names.fresh("binding"), names.fresh("handles"));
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
    let called = Called {
        format: format.as_deref().unwrap_or_default(),
        nodes: nodes.as_deref().unwrap_or_default(),
        handles: &handles,
    };
    for site in sites {
        edits.push(site_edit(site, &calls, &called)?);
    }
    // A site may lie inside another, as the tag of `intent(mf2`...`)` does,
    // but two sites never cross.
    check_nesting(&mut edits).map_err(|at| failure(at as u32, "two sites overlap"))?;
    write(
        source,
        &edits,
        insert_at,
        &prologue(&binding, format.as_deref(), nodes.as_deref(), &handles),
    )
}

/// The names the lowered module calls the binding's members by.
struct Called<'n> {
    format: &'n str,
    nodes: &'n str,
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

/// What the top level of a module in the bounded shape gives the lowering.
struct TopLevel {
    /// The intrinsic imports removed, and the `export` dropped from
    /// `render`.
    edits: Vec<Edit>,
    /// Where the factory opens: after the intrinsic imports that start the
    /// module, or else at its first other statement, so a later import moves
    /// nothing out.
    insert_at: usize,
}

/// Check that the module's top level is in the bounded shape, and find what
/// the lowering removes from it and where the factory opens. `mappings` are
/// the names the assembling uses give their mappings by.
fn top_level(
    source: &str,
    program: &Program<'_>,
    modules: &[&str],
    sites: &[Site],
    mappings: &BTreeSet<String>,
) -> Result<TopLevel, LoweringFailure> {
    let mf2_ranges: BTreeSet<(usize, usize)> = sites
        .iter()
        .filter_map(|site| match site {
            Site::Mf2Declaration { range, .. } => Some((range.start, range.end)),
            _ => None,
        })
        .collect();
    let constants = Constants::of(program, mappings);
    let mut edits: Vec<Edit> = Vec::new();
    let mut opening_imports_end = None;
    let mut first_statement = None;
    let mut render = false;
    for statement in &program.body {
        let span = statement.span();
        let intrinsic = matches!(
            statement,
            Statement::ImportDeclaration(import) if modules.contains(&import.source.value.as_str())
        );
        match statement {
            Statement::ImportDeclaration(_) if intrinsic => {
                let end = after_newline(source, span.end as usize);
                edits.push(Edit::removal(span.start as usize..end));
                if first_statement.is_none() {
                    opening_imports_end = Some(end);
                }
            }
            Statement::ImportDeclaration(import) => {
                return Err(failure(
                    span.start,
                    &format!(
                        "only imports from `{}` are supported, not from `{}`",
                        modules.join("` and `"),
                        import.source.value
                    ),
                ));
            }
            Statement::ExportNamedDeclaration(export) => match &export.declaration {
                Some(Declaration::FunctionDeclaration(function))
                    if export.source.is_none()
                        && export.specifiers.is_empty()
                        && function.id.as_ref().is_some_and(|id| id.name == "render")
                        && !render =>
                {
                    render = true;
                    edits.push(Edit::removal(
                        span.start as usize..function.span.start as usize,
                    ));
                }
                _ => {
                    return Err(failure(
                        span.start,
                        "the only supported export is one `export function render`",
                    ));
                }
            },
            Statement::VariableDeclaration(declaration)
                if declaration.kind == VariableDeclarationKind::Const =>
            {
                for declarator in &declaration.declarations {
                    let mf2 = declarator.init.as_ref().is_some_and(|init| {
                        let span = init.span();
                        mf2_ranges.contains(&(span.start as usize, span.end as usize))
                    });
                    if !mf2 {
                        constants.admit(declarator)?;
                    }
                }
            }
            Statement::TSTypeAliasDeclaration(_)
            | Statement::TSInterfaceDeclaration(_)
            | Statement::EmptyStatement(_) => {}
            _ => {
                return Err(failure(
                    span.start,
                    "only `mf2` declarations, mappings of assembling uses, types and `export function render` may be at the top level",
                ));
            }
        }
        if !intrinsic && first_statement.is_none() {
            first_statement = Some(span.start as usize);
        }
    }
    if !render {
        return Err(failure(0, "the module has no `export function render`"));
    }
    Ok(TopLevel {
        edits,
        insert_at: opening_imports_end.or(first_statement).unwrap_or(0),
    })
}

/// The top level's variable bindings, and which of its `const` bindings hold
/// a mapping an assembling use names.
struct Constants {
    /// Where each top-level variable binding is declared, by its name.
    declared: BTreeMap<String, u32>,
    /// The names an assembling use gives its mapping by, with every name one
    /// of them renames, through declarations anywhere in the module.
    mappings: BTreeSet<String>,
}

impl Constants {
    fn of(program: &Program<'_>, used: &BTreeSet<String>) -> Self {
        let mut declared = BTreeMap::new();
        for statement in &program.body {
            let Statement::VariableDeclaration(declaration) = statement else {
                continue;
            };
            for declarator in &declaration.declarations {
                if let BindingPattern::BindingIdentifier(binding) = &declarator.id {
                    declared.insert(binding.name.to_string(), declarator.span.start);
                }
            }
        }
        // A use may name a binding declared inside `render` that renames one
        // at the top level, so renamings are followed at any depth, by name:
        // a name that another scope also declares can only let one more
        // `const` stand at the top level, which `admit` still checks.
        let mut renamings = Renamings::default();
        renamings.visit_program(program);
        let mut mappings = used.clone();
        let mut pending: Vec<String> = used.iter().cloned().collect();
        while let Some(name) = pending.pop() {
            for target in renamings.0.get(&name).into_iter().flatten() {
                if mappings.insert(target.clone()) {
                    pending.push(target.clone());
                }
            }
        }
        Self { declared, mappings }
    }

    /// Whether `name` is bound by a top-level declaration before `start`,
    /// whose binding a read at `start` finds initialized.
    fn bound_before(&self, name: &str, start: u32) -> bool {
        self.declared.get(name).is_some_and(|at| *at < start)
    }

    /// Admit one top-level `const` declarator other than an `mf2`
    /// declaration: a mapping whose evaluation has no effect.
    fn admit(&self, declarator: &VariableDeclarator<'_>) -> Result<(), LoweringFailure> {
        let start = declarator.span.start;
        let mapping = match &declarator.id {
            BindingPattern::BindingIdentifier(binding) => {
                self.mappings.contains(binding.name.as_str())
            }
            _ => false,
        };
        if !mapping {
            return Err(failure(
                start,
                "only `mf2` declarations, mappings of assembling uses, types and `export function render` may be at the top level",
            ));
        }
        let admitted = match declarator.init.as_ref().map(unwrapped) {
            Some(Expression::ObjectExpression(object)) => {
                object.properties.iter().all(|property| match property {
                    ObjectPropertyKind::ObjectProperty(property) => {
                        property.kind == PropertyKind::Init
                            && !property.method
                            && !property.computed
                            && match unwrapped(&property.value) {
                                Expression::FunctionExpression(_) => true,
                                // An arrow takes `this` and `arguments` from
                                // where it is written: from the module, and
                                // from the factory once moved into it.
                                Expression::ArrowFunctionExpression(arrow) => !reads_context(arrow),
                                // A name the module does not bind is a
                                // global, whose read could run a getter or
                                // throw, and one bound later is not yet
                                // initialized.
                                Expression::Identifier(identifier) => {
                                    self.bound_before(&identifier.name, start)
                                }
                                _ => false,
                            }
                    }
                    ObjectPropertyKind::SpreadProperty(_) => false,
                })
            }
            Some(Expression::Identifier(target)) => self.bound_before(&target.name, start),
            _ => false,
        };
        if admitted {
            Ok(())
        } else {
            Err(failure(
                start,
                "a mapping at the top level may hold only function expressions, arrow functions that read neither `this` nor `arguments`, and identifiers of top-level declarations before it, or rename a mapping declared before it",
            ))
        }
    }
}

/// Whether `arrow` reads `this` or `arguments` where it takes them from the
/// code around it: anywhere but inside a function in it that is not an
/// arrow, which has its own. A class's fields and static blocks count as
/// reading them, which can only refuse more.
fn reads_context(arrow: &ArrowFunctionExpression<'_>) -> bool {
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
            AstKind::ThisExpression(_) => self.reads |= self.depth == 0,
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

/// Each variable declaration of the module, at any depth, that only renames
/// another binding: by the name it binds, the names it renames.
#[derive(Default)]
struct Renamings(BTreeMap<String, Vec<String>>);

impl<'a> Visit<'a> for Renamings {
    fn visit_variable_declarator(&mut self, declarator: &VariableDeclarator<'a>) {
        if let (BindingPattern::BindingIdentifier(binding), Some(Expression::Identifier(target))) =
            (&declarator.id, declarator.init.as_ref().map(unwrapped))
        {
            self.0
                .entry(binding.name.to_string())
                .or_default()
                .push(target.name.to_string());
        }
        walk::walk_variable_declarator(self, declarator);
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

/// The edit that replaces one site.
fn site_edit(site: &Site, calls: &Calls, called: &Called<'_>) -> Result<Edit, LoweringFailure> {
    let Called {
        format,
        nodes,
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
            Edit {
                range: call.clone(),
                parts: vec![
                    Part::Text("(".to_owned()),
                    Part::Source(value.clone()),
                    Part::Text(")".to_owned()),
                ],
            }
        }
    })
}

/// The module with every edit applied, the factory's prologue written at
/// `insert_at`, and the factory closed after the last statement.
fn write(
    source: &str,
    edits: &[Edit],
    insert_at: usize,
    prologue: &str,
) -> Result<String, LoweringFailure> {
    let mut out = apply(source, edits, insert_at, prologue).map_err(|at| {
        failure(
            at as u32,
            "a site lies inside text that another site replaces",
        )
    })?;
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str("  return { render }\n}\n");
    Ok(out)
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

fn prologue(binding: &str, format: Option<&str>, nodes: Option<&str>, handles: &str) -> String {
    let entry = |name: Option<&str>, member: &str| {
        name.map_or_else(String::new, |name| {
            format!("  const {name} = {binding}.{member}\n")
        })
    };
    format!(
        "export function createApplication({binding}) {{\n{}{}  const {handles} = {binding}.handles\n",
        entry(format, "format"),
        entry(nodes, "nodes")
    )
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
}

impl Calls {
    fn arguments(&self, call: &Range<usize>) -> Result<&[Range<usize>], LoweringFailure> {
        self.by_range
            .get(&(call.start, call.end))
            .map(Vec::as_slice)
            .ok_or_else(|| failure(call.start as u32, "no call is at the recognized site"))
    }

    /// The names the assembling uses among `sites` give their mappings by,
    /// for those that name it by an identifier.
    fn mappings(&self, sites: &[Site]) -> BTreeSet<String> {
        sites
            .iter()
            .filter_map(|site| match site {
                Site::InlineIntent {
                    call,
                    assembles: true,
                    ..
                }
                | Site::DeclarationUse {
                    call,
                    assembles: true,
                    ..
                } => self.names.get(&(call.start, call.end))?.get(1)?.clone(),
                _ => None,
            })
            .collect()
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
        walk::walk_call_expression(self, call);
    }
}

/// Every identifier-like word of the source, to pick names that capture
/// nothing.
struct Names {
    words: BTreeSet<String>,
}

impl Names {
    fn new(source: &str) -> Self {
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
        Self { words }
    }

    /// `base`, or `base` with the smallest number that no word of the
    /// source spells.
    fn fresh(&self, base: &str) -> String {
        if !self.words.contains(base) {
            return base.to_owned();
        }
        let mut n = 1_usize;
        loop {
            let name = format!("{base}{n}");
            if !self.words.contains(&name) {
                return name;
            }
            n += 1;
        }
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
    fn a_module_without_a_final_line_break_closes_the_factory_on_its_own_line() {
        let source = APP.trim_end();
        let lowered = lower_module(source, SourceType::ts(), &["intlify"], &sites()).unwrap();
        assert!(lowered.ends_with("  first.title = ('Intlify')\n}\n  return { render }\n}\n"));
    }

    #[test]
    fn the_module_becomes_a_factory_with_each_site_replaced() {
        assert_eq!(
            lower_module(APP, SourceType::ts(), &["intlify"], &sites()).unwrap(),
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
    fn generated_names_capture_nothing_the_module_spells() {
        let source = APP.replace("const first", "const format = 1\n  const first");
        let sites: Vec<Site> = sites()
            .into_iter()
            .map(|site| shift(site, &source))
            .collect();
        let lowered = lower_module(&source, SourceType::ts(), &["intlify"], &sites).unwrap();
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

    #[test]
    fn a_module_outside_the_bounded_shape_is_refused() {
        for (label, source) in [
            (
                "another import",
                "import x from 'other'\nexport function render() {}\n",
            ),
            (
                "another export",
                "export const x = 1\nexport function render() {}\n",
            ),
            (
                "module code",
                "console.log(1)\nexport function render() {}\n",
            ),
            (
                "a plain constant",
                "const x = 1\nexport function render() {}\n",
            ),
            ("no render", "const x = 1\n"),
            (
                "two renders",
                "export function render() {}\nexport function render() {}\n",
            ),
        ] {
            assert!(
                lower_module(source, SourceType::ts(), &["intlify"], &[]).is_err(),
                "{label}"
            );
        }
        assert!(lower_module(
            "export function render( {}\n",
            SourceType::ts(),
            &["intlify"],
            &[]
        )
        .is_err());
    }

    #[test]
    fn a_site_that_is_not_a_call_is_refused() {
        let wrong = [Site::Exclusion {
            call: range(APP, "'Intlify'"),
        }];
        assert!(lower_module(APP, SourceType::ts(), &["intlify"], &wrong).is_err());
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
            lower_module(source, SourceType::ts(), &["intlify"], &sites).unwrap(),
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
            lower_module(source, SourceType::ts(), &["intlify"], &sites).unwrap(),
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
            lower_module(APP, SourceType::ts(), &["intlify"], &crossing)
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
            lower_module(APP, SourceType::ts(), &["intlify"], &dropped)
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
    fn a_module_imports_only_from_the_modules_it_is_given() {
        // Without the DOM entry, its import is application code.
        assert!(lower_module(NODES, SourceType::ts(), &["intlify"], &assembling_sites()).is_err());
        // An import from any other module is refused, naming each module
        // given.
        let failure = lower_module(
            "import { intent } from 'intlify'\nimport { helper } from './helper'\n",
            SourceType::ts(),
            &["intlify", "intlify/dom"],
            &[],
        )
        .unwrap_err();
        assert!(
            failure.to_string().starts_with(
                "only imports from `intlify` and `intlify/dom` are supported, not from `./helper`"
            ),
            "{failure}"
        );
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
        )
    }

    #[test]
    fn a_mapping_at_the_top_level_moves_into_the_factory_as_written() {
        let mapping = concat!(
            "const elements = {\n",
            "  link: () => document.createElement('a'),\n",
            "  strong: function () { return document.createElement('strong') },\n",
            "}\n",
        );
        assert_eq!(
            lower_shared(mapping).unwrap(),
            [
                "export function createApplication(binding) {\n",
                "  const nodes = binding.nodes\n",
                "  const handles = binding.handles\n",
                "\n",
                "const help = handles[0]\n",
                "const reply = handles[1]\n",
                mapping,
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
    fn a_mapping_at_the_top_level_that_evaluation_could_observe_is_refused() {
        let reason = "a mapping at the top level may hold only function expressions, arrow functions that read neither `this` nor `arguments`, and identifiers of top-level declarations before it, or rename a mapping declared before it";
        for mapping in [
            "const elements = { link: make() }\n",
            "const elements = { link: document.createElement }\n",
            "const elements = { link: () => a(), strong: `strong` }\n",
            "const elements = { ...more }\n",
            "const elements = { link() { return a() } }\n",
            "const elements = { get link() { return a } }\n",
            "const elements = { [name]: () => a() }\n",
            // A global, whose read could run a getter or throw, and a
            // function declaration, which is no declaration before it.
            "const elements = { link: makeLink }\n",
            "const elements = { link: () => a(), strong: makeStrong }\n",
            "const elements = { render }\n",
            // `later` is uninitialized when the mapping is evaluated.
            "const elements = { link: later }\nconst later = { link: () => a() }\n",
            "const elements = { elements }\n",
            "const elements = shared\nconst shared = { link: () => a() }\n",
            "const elements = elements\n",
            // A cycle of renamings.
            "const elements = other\nconst other = elements\n",
            "const elements = make()\n",
        ] {
            let source = shared(mapping);
            let failure = lower_module(
                &source,
                SourceType::ts(),
                &["intlify", "intlify/dom"],
                &shared_sites(&source),
            )
            .unwrap_err();
            assert_eq!(failure.reason, reason, "{mapping}");
            assert_eq!(failure.at, range(&source, "elements = ").start, "{mapping}");
        }
        // A `const` object no assembling use names is not a mapping.
        let mapping = "const elements = { link: () => a() }\nconst other = { link: () => a() }\n";
        let source = shared(mapping);
        let failure = lower_module(
            &source,
            SourceType::ts(),
            &["intlify", "intlify/dom"],
            &shared_sites(&source),
        )
        .unwrap_err();
        assert_eq!(
            failure.reason,
            "only `mf2` declarations, mappings of assembling uses, types and `export function render` may be at the top level"
        );
        assert_eq!(failure.at, range(&source, "other = ").start);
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
        )
        .unwrap();
        assert!(lowered.contains("const elements = { link: () => document.createElement('a') }\n"));
    }

    #[test]
    fn a_top_level_arrow_that_reads_the_modules_this_or_arguments_is_refused() {
        let reason = "a mapping at the top level may hold only function expressions, arrow functions that read neither `this` nor `arguments`, and identifiers of top-level declarations before it, or rename a mapping declared before it";
        for mapping in [
            "const elements = { link: () => this.a }\n",
            "const elements = { link: (x = this) => x }\n",
            "const elements = { link: () => arguments[0] }\n",
            "const elements = { link: () => () => this }\n",
            // Read after a function that has its own, or before one that
            // reads its own.
            "const elements = { link: () => [function () {}, this] }\n",
            "const elements = { link: () => [this, function () { return this }] }\n",
            "const elements = { link: () => [arguments, function () { return arguments }] }\n",
            // A computed key is evaluated where the class is written.
            "const elements = { link: () => class { [this.key]() {} } }\n",
        ] {
            let source = shared(mapping);
            let failure = lower_module(
                &source,
                SourceType::ts(),
                &["intlify", "intlify/dom"],
                &shared_sites(&source),
            )
            .unwrap_err();
            assert_eq!(failure.reason, reason, "{mapping}");
            assert_eq!(failure.at, range(&source, "elements = ").start, "{mapping}");
        }
        // A function that is not an arrow has its own `this` and
        // `arguments`, wherever it is.
        for mapping in [
            "const elements = { link: function () { return this } }\n",
            "const elements = { link: () => function () { return arguments } }\n",
            "const elements = { link: () => ({ make() { return this } }) }\n",
            "const elements = { link: () => class { make() { return this } } }\n",
        ] {
            assert!(lower_shared(mapping).is_ok(), "{mapping}");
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
        ] {
            let (source, sites) = renamed_in_render(body);
            let lowered = lower_module(
                &source,
                SourceType::ts(),
                &["intlify", "intlify/dom"],
                &sites,
            )
            .unwrap_or_else(|failure| panic!("{failure}: {body}"));
            assert!(
                lowered.contains("const shared = { link: () => document.createElement('a') }\n"),
                "{body}"
            );
        }
        // A renaming of the object that no use names leaves it unadmitted.
        let (source, sites) = renamed_in_render(
            "  const other = shared\n  const elements = { link: () => a() }\n  document.body.append(intentNodes(help, elements))\n",
        );
        let failure = lower_module(
            &source,
            SourceType::ts(),
            &["intlify", "intlify/dom"],
            &sites,
        )
        .unwrap_err();
        assert_eq!(
            failure.reason,
            "only `mf2` declarations, mappings of assembling uses, types and `export function render` may be at the top level"
        );
        assert_eq!(failure.at, range(&source, "shared = ").start);
    }

    #[test]
    fn the_parameters_a_formatting_use_names_are_no_mapping() {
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
        let failure = lower_module(source, SourceType::ts(), &["intlify"], &sites).unwrap_err();
        assert_eq!(
            failure.reason,
            "only `mf2` declarations, mappings of assembling uses, types and `export function render` may be at the top level"
        );
        assert_eq!(failure.at, range(source, "parameters = ").start);
    }
}
