// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! What was traced before [`follow`](crate::follow) settled it over all units
//! at once: each unit was read until nothing more was found out of it, and
//! again while what it imports changed. Both say the same of random units.

use oxc_ast::ast::{
    ArrowFunctionExpression, Class, Function, FunctionBody, IdentifierReference,
    ObjectPropertyKind, PropertyKind, ReturnStatement,
};
use oxc_semantic::ScopeFlags;
use oxc_span::GetSpan;

use super::*;
use crate::follow::{value_symbol, Traced};
use crate::grammar::Grammar;
use crate::limits::tests::generous;
use crate::test_support::{admit, profile};

mod programs;

/// What each binding of a unit holds, for the ones that hold something
/// traced.
#[derive(Debug)]
struct Before {
    by_symbol: BTreeMap<SymbolId, Traced>,
}

impl Before {
    /// Decide what each binding of `program` holds, given what the names it
    /// imports hold, `imported`.
    fn of(
        program: &Program<'_>,
        scoping: &Scoping,
        intrinsics: &IntrinsicSymbols,
        imported: &BTreeMap<SymbolId, Traced>,
    ) -> Self {
        let mut traces = Self {
            by_symbol: imported.clone(),
        };
        // Each round decides what it can from what the rounds before it
        // decided, and a binding is decided once, so the rounds end by the
        // number of bindings.
        loop {
            let mut round = Round {
                reader: Reader {
                    scoping,
                    intrinsics,
                },
                traces: &traces,
                decided: Vec::new(),
            };
            round.visit_program(program);
            if round.decided.is_empty() {
                return traces;
            }
            traces.by_symbol.extend(round.decided);
        }
    }

    /// Whether `expression` gives a value traced to explicit authoring.
    fn traced(
        &self,
        expression: &Expression<'_>,
        scoping: &Scoping,
        intrinsics: &IntrinsicSymbols,
    ) -> bool {
        Reader {
            scoping,
            intrinsics,
        }
        .held(expression, self)
            == Some(Traced::Value)
    }

    /// Whether some binding holds a table that holds text.
    fn any_table_holds_text(&self) -> bool {
        self.by_symbol.values().any(Traced::holds_text)
    }

    /// What the binding `symbol` holds, if anything traced.
    fn get(&self, symbol: SymbolId) -> Option<&Traced> {
        self.by_symbol.get(&symbol)
    }

    /// What the name `identifier` reads holds, if anything traced.
    fn named(&self, identifier: &IdentifierReference<'_>, scoping: &Scoping) -> Option<&Traced> {
        self.get(value_symbol(identifier, scoping)?)
    }
}

/// Reads expressions against what the bindings hold.
struct Reader<'r> {
    scoping: &'r Scoping,
    intrinsics: &'r IntrinsicSymbols,
}

impl Reader<'_> {
    /// What `expression` gives, if it is traced.
    fn held(&self, expression: &Expression<'_>, traces: &Before) -> Option<Traced> {
        match transparent(expression) {
            Expression::CallExpression(call) if !call.optional => {
                let Expression::Identifier(callee) = transparent(&call.callee) else {
                    return None;
                };
                let symbol = value_symbol(callee, self.scoping)?;
                match self.intrinsics.get(symbol) {
                    Some(Intrinsic::Intent | Intrinsic::NoIntent) => Some(Traced::Value),
                    Some(_) => None,
                    None => {
                        (traces.get(symbol) == Some(&Traced::Function)).then_some(Traced::Value)
                    }
                }
            }
            Expression::Identifier(identifier) => match traces.named(identifier, self.scoping)? {
                Traced::Function => None,
                held => Some(held.clone()),
            },
            Expression::StaticMemberExpression(member) if !member.optional => self
                .held(&member.object, traces)?
                .member(member.property.name.as_str())
                .cloned(),
            Expression::ConditionalExpression(conditional) => {
                (self.held(&conditional.consequent, traces) == Some(Traced::Value)
                    && self.held(&conditional.alternate, traces) == Some(Traced::Value))
                .then_some(Traced::Value)
            }
            Expression::ObjectExpression(object) => {
                let mut properties = BTreeMap::new();
                for property in &object.properties {
                    let ObjectPropertyKind::ObjectProperty(property) = property else {
                        return None;
                    };
                    if property.computed || property.method || property.kind != PropertyKind::Init {
                        return None;
                    }
                    let name = property.key.static_name()?;
                    match self.held(&property.value, traces)? {
                        Traced::Function => return None,
                        held => {
                            properties.insert(name.into_owned(), held);
                        }
                    }
                }
                Some(properties.into())
            }
            _ => None,
        }
    }
}

