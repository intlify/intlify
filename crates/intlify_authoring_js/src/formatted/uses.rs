// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! What a unit does with its names, beside reading what is in them.
//!
//! An object or a list may be changed by whatever has it, so what is in one
//! stays known only while the names that hold it are the only ones to have
//! it, and only read it. Each use of a name is taken for one that gives what
//! it holds to something else, unless it is one of these: a read of a
//! member or an element, a call of a method, a spread, a loop over it, and a
//! pattern that takes something out of it. What a type says is no use.

use std::collections::{BTreeMap, BTreeSet};

use oxc_ast::ast::{
    Argument, BindingPattern, CallExpression, ExportDefaultDeclaration, ExportSpecifier,
    Expression, ForOfStatement, IdentifierReference, ImportExpression, MemberExpression,
    MethodDefinition, ObjectProperty, Program, PropertyDefinition, PropertyKey,
    SimpleAssignmentTarget, SpreadElement, TSType, TaggedTemplateExpression, UnaryExpression,
    UnaryOperator, VariableDeclarator,
};
use oxc_ast_visit::{walk, Visit};
use oxc_semantic::{Scoping, SymbolId};

use super::{formatter_takes, Held, MAP};
use crate::syntax::{static_string, transparent};

/// The methods of a list that leave it as it is, and give it to nothing but
/// the function they are called with.
const READERS: [&str; 21] = [
    "at",
    "entries",
    "every",
    "filter",
    "find",
    "findIndex",
    "findLast",
    "findLastIndex",
    "forEach",
    "includes",
    "indexOf",
    "join",
    "keys",
    "lastIndexOf",
    MAP,
    "slice",
    "some",
    "toReversed",
    "toSorted",
    "values",
    "with",
];

/// Those of them that call the function with the list, too, after an element
/// and its place.
const CALLERS: [&str; 9] = [
    "every",
    "filter",
    "find",
    "findIndex",
    "findLast",
    "findLastIndex",
    "forEach",
    MAP,
    "some",
];

/// The functions of the platform that a list is read with, which change
/// nothing. Any other name no unit declares may be one a script of the page
/// gives, which may do anything.
const CONVERSIONS: [&str; 7] = [
    "BigInt",
    "Boolean",
    "Number",
    "String",
    "encodeURIComponent",
    "parseFloat",
    "parseInt",
];

/// What is done with a name, beside reading what is in it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Use {
    /// Whether something else may have what it holds, and change it.
    is_shared: bool,
    /// Whether another unit may import it. Not every import is resolved, so
    /// one that is not known of may change what it holds.
    is_exported: bool,
    /// The methods that are called of it.
    called: BTreeSet<String>,
}

impl Use {
    /// What is still known of what the name holds, given that it was `held`.
    pub(super) fn keeps(&self, held: &Held) -> Held {
        let is_function = |held: &Held| matches!(held, Held::Function(_));
        let only_calls =
            |is_known: &dyn Fn(&str) -> bool| self.called.iter().all(|name| is_known(name));
        match held {
            // It is an object still, so what it has is no method of a list, a
            // number, or a date.
            Held::Object(_) if self.is_shared => Held::object(BTreeMap::new()),
            Held::List(_) if self.is_shared => Held::Other,
            Held::List(_) if !self.is_exported && only_calls(&|name| READERS.contains(&name)) => {
                held.clone()
            }
            Held::Object(members)
                if only_calls(&|name| members.get(name).is_some_and(is_function)) =>
            {
                if !self.is_exported {
                    return held.clone();
                }
                // A function in one is not put there to be changed.
                let functions = members.iter().filter(|(_, held)| is_function(held));
                let functions = functions.map(|(name, held)| (name.clone(), held.clone()));
                Held::object(functions.collect())
            }
            Held::Object(_) => Held::object(BTreeMap::new()),
            Held::List(_) => Held::Other,
            // Nothing changes a text or a function.
            _ => held.clone(),
        }
    }

    /// Note that something else may have what the name holds.
    pub(crate) fn share(&mut self) {
        self.is_shared = true;
    }

    /// Note that another unit may import the name.
    pub(crate) fn export(&mut self) {
        self.is_exported = true;
    }

    /// Add what `other` says is done with the same.
    pub(crate) fn join(&mut self, other: &Self) {
        self.is_shared |= other.is_shared;
        self.is_exported |= other.is_exported;
        self.called.extend(other.called.iter().cloned());
    }
}

