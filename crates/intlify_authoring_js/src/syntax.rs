// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! How the recognizers read an expression.

use oxc_ast::ast::{
    Expression, ObjectProperty, PropertyKind, StringLiteral, TemplateElement, TemplateLiteral,
    UnaryOperator,
};
use oxc_semantic::{Scoping, SymbolFlags, SymbolId};
use oxc_span::Span;

/// Return the expression transparent wrappers enclose.
///
/// Parentheses and TypeScript's `as`, `satisfies`, `!` and angle-bracket
/// assertions change nothing at run time, so what an expression is seen
/// through them is what its value is. They preserve what is already known;
/// they never establish anything the enclosed expression does not.
pub(crate) fn transparent<'x, 'a>(expression: &'x Expression<'a>) -> &'x Expression<'a> {
    let mut current = expression;
    loop {
        current = match current {
            Expression::ParenthesizedExpression(inner) => &inner.expression,
            Expression::TSAsExpression(inner) => &inner.expression,
            Expression::TSSatisfiesExpression(inner) => &inner.expression,
            Expression::TSNonNullExpression(inner) => &inner.expression,
            Expression::TSTypeAssertion(inner) => &inner.expression,
            _ => return current,
        };
    }
}

/// Whether `symbol` is what an import binds.
///
/// A TypeScript module may declare a value under the name of a type that it
/// imports. The name is one symbol then, and reads what the module declares.
pub(crate) fn is_imported(symbol: SymbolId, scoping: &Scoping) -> bool {
    let flags = scoping.symbol_flags(symbol);
    flags.contains(SymbolFlags::Import) && !flags.intersects(SymbolFlags::Value)
}

/// A literal whose whole text is written in the source: a string literal, or
/// a template without substitutions.
#[derive(Debug, Clone, Copy)]
pub(crate) enum StaticLiteral<'x, 'a> {
    String(&'x StringLiteral<'a>),
    Template(&'x TemplateLiteral<'a>),
}

impl StaticLiteral<'_, '_> {
    /// The literal's own span, inside any wrapper around it.
    pub(crate) fn span(self) -> Span {
        match self {
            Self::String(literal) => literal.span,
            Self::Template(template) => template.span,
        }
    }
}

/// Return the static literal an expression is, seen through its transparent
/// wrappers, when it is one.
pub(crate) fn static_literal<'x, 'a>(
    expression: &'x Expression<'a>,
) -> Option<StaticLiteral<'x, 'a>> {
    match transparent(expression) {
        Expression::StringLiteral(literal) => Some(StaticLiteral::String(literal)),
        Expression::TemplateLiteral(template) if template.expressions.is_empty() => {
            Some(StaticLiteral::Template(template))
        }
        _ => None,
    }
}

/// Return the string an expression spells statically, when it spells one.
///
/// A static literal spells its cooked value. This is for values where only
/// the text matters, such as a module specifier; message text is decoded with
/// its source positions instead.
pub(crate) fn static_string<'x>(expression: &'x Expression<'_>) -> Option<&'x str> {
    match static_literal(expression)? {
        StaticLiteral::String(literal) if !literal.lone_surrogates => Some(literal.value.as_str()),
        StaticLiteral::String(_) => None,
        StaticLiteral::Template(template) => {
            let element = template.quasis.first()?;
            if element.lone_surrogates {
                return None;
            }
            element.value.cooked.as_deref()
        }
    }
}

/// Whether `text`, the value of a literal the parser read, holds a letter.
///
/// A lone surrogate is no character, so the parser spells one, in a literal
/// that has any, as U+FFFD and four hexadecimal digits.
pub(crate) fn has_letter(text: &str, lone_surrogates: bool) -> bool {
    let mut characters = text.chars();
    while let Some(character) = characters.next() {
        if lone_surrogates && character == char::REPLACEMENT_CHARACTER {
            characters.nth(3);
        } else if character.is_alphabetic() {
            return true;
        }
    }
    false
}

/// Whether `element`, a part of a template between its values, holds a
/// letter.
pub(crate) fn element_has_letter(element: &TemplateElement<'_>) -> bool {
    let (text, lone_surrogates) = match &element.value.cooked {
        Some(cooked) => (cooked.as_str(), element.lone_surrogates),
        None => (element.value.raw.as_str(), false),
    };
    has_letter(text, lone_surrogates)
}

