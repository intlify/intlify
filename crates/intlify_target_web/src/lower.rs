// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Lowering one bounded application module into a factory that receives a
//! locale-bound formatting binding.
//!
//! The module may hold only intrinsic imports, immutable `mf2` declarations,
//! type declarations and one exported `render` function. Each recognized site
//! is replaced in place: a UI literal and an inline `intent()` call become a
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

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::ops::Range;

use oxc_allocator::Allocator;
use oxc_ast::ast::{
    CallExpression, Declaration, ImportDeclaration, ImportDeclarationSpecifier, Statement,
    VariableDeclarationKind,
};
use oxc_ast_visit::{walk, Visit};
use oxc_parser::Parser;
use oxc_span::{GetSpan, SourceType, Span};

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
    /// An `intent()` call with an inline literal: the call is replaced.
    InlineIntent {
        /// The call.
        call: Range<usize>,
        /// The message's handle.
        handle: usize,
        /// The use's number.
        use_index: usize,
    },
    /// An `intent()` call naming a local `mf2` declaration: the call is
    /// replaced and the read of the declaration kept.
    DeclarationUse {
        /// The call.
        call: Range<usize>,
        /// The use's number.
        use_index: usize,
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

/// Lower `source`, whose intrinsics come from `module`.
pub fn lower_module(
    source: &str,
    source_type: SourceType,
    module: &str,
    sites: &[Site],
) -> Result<String, LoweringFailure> {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, source, source_type).parse();
    if parsed.panicked || !parsed.diagnostics.is_empty() {
        let at = parsed
            .diagnostics
            .first()
            .and_then(|diagnostic| diagnostic.labels.as_ref().first())
            .map_or(0, oxc_diagnostics::LabeledSpan::offset);
        return Err(failure(at, "the module does not parse"));
    }
    let program = parsed.program;

    let mf2_ranges: BTreeSet<(usize, usize)> = sites
        .iter()
        .filter_map(|site| match site {
            Site::Mf2Declaration { range, .. } => Some((range.start, range.end)),
            _ => None,
        })
        .collect();
    let mut edits: Vec<Edit> = Vec::new();
    // The factory opens after the intrinsic imports that start the module, or
    // else at its first other statement, so a later import moves nothing out.
    let mut opening_imports_end = None;
    let mut first_statement = None;
    let mut render = false;
    for statement in &program.body {
        let span = statement.span();
        let intrinsic = matches!(
            statement,
            Statement::ImportDeclaration(import) if import.source.value == module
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
                        "only imports from `{module}` are supported, not from `{}`",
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
                if declaration.kind == VariableDeclarationKind::Const
                    && declaration.declarations.iter().all(|declarator| {
                        declarator.init.as_ref().is_some_and(|init| {
                            let span = init.span();
                            mf2_ranges.contains(&(span.start as usize, span.end as usize))
                        })
                    }) => {}
            Statement::TSTypeAliasDeclaration(_)
            | Statement::TSInterfaceDeclaration(_)
            | Statement::EmptyStatement(_) => {}
            _ => {
                return Err(failure(
                    span.start,
                    "only `mf2` declarations, types and `export function render` may be at the top level",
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

    let mut calls = Calls::default();
    calls.visit_program(&program);
    let names = Names::new(source);
    let (binding, format, handles) = (
        names.fresh("binding"),
        names.fresh("format"),
        names.fresh("handles"),
    );
    for site in sites {
        edits.push(match site {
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
            } => {
                let arguments = calls.arguments(call)?;
                let mut parts = vec![Part::Text(format!(
                    "{format}({handles}[{handle}], {use_index}"
                ))];
                if let Some(parameters) = arguments.get(1) {
                    parts.push(Part::Text(", ".to_owned()));
                    parts.push(Part::Source(parameters.clone()));
                }
                parts.push(Part::Text(")".to_owned()));
                Edit {
                    range: call.clone(),
                    parts,
                }
            }
            Site::DeclarationUse { call, use_index } => {
                let arguments = calls.arguments(call)?;
                let declaration = arguments
                    .first()
                    .ok_or_else(|| failure(call.start as u32, "`intent()` names no declaration"))?;
                let mut parts = vec![
                    Part::Text(format!("{format}(")),
                    Part::Source(declaration.clone()),
                    Part::Text(format!(", {use_index}")),
                ];
                if let Some(parameters) = arguments.get(1) {
                    parts.push(Part::Text(", ".to_owned()));
                    parts.push(Part::Source(parameters.clone()));
                }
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
        });
    }
    // A site may lie inside another, as the tag of `intent(mf2`...`)` does,
    // but two sites never cross.
    edits.sort_by_key(|edit| (edit.range.start, Reverse(edit.range.end)));
    let mut enclosing: Vec<usize> = Vec::new();
    for edit in &edits {
        while enclosing.last().is_some_and(|&end| end <= edit.range.start) {
            enclosing.pop();
        }
        if enclosing.last().is_some_and(|&end| end < edit.range.end) {
            return Err(failure(edit.range.start as u32, "two sites overlap"));
        }
        enclosing.push(edit.range.end);
    }

    let insert_at = opening_imports_end.or(first_statement).unwrap_or(0);
    let prologue = prologue(&binding, &format, &handles);
    let mut writer = Writer {
        source,
        edits: &edits,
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
            out.push_str(&prologue);
            inserted = true;
        }
        out.push_str(&source[position..range.start]);
        writer.write(index, &mut out);
        position = range.end;
        if !inserted && position == insert_at {
            out.push_str(&prologue);
            inserted = true;
        }
    }
    if !inserted {
        out.push_str(&source[position..insert_at.max(position)]);
        position = position.max(insert_at);
        out.push_str(&prologue);
    }
    out.push_str(&source[position..]);
    if let Some(index) = writer.written.iter().position(|written| !written) {
        return Err(failure(
            edits[index].range.start as u32,
            "a site lies inside text that another site replaces",
        ));
    }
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

/// What replaces a range of the module: text, and ranges of the source that
/// are copied with the sites inside them replaced in turn.
struct Edit {
    range: Range<usize>,
    parts: Vec<Part>,
}

impl Edit {
    fn removal(range: Range<usize>) -> Self {
        Self {
            range,
            parts: Vec::new(),
        }
    }
}

enum Part {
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

fn prologue(binding: &str, format: &str, handles: &str) -> String {
    format!(
        "export function createApplication({binding}) {{\n  const {format} = {binding}.format\n  const {handles} = {binding}.handles\n"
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

/// Every call in the module, by its range, with its arguments' ranges.
#[derive(Default)]
struct Calls {
    by_range: BTreeMap<(usize, usize), Vec<Range<usize>>>,
}

impl Calls {
    fn arguments(&self, call: &Range<usize>) -> Result<&[Range<usize>], LoweringFailure> {
        self.by_range
            .get(&(call.start, call.end))
            .map(Vec::as_slice)
            .ok_or_else(|| failure(call.start as u32, "no call is at the recognized site"))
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
            },
            Site::DeclarationUse {
                call: range(APP, "intent(greeting, { name })"),
                use_index: 2,
            },
            Site::Exclusion {
                call: range(APP, "noIntent('Intlify', 'Product name')"),
            },
        ]
    }

    #[test]
    fn the_module_becomes_a_factory_with_each_site_replaced() {
        assert_eq!(
            lower_module(APP, SourceType::ts(), "intlify", &sites()).unwrap(),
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
        let lowered = lower_module(&source, SourceType::ts(), "intlify", &sites).unwrap();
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
            } => Site::InlineIntent {
                call: moved(&call),
                handle,
                use_index,
            },
            Site::DeclarationUse { call, use_index } => Site::DeclarationUse {
                call: moved(&call),
                use_index,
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
                lower_module(source, SourceType::ts(), "intlify", &[]).is_err(),
                "{label}"
            );
        }
        assert!(lower_module(
            "export function render( {}\n",
            SourceType::ts(),
            "intlify",
            &[]
        )
        .is_err());
    }

    #[test]
    fn a_site_that_is_not_a_call_is_refused() {
        let wrong = [Site::Exclusion {
            call: range(APP, "'Intlify'"),
        }];
        assert!(lower_module(APP, SourceType::ts(), "intlify", &wrong).is_err());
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
            },
            Site::InlineIntent {
                call: range(source, "intent('Ada')"),
                handle: 1,
                use_index: 1,
            },
            Site::InlineIntent {
                call: range(source, "intent('Hi {$who}!', { who: intent('Grace') })"),
                handle: 2,
                use_index: 2,
            },
            Site::InlineIntent {
                call: range(source, "intent('Grace')"),
                handle: 3,
                use_index: 3,
            },
        ];
        assert_eq!(
            lower_module(source, SourceType::ts(), "intlify", &sites).unwrap(),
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
            },
        ];
        assert_eq!(
            lower_module(source, SourceType::ts(), "intlify", &sites).unwrap(),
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
            lower_module(APP, SourceType::ts(), "intlify", &crossing)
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
            },
            Site::UiLiteral {
                range: range(APP, "'Welcome'"),
                handle: 0,
                use_index: 0,
            },
        ];
        assert_eq!(
            lower_module(APP, SourceType::ts(), "intlify", &dropped)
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
}
