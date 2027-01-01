// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Random units of the forms that a value is traced through, and of the forms
//! beside them that it is not.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use crate::test_support::PRELUDE;

/// A generator that a seed names a project by (`SplitMix64`).
struct Random(u64);

impl Random {
    fn below(&mut self, count: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut next = self.0;
        next = (next ^ (next >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        next = (next ^ (next >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        usize::try_from((next ^ (next >> 31)) % count as u64).unwrap()
    }

    fn one_in(&mut self, count: usize) -> bool {
        self.below(count) == 0
    }

    fn pick<'p>(&mut self, all: &[&'p str]) -> &'p str {
        all[self.below(all.len())]
    }

    fn key(&mut self) -> &'static str {
        self.pick(&["save", "close", "form", "title"])
    }
}

/// Writes one unit.
struct Writer<'r> {
    random: &'r mut Random,
    /// The names that can be read where the next expression is.
    names: Vec<String>,
    /// Those that each scope around declares a value by, the innermost last.
    declared: Vec<BTreeSet<String>>,
    count: usize,
    is_typed: bool,
}

impl Writer<'_> {
    fn fresh(&mut self, kind: &str) -> String {
        self.count += 1;
        format!("{kind}{}", self.count)
    }

    /// A name to declare a value by: a new one, or one that another scope
    /// declares, or that the unit imports.
    fn declare(&mut self, kind: &str) -> String {
        let mut name = self.fresh(kind);
        if !self.names.is_empty() && self.random.one_in(6) {
            let other = &self.names[self.random.below(self.names.len())];
            if self.declared.last().is_some_and(|all| !all.contains(other)) {
                name.clone_from(other);
            }
        }
        if let Some(all) = self.declared.last_mut() {
            all.insert(name.clone());
        }
        name
    }

    /// What a function takes, which may have the name of another value.
    fn given(&mut self) -> String {
        match self.random.below(8) {
            0 => "given".to_owned(),
            1 if !self.names.is_empty() => self.names[self.random.below(self.names.len())].clone(),
            _ => String::new(),
        }
    }

    /// A name to read. The ones declared last are met more often.
    fn name(&mut self) -> String {
        if self.names.is_empty() || self.random.one_in(30) {
            return "missing".to_owned();
        }
        let all = self.names.len();
        let last = if self.random.one_in(3) {
            all
        } else {
            all.min(4)
        };
        self.names[all - 1 - self.random.below(last)].clone()
    }

    fn settled(&mut self) -> String {
        let settled = match self.random.below(8) {
            0 => "noIntent('kept', 'a name')",
            1 => "(intent('Wrapped'))",
            _ => "intent('Save it')",
        };
        settled.to_owned()
    }

    fn value(&mut self, depth: usize) -> String {
        if depth == 0 {
            return if self.random.one_in(2) {
                self.settled()
            } else {
                self.name()
            };
        }
        match self.random.below(40) {
            0..=7 => self.settled(),
            8..=11 => self.name(),
            12..=16 => format!("{}()", self.name()),
            17..=21 => format!("{}.{}", self.name(), self.random.key()),
            22 => {
                let (one, other) = (self.random.key(), self.random.key());
                format!("{}.{one}.{other}", self.name())
            }
            23..=25 => format!("flag ? {} : {}", self.inner(depth), self.inner(depth)),
            26..=29 => self.object(depth),
            30 => self.inner(depth),
            31 if self.is_typed => {
                let value = self.value(depth - 1);
                match self.random.below(3) {
                    0 => format!("({value} as string)"),
                    1 => format!("({value})!"),
                    _ => format!("({value} satisfies string)"),
                }
            }
            32 => self.function(depth),
            _ => self.beside(depth),
        }
    }

    fn inner(&mut self, depth: usize) -> String {
        format!("({})", self.value(depth - 1))
    }

    /// A value that is not traced, whatever is in it.
    fn beside(&mut self, depth: usize) -> String {
        let name = self.name();
        match self.random.below(18) {
            0 => format!("{name}?.()"),
            1 => format!("{name}?.save"),
            2 => format!("{name}['save']"),
            3 => format!("{} || {}", self.inner(depth), self.inner(depth)),
            4 => format!("{} ?? {}", self.inner(depth), self.inner(depth)),
            5 => format!("{} + ''", self.inner(depth)),
            6 => format!("`a ${{{}}}`", self.value(depth - 1)),
            7 => format!("[{}][0]", self.value(depth - 1)),
            8 => "'plain'".to_owned(),
            9 => "1".to_owned(),
            10 => format!("(flag, {})", self.value(depth - 1)),
            11 => format!("new {name}()"),
            12 => format!("{name}.save()"),
            13 => "mf2('Hi')".to_owned(),
            14 => "intent".to_owned(),
            15 => "intent?.('Save')".to_owned(),
            16 => format!("({name}.save)()"),
            _ => format!("({})()", self.function(depth)),
        }
    }

    fn object(&mut self, depth: usize) -> String {
        let mut members = Vec::new();
        for _ in 0..self.random.below(4) {
            let key = self.random.key();
            let value = self.value(depth - 1);
            members.push(match self.random.below(40) {
                0 => format!("...{}", self.name()),
                1 => format!("['{key}']: {value}"),
                2 => format!("{key}() {{ return {value} }}"),
                3 => format!("get {key}() {{ return {value} }}"),
                4 => format!("'{key}': {value}"),
                5 => format!("1: {value}"),
                6 => self.name(),
                7 => format!("set {key}(given) {{}}"),
                _ => format!("{key}: {value}"),
            });
        }
        format!("{{ {} }}", members.join(", "))
    }

    fn function(&mut self, depth: usize) -> String {
        let depth = depth.saturating_sub(1);
        let given = self.given();
        match self.random.below(12) {
            0..=3 => format!("({given}) => ({})", self.value(depth)),
            4..=6 => format!("({given}) => {{ {} }}", self.body(depth, &given)),
            7..=8 => format!("function ({given}) {{ {} }}", self.body(depth, &given)),
            9 => {
                let own = self.fresh("own");
                self.names.push(own.clone());
                let body = self.body(depth, &given);
                self.names.pop();
                format!("function {own}({given}) {{ {body} }}")
            }
            10 => format!("async () => ({})", self.value(depth)),
            _ => format!("function* () {{ {} }}", self.body(depth, "")),
        }
    }

    /// The body of a function that takes `given`.
    fn body(&mut self, depth: usize, given: &str) -> String {
        let (names, depth) = (self.names.len(), depth.saturating_sub(1));
        self.declared.push(BTreeSet::from([given.to_owned()]));
        let mut body = String::new();
        if self.random.one_in(3) {
            for _ in 0..=self.random.below(2) {
                body += &self.statement(depth, false);
            }
        }
        if self.random.one_in(5) {
            let value = self.value(depth);
            let _ = match self.random.below(4) {
                0 => write!(body, "if (flag) return; "),
                1 => write!(body, "for (const one of flag) {{ return {value} }} "),
                2 => write!(body, "switch (flag) {{ case 1: return {value} }} "),
                _ => write!(body, "if (flag) {{ return {value} }} "),
            };
        }
        if !self.random.one_in(12) {
            let _ = write!(body, "return {}", self.value(depth));
        }
        self.declared.pop();
        self.names.truncate(names);
        body
    }

    /// A statement whose names can be read in it alone.
    fn apart(&mut self, depth: usize) -> String {
        let names = self.names.len();
        self.declared.push(BTreeSet::new());
        let statement = self.statement(depth, false);
        self.declared.pop();
        self.names.truncate(names);
        statement
    }

    fn statement(&mut self, depth: usize, is_top: bool) -> String {
        let export = if is_top && self.random.one_in(2) {
            "export "
        } else {
            ""
        };
        match self.random.below(30) {
            0..=12 => {
                let (name, value) = (self.declare("c"), self.value(depth));
                let itself = self.random.one_in(40).then(|| format!("{name} || "));
                self.names.push(name.clone());
                let itself = itself.unwrap_or_default();
                format!("{export}const {name} = {itself}{value};\n")
            }
            13..=14 => {
                let (name, value) = (self.declare("c"), self.function(depth.max(1)));
                self.names.push(name.clone());
                format!("{export}const {name} = {value};\n")
            }
            15..=20 => {
                // It can be read before it is declared, and call itself.
                let name = self.declare("f");
                self.names.push(name.clone());
                let given = self.given();
                let body = self.body(depth, &given);
                format!("{export}function {name}({given}) {{ {body} }}\n")
            }
            21 => {
                let (name, value) = (self.fresh("l"), self.value(depth));
                self.names.push(name.clone());
                let kind = self.random.pick(&["let", "var"]);
                format!("{export}{kind} {name} = {value};\n")
            }
            22 => {
                let (name, other) = (self.declare("p"), self.value(depth));
                self.names.push(name.clone());
                let value = self.value(depth);
                format!("{export}const {{ save: {name} = {other} }} = {value};\n")
            }
            23 => self.functions_of_one_name(depth, export),
            24 => {
                let name = self.declare("K");
                let (field, body) = (self.value(depth), self.body(depth, ""));
                self.names.push(name.clone());
                format!("{export}class {name} {{ one = {field}; two() {{ {body} }} }}\n")
            }
            25 => format!("if (flag) {{ {} }}\n", self.apart(depth)),
            26 if self.is_typed && is_top => {
                let name = self.fresh("N");
                format!("{export}namespace {name} {{ {} }}\n", self.apart(depth))
            }
            27 if self.is_typed => {
                let (name, body) = (self.fresh("o"), self.body(depth, ""));
                self.names.push(name.clone());
                let first = format!("{export}function {name}(): string;\n");
                format!("{first}{export}function {name}(given?: string) {{ {body} }}\n")
            }
            28 => self.assignment(depth),
            _ => format!("sink({});\n", self.value(depth)),
        }
    }

    /// Two functions of one name, as a function can declare.
    fn functions_of_one_name(&mut self, depth: usize, export: &str) -> String {
        let (outer, inner) = (self.fresh("f"), self.fresh("g"));
        let (one, other) = (self.body(depth, ""), self.body(depth, ""));
        self.names.push(outer.clone());
        let one = format!("function {inner}() {{ {one} }}");
        let other = format!("function {inner}() {{ {other} }}");
        format!("{export}function {outer}() {{ {one} {other} return {inner}() }}\n")
    }

    fn assignment(&mut self, depth: usize) -> String {
        let (name, value) = (self.name(), self.value(depth));
        match self.random.below(3) {
            0 if name.starts_with(['f', 'l']) => format!("{name} = {value};\n"),
            1 => format!("{name}.save = {value};\n"),
            _ => format!("sink(other = {value});\n"),
        }
    }

    /// Import and export names of the unit `from`. Not each of them is there.
    fn between(&mut self, from: &str) -> String {
        let mut text = String::new();
        for _ in 0..self.random.below(4) {
            let kinds = ["c", "c", "f", "f", "i", "r", "l", "o", "K"];
            let name = format!("{}{}", self.random.pick(&kinds), 1 + self.random.below(9));
            let local = self.fresh("i");
            let _ = match self.random.below(14) {
                0 => writeln!(text, "import {local} from '{from}';"),
                1 => writeln!(text, "import * as {local} from '{from}';"),
                2 if self.is_typed => {
                    writeln!(text, "import type {{ {name} as {local} }} from '{from}';")
                }
                _ => writeln!(text, "import {{ {name} as {local} }} from '{from}';"),
            };
            self.names.push(local);
        }
        if self.random.one_in(5) {
            let number = 1 + self.random.below(9);
            let _ = match self.random.below(4) {
                0 => writeln!(text, "export * from '{from}';"),
                1 => writeln!(text, "export * as r{number} from '{from}';"),
                2 => writeln!(text, "export {{ c{number} as r{number} }} from '{from}';"),
                _ => writeln!(text, "export {{ default as r{number} }} from '{from}';"),
            };
        }
        text
    }

    fn default_export(&mut self) -> String {
        match self.random.below(5) {
            0 => format!("export default {};\n", self.value(2)),
            1 => format!("export default {};\n", self.name()),
            2 => format!("export default function () {{ {} }}\n", self.body(2, "")),
            3 => format!(
                "export default function named() {{ {} }}\n",
                self.body(2, "")
            ),
            _ => format!("export {{ {} as r9 }};\n", self.name()),
        }
    }
}

/// The units of the project `seed`: up to four, which import from each other.
pub(super) fn project(seed: u64) -> Vec<(&'static str, String)> {
    const UNITS: [(&str, &str); 4] = [
        ("a.ts", "./a.ts"),
        ("b.ts", "./b.ts"),
        ("c.ts", "./c.ts"),
        ("d.ts", "./d.ts"),
    ];
    let mut random = Random(seed);
    let units = &UNITS[..=random.below(4)];
    let mut project = Vec::new();
    for (name, _) in units {
        let mut writer = Writer {
            is_typed: !random.one_in(4),
            random: &mut random,
            names: Vec::new(),
            declared: vec![BTreeSet::new()],
            count: 0,
        };
        let mut text = PRELUDE.to_owned();
        for (_, from) in units.iter().filter(|(other, _)| other != name) {
            if !writer.random.one_in(4) {
                text += &writer.between(from);
            }
        }
        for _ in 0..2 + writer.random.below(7) {
            text += &writer.statement(3, true);
        }
        if writer.random.one_in(3) {
            text += &writer.default_export();
        }
        project.push((*name, text));
    }
    project
}