/// One walk of a unit that decides, for each `const` and function
/// declaration not decided yet, what it holds as far as the rounds before
/// it decided.
struct Round<'r> {
    reader: Reader<'r>,
    traces: &'r Before,
    decided: Vec<(SymbolId, Traced)>,
}

impl Round<'_> {
    fn undecided(&self, symbol: Option<SymbolId>) -> Option<SymbolId> {
        symbol.filter(|symbol| self.traces.get(*symbol).is_none())
    }

    /// Whether a function returns, and every `return` of its body gives a
    /// traced value.
    fn returns_traced(&self, function: &Function<'_>) -> bool {
        !function.r#async
            && !function.generator
            && function
                .body
                .as_ref()
                .is_some_and(|body| self.body_returns_traced(body))
    }

    fn body_returns_traced(&self, body: &FunctionBody<'_>) -> bool {
        let mut check = ReturnCheck {
            reader: &self.reader,
            traces: self.traces,
            returns: false,
            traced: true,
        };
        for statement in &body.statements {
            check.visit_statement(statement);
        }
        check.returns && check.traced
    }

    fn arrow_returns_traced(&self, arrow: &ArrowFunctionExpression<'_>) -> bool {
        if arrow.r#async {
            return false;
        }
        if arrow.expression {
            return match arrow.body.statements.first() {
                Some(Statement::ExpressionStatement(statement)) => {
                    self.reader.held(&statement.expression, self.traces) == Some(Traced::Value)
                }
                _ => false,
            };
        }
        self.body_returns_traced(&arrow.body)
    }
}

impl<'a> Visit<'a> for Round<'_> {
    fn visit_variable_declaration(&mut self, declaration: &VariableDeclaration<'a>) {
        if declaration.kind == VariableDeclarationKind::Const {
            for declarator in &declaration.declarations {
                let (BindingPattern::BindingIdentifier(binding), Some(init)) =
                    (&declarator.id, &declarator.init)
                else {
                    continue;
                };
                let Some(symbol) = self.undecided(binding.symbol_id.get()) else {
                    continue;
                };
                let held = match transparent(init) {
                    Expression::FunctionExpression(function) => {
                        self.returns_traced(function).then_some(Traced::Function)
                    }
                    Expression::ArrowFunctionExpression(arrow) => {
                        self.arrow_returns_traced(arrow).then_some(Traced::Function)
                    }
                    value => self.reader.held(value, self.traces),
                };
                if let Some(held) = held {
                    self.decided.push((symbol, held));
                }
            }
        }
        walk::walk_variable_declaration(self, declaration);
    }

    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        if function.is_declaration() {
            let symbol = function.id.as_ref().and_then(|id| id.symbol_id.get());
            if let Some(symbol) = self.undecided(symbol) {
                if self.returns_traced(function) {
                    self.decided.push((symbol, Traced::Function));
                }
            }
        }
        walk::walk_function(self, function, flags);
    }
}

/// Checks the `return` statements of one body, not of the functions inside
/// it: whether there is one, and whether each gives a traced value.
struct ReturnCheck<'c, 'r> {
    reader: &'c Reader<'r>,
    traces: &'c Before,
    returns: bool,
    traced: bool,
}

impl<'a> Visit<'a> for ReturnCheck<'_, '_> {
    fn visit_return_statement(&mut self, statement: &ReturnStatement<'a>) {
        self.returns = true;
        self.traced &= statement
            .argument
            .as_ref()
            .is_some_and(|value| self.reader.held(value, self.traces) == Some(Traced::Value));
    }