/// Whether `expression` shows no text wherever it is shown, as what it shows
/// reads the same in every locale: it is spelled as a string without a letter,
/// such as an empty one, `'×'` or `'12:30'`, as a number, or as a conditional
/// or a logical expression of such operands.
pub(crate) fn shows_no_text(expression: &Expression<'_>) -> bool {
    match transparent(expression) {
        Expression::NumericLiteral(_) | Expression::BigIntLiteral(_) => true,
        Expression::UnaryExpression(signed) => {
            matches!(
                signed.operator,
                UnaryOperator::UnaryNegation | UnaryOperator::UnaryPlus
            ) && matches!(
                transparent(&signed.argument),
                Expression::NumericLiteral(_) | Expression::BigIntLiteral(_)
            )
        }
        Expression::ConditionalExpression(either) => {
            shows_no_text(&either.consequent) && shows_no_text(&either.alternate)
        }
        Expression::LogicalExpression(either) => {
            shows_no_text(&either.left) && shows_no_text(&either.right)
        }
        _ => static_string(expression).is_some_and(|text| !has_letter(text, false)),
    }
}

/// Whether `property`, of an object literal, sets the object's prototype
/// rather than creating a property, as `__proto__: value` does. The shorthand
/// `{ __proto__ }`, a method, an accessor and a computed key each create one.
pub(crate) fn sets_prototype(property: &ObjectProperty<'_>) -> bool {
    property.kind == PropertyKind::Init
        && !property.method
        && !property.shorthand
        && !property.computed
        && property.key.static_name().as_deref() == Some("__proto__")
}

/// Whether `text` holds nothing but white space, if it holds anything.
pub(crate) fn is_blank(text: &str) -> bool {
    text.chars().all(is_blank_character)
}

/// Whether `character` is white space.
pub(crate) fn is_blank_character(character: char) -> bool {
    // JavaScript takes U+FEFF for white space, and Unicode does not.
    character.is_whitespace() || character == '\u{feff}'
}

#[cfg(test)]
mod tests {
    use oxc_allocator::Allocator;
    use oxc_ast::ast::ObjectPropertyKind;
    use oxc_parser::Parser;
    use oxc_span::GetSpan;

    use super::*;
    use crate::grammar::Grammar;
    use crate::test_support::parse;

    /// Whether `label` is what an import binds in the TypeScript module
    /// `text`.
    fn is_label_imported(text: &str) -> bool {
        let arena = Allocator::default();
        let parsed = parse(&arena, text, Grammar::TsModule);
        let scoping = parsed.semantic.scoping();
        let label = scoping.find_binding(scoping.root_scope_id(), "label".into());
        is_imported(label.expect("a name of the module"), scoping)
    }

    const IMPORTS: [&str; 3] = [
        "import { label } from './words'",
        "import label from './words'",
        "import * as label from './words'",
    ];

    #[test]
    fn a_name_that_a_module_declares_a_value_by_is_not_imported() {
        for declared in [
            "const label = 'Save'",
            "let label",
            "var label",
            "if (on) { var label = 'Save' }",
            "const { label } = words",
            "export const label = 'Save'",
            "function label() {}",
            "class label {}",
            "enum label { Save }",
            "namespace label { export const save = 'Save' }",
        ] {
            assert!(!is_label_imported(declared), "{declared}");
            for import in IMPORTS {
                for text in [
                    format!("{import}\n{declared}\n"),
                    format!("{declared}\n{import}\n"),
                ] {
                    assert!(!is_label_imported(&text), "{text}");
                }
            }
        }
    }

    #[test]
    fn a_name_that_a_module_declares_no_value_by_is_imported() {
        for declared in [
            "",
            "interface label {}",
            "type label = string",
            "function show(label: string) { const save = label }",
            "{ const label = 'Save' }",
        ] {
            for import in IMPORTS {
                let text = format!("{import}\n{declared}\n");
                assert!(is_label_imported(&text), "{text}");
            }
        }
    }

    #[test]
    fn a_type_that_a_module_declares_itself_is_not_imported() {
        for declared in ["interface label {}", "type label = string"] {
            assert!(!is_label_imported(declared), "{declared}");
        }
    }

