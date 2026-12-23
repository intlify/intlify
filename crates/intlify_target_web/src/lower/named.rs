// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Which files a unit names, by an import and by a URL.
//!
//! Vite's dev server asks its plugins where each import of a module leads.
//! It asks in the same way about each file the module names by its URL, as
//! `new URL('./worker.ts', import.meta.url)` does, to watch that file, and
//! nothing in what it asks says which of the two it is. The unit does, so it
//! is read for both.

use std::collections::BTreeSet;

use oxc_allocator::Allocator;
use oxc_ast::ast::{Argument, Expression, ImportDeclaration, NewExpression};
use oxc_ast::AstKind;
use oxc_semantic::Semantic;
use oxc_span::SourceType;

use super::map::semantic;
use super::{parse, unwrapped, LoweringFailure};

/// How a unit names other files, each as it is written.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NamedFiles {
    /// The specifiers of its imports, and of its exports from other modules,
    /// but where TypeScript erases them: where only types are taken, or
    /// nothing reads a name an import takes. Nothing asks for such a module.
    pub imports: BTreeSet<String>,
    /// The URLs it resolves against its own.
    pub urls: BTreeSet<String>,
}

impl NamedFiles {
    /// Read the files `source` names.
    ///
    /// # Errors
    ///
    /// When `source` does not parse.
    pub fn of(source: &str, source_type: SourceType) -> Result<Self, LoweringFailure> {
        let allocator = Allocator::default();
        let program = parse(&allocator, source, source_type)?;
        let semantic = semantic(&program);
        let mut named = Self::default();
        for node in semantic.nodes() {
            let import = match node.kind() {
                AstKind::ImportDeclaration(import)
                    if !source_type.is_typescript() || is_kept(import, &semantic) =>
                {
                    Some(import.source.value.to_string())
                }
                AstKind::ExportNamedDeclaration(export)
                    if export.export_kind.is_value()
                        && (export.specifiers.is_empty()
                            || export
                                .specifiers
                                .iter()
                                .any(|name| name.export_kind.is_value())) =>
                {
                    export
                        .source
                        .as_ref()
                        .map(|source| source.value.to_string())
                }
                AstKind::ExportAllDeclaration(export) if export.export_kind.is_value() => {
                    Some(export.source.value.to_string())
                }
                AstKind::ImportExpression(import) => text_of(&import.source),
                AstKind::NewExpression(new) => {
                    named.urls.extend(own_url(new));
                    None
                }
                _ => None,
            };
            named.imports.extend(import);
        }
        Ok(named)
    }
}

/// Whether an import stays once TypeScript is compiled: one that only runs
/// its module does, and one of names does when the unit reads any of them as
/// a value. `verbatimModuleSyntax`, which is not known here, keeps the others
/// too, but for those written with `type`.
fn is_kept(import: &ImportDeclaration<'_>, semantic: &Semantic<'_>) -> bool {
    import.import_kind.is_value()
        && import.specifiers.as_ref().is_none_or(|names| {
            names.is_empty()
                || names.iter().any(|name| {
                    semantic
                        .scoping()
                        .get_resolved_references(name.local().symbol_id())
                        .any(oxc_semantic::Reference::is_value)
                })
        })
}

/// The URL `new URL(url, import.meta.url)` resolves against the module's own,
/// where it is written as a text.
fn own_url(new: &NewExpression<'_>) -> Option<String> {
    let Expression::Identifier(callee) = unwrapped(&new.callee) else {
        return None;
    };
    let mut arguments = new.arguments.iter().map(Argument::as_expression);
    let (url, base) = (arguments.next()??, arguments.next()??);
    let is_own = matches!(
        unwrapped(base),
        Expression::StaticMemberExpression(member)
            if member.property.name == "url"
                && matches!(unwrapped(&member.object), Expression::ImportMeta(_))
    );
    if callee.name == "URL" && is_own {
        text_of(url)
    } else {
        None
    }
}