/// What a unit does with its names, and what else of it another has to know.
#[derive(Debug, Default)]
pub(crate) struct Uses {
    pub(super) names: BTreeMap<SymbolId, Use>,
    /// Those of the names of the platform's methods that format a value that
    /// it has methods of its own under.
    pub(crate) methods: BTreeSet<String>,
    /// The specifiers of the units it loads when they are used.
    pub(crate) loaded: BTreeSet<String>,
}

impl Uses {
    pub(crate) fn of(program: &Program<'_>, scoping: &Scoping) -> Self {
        let mut survey = Survey {
            scoping,
            uses: Self::default(),
            read: BTreeSet::new(),
        };
        survey.visit_program(program);
        survey.uses
    }

    /// What is done with each name of the top level, by name.
    pub(crate) fn top_level(&self, scoping: &Scoping) -> BTreeMap<String, Use> {
        let names = scoping.iter_bindings_in(scoping.root_scope_id());
        let used = names.filter_map(|symbol| {
            let name = scoping.symbol_name(symbol).to_owned();
            Some((name, self.names.get(&symbol)?.clone()))
        });
        used.collect()
    }
}

struct Survey<'s> {
    scoping: &'s Scoping,
    uses: Uses,
    /// Where the names start that are only read there.
    read: BTreeSet<u32>,
}

impl Survey<'_> {
    /// The use of the name that `expression` is, if it is one of the unit.
    fn use_of(&mut self, expression: &Expression<'_>) -> Option<&mut Use> {
        let Expression::Identifier(name) = transparent(expression) else {
            return None;
        };
        let reference = self.scoping.get_reference(name.reference_id.get()?);
        Some(self.uses.names.entry(reference.symbol_id()?).or_default())
    }

    /// Note that `expression`, if it is a name, is only read where it is.
    fn only_read(&mut self, expression: &Expression<'_>) {
        if let Expression::Identifier(name) = transparent(expression) {
            self.read.insert(name.span.start);
        }
    }

    /// Note that what `expression` holds, if it is a name, may be changed.
    fn share(&mut self, expression: &Expression<'_>) {
        if let Some(used) = self.use_of(expression) {
            used.share();
        }
    }

    /// Note that `call` calls `member`.
    fn call_method(&mut self, call: &CallExpression<'_>, member: &MemberExpression<'_>) {
        let object = member.object();
        let Some(name) = member.static_property_name() else {
            return self.share(object);
        };
        if let Some(used) = self.use_of(object) {
            used.called.insert(name.to_owned());
        }
        if CALLERS.contains(&name) && !self.takes_two(call.arguments.first()) {
            self.share(object);
        }
    }

    /// Whether `function` is known to take no more than an element and its
    /// place: it is written there and names no more, or it is one of the
    /// [`CONVERSIONS`].
    fn takes_two(&self, function: Option<&Argument<'_>>) -> bool {
        match function.and_then(Argument::as_expression) {
            Some(Expression::ArrowFunctionExpression(arrow)) => {
                arrow.params.rest.is_none() && arrow.params.items.len() <= 2
            }
            Some(Expression::Identifier(name)) => {
                let reference = name.reference_id.get();
                let symbol = |id| self.scoping.get_reference(id).symbol_id();
                reference.and_then(symbol).is_none() && CONVERSIONS.contains(&name.name.as_str())
            }
            _ => false,
        }
    }

    /// Note that the unit has a method of its own under `key`, unless the
    /// `value` it is given there is a literal.
    fn own(&mut self, key: Option<&str>, value: Option<&Expression<'_>>) {
        let is_method = !value.is_some_and(Expression::is_literal);
        if let Some(name) = key.filter(|name| is_method && formatter_takes(name).is_some()) {
            self.uses.methods.insert(name.to_owned());
        }
    }
}

/// How `key` names a member, if the code says it.
pub(super) fn name_of(key: &PropertyKey<'_>) -> Option<String> {
    key.static_name().map(std::borrow::Cow::into_owned)
}