    /// Parse `text` as one TypeScript expression and hand it to `check`.
    fn with_expression(text: &str, check: impl FnOnce(&Expression<'_>)) {
        let allocator = Allocator::default();
        let expression = Parser::new(&allocator, text, Grammar::TsModule.source_type())
            .parse_expression()
            .unwrap_or_else(|errors| panic!("{text:?} is an expression: {errors:?}"));
        check(&expression);
    }

    /// The source an expression covers once its wrappers are seen through.
    fn seen_through(text: &str) -> String {
        let mut seen = String::new();
        with_expression(text, |expression| {
            let span = transparent(expression).span();
            seen = text[span.start as usize..span.end as usize].to_owned();
        });
        seen
    }

    /// What `static_literal` reads `text` as: its kind and the source its
    /// span covers.
    fn literal(text: &str) -> Option<(&'static str, String)> {
        let mut found = None;
        with_expression(text, |expression| {
            found = static_literal(expression).map(|literal| {
                let kind = match literal {
                    StaticLiteral::String(_) => "string",
                    StaticLiteral::Template(_) => "template",
                };
                let span = literal.span();
                (
                    kind,
                    text[span.start as usize..span.end as usize].to_owned(),
                )
            });
        });
        found
    }

    fn spelled(text: &str) -> Option<String> {
        let mut spelled = None;
        with_expression(text, |expression| {
            spelled = static_string(expression).map(str::to_owned);
        });
        spelled
    }

    #[test]
    fn only_a_plain_member_of_that_name_sets_the_prototype() {
        for (text, sets) in [
            ("({ __proto__: a })", true),
            ("({ '__proto__': a })", true),
            ("({ __proto__ })", false),
            ("({ ['__proto__']: a })", false),
            ("({ __proto__() {} })", false),
            ("({ get __proto__() { return a } })", false),
            ("({ prototype: a })", false),
        ] {
            with_expression(text, |expression| {
                let Expression::ObjectExpression(object) = transparent(expression) else {
                    panic!("{text} is an object literal");
                };
                let ObjectPropertyKind::ObjectProperty(property) = &object.properties[0] else {
                    panic!("{text} has a property");
                };
                assert_eq!(sets_prototype(property), sets, "{text}");
            });
        }
    }

    #[test]
    fn white_space_as_javascript_and_as_unicode_say_is_blank() {
        for text in [
            "",
            " ",
            "\t\r\n",
            "\u{a0}",
            "\u{2028}",
            "\u{3000}",
            "\u{feff}",
            " \u{feff} ",
        ] {
            assert!(is_blank(text), "{text:?}");
        }
    }

    #[test]
    fn a_text_with_one_other_character_is_not_blank() {
        for text in ["a", " a ", "\u{feff}a", "-"] {
            assert!(!is_blank(text), "{text:?}");
        }
    }

    #[test]
    fn every_transparent_wrapper_is_seen_through_however_deeply_nested() {
        assert_eq!(seen_through("('Pay')"), "'Pay'");
        assert_eq!(seen_through("'Pay' as string"), "'Pay'");
        assert_eq!(seen_through("'Pay' satisfies string"), "'Pay'");
        assert_eq!(seen_through("value!"), "value");
        assert_eq!(seen_through("<string>'Pay'"), "'Pay'");
        assert_eq!(
            seen_through("((<string>('Pay' as string))!) satisfies string"),
            "'Pay'"
        );
    }

    #[test]
    fn an_expression_that_changes_its_value_is_not_a_wrapper() {
        // Each of these computes something, so what it holds is not what the
        // expression inside it holds.
        for text in [
            "-('Pay')",
            "`${'Pay'}`",
            "void 'Pay'",
            "f('Pay')",
            "flag ? 'Pay' : 'Save'",
        ] {
            assert_eq!(seen_through(text), text);
        }
    }

    #[test]
    fn a_string_literal_is_a_static_literal_inside_its_wrappers() {
        assert_eq!(literal("'Pay'"), Some(("string", "'Pay'".to_owned())));
        assert_eq!(
            literal("('Pay' as string)"),
            Some(("string", "'Pay'".to_owned()))
        );
    }

    #[test]
    fn a_template_without_substitutions_is_a_static_literal() {
        assert_eq!(literal("`Pay`"), Some(("template", "`Pay`".to_owned())));
        assert_eq!(literal("(`Pay`)!"), Some(("template", "`Pay`".to_owned())));
    }

    #[test]
    fn a_lone_surrogate_is_still_a_static_literal() {
        // Whether its text is accepted is for the decoder to say.
        assert_eq!(
            literal("'\x5cuD800'"),
            Some(("string", "'\x5cuD800'".to_owned()))
        );
    }

    #[test]
    fn anything_computed_is_not_a_static_literal() {
        for text in ["`Pay ${amount}`", "mf2`Pay`", "name", "'Pay' + 'now'", "42"] {
            assert_eq!(literal(text), None, "{text:?}");
        }
    }

    #[test]
    fn only_a_string_or_a_template_without_substitutions_spells_a_static_string() {
        assert_eq!(
            spelled("'fixture-authoring'"),
            Some("fixture-authoring".to_owned())
        );
        assert_eq!(
            spelled("`fixture-authoring`"),
            Some("fixture-authoring".to_owned())
        );
        assert_eq!(spelled("('fixture' as string)"), Some("fixture".to_owned()));
        // The cooked value, not the spelling.
        assert_eq!(
            spelled("'fixture\\x2dauthoring'"),
            Some("fixture-authoring".to_owned())
        );
        assert_eq!(spelled("``"), Some(String::new()));
        assert_eq!(spelled("`fixture-${name}`"), None);
        assert_eq!(spelled("name"), None);
        assert_eq!(spelled("'fixture' + '-authoring'"), None);
        assert_eq!(spelled("42"), None);
    }

    #[test]
    fn a_lone_surrogate_spells_no_string() {
        // The value is not a Rust string, so it is not a module specifier.
        assert_eq!(spelled("'\x5cuD800'"), None);
        assert_eq!(spelled("`\x5cuDC00`"), None);
    }

    #[test]
    fn a_letter_of_any_script_is_a_letter() {
        for text in ["a", "É", "保存", "4 а"] {
            assert!(has_letter(text, false), "{text}");
        }
        for text in ["", " ", "123", "×", "…", "—", "\u{FFFD}"] {
            assert!(!has_letter(text, false), "{text:?}");
        }
    }

    #[test]
    fn the_digits_that_spell_a_lone_surrogate_are_no_letters() {
        for text in ["\u{FFFD}d800", "\u{FFFD}fffd", "1\u{FFFD}d800\u{FFFD}dbff"] {
            assert!(!has_letter(text, true), "{text:?}");
        }
        for text in [
            "\u{FFFD}d800a",
            "a\u{FFFD}d800",
            "\u{FFFD}d800 \u{FFFD}dbff É",
        ] {
            assert!(has_letter(text, true), "{text:?}");
        }
        // They are letters in a literal that has none.
        assert!(has_letter("\u{FFFD}d800", false));
    }

    #[test]
    fn a_string_without_a_letter_and_a_number_show_no_text() {
        let shows = |text: &str| {
            let mut none = false;
            with_expression(text, |expression| none = shows_no_text(expression));
            !none
        };
        for text in [
            "''",
            "``",
            "' '",
            "'×'",
            "`…`",
            "'12:30'",
            "'$5.00'",
            "'😀'",
            "('→' as string)",
            "0",
            "1.5",
            "0x10",
            "10n",
            "-1",
            "+1",
            "-(1)",
            "-1n",
            "(0)!",
            "x ? '▲' : '▼'",
            "x ? 0 : (y ? '' : '—')",
            "'' || '—'",
        ] {
            assert!(!shows(text), "{text}");
        }
        for text in [
            "'a'",
            "`É`",
            "'5 kg'",
            "'保'",
            "`${x}`",
            "`×${x}`",
            "'×' + x",
            "x",
            "-x",
            "!0",
            "~1",
            "null",
            "true",
            "'\\ud800'",
            "'×\\udfff'",
            "x ? 'a' : ''",
            "x ? '' : 'a'",
            "x || '—'",
            "'' || x",
        ] {
            assert!(shows(text), "{text}");
        }
    }
}
