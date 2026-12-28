// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! What the top level of a unit may hold.
//!
//! A declaration that needs a Localizer moves into the factory, so it may take
//! only a form whose evaluation runs no application code; and a name that needs
//! one is read by an import of it, not from the namespace of its unit, which the
//! lowered module no longer exports it from.

use std::collections::BTreeSet;
use std::ops::Range;

use oxc_ast::ast::{
    ArrayExpressionElement, BindingPattern, CallExpression, Class, ClassElement, Declaration,
    ExportDefaultDeclarationKind, Expression, ObjectPropertyKind, PropertyKind, Statement,
    UnaryOperator, VariableDeclaration, VariableDeclarationKind,
};
use oxc_span::{GetSpan, Span};

use super::map::ImportBinding;
use super::split::{is_identifier, key, span_range, Unit};
use super::taken::{taken_from, Taken};
use super::{failure, reads_arguments, unwrapped, LoweringFailure, Site};

/// Which function has a Localizer when it runs: what a module runs at its top
/// has none.
pub(super) const CALLED_THROUGH_ONE: &str =
    "that another module calls through a Localizer, such as `localizer.instantiate(page).render()`";

impl Unit<'_, '_> {
    /// Check that a declaration that needs a Localizer takes a form that may
    /// move into the factory.
    pub(super) fn admit(
        &self,
        statement: &Statement<'_>,
        index: usize,
    ) -> Result<(), LoweringFailure> {
        let before = self.declared_before(index);
        match statement {
            Statement::FunctionDeclaration(_) => Ok(()),
            Statement::ClassDeclaration(class) => admit_class(class, &before, self),
            Statement::VariableDeclaration(declaration) => self.admit_const(declaration, &before),
            Statement::ExportNamedDeclaration(export) => match &export.declaration {
                Some(Declaration::FunctionDeclaration(_)) => Ok(()),
                Some(Declaration::ClassDeclaration(class)) => admit_class(class, &before, self),
                Some(Declaration::VariableDeclaration(declaration)) => {
                    self.admit_const(declaration, &before)
                }
                _ => Err(unsupported_declaration(export.span.start)),
            },
            Statement::ExportDefaultDeclaration(export) => match &export.declaration {
                ExportDefaultDeclarationKind::FunctionDeclaration(_) => Ok(()),
                ExportDefaultDeclarationKind::ClassDeclaration(class) => {
                    admit_class(class, &before, self)
                }
                expression => match expression.as_expression() {
                    Some(expression) => self.admit_value(expression, &before),
                    None => Err(unsupported_declaration(export.span.start)),
                },
            },
            _ => Err(unsupported_declaration(statement.span().start)),
        }
    }

    /// Check that a `const` that needs a Localizer binds one name to a value
    /// whose evaluation runs no application code.
    fn admit_const(
        &self,
        declaration: &VariableDeclaration<'_>,
        before: &BTreeSet<String>,
    ) -> Result<(), LoweringFailure> {
        if declaration.kind != VariableDeclarationKind::Const {
            return Err(failure(
                declaration.span.start,
                "a `let` or `var` declaration that needs a Localizer may not be at the top level: declare it with `const`, or inside a function",
            ));
        }
        for declarator in &declaration.declarations {
            let (BindingPattern::BindingIdentifier(_), Some(init)) =
                (&declarator.id, &declarator.init)
            else {
                return Err(failure(
                    declarator.span.start,
                    "a top-level `const` that needs a Localizer binds one name to a value",
                ));
            };
            self.admit_value(init, before)?;
        }
        Ok(())
    }

    /// The names bound before the statement at `index`: every import, and
    /// what each earlier statement declares.
    fn declared_before(&self, index: usize) -> BTreeSet<String> {
        let map = self.map;
        let mut before: BTreeSet<String> = map
            .imports
            .iter()
            .flat_map(|import| {
                import.bindings.iter().map(|binding| match binding {
                    ImportBinding::Named { local, .. }
                    | ImportBinding::Default { local }
                    | ImportBinding::Namespace { local } => local.clone(),
                })
            })
            .collect();
        for statement in &map.statements[..index] {
            before.extend(statement.declares.iter().cloned());
        }
        before
    }