impl<'a> Visit<'a> for Survey<'_> {
    fn visit_identifier_reference(&mut self, name: &IdentifierReference<'a>) {
        if !self.read.remove(&name.span.start) {
            let reference = name.reference_id.get();
            let symbol = |id| self.scoping.get_reference(id).symbol_id();
            if let Some(symbol) = reference.and_then(symbol) {
                self.uses.names.entry(symbol).or_default().share();
            }
        }
    }

    fn visit_ts_type(&mut self, _type: &TSType<'a>) {}

    /// Each unit that imports the name says what it does with it.
    fn visit_export_specifier(&mut self, _export: &ExportSpecifier<'a>) {}

    fn visit_export_default_declaration(&mut self, export: &ExportDefaultDeclaration<'a>) {
        if let Some(value) = export.declaration.as_expression() {
            self.only_read(value);
        }
        walk::walk_export_default_declaration(self, export);
    }

    fn visit_member_expression(&mut self, member: &MemberExpression<'a>) {
        self.only_read(member.object());
        walk::walk_member_expression(self, member);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if let Some(member) = transparent(&call.callee).as_member_expression() {
            self.call_method(call, member);
        }
        walk::walk_call_expression(self, call);
    }

    fn visit_tagged_template_expression(&mut self, tagged: &TaggedTemplateExpression<'a>) {
        if let Some(member) = transparent(&tagged.tag).as_member_expression() {
            self.share(member.object());
        }
        walk::walk_tagged_template_expression(self, tagged);
    }

    fn visit_spread_element(&mut self, spread: &SpreadElement<'a>) {
        self.only_read(&spread.argument);
        walk::walk_spread_element(self, spread);
    }

    fn visit_for_of_statement(&mut self, statement: &ForOfStatement<'a>) {
        self.only_read(&statement.right);
        walk::walk_for_of_statement(self, statement);
    }

    fn visit_variable_declarator(&mut self, declarator: &VariableDeclarator<'a>) {
        if !matches!(declarator.id, BindingPattern::BindingIdentifier(_)) {
            if let Some(value) = &declarator.init {
                self.only_read(value);
            }
        }
        walk::walk_variable_declarator(self, declarator);
    }

    fn visit_unary_expression(&mut self, unary: &UnaryExpression<'a>) {
        if unary.operator == UnaryOperator::Delete {
            if let Some(member) = transparent(&unary.argument).as_member_expression() {
                self.share(member.object());
            }
        }
        walk::walk_unary_expression(self, unary);
    }

    fn visit_simple_assignment_target(&mut self, target: &SimpleAssignmentTarget<'a>) {
        // It may have a type assertion around it.
        let inner = target.get_expression().map(transparent);
        let member = target.as_member_expression();
        if let Some(member) = member.or_else(|| inner?.as_member_expression()) {
            self.share(member.object());
            self.own(member.static_property_name(), None);
        }
        walk::walk_simple_assignment_target(self, target);
    }

    fn visit_import_expression(&mut self, import: &ImportExpression<'a>) {
        if let Some(specifier) = static_string(&import.source) {
            self.uses.loaded.insert(specifier.to_owned());
        }
        walk::walk_import_expression(self, import);
    }

    fn visit_object_property(&mut self, property: &ObjectProperty<'a>) {
        self.own(name_of(&property.key).as_deref(), Some(&property.value));
        walk::walk_object_property(self, property);
    }

    fn visit_method_definition(&mut self, method: &MethodDefinition<'a>) {
        self.own(name_of(&method.key).as_deref(), None);
        walk::walk_method_definition(self, method);
    }

    fn visit_property_definition(&mut self, property: &PropertyDefinition<'a>) {
        self.own(name_of(&property.key).as_deref(), property.value.as_ref());
        walk::walk_property_definition(self, property);
    }
}

#[cfg(test)]
mod tests {
    use oxc_allocator::Allocator;

    use super::super::tests::gives;
    use super::*;
    use crate::grammar::Grammar;
    use crate::test_support::parse;

    /// What a unit of `body` does with its names.
    fn uses(body: &str) -> (Uses, BTreeMap<String, Use>) {
        let arena = Allocator::default();
        let parsed = parse(&arena, body, Grammar::TsModule);
        let scoping = parsed.semantic.scoping();
        let uses = Uses::of(parsed.program, scoping);
        let named = uses.top_level(scoping);
        (uses, named)
    }

    /// What `body` does with `cart`, which it declares.
    fn used(body: &str) -> Use {
        let (_, named) = uses(&format!("const cart = given;\n{body}\n"));
        named.get("cart").cloned().unwrap_or_default()
    }

    #[test]
    fn a_name_is_shared_unless_it_is_only_read() {
        for body in [
            "cart.label",
            "cart['label']",
            "cart[0]",
            "cart[key]",
            "cart?.label",
            "(cart as any).label",
            "cart.lines.label = name",
            "print(cart.label)",
            "print(!cart.label, typeof cart.label)",
            "print({ ...cart }, [...cart], ...cart)",
            "const { label, ...rest } = cart",
            "const [first] = cart",
            "for (const each of cart) print(each)",
            "export { cart }",
            "export { cart as default }",
            "export default cart",
            "type Cart = typeof cart",
            "const other = { cart: 1 }",
        ] {
            assert_eq!(used(body), Use::default(), "{body}");
        }
        for body in [
            "print(cart)",
            "new Page(cart)",
            "const same = cart",
            "let same\nsame = cart",
            "const all = [cart]",
            "const all = { cart }",
            "const get = () => cart",
            "function get() { return cart }",
            "print(open ? cart : given)",
            "print(cart ?? given)",
            "for (const key in cart) print(key)",
            "tag`${cart}`",
            "module.exports = cart",
            "class Page { cart = cart }",
            // It is written to.
            "cart.label = name",
            "cart['label'] = name",
            "cart[key] = name",
            "(cart as any).label = name",
            "(cart.label as any) = name",
            "cart.label += name",
            "cart.label++",
            "delete cart.label",
            "delete (cart.label as any)",
            "delete (cart as any)[key]",
            "[cart.label] = names",
            "({ label: cart.label } = row)",
            "for (cart.label of names) print(1)",
            // It is given as `this` to a function that is not known by name.
            "cart[key]()",
            "cart.label`text`",
            "(cart.label as any)`text`",
        ] {
            assert!(used(body).is_shared, "{body}");
        }
    }

    #[test]
    fn a_name_is_shared_wherever_in_the_unit_that_is_written() {
        for body in [
            "print(change(cart))",
            "change(cart)()",
            "change(cart).label",
            "all[change(cart)]",
            "change(cart)`text`",
            "tag`${change(cart)}`",
            "print(...change(cart))",
            "void change(cart)",
            "import(change(cart))",
            "for (const each of change(cart)) print(each)",
            "for (const each of all) change(cart)",
            "const label = change(cart)",
            "const { label } = change(cart)",
            "const { label = change(cart) } = row",
            "label = change(cart)",
            "change(cart).label = name",
            "all[change(cart)] = name",
            "const all = { label: change(cart) }",
            "const all = { [change(cart)]: name }",
            "class Page { show() { change(cart) } }",
            "class Page { label = change(cart) }",
            "namespace Shop { change(cart) }",
            "export default change(cart)",
            "export default () => change(cart)",
        ] {
            assert!(used(body).is_shared, "{body}");
        }
    }

    #[test]
    fn a_method_that_is_called_is_noted() {
        let called = |body: &str| used(body).called.into_iter().collect::<Vec<_>>();
        assert_eq!(
            called("cart.rename(name)\ncart?.['add'](1)"),
            ["add", "rename"]
        );
        assert_eq!(called("(cart.rename as any)(name)"), ["rename"]);
        assert_eq!(called("cart.lines.add(1)\nprint(cart.add)"), [""; 0]);
        for (call, is_shared) in [
            ("cart.map((each) => each)", false),
            ("cart.map((each, at) => at)", false),
            ("cart.map(Number)", false),
            ("cart.filter(Boolean)", false),
            ("cart.toSorted(compare)", false),
            // The list is given to the function, too.
            ("cart.map((each, at, all) => all)", true),
            ("cart.map((...given) => given)", true),
            ("cart.map(function (each) { return each })", true),
            ("cart.map(used)", true),
            ("cart.map(own.make)", true),
            // Nothing says what a name no unit declares does with it.
            ("cart.map(given)", true),
            ("cart.forEach()", true),
        ] {
            let body = format!("const used = (each) => each\n{call}");
            assert_eq!(used(&body).is_shared, is_shared, "{call}");
        }
    }

    #[test]
    fn a_conversion_of_the_platform_is_given_no_list() {
        for name in [
            "BigInt",
            "Boolean",
            "Number",
            "String",
            "encodeURIComponent",
            "parseFloat",
            "parseInt",
        ] {
            let call = format!("cart.map({name})");
            assert!(!used(&call).is_shared, "{name}");
            // One the unit declares by that name may do anything.
            let own = format!("const {name} = (each, at, all) => all\n{call}");
            assert!(used(&own).is_shared, "{name}");
        }
    }

    #[test]
    fn a_list_is_known_after_each_method_that_leaves_it_as_it_is() {
        let list = "const cart = [low.toFixed(2), high.toFixed(2)]";
        let is_known = |call: &str| gives(&format!("{list}\ncart.{call}"), "cart[0]");
        for call in [
            "at(0)",
            "entries()",
            "includes(name)",
            "indexOf(name)",
            "join()",
            "keys()",
            "lastIndexOf(name)",
            "slice(1)",
            "toReversed()",
            "toSorted(compare)",
            "values()",
            "with(0, name)",
        ] {
            assert!(is_known(call), "{call}");
        }
        // What these call may change the list when it takes that, too.
        for name in [
            "every",
            "filter",
            "find",
            "findIndex",
            "findLast",
            "findLastIndex",
            "forEach",
            "map",
            "some",
        ] {
            let call = |given: &str| format!("{name}(({given}) => print(each))");
            assert!(is_known(&call("each, at")), "{name}");
            assert!(!is_known(&call("each, at, all")), "{name}");
        }
        for call in [
            "copyWithin(0, 1)",
            "fill(name)",
            "pop()",
            "push(name)",
            "reverse()",
            "shift()",
            "sort()",
            "splice(0, 1, name)",
            "unshift(name)",
        ] {
            assert!(!is_known(call), "{call}");
        }
    }

    #[test]
    fn what_a_name_holds_is_known_while_nothing_may_have_changed_it() {
        let object = "const cart = { label: total.toFixed(2), price: (n) => n.toFixed(2), rename() { print(this) } }";
        let list = "const cart = [low.toFixed(2), high.toFixed(2)]";
        let text = "const cart = total.toFixed(2)";
        for (body, of_object, of_list) in [
            ("", true, true),
            ("print(cart)", false, false),
            ("cart.price(1)", true, false),
            ("cart.rename(name)", false, false),
            ("cart.none()", false, false),
            ("cart.join()", false, true),
            ("cart.push(name)", false, false),
            ("cart.sort()", false, false),
        ] {
            for value in ["cart.label", "cart.price(2)"] {
                let before = format!("{object}\n{body}");
                assert_eq!(gives(&before, value), of_object, "{body} {value}");
            }
            for value in ["cart[0]", "cart.join()"] {
                let before = format!("{list}\n{body}");
                assert_eq!(gives(&before, value), of_list, "{body} {value}");
            }
            assert!(gives(&format!("{text}\n{body}"), "cart"), "{body}");
        }
    }

    #[test]
    fn only_the_functions_are_known_of_what_another_unit_may_change() {
        let written = |held: Held| Held::object(BTreeMap::from([("a".to_owned(), held)]));
        let function = Held::function(Held::Formatted);
        let list = Held::List(std::sync::Arc::new((Held::Formatted, Held::Text)));
        let mut used = Use::default();
        assert_eq!(
            used.keeps(&written(Held::Formatted)),
            written(Held::Formatted)
        );
        assert_eq!(used.keeps(&list), list);
        used.export();
        assert_eq!(
            used.keeps(&written(function.clone())),
            written(function.clone())
        );
        assert_eq!(used.keeps(&written(Held::Formatted)), written(Held::Other));
        assert_eq!(used.keeps(&list), Held::Other);
        assert_eq!(used.keeps(&function), function);
        // What another does is joined with what this one does.
        let mut other = Use::default();
        other.join(&used);
        assert_eq!(other, used);
        used.share();
        other.join(&used);
        let nothing = Held::object(BTreeMap::new());
        assert_eq!(other.keeps(&written(function.clone())), nothing);
        assert_eq!(other.keeps(&list), Held::Other);
        assert_eq!(other.keeps(&function), function);
        let mut other = Use::default();
        other.join(&self::used("cart.none()"));
        assert_eq!(other.keeps(&written(function)), nothing);
        assert_eq!(other.keeps(&list), Held::Other);
    }

    #[test]
    fn what_is_done_with_each_name_of_the_top_level_is_told() {
        let (_, named) = uses("const a = 1, b = a, c = b\nfunction d(e) { print(c, e) }");
        assert_eq!(named.keys().collect::<Vec<_>>(), ["a", "b", "c"]);
    }

    #[test]
    fn what_a_unit_has_of_its_own_and_loads_is_noted() {
        let own = |body: &str| uses(body).0.methods.into_iter().collect::<Vec<_>>();
        assert_eq!(
            own("class A { toFixed() {} map() {} format() {} }\nconst b = { toPrecision, toString: 2, toDateString: 2 }"),
            ["toFixed", "toPrecision"]
        );
        let loaded = |body: &str| uses(body).0.loaded.into_iter().collect::<Vec<_>>();
        assert_eq!(
            loaded("import a from './a'\nconst b = await import('./b')\nimport(c)\nrequire('./d')\nimport(`./e`)\nimport(`./${c}`)"),
            ["./b", "./e"]
        );
    }
}
