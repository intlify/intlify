// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Lowered units that import each other, run in Node from two Localizers:
//! what needs no Localizer is evaluated once, with its module, each
//! Localizer has instances of its own, a name read from another unit comes
//! from that unit's instance for the same Localizer, units whose imports
//! form a cycle work, a top-level table of messages is formatted once for
//! each instance, and statements stay apart: without semicolons, on one
//! line, and with a comment between.
//!
//! The harness stands in for the runtime: a Localizer keeps one instance for
//! each module, calls the factory as a plain function, and gives the
//! instance every export of the module.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::process::Command;

use intlify_target_web::{lower_module, Links, Site};
use oxc_span::SourceType;
use serde_json::{json, Value};

/// The sites of `source`: each `mf2` tag and each `intent()` call that the
/// needles spell, with handles and uses in the order given.
fn sites(source: &str, tags: &[&str], intents: &[&str], uses: &[&str]) -> Vec<Site> {
    let at = |needle: &str| {
        let start = source
            .find(needle)
            .unwrap_or_else(|| panic!("{needle} is in the source"));
        start..start + needle.len()
    };
    let mut found = Vec::new();
    for (handle, tag) in tags.iter().enumerate() {
        found.push(Site::Mf2Declaration {
            range: at(tag),
            handle,
        });
    }
    for (index, call) in intents.iter().enumerate() {
        found.push(Site::InlineIntent {
            call: at(call),
            handle: 10 + index,
            use_index: index,
            assembles: false,
        });
    }
    for (index, call) in uses.iter().enumerate() {
        found.push(Site::DeclarationUse {
            call: at(call),
            use_index: 20 + index,
            assembles: false,
        });
    }
    found
}

fn links(entries: &[(&str, &[&str])]) -> Links {
    Links {
        needing: entries
            .iter()
            .map(|(specifier, names)| {
                (
                    (*specifier).to_owned(),
                    names
                        .iter()
                        .map(|name| (*name).to_owned())
                        .collect::<BTreeSet<_>>(),
                )
            })
            .collect::<BTreeMap<_, _>>(),
        declarations: BTreeMap::new(),
    }
}

fn lowered(source: &str, sites: &[Site], links: &Links) -> String {
    lower_module(source, SourceType::mjs(), &["intlify"], sites, links)
        .unwrap_or_else(|failure| panic!("{failure}\n{source}"))
}

