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
//! parenthesized value. The intrinsic import is removed, and everything after
//! it moves into `createApplication(binding)`, which returns `{ render }`.
//! Parameter objects and receivers stay where they were, so they evaluate
//! once and in their original order. Anything else is refused rather than
//! rewritten.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::ops::Range;

use oxc_allocator::Allocator;
use oxc_ast::ast::{CallExpression, Declaration, Statement, VariableDeclarationKind};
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
    typescript: bool,
    module: &str,
    sites: &[Site],
) -> Result<String, LoweringFailure> {
    let allocator = Allocator::default();
    let source_type = if typescript {
        SourceType::ts()
    } else {
        SourceType::mjs()
    };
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
    let mut edits: Vec<(Range<usize>, String)> = Vec::new();
    let mut body_start = None;
    let mut render = false;
    for statement in &program.body {
        let span = statement.span();
        match statement {
            Statement::ImportDeclaration(import) if import.source.value == module => {
                let end = after_newline(source, span.end as usize);
                edits.push((span.start as usize..end, String::new()));
                body_start = Some(end);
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
                    edits.push((
                        span.start as usize..function.span.start as usize,
                        String::new(),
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
    let text = |range: &Range<usize>| &source[range.clone()];
    for site in sites {
        let (range, replacement) = match site {
            Site::UiLiteral {
                range,
                handle,
                use_index,
            } => (
                range.clone(),
                format!("{format}({handles}[{handle}], {use_index})"),
            ),
            Site::InlineIntent {
                call,
                handle,
                use_index,
            } => {
                let arguments = calls.arguments(call)?;
                let mut replacement = format!("{format}({handles}[{handle}], {use_index}");
                if let Some(parameters) = arguments.get(1) {
                    replacement.push_str(", ");
                    replacement.push_str(text(parameters));
                }
                replacement.push(')');
                (call.clone(), replacement)
            }
            Site::DeclarationUse { call, use_index } => {
                let arguments = calls.arguments(call)?;
                let declaration = arguments
                    .first()
                    .ok_or_else(|| failure(call.start as u32, "`intent()` names no declaration"))?;
                let mut replacement = format!("{format}({}, {use_index}", text(declaration));
                if let Some(parameters) = arguments.get(1) {
                    replacement.push_str(", ");
                    replacement.push_str(text(parameters));
                }
                replacement.push(')');
                (call.clone(), replacement)
            }
            Site::Mf2Declaration { range, handle } => {
                (range.clone(), format!("{handles}[{handle}]"))
            }
            Site::Exclusion { call } => {
                let arguments = calls.arguments(call)?;
                let value = arguments
                    .first()
                    .ok_or_else(|| failure(call.start as u32, "`noIntent()` has no value"))?;
                (call.clone(), format!("({})", text(value)))
            }
        };
        edits.push((range, replacement));
    }
    edits.sort_by_key(|(range, _)| (range.start, range.end));
    if let Some(pair) = edits
        .windows(2)
        .find(|pair| pair[0].0.end > pair[1].0.start)
    {
        return Err(failure(pair[1].0.start as u32, "two sites overlap"));
    }

    let insert_at = body_start.unwrap_or(0);
    let mut out = String::with_capacity(source.len() + 256);
    let mut position = 0;
    let mut inserted = false;
    for (range, replacement) in &edits {
        if !inserted && range.start >= insert_at {
            out.push_str(&source[position..insert_at.max(position)]);
            position = position.max(insert_at);
            out.push_str(&prologue(&binding, &format, &handles));
            inserted = true;
        }
        out.push_str(&source[position..range.start]);
        out.push_str(replacement);
        position = range.end;
        if !inserted && position == insert_at {
            out.push_str(&prologue(&binding, &format, &handles));
            inserted = true;
        }
    }
    if !inserted {
        out.push_str(&source[position..insert_at.max(position)]);
        position = position.max(insert_at);
        out.push_str(&prologue(&binding, &format, &handles));
    }
    out.push_str(&source[position..]);
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str("  return { render }\n}\n");
    Ok(out)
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
            lower_module(APP, true, "intlify", &sites()).unwrap(),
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
        let lowered = lower_module(&source, true, "intlify", &sites).unwrap();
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
                lower_module(source, true, "intlify", &[]).is_err(),
                "{label}"
            );
        }
        assert!(lower_module("export function render( {}\n", true, "intlify", &[]).is_err());
    }

    #[test]
    fn a_site_that_is_not_a_call_is_refused() {
        let wrong = [Site::Exclusion {
            call: range(APP, "'Intlify'"),
        }];
        assert!(lower_module(APP, true, "intlify", &wrong).is_err());
    }
}