    /// Check that evaluating `value` runs no application code.
    fn admit_value(
        &self,
        value: &Expression<'_>,
        before: &BTreeSet<String>,
    ) -> Result<(), LoweringFailure> {
        let refused = || {
            failure(
                value.span().start,
                &format!("a top-level declaration that needs a Localizer may hold only functions, arrow functions that do not read `arguments`, `mf2` tags, literals, names imported or declared before it, `intent()` without a parameter object, `noIntent()` of one of these, and objects and arrays of them: move anything else into a function, and call that inside one {CALLED_THROUGH_ONE}"),
            )
        };
        match unwrapped(value) {
            Expression::FunctionExpression(_)
            | Expression::StringLiteral(_)
            | Expression::NumericLiteral(_)
            | Expression::BigIntLiteral(_)
            | Expression::BooleanLiteral(_)
            | Expression::NullLiteral(_)
            | Expression::RegExpLiteral(_) => Ok(()),
            // `-1` is a number to whoever reads it.
            Expression::UnaryExpression(signed)
                if signed.operator == UnaryOperator::UnaryNegation
                    && matches!(
                        unwrapped(&signed.argument),
                        Expression::NumericLiteral(_) | Expression::BigIntLiteral(_)
                    ) =>
            {
                Ok(())
            }
            Expression::TemplateLiteral(template) if template.expressions.is_empty() => Ok(()),
            Expression::ArrowFunctionExpression(arrow) if !reads_arguments(arrow) => Ok(()),
            Expression::TaggedTemplateExpression(tag)
                if self.is_site(tag.span, |site| matches!(site, Site::Mf2Declaration { .. })) =>
            {
                Ok(())
            }
            Expression::Identifier(identifier) if before.contains(identifier.name.as_str()) => {
                Ok(())
            }
            Expression::CallExpression(call) => match self.kept(call) {
                Some(kept) => self.admit_value(kept, before),
                None => self.admit_call(call.span, value),
            },
            Expression::ObjectExpression(object) => {
                for property in &object.properties {
                    match property {
                        ObjectPropertyKind::ObjectProperty(property) if !property.computed => {
                            if property.kind == PropertyKind::Init {
                                self.admit_value(&property.value, before)?;
                            }
                        }
                        _ => return Err(refused()),
                    }
                }
                Ok(())
            }
            Expression::ArrayExpression(array) => {
                for element in &array.elements {
                    match element {
                        ArrayExpressionElement::SpreadElement(_) => return Err(refused()),
                        ArrayExpressionElement::Elision(_) => {}
                        element => {
                            if let Some(expression) = element.as_expression() {
                                self.admit_value(expression, before)?;
                            }
                        }
                    }
                }
                Ok(())
            }
            _ => Err(refused()),
        }
    }

    /// The value `call` keeps as written, when it is a `noIntent()`, which
    /// gives that value and runs nothing.
    fn kept<'x, 'n>(&self, call: &'x CallExpression<'n>) -> Option<&'x Expression<'n>> {
        let range = span_range(call.span);
        self.sites
            .iter()
            .any(|site| matches!(site, Site::Exclusion { call } if *call == range))
            .then(|| call.arguments.first()?.as_expression())
            .flatten()
    }

    /// Check a call held by a declaration that moves: only an `intent()`
    /// without a parameter object, which formats once for each instance.
    fn admit_call(&self, span: Span, value: &Expression<'_>) -> Result<(), LoweringFailure> {
        let range = span_range(span);
        let site = self.sites.iter().find(|site| match site {
            Site::InlineIntent { call, .. } | Site::DeclarationUse { call, .. } => *call == range,
            _ => false,
        });
        let parameterless = self
            .calls
            .arguments(&range)
            .is_ok_and(|arguments| arguments.len() == 1);
        match site {
            Some(Site::InlineIntent {
                assembles: false, ..
            }) if parameterless => Ok(()),
            Some(Site::DeclarationUse {
                assembles: false, ..
            }) if parameterless && self.names_one_declaration(&range) => Ok(()),
            Some(_) => Err(failure(
                span.start,
                &format!("an `intent()` with a parameter object, an `intent()` choosing among declarations, or an `intentNodes()` may not be in a top-level declaration, where it would run for each Localizer: move it into a function, and call that inside one {CALLED_THROUGH_ONE}"),
            )),
            None => Err(failure(
                value.span().start,
                &format!("a top-level declaration that needs a Localizer may not call anything but `noIntent()` and an `intent()` without a parameter object: move the call into a function, and call that inside one {CALLED_THROUGH_ONE}"),
            )),
        }
    }

    /// Whether the use at `call` names its declaration directly, choosing
    /// none by a condition, which would run application code.
    fn names_one_declaration(&self, call: &Range<usize>) -> bool {
        self.calls
            .names
            .get(&(call.start, call.end))
            .and_then(|names| names.first())
            .is_some_and(Option::is_some)
    }

