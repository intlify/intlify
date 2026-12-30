// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! What code takes out of the namespace of a module, by reading its members,
//! by taking it apart, by spreading it, or by asking for its names.

use std::borrow::Cow;

use oxc_ast::ast::{AssignmentTarget, AssignmentTargetProperty, BindingPattern, Expression};
use oxc_ast::AstKind;
use oxc_semantic::{AstNodes, NodeId};
use oxc_span::{GetSpan, Span};

use super::split::member_access;

/// What code takes out of a namespace.
pub(super) enum Taken<'a> {
    /// The export of this name.
    Name(Cow<'a, str>),
    /// The export of a name made when the code runs.
    Computed,
    /// Every export but those taken by their names.
    Others,
}

impl<'a> Taken<'a> {
    /// The export of `name`, which is none where the code makes it.
    fn by(name: Option<Cow<'a, str>>) -> Self {
        name.map_or(Self::Computed, Self::Name)
    }

    /// What is taken out of `namespace`, as a statement's reads name it: as
    /// code writes it, such as `page.render` or `page["*"]`, or `page.*`, which
    /// no code writes, where it is taken by no name.
    pub(super) fn read_from(&self, namespace: &str) -> String {
        match self {
            Self::Name(name) => format!("{namespace}{}", member_access(name)),
            Self::Computed | Self::Others => format!("{namespace}.*"),
        }
    }
}

/// What the code around `given`, a read of a namespace, takes out of it, and
/// where: by reading a member, by taking it apart, by spreading it, or by
/// asking for its names. What [`gives_on`] the same namespace is seen
/// through.
///
/// What is taken once the namespace is in a variable, an object, or an array,
/// or once a function has it, is not here.
pub(super) fn taken_from<'a>(nodes: &AstNodes<'a>, given: NodeId) -> Vec<(Taken<'a>, Span)> {
    let mut taken = Vec::new();
    let mut value = given;
    loop {
        let span = nodes.kind(value).span();
        let user = nodes.parent_id(value);
        match nodes.kind(user) {
            user if gives_on(user, span) => {}
            AstKind::AssignmentExpression(assigned) => {
                taken_by_target(&assigned.left, &mut taken);
            }
            user => {
                match user {
                    AstKind::StaticMemberExpression(member) => {
                        let name = member.property.name.as_str().into();
                        taken.push((Taken::Name(name), member.span));
                    }
                    AstKind::ComputedMemberExpression(member) if member.object.span() == span => {
                        let name = member.static_property_name();
                        let name = name.map(|name| name.as_str().into());
                        taken.push((Taken::by(name), member.span));
                    }
                    AstKind::VariableDeclarator(declared) => {
                        taken_by_pattern(&declared.id, &mut taken);
                    }
                    AstKind::FormalParameter(parameter) => {
                        taken_by_pattern(&parameter.pattern, &mut taken);
                    }
                    AstKind::AssignmentPattern(default) => {
                        taken_by_pattern(&default.left, &mut taken);
                    }
                    AstKind::AssignmentTargetWithDefault(default) => {
                        taken_by_target(&default.binding, &mut taken);
                    }
                    // `{ ...namespace }`.
                    AstKind::SpreadElement(spread) => {
                        taken.push((Taken::Others, spread.span));
                    }
                    // `for (const name in namespace)`.
                    AstKind::ForInStatement(_) => taken.push((Taken::Others, span)),
                    AstKind::BinaryExpression(asked)
                        if asked.operator.is_in() && asked.right.span() == span =>
                    {
                        taken.push((Taken::by(written_name(&asked.left)), asked.span));
                    }
                    // `import show = namespace.show`.
                    AstKind::TSQualifiedName(member) => {
                        let name = member.right.name.as_str().into();
                        taken.push((Taken::Name(name), member.span));
                    }
                    _ => {}
                }
                return taken;
            }
        }
        value = user;
    }
}

/// Whether the value of `user` may be the namespace that its part at `given`
/// is. A namespace is an object, so what follows it is the value of an `&&`,
/// and a condition only asks whether it is there. It is no promise either, so
/// `await` gives it as it is, unless the module exports a function `then`,
/// which would keep an `import()` from giving the module too.
fn gives_on(user: AstKind<'_>, given: Span) -> bool {
    match user {
        AstKind::ParenthesizedExpression(_)
        | AstKind::TSAsExpression(_)
        | AstKind::TSSatisfiesExpression(_)
        | AstKind::TSNonNullExpression(_)
        | AstKind::TSTypeAssertion(_)
        | AstKind::AwaitExpression(_) => true,
        AstKind::LogicalExpression(chosen) => {
            !(chosen.operator.is_and() && chosen.left.span() == given)
        }
        AstKind::ConditionalExpression(chosen) => chosen.test.span() != given,
        AstKind::SequenceExpression(sequence) => sequence
            .expressions
            .last()
            .is_some_and(|last| last.span() == given),
        _ => false,
    }
}

/// The name `expression` writes, or none where the code makes it.
fn written_name<'a>(expression: &Expression<'a>) -> Option<Cow<'a, str>> {
    match expression.get_inner_expression() {
        Expression::StringLiteral(name) => Some(name.value.as_str().into()),
        Expression::TemplateLiteral(name) => name.single_quasi().map(|name| name.as_str().into()),
        _ => None,
    }
}

/// Add what `pattern` takes out of the namespace it is given.
fn taken_by_pattern<'a>(pattern: &BindingPattern<'a>, taken: &mut Vec<(Taken<'a>, Span)>) {
    let BindingPattern::ObjectPattern(pattern) = pattern else {
        return;
    };
    for property in &pattern.properties {
        taken.push((Taken::by(property.key.static_name()), property.span));
    }
    if let Some(rest) = &pattern.rest {
        taken.push((Taken::Others, rest.span));
    }
}

/// Add what an assignment to `target` takes out of the namespace it is given.
fn taken_by_target<'a>(target: &AssignmentTarget<'a>, taken: &mut Vec<(Taken<'a>, Span)>) {
    let AssignmentTarget::ObjectAssignmentTarget(pattern) = target else {
        return;
    };
    for property in &pattern.properties {
        let name = match property {
            AssignmentTargetProperty::AssignmentTargetPropertyIdentifier(property) => {
                Some(property.binding.name.as_str().into())
            }
            AssignmentTargetProperty::AssignmentTargetPropertyProperty(property) => {
                property.name.static_name()
            }
        };
        taken.push((Taken::by(name), property.span()));
    }
    if let Some(rest) = &pattern.rest {
        taken.push((Taken::Others, rest.span));
    }
}