/// The text a string, or a template that takes no value, holds.
fn text_of(expression: &Expression<'_>) -> Option<String> {
    match unwrapped(expression) {
        Expression::StringLiteral(text) => Some(text.value.to_string()),
        Expression::TemplateLiteral(template) if template.expressions.is_empty() => template
            .quasis
            .first()?
            .value
            .cooked
            .as_ref()
            .map(ToString::to_string),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(source: &str) -> (Vec<String>, Vec<String>) {
        let NamedFiles { imports, urls } =
            NamedFiles::of(source, SourceType::ts()).expect("the source parses");
        (imports.into_iter().collect(), urls.into_iter().collect())
    }

    #[test]
    fn an_import_that_runs_its_module_names_it() {
        for source in [
            "import '@/a'",
            "import {} from '@/a'",
            "import { a } from '@/a'\na()",
            "import { type A, a } from '@/a'\nexport const b: A = a",
            "import a from '@/a'\nexport { a }",
            "import * as a from '@/a'\nexport const b = () => a.b",
            "export { a } from '@/a'",
            "export { type A, a } from '@/a'",
            "export {} from '@/a'",
            "export * from '@/a'",
            "export * as a from '@/a'",
            "export const a = () => import('@/a')",
            "export const a = () => import(`@/a`)",
            "export const a = () => import(('@/a' as string))",
        ] {
            assert_eq!(named(source), (vec!["@/a".to_owned()], vec![]), "{source}");
        }
    }

    #[test]
    fn an_import_of_types_alone_names_nothing() {
        for source in [
            "import type { A } from '@/a'\nexport const b = (a: A) => a",
            "import type { A } from '@/a'\nexport { A }",
            "import type {} from '@/a'",
            "import { type A } from '@/a'\nexport const b = (a: A) => a",
            // It is no `type` import, and is erased all the same.
            "import { A } from '@/a'\nexport const b = (a: A) => a",
            "import * as a from '@/a'\nexport const b = (c: a.A) => c",
            "import { a } from '@/a'",
            "export type { A } from '@/a'",
            "export { type A } from '@/a'",
            "export type * from '@/a'",
            "export type A = typeof import('@/a')",
            "export const a = (name: string) => import(name)",
            "export const a = (name: string) => import(`./${name}.ts`)",
        ] {
            assert_eq!(named(source), (vec![], vec![]), "{source}");
        }
    }

    #[test]
    fn javascript_keeps_every_import() {
        for source in [
            "import '@/a'",
            "import {} from '@/a'",
            "import { a } from '@/a'",
            "import * as a from '@/a'",
        ] {
            let named = NamedFiles::of(source, SourceType::mjs()).expect("the source parses");
            assert_eq!(
                named.imports,
                BTreeSet::from(["@/a".to_owned()]),
                "{source}"
            );
        }
    }

    #[test]
    fn a_text_resolved_against_the_modules_own_url_names_a_file() {
        for source in [
            "new URL('./a.ts', import.meta.url)",
            "new URL(`./a.ts`, import.meta.url).href",
            "new Worker(new URL('./a.ts', import.meta.url), { type: 'module' })",
            "new /* the */ URL(\n  // the worker's\n  './a.ts',\n  import.meta.url,\n)",
            "new URL('./a.ts' as string, (import.meta).url)",
            "new (URL)(('./a.ts'), (import.meta.url as string))",
        ] {
            assert_eq!(
                named(source),
                (vec![], vec!["./a.ts".to_owned()]),
                "{source}"
            );
        }
    }

    #[test]
    fn any_other_url_names_no_file_of_the_unit() {
        for source in [
            "new URL('./a.ts')",
            "new URL('./a.ts', document.baseURI)",
            "new URL('./a.ts', import.meta.env)",
            "new URL('./a.ts', location.url)",
            "new URL('./a.ts', '' + import.meta.url)",
            "new Request('./a.ts', import.meta.url)",
            "new self.URL('./a.ts', import.meta.url)",
            "new URL(...a, import.meta.url)",
            "new URL(a, import.meta.url)",
            "new URL(`./${a}.ts`, import.meta.url)",
            "URL('./a.ts', import.meta.url)",
        ] {
            assert_eq!(named(source), (vec![], vec![]), "{source}");
        }
    }

    #[test]
    fn a_unit_that_does_not_parse_says_so() {
        assert!(NamedFiles::of("import {", SourceType::ts()).is_err());
    }
}