    /// Whether one of the sites satisfying `kind` lies exactly at `span`.
    fn is_site(&self, span: Span, kind: impl Fn(&Site) -> bool) -> bool {
        let range = span_range(span);
        self.sites.iter().any(|site| {
            kind(site)
                && match site {
                    Site::Mf2Declaration { range: at, .. } => *at == range,
                    _ => false,
                }
        })
    }

    /// Refuse what takes a name that needs a Localizer out of a namespace
    /// import, which the lowered module no longer exports, and what may take
    /// one: a computed name, and the rest of the names.
    pub(super) fn check_namespace_reads(&self) -> Result<(), LoweringFailure> {
        let scoping = self.semantic.scoping();
        let nodes = self.semantic.nodes();
        for import in &self.map.imports {
            let Some(needing) = self.needing_of(&import.specifier) else {
                continue;
            };
            let unit = &import.specifier;
            for binding in &import.bindings {
                let ImportBinding::Namespace { local } = binding else {
                    continue;
                };
                let Some(symbol) =
                    scoping.get_binding(scoping.root_scope_id(), local.as_str().into())
                else {
                    continue;
                };
                for reference in scoping.get_resolved_references(symbol) {
                    if !reference.is_value() {
                        continue;
                    }
                    for (taken, at) in taken_from(nodes, reference.node_id()) {
                        let reason = match taken {
                            Taken::Name(name) if !needing.contains(&*name) => continue,
                            Taken::Name(name) => {
                                let import = import_of_name(&name, unit);
                                format!("`{name}` needs a Localizer: import it by name, `{import}`, rather than read it from a namespace")
                            }
                            Taken::Computed => format!("`{local}` names a unit with names that need a Localizer, so its members may not be read by a computed name"),
                            Taken::Others => format!("`{local}` names a unit with names that need a Localizer, so its members may not be taken together: take each by its name"),
                        };
                        return Err(failure(at, &reason));
                    }
                }
            }
        }
        Ok(())
    }
}

/// Check that evaluating a class that moves runs no application code.
fn admit_class(
    class: &Class<'_>,
    before: &BTreeSet<String>,
    unit: &Unit<'_, '_>,
) -> Result<(), LoweringFailure> {
    let refused = |at: u32| {
        failure(
            at,
            &format!("a top-level class that needs a Localizer may extend only a name imported or declared before it, and may have no static block, computed key, or decorator, and only such values as static fields as a top-level `const` that needs a Localizer may hold: declare any other class, such as a custom element, in a function {CALLED_THROUGH_ONE}"),
        )
    };
    if !class.decorators.is_empty() {
        return Err(refused(class.span.start));
    }
    if let Some(parent) = &class.super_class {
        match unwrapped(parent) {
            Expression::Identifier(identifier) if before.contains(identifier.name.as_str()) => {}
            _ => return Err(refused(parent.span().start)),
        }
    }
    for element in &class.body.body {
        match element {
            ClassElement::StaticBlock(block) => return Err(refused(block.span.start)),
            ClassElement::MethodDefinition(method) => {
                if method.computed || !method.decorators.is_empty() {
                    return Err(refused(method.span.start));
                }
            }
            ClassElement::PropertyDefinition(property) => {
                if property.computed || !property.decorators.is_empty() {
                    return Err(refused(property.span.start));
                }
                if property.r#static {
                    if let Some(value) = &property.value {
                        unit.admit_value(value, before)?;
                    }
                }
            }
            ClassElement::AccessorProperty(property) => {
                if property.computed || !property.decorators.is_empty() {
                    return Err(refused(property.span.start));
                }
                if property.r#static {
                    if let Some(value) = &property.value {
                        unit.admit_value(value, before)?;
                    }
                }
            }
            ClassElement::TSIndexSignature(_) => {}
        }
    }
    Ok(())
}

fn unsupported_declaration(at: u32) -> LoweringFailure {
    failure(
        at,
        "only a function, a class, or a `const` may need a Localizer at the top level",
    )
}

/// The import of `name`, an export of `unit`, by its name.
fn import_of_name(name: &str, unit: &str) -> String {
    match name {
        "default" => format!("import name from '{unit}'"),
        name if is_identifier(name) => format!("import {{ {name} }} from '{unit}'"),
        name => format!("import {{ {} as name }} from '{unit}'", key(name)),
    }
}