    fn visit_function(&mut self, _function: &Function<'a>, _flags: ScopeFlags) {}

    fn visit_arrow_function_expression(&mut self, _arrow: &ArrowFunctionExpression<'a>) {}

    fn visit_class(&mut self, _class: &Class<'a>) {}
}

/// What each top-level binding of `unit` is traced as, by name, given what
/// its imported names are traced as.
fn local_traces(
    profile: &JsAuthoringProfile,
    unit: &AdmittedUnit<'_>,
    imported: &BTreeMap<String, Traced>,
    limits: &JsAuthoringLimits,
) -> Result<BTreeMap<String, Traced>, ProducerFailure> {
    reading(profile, unit, limits, |parsed, intrinsics, _, _| {
        let scoping = parsed.semantic.scoping();
        let root = scoping.root_scope_id();
        let traces = Before::of(
            parsed.program,
            scoping,
            intrinsics,
            &symbols(scoping, imported),
        );
        let held = scoping.iter_bindings_in(root).filter_map(|symbol| {
            let held = traces.get(symbol)?.clone();
            Some((scoping.symbol_name(symbol).to_owned(), held))
        });
        Ok(held.collect())
    })
}

/// `imported`, by the bindings of the names.
fn symbols(scoping: &Scoping, imported: &BTreeMap<String, Traced>) -> BTreeMap<SymbolId, Traced> {
    let root = scoping.root_scope_id();
    let imported = imported.iter().filter_map(|(name, held)| {
        let symbol = scoping.get_binding(root, name.as_str().into())?;
        Some((symbol, held.clone()))
    });
    imported.collect()
}

/// Compares what both say of each expression of a unit.
struct Comparison<'c> {
    scoping: &'c Scoping,
    intrinsics: &'c IntrinsicSymbols,
    before: &'c Before,
    after: &'c Traces,
    /// How many expressions are traced.
    traced: usize,
    /// Where the two differ.
    differ: Vec<u32>,
}

impl<'a> Visit<'a> for Comparison<'_> {
    fn visit_expression(&mut self, expression: &Expression<'a>) {
        let before = self
            .before
            .traced(expression, self.scoping, self.intrinsics);
        self.traced += usize::from(before);
        if self.after.traced(expression) != before {
            self.differ.push(expression.span().start);
        }
        walk::walk_expression(self, expression);
    }
}

/// How many names hold something and how many expressions are traced in
/// `files`, of each of which both say the same.
fn compared(files: &[(&str, String)]) -> [usize; 2] {
    let (profile, limits) = (profile(), generous());
    let units = files.iter();
    let units = units.map(|(name, text)| (*name, Grammar::TsModule, text.as_bytes()));
    let units = admit(&units.collect::<Vec<_>>());
    let resolve = |_: &str, specifier: &str| specifier.strip_prefix("./").map(str::to_owned);
    let after = linked(&profile, &units, &limits, &resolve).unwrap();
    let modules = units.iter().filter_map(module_of).enumerate();
    let modules = modules.map(|(place, module)| {
        let own = local_shared(&profile, module.unit, &limits).unwrap();
        let mut imported = module.imported;
        imported.retain(|import| !own.hidden.contains(&import.local));
        Module {
            place,
            unit: module.unit,
            imported,
            exported: module.exported,
        }
    });
    let modules: Vec<Module<'_>> = modules.collect();
    let names = names(&modules, &resolve);
    let none = |_: BTreeMap<String, Traced>| None;
    let before = settle(&modules, &names, none, |module, imported| {
        local_traces(&profile, module.unit, imported, &limits)
    });
    let (mut held, mut traced) = (0, 0);
    for (module, imported) in modules.iter().zip(before.unwrap()) {
        let read = reading(
            &profile,
            module.unit,
            &limits,
            |parsed, intrinsics, _, _| {
                let scoping = parsed.semantic.scoping();
                let imported = symbols(scoping, &imported);
                let before = Before::of(parsed.program, scoping, intrinsics, &imported);
                let alone = Traces::alone(parsed, intrinsics);
                let after = after.get(module.identity());
                let after = after.map_or(&alone, |linked| linked.traces.as_ref().unwrap());
                assert_eq!(before.any_table_holds_text(), after.any_table_holds_text());
                for symbol in scoping.symbol_ids() {
                    let now = after.at(scoping.symbol_span(symbol).start);
                    let name = scoping.symbol_name(symbol);
                    assert_eq!(before.get(symbol), now, "{name} in {files:#?}");
                    held += usize::from(now.is_some());
                }
                let mut comparison = Comparison {
                    scoping,
                    intrinsics,
                    before: &before,
                    after,
                    traced: 0,
                    differ: Vec::new(),
                };
                comparison.visit_program(parsed.program);
                let differ = comparison.differ;
                assert!(
                    differ.is_empty(),
                    "{differ:?} of {} in {files:#?}",
                    module.identity()
                );
                traced += comparison.traced;
                Ok(())
            },
        );
        read.unwrap();
    }
    [held, traced]
}

#[test]
fn both_say_the_same_of_random_units() {
    let mut count = [0, 0];
    for seed in 0..1_000 {
        let [held, traced] = compared(&programs::project(seed));
        count = [count[0] + held, count[1] + traced];
    }
    // The units are about what is compared.
    assert!(count[0] > 2_000 && count[1] > 8_000, "{count:?}");
}