/// Run `script` beside `modules`, each written as `name.mjs`, and read what
/// it prints as JSON.
fn run(modules: &[(&str, String)], script: &str) -> Value {
    let dir = tempfile::tempdir().unwrap();
    for (name, module) in modules {
        fs::write(dir.path().join(format!("{name}.mjs")), module).unwrap();
    }
    fs::write(dir.path().join("run.mjs"), script).unwrap();
    let output = Command::new("node")
        .arg("run.mjs")
        .current_dir(dir.path())
        .output()
        .expect("node runs the lowered modules");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

/// What stands in for the runtime: a Localizer named `name` that formats a
/// call as its name, the message's handle, the use, and the parameters.
const HARNESS: &str = r"
function localizer(name) {
  const instances = new Map()
  const handles = Array.from({ length: 32 }, (_, n) => Object.freeze({ n }))
  const binding = {
    format: (handle, use, parameters) =>
      `${name}:${handle.n}:${use}${parameters === undefined ? '' : ':' + JSON.stringify(parameters)}`,
    handles,
    instanceOf: namespace => instantiate(namespace),
  }
  function instantiate(namespace) {
    let instance = instances.get(namespace)
    if (instance === undefined) {
      instance = {}
      instances.set(namespace, instance)
      for (const key of Object.keys(namespace)) {
        if (key !== 'createApplication') {
          Object.defineProperty(instance, key, { get: () => namespace[key], enumerable: true })
        }
      }
      if (typeof namespace.createApplication === 'function') {
        const factory = namespace.createApplication
        Object.defineProperties(instance, Object.getOwnPropertyDescriptors(factory(binding)))
      }
    }
    return instance
  }
  return { instantiate }
}
";

#[test]
fn two_localizers_share_the_module_code_and_keep_their_own_instances() {
    let inbox = "import { intent, mf2 } from 'intlify'\n\
                 globalThis.evaluated = (globalThis.evaluated ?? 0) + 1\n\
                 const LIMIT = 99\n\
                 function clamp(n) { return Math.min(n, LIMIT) }\n\
                 const unread = mf2`{$n} unread`\n\
                 export function unreadLabel(n) { return intent(unread, { n: clamp(n) }) }\n\
                 export { LIMIT }\n";
    let inbox_sites = sites(
        inbox,
        &["mf2`{$n} unread`"],
        &[],
        &["intent(unread, { n: clamp(n) })"],
    );
    let app = "import { intent } from 'intlify'\n\
               import { unreadLabel, LIMIT } from './inbox.mjs'\n\
               export class App { render(n) { return [unreadLabel(n), LIMIT] } }\n\
               export const labels = { save: intent('Save') }\n";
    let app_sites = sites(app, &[], &["intent('Save')"], &[]);
    let modules = [
        ("inbox", lowered(inbox, &inbox_sites, &Links::default())),
        (
            "app",
            lowered(
                app,
                &app_sites,
                &links(&[("./inbox.mjs", &["unreadLabel"])]),
            ),
        ),
    ];
    let script = format!(
        "{HARNESS}
import * as app from './app.mjs'
import * as inbox from './inbox.mjs'
const en = localizer('en')
const ja = localizer('ja')
const enApp = en.instantiate(app)
const jaApp = ja.instantiate(app)
console.log(JSON.stringify({{
  en: new enApp.App().render(120),
  ja: new jaApp.App().render(3),
  labels: [enApp.labels.save, jaApp.labels.save],
  same: en.instantiate(app) === enApp,
  apart: enApp.App === jaApp.App,
  shared: en.instantiate(inbox).LIMIT,
  evaluated: globalThis.evaluated,
}}))
"
    );
    assert_eq!(
        run(&modules, &script),
        json!({
            "en": ["en:0:20:{\"n\":99}", 99],
            "ja": ["ja:0:20:{\"n\":3}", 99],
            "labels": ["en:10:0", "ja:10:0"],
            "same": true,
            "apart": false,
            "shared": 99,
            "evaluated": 1,
        })
    );
}

#[test]
fn a_unit_calls_its_own_function_by_the_name_of_the_factory() {
    let app = "export function createApplication() { return 'made' }\n";
    let page = "import { intent } from 'intlify'\n\
                import { createApplication } from './app.mjs'\n\
                export function render() { return [createApplication(), intent('Hi')] }\n";
    let modules = [
        ("app", app.to_owned()),
        (
            "page",
            lowered(
                page,
                &sites(page, &[], &["intent('Hi')"], &[]),
                &Links::default(),
            ),
        ),
    ];
    let script = format!(
        "{HARNESS}
import * as page from './page.mjs'
console.log(JSON.stringify(localizer('en').instantiate(page).render()))
"
    );
    assert_eq!(run(&modules, &script), json!(["made", "en:10:0"]));
}

#[test]
fn units_whose_imports_form_a_cycle_read_each_other_when_they_run() {
    let a = "import { intent } from 'intlify'\n\
             import { b } from './b.mjs'\n\
             export function a(n) { return n === 0 ? intent('A') : b(n - 1) }\n";
    let b = "import { a } from './a.mjs'\n\
             export function b(n) { return a(n) }\n";
    let modules = [
        (
            "a",
            lowered(
                a,
                &sites(a, &[], &["intent('A')"], &[]),
                &links(&[("./b.mjs", &["b"])]),
            ),
        ),
        ("b", lowered(b, &[], &links(&[("./a.mjs", &["a"])]))),
    ];
    let script = format!(
        "{HARNESS}
import * as a from './a.mjs'
const en = localizer('en')
console.log(JSON.stringify(en.instantiate(a).a(3)))
"
    );
    assert_eq!(run(&modules, &script), json!("en:10:0"));
}

#[test]
fn a_re_export_passes_the_instance_on() {
    let inbox =
        "import { intent } from 'intlify'\nexport function label() { return intent('Hi') }\n";
    let index = "export { label as shown } from './inbox.mjs'\nexport * from './inbox.mjs'\n";
    let modules = [
        (
            "inbox",
            lowered(
                inbox,
                &sites(inbox, &[], &["intent('Hi')"], &[]),
                &Links::default(),
            ),
        ),
        (
            "index",
            lowered(index, &[], &links(&[("./inbox.mjs", &["label"])])),
        ),
    ];
    let script = format!(
        "{HARNESS}
import * as index from './index.mjs'
const ja = localizer('ja')
const instance = ja.instantiate(index)
console.log(JSON.stringify([instance.shown(), instance.label()]))
"
    );
    assert_eq!(run(&modules, &script), json!(["ja:10:0", "ja:10:0"]));
}

#[test]
fn statements_written_without_semicolons_stay_apart_when_lowered() {
    let parts = "import { intent } from 'intlify'\n\
                 export function first(out) { out.push(intent('A')) }\n\
                 export function second(out) { out.push(intent('B')) }\n";
    // `show` moves, which leaves the table and the loop side by side.
    let page = "import { first, second } from './parts.mjs'\n\
                const order = []\n\
                export function show() {\n\
                  const out = []\n\
                  first(out)\n\
                  second(out)\n\
                  return out\n\
                }\n\
                [1, 2].forEach(n => order.push(n))\n\
                export function noted() { return order }\n";
    let modules = [
        (
            "parts",
            lowered(
                parts,
                &sites(parts, &[], &["intent('A')", "intent('B')"], &[]),
                &Links::default(),
            ),
        ),
        (
            "page",
            lowered(page, &[], &links(&[("./parts.mjs", &["first", "second"])])),
        ),
    ];
    let script = format!(
        "{HARNESS}
import * as page from './page.mjs'
const instance = localizer('en').instantiate(page)
console.log(JSON.stringify({{ shown: instance.show(), order: instance.noted() }}))
"
    );
    assert_eq!(
        run(&modules, &script),
        json!({ "shown": ["en:10:0", "en:11:1"], "order": [1, 2] })
    );
}

#[test]
fn statements_on_one_line_stay_apart_when_lowered() {
    let parts = "import { intent } from 'intlify'; export const seen = []; seen.push(1)\n\
                 export const label = () => intent('A'); export const LIMIT = 3; seen.push(2)\n\
                 const count = 1; export { count, label as shown }; seen.push(count)\n";
    // Each of these is written anew: with a namespace beside it, and
    // without the names that need a Localizer.
    let page = "import { label, LIMIT } from './parts.mjs'; import { seen } from './parts.mjs'\n\
                export const show = () => label(); export { count, shown } from './parts.mjs'; seen.push(LIMIT)\n\
                export { label } from './parts.mjs'; seen.push(4)\n";
    let modules = [
        (
            "parts",
            lowered(
                parts,
                &sites(parts, &[], &["intent('A')"], &[]),
                &Links::default(),
            ),
        ),
        (
            "page",
            lowered(page, &[], &links(&[("./parts.mjs", &["label", "shown"])])),
        ),
    ];
    let script = format!(
        "{HARNESS}
import * as page from './page.mjs'
import {{ seen }} from './parts.mjs'
const instance = localizer('en').instantiate(page)
const shown = [instance.show(), instance.shown(), instance.label()]
console.log(JSON.stringify([shown, seen]))
"
    );
    assert_eq!(
        run(&modules, &script),
        json!([["en:10:0", "en:10:0", "en:10:0"], [1, 2, 1, 3, 4]])
    );
}

#[test]
fn statements_that_end_in_a_comment_stay_apart_when_lowered() {
    let parts = "import { intent } from 'intlify'\n\
                 export const seen = [] // what a page has shown\n\
                 export const first = () => intent('A') /* the first\n\
                 of them */\n\
                 seen.push(1)\n\
                 const more = seen /* the same\n\
                 one */ export const second = () => intent('B') // the last\n\
                 more.push(2)\n\
                 const all = more // both\n\
                 export const third = () => intent('C')\n\
                 import { noIntent } from 'intlify'\n\
                 all.push(3)";
    let modules = [(
        "parts",
        lowered(
            parts,
            &sites(
                parts,
                &[],
                &["intent('A')", "intent('B')", "intent('C')"],
                &[],
            ),
            &Links::default(),
        ),
    )];
    let script = format!(
        "{HARNESS}
import * as parts from './parts.mjs'
const instance = localizer('en').instantiate(parts)
const shown = [instance.first(), instance.second(), instance.third()]
console.log(JSON.stringify([shown, instance.seen ?? parts.seen]))
"
    );
    assert_eq!(
        run(&modules, &script),
        json!([["en:10:0", "en:11:1", "en:12:2"], [1, 2, 3]])
    );
}

#[test]
fn a_declaration_of_another_unit_is_the_instances_handle_of_it() {
    let messages = "import { mf2 } from 'intlify'\n\
                    globalThis.read = (globalThis.read ?? 0) + 1\n\
                    export const greeting = mf2`Hello {$name}!`\n";
    let messages_sites = sites(messages, &["mf2`Hello {$name}!`"], &[], &[]);
    let page = "import { intent } from 'intlify'\n\
                import { greeting } from './messages.mjs'\n\
                export function show(name) { return intent(greeting, { name }) }\n";
    let call = page.find("intent(greeting, { name })").unwrap();
    let page_sites = [Site::DeclarationUse {
        call: call..call + "intent(greeting, { name })".len(),
        use_index: 5,
        assembles: false,
    }];
    let mut page_links = links(&[("./messages.mjs", &["greeting"])]);
    page_links.declarations = BTreeMap::from([("greeting".to_owned(), 0)]);
    let modules = [
        (
            "messages",
            lowered(messages, &messages_sites, &Links::default()),
        ),
        ("page", lowered(page, &page_sites, &page_links)),
    ];
    let script = format!(
        "{HARNESS}
import * as page from './page.mjs'
const shown = [localizer('en').instantiate(page).show('Ada'), localizer('ja').instantiate(page).show('Ada')]
console.log(JSON.stringify({{ shown, read: globalThis.read }}))
"
    );
    // The importing unit formats with the handle its own Localizer gives,
    // and the declaring unit still runs, once.
    assert_eq!(
        run(&modules, &script),
        json!({
            "shown": ["en:0:5:{\"name\":\"Ada\"}", "ja:0:5:{\"name\":\"Ada\"}"],
            "read": 1
        })
    );
}
