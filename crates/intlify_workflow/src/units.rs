// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The project's source units as lowering takes them: the sites of each, what
//! it needs to know of the units it imports from, and what it refuses.

use std::collections::{BTreeMap, BTreeSet};

use intlify_authoring::{AuthoringInventory, Occurrence, OccurrenceRole, ReferenceOutput};
use intlify_target_web::{Export, ImportBinding, Links, Site, UnitMap};

use crate::build::{refused, BuildFailure};
use crate::identity::Warning;
use crate::imports::resolve_unit;
use crate::sources::{CapturedUnit, UnitKind};
use crate::top_level;

/// A source unit, with what lowering it takes.
#[derive(Debug, Clone)]
pub(crate) struct UnitBuild {
    /// The path of its file, for a reader.
    pub(crate) path: String,
    pub(crate) kind: UnitKind,
    pub(crate) bytes: Vec<u8>,
    pub(crate) sites: Vec<Site>,
    /// What lowering needs to know of the units it imports from.
    pub(crate) links: Links,
    /// Whether the unit has a site, or imports or exports from a unit with
    /// names that need a Localizer, so that lowering rewrites it.
    pub(crate) lowered: bool,
    /// The warnings of what no build can make at its top level, for which
    /// lowering refuses it.
    pub(crate) refused: Vec<Warning>,
}

/// Each of `units` by its name, with the sites `inventory` gives it, the
/// messages numbered as `handles` says, linked to the units it imports from.
pub(crate) fn to_lower(
    units: &[CapturedUnit],
    inventory: &AuthoringInventory,
    handles: &BTreeMap<&Occurrence, usize>,
) -> Result<BTreeMap<String, UnitBuild>, BuildFailure> {
    let mut units = sites_by_unit(units, inventory, handles)?;
    link_units(&mut units)?;
    Ok(units)
}

/// What no build can make at the top level of each of `units`, whether or not
/// their messages have IDs: the messages are numbered in the order `inventory`
/// has them, since which number one has decides nothing of it.
pub(crate) fn refused_in(
    units: &[CapturedUnit],
    inventory: &AuthoringInventory,
) -> Result<Vec<Warning>, BuildFailure> {
    let declarations = inventory.declarations().iter().enumerate();
    let handles = declarations.map(|(handle, facts)| (facts.occurrence(), handle));
    Ok(all_refused(&to_lower(
        units,
        inventory,
        &handles.collect(),
    )?))
}

/// What no build can make at the top level of each of `units`, in the order
/// of the sources.
pub(crate) fn all_refused(units: &BTreeMap<String, UnitBuild>) -> Vec<Warning> {
    let refused = units.values().flat_map(|unit| &unit.refused);
    refused.cloned().collect()
}

/// Decide across units which exports need a Localizer, and give each unit
/// what lowering needs to know of the units it imports from.
///
/// Each unit's top level is mapped and its relative specifiers resolved to
/// units. A unit's exports that need a Localizer are those of its own
/// statements that need one, given the names it imports that need one, and
/// those it exports from another unit; this is repeated over every unit
/// until nothing changes, so a need follows the imports whatever their
/// order, cycles included.
fn link_units(units: &mut BTreeMap<String, UnitBuild>) -> Result<(), BuildFailure> {
    let names: BTreeSet<String> = units.keys().cloned().collect();
    let mut mapped: Mapped = BTreeMap::new();
    for (name, unit) in units.iter() {
        let source = source_of(unit)?;
        let map = UnitMap::of(source, unit.kind.grammar().source_type(), &unit.sites)
            .map_err(|failure| refused(&unit.path, source, failure))?;
        let specifiers = map.imports.iter().map(|import| &import.specifier).chain(
            map.exports.iter().filter_map(|export| match export {
                Export::Named { specifier, .. }
                | Export::All { specifier }
                | Export::Namespace { specifier, .. } => Some(specifier),
                Export::Local { .. } => None,
            }),
        );
        let resolved = specifiers
            .filter_map(|specifier| {
                resolve_unit(name, specifier, &names).map(|unit| (specifier.clone(), unit))
            })
            .collect();
        mapped.insert(name.clone(), (map, resolved));
    }
    let mut needing: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    loop {
        let mut changed = false;
        for (name, (map, resolved)) in &mapped {
            let exported = links_of(resolved, &needing).exported(map);
            if needing.get(name) != Some(&exported) {
                needing.insert(name.clone(), exported);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    // What a unit declares does not depend on what it imports, so each
    // export of a declaration is resolved once.
    let declared: BTreeMap<String, BTreeMap<String, usize>> = mapped
        .keys()
        .map(|name| (name.clone(), exported_declarations(&mapped, name)))
        .collect();
    for (name, unit) in units.iter_mut() {
        let (map, resolved) = &mapped[name];
        unit.links = links_of(resolved, &needing);
        unit.links.declarations = imported_declarations(map, resolved, &declared);
        unit.lowered = !unit.sites.is_empty() || unit.links.touches(map);
        if unit.lowered {
            let source = source_of(unit)?;
            unit.refused = top_level::warnings_of(unit, source)
                .map_err(|failure| refused(&unit.path, source, failure))?;
        }
    }
    Ok(())
}

/// The source of `unit`, as text.
pub(crate) fn source_of(unit: &UnitBuild) -> Result<&str, BuildFailure> {
    std::str::from_utf8(&unit.bytes)
        .map_err(|_| BuildFailure::Compile(format!("{} is not UTF-8", unit.path)))
}

/// Each unit's map and the units its specifiers resolve to, by its name.
type Mapped = BTreeMap<String, (UnitMap, BTreeMap<String, String>)>;

/// The handle of each `mf2` declaration the unit at `path` exports, by
/// exported name: its own, and those it passes on from another unit. Each
/// export is resolved as ES resolves one, to the binding that declares it,
/// so a name the unit exports itself, whatever it holds, comes before
/// `export *`, and a name `export *` passes on from two different
/// bindings is passed on by neither.
fn exported_declarations(mapped: &Mapped, path: &str) -> BTreeMap<String, usize> {
    exported_names(mapped, path, &mut BTreeSet::new())
        .into_iter()
        .filter_map(|name| {
            let Resolution::Found(unit, binding) =
                resolve_export(mapped, path, &name, &mut BTreeSet::new())
            else {
                return None;
            };
            let handle = mapped.get(&unit)?.0.declarations.get(&binding)?;
            Some((name, *handle))
        })
        .collect()
}

/// What resolving one exported name of a unit gives.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Resolution {
    /// The binding it names: the unit's path and the binding's name there.
    Found(String, String),
    /// No binding: the unit does not export the name, the name names a
    /// namespace or a module outside the project, or it resolves through a
    /// cycle.
    Missing,
    /// `export *` passes the name on from two different bindings.
    Ambiguous,
}

/// Resolve the export `name` of the unit at `path` to the binding it
/// names, as ES resolves an export; `seen` holds the exports already asked
/// for, so a cycle resolves to nothing.
fn resolve_export(
    mapped: &Mapped,
    path: &str,
    name: &str,
    seen: &mut BTreeSet<(String, String)>,
) -> Resolution {
    let Some((map, resolved)) = mapped.get(path) else {
        return Resolution::Missing;
    };
    if !seen.insert((path.to_owned(), name.to_owned())) {
        return Resolution::Missing;
    }
    let follow = |specifier: &str, imported: &str, seen: &mut BTreeSet<(String, String)>| {
        resolved.get(specifier).map_or(Resolution::Missing, |unit| {
            resolve_export(mapped, unit, imported, seen)
        })
    };
    for export in &map.exports {
        match export {
            Export::Local { exported, local } if exported == name => {
                return match imported_by(map, local) {
                    Some((specifier, imported)) => follow(specifier, imported, seen),
                    None => Resolution::Found(path.to_owned(), local.clone()),
                };
            }
            Export::Named {
                exported,
                specifier,
                imported,
            } if exported == name => return follow(specifier, imported, seen),
            Export::Namespace { exported, .. } if exported == name => return Resolution::Missing,
            _ => {}
        }
    }
    if name == "default" {
        return Resolution::Missing;
    }
    let mut star = None;
    for export in &map.exports {
        let Export::All { specifier } = export else {
            continue;
        };
        match follow(specifier, name, seen) {
            Resolution::Found(unit, binding) => match &star {
                None => star = Some((unit, binding)),
                Some(first) if *first == (unit.clone(), binding.clone()) => {}
                Some(_) => return Resolution::Ambiguous,
            },
            Resolution::Ambiguous => return Resolution::Ambiguous,
            Resolution::Missing => {}
        }
    }
    star.map_or(Resolution::Missing, |(unit, binding)| {
        Resolution::Found(unit, binding)
    })
}

/// The specifier and the exported name a named or default import of `map`
/// binds `local` from; nothing for a binding of the unit's own, or a
/// namespace, which is the unit's binding.
fn imported_by<'m>(map: &'m UnitMap, local: &str) -> Option<(&'m str, &'m str)> {
    map.imports.iter().find_map(|import| {
        import.bindings.iter().find_map(|binding| match binding {
            ImportBinding::Named {
                imported,
                local: bound,
            } if bound == local => Some((import.specifier.as_str(), imported.as_str())),
            ImportBinding::Default { local: bound } if bound == local => {
                Some((import.specifier.as_str(), "default"))
            }
            _ => None,
        })
    })
}

/// Every name the unit at `path` exports, its own and those `export *`
/// passes on, but the default; `visited` holds the units already read, so
/// a cycle of `export *` ends.
fn exported_names(mapped: &Mapped, path: &str, visited: &mut BTreeSet<String>) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let Some((map, resolved)) = mapped.get(path) else {
        return names;
    };
    if !visited.insert(path.to_owned()) {
        return names;
    }
    for export in &map.exports {
        match export {
            Export::Local { exported, .. }
            | Export::Named { exported, .. }
            | Export::Namespace { exported, .. } => {
                names.insert(exported.clone());
            }
            Export::All { specifier } => {
                if let Some(unit) = resolved.get(specifier) {
                    names.extend(
                        exported_names(mapped, unit, visited)
                            .into_iter()
                            .filter(|name| name != "default"),
                    );
                }
            }
        }
    }
    names
}

/// The handle of each `mf2` declaration of another unit that an import of
/// `map` names, by the import's local name, as `declared` says that unit
/// exports it.
fn imported_declarations(
    map: &UnitMap,
    resolved: &BTreeMap<String, String>,
    declared: &BTreeMap<String, BTreeMap<String, usize>>,
) -> BTreeMap<String, usize> {
    map.imports
        .iter()
        .flat_map(|import| {
            let names = resolved
                .get(&import.specifier)
                .and_then(|unit| declared.get(unit));
            import.bindings.iter().filter_map(move |binding| {
                let (name, local) = match binding {
                    ImportBinding::Named { imported, local } => (imported.as_str(), local),
                    ImportBinding::Default { local } => ("default", local),
                    ImportBinding::Namespace { .. } => return None,
                };
                names?.get(name).map(|handle| (local.clone(), *handle))
            })
        })
        .collect()
}

/// The links of a unit whose specifiers name the units `resolved` gives, as
/// far as `needing` says which names of each unit need a Localizer.
fn links_of(
    resolved: &BTreeMap<String, String>,
    needing: &BTreeMap<String, BTreeSet<String>>,
) -> Links {
    Links {
        needing: resolved
            .iter()
            .map(|(specifier, unit)| {
                (
                    specifier.clone(),
                    needing.get(unit).cloned().unwrap_or_default(),
                )
            })
            .collect(),
        declarations: BTreeMap::new(),
    }
}

/// Each unit's build by its name: its bytes and the sites its lowering
/// rewrites. A use is numbered in unit and source order.
fn sites_by_unit(
    units: &[CapturedUnit],
    inventory: &AuthoringInventory,
    handles: &BTreeMap<&Occurrence, usize>,
) -> Result<BTreeMap<String, UnitBuild>, BuildFailure> {
    let mut by_unit: BTreeMap<&str, UnitBuild> = units
        .iter()
        .map(|unit| {
            (
                unit.snapshot.unit().as_str(),
                UnitBuild {
                    path: unit.path.clone(),
                    kind: unit.kind,
                    bytes: unit.bytes.clone(),
                    sites: Vec::new(),
                    links: Links::default(),
                    lowered: false,
                    refused: Vec::new(),
                },
            )
        })
        .collect();
    let mut push = |occurrence: &Occurrence, site: Site| {
        if let Some(unit) = by_unit.get_mut(occurrence.source().unit().as_str()) {
            unit.sites.push(site);
        }
    };
    let range = |occurrence: &Occurrence| {
        occurrence.range().start() as usize..occurrence.range().end() as usize
    };
    for facts in inventory.declarations() {
        if facts.occurrence().role() == OccurrenceRole::Mf2Declaration {
            let handle = handles[facts.occurrence()];
            push(
                facts.occurrence(),
                Site::Mf2Declaration {
                    range: range(facts.occurrence()),
                    handle,
                },
            );
        }
    }
    let mut references: Vec<_> = inventory.references().iter().collect();
    references.sort_by_key(|facts| {
        (
            facts.occurrence().source().unit().as_str().to_owned(),
            facts.occurrence().range().start(),
        )
    });
    for (use_index, facts) in references.into_iter().enumerate() {
        let assembles = facts.output() == ReferenceOutput::Parts;
        let declaration = match facts.declarations() {
            [declaration] => declaration,
            [] => {
                return Err(BuildFailure::Compile(
                    "a use without a declaration".to_owned(),
                ))
            }
            alternatives => {
                // A use choosing among declarations reads local `mf2`
                // declarations, and its call keeps the choice.
                if !alternatives.iter().all(|alternative| {
                    alternative.role() == OccurrenceRole::Mf2Declaration
                        && handles.contains_key(alternative)
                }) {
                    return Err(BuildFailure::Compile(
                        "a use choosing among other than known mf2 declarations".to_owned(),
                    ));
                }
                push(
                    facts.occurrence(),
                    Site::DeclarationUse {
                        call: range(facts.occurrence()),
                        use_index,
                        assembles,
                    },
                );
                continue;
            }
        };
        let handle = *handles
            .get(declaration)
            .ok_or_else(|| BuildFailure::Compile("a use of an unknown declaration".to_owned()))?;
        let site = match declaration.role() {
            OccurrenceRole::UiLiteral => Site::UiLiteral {
                range: range(declaration),
                handle,
                use_index,
            },
            OccurrenceRole::IntentLiteral => Site::InlineIntent {
                call: range(facts.occurrence()),
                handle,
                use_index,
                assembles,
            },
            _ => Site::DeclarationUse {
                call: range(facts.occurrence()),
                use_index,
                assembles,
            },
        };
        push(facts.occurrence(), site);
    }
    for exclusion in inventory.exclusions() {
        push(
            exclusion.occurrence(),
            Site::Exclusion {
                call: range(exclusion.occurrence()),
            },
        );
    }
    Ok(by_unit
        .into_iter()
        .map(|(name, build)| (name.to_owned(), build))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A TypeScript unit of `source`, whose sites are found by the text
    /// each spells: an `mf2` tag, or an `intent()` call naming a
    /// declaration.
    fn script(source: &str, tags: &[&str], uses: &[&str]) -> UnitBuild {
        let at = |needle: &str| {
            let start = source.find(needle).expect("the needle is in the source");
            start..start + needle.len()
        };
        let mut sites: Vec<Site> = tags
            .iter()
            .enumerate()
            .map(|(handle, tag)| Site::Mf2Declaration {
                range: at(tag),
                handle,
            })
            .collect();
        sites.extend(
            uses.iter()
                .enumerate()
                .map(|(use_index, call)| Site::DeclarationUse {
                    call: at(call),
                    use_index,
                    assembles: false,
                }),
        );
        UnitBuild {
            path: "src/unit.ts".to_owned(),
            kind: UnitKind::Script(intlify_authoring_js::Grammar::TsModule),
            bytes: source.as_bytes().to_vec(),
            sites,
            links: Links::default(),
            lowered: false,
            refused: Vec::new(),
        }
    }

    fn linked(units: &[(&str, UnitBuild)]) -> BTreeMap<String, UnitBuild> {
        let mut units: BTreeMap<String, UnitBuild> = units
            .iter()
            .map(|(path, unit)| ((*path).to_owned(), unit.clone()))
            .collect();
        link_units(&mut units).unwrap();
        units
    }

    fn needing(units: &BTreeMap<String, UnitBuild>, path: &str, specifier: &str) -> Vec<String> {
        units[path].links.needing[specifier]
            .iter()
            .cloned()
            .collect()
    }

    const INBOX: &str = "const unread = mf2`{$n} unread`\n\
                         export function unreadLabel(n: number) { return intent(unread, { n }) }\n\
                         export const LIMIT = 99\n";

    /// A unit of `source` whose `mf2` tags are declarations at the handles
    /// they are listed with.
    fn declaring(source: &str, tags: &[(&str, usize)]) -> UnitBuild {
        let mut unit = script(source, &[], &[]);
        unit.sites = tags
            .iter()
            .map(|(tag, handle)| {
                let start = source.find(tag).expect("the tag is in the source");
                Site::Mf2Declaration {
                    range: start..start + tag.len(),
                    handle: *handle,
                }
            })
            .collect();
        unit
    }

    /// The handle each import of the unit at `path` binds, by local name.
    fn bound(units: &BTreeMap<String, UnitBuild>, path: &str) -> Vec<(String, usize)> {
        units[path]
            .links
            .declarations
            .iter()
            .map(|(local, handle)| (local.clone(), *handle))
            .collect()
    }

    const DECLARED: &str = "export const greeting = mf2`Hello {$name}!`\n\
                            export const farewell = mf2`Bye`\n\
                            const thanks = mf2`Thanks`\n\
                            export default thanks\n";

    fn declared() -> UnitBuild {
        declaring(
            DECLARED,
            &[
                ("mf2`Hello {$name}!`", 3),
                ("mf2`Bye`", 4),
                ("mf2`Thanks`", 5),
            ],
        )
    }

    /// A unit that declares one `mf2` message, `text`, as `msg`, with
    /// `handle`.
    fn message(text: &str, handle: usize) -> UnitBuild {
        let source = format!("export const msg = mf2`{text}`\n");
        let tag = format!("mf2`{text}`");
        declaring(&source, &[(tag.as_str(), handle)])
    }

    #[test]
    fn an_import_binds_the_handle_of_the_declaration_it_names() {
        let units = linked(&[
            ("src/messages.ts", declared()),
            (
                "src/page.ts",
                script(
                    "import thanks, { greeting as hi } from './messages'\n",
                    &[],
                    &[],
                ),
            ),
        ]);
        assert_eq!(
            bound(&units, "src/page.ts"),
            [("hi".to_owned(), 3), ("thanks".to_owned(), 5)]
        );
    }

    #[test]
    fn a_declaration_passed_on_by_another_unit_keeps_its_handle() {
        let units = linked(&[
            ("src/messages.ts", declared()),
            (
                "src/index.ts",
                script(
                    "import { greeting } from './messages'\nexport { greeting as hello }\nexport * from './messages'\n",
                    &[],
                    &[],
                ),
            ),
            (
                "src/page.ts",
                script(
                    "import { hello, farewell } from './index'\n",
                    &[],
                    &[],
                ),
            ),
        ]);
        assert_eq!(
            bound(&units, "src/page.ts"),
            [("farewell".to_owned(), 4), ("hello".to_owned(), 3)]
        );
    }

    #[test]
    fn export_all_passes_on_neither_the_default_nor_a_declaration_the_unit_makes_itself() {
        let units = linked(&[
            ("src/messages.ts", declared()),
            (
                "src/index.ts",
                // The unit's own export comes first, as an export list does.
                declaring(
                    "const farewell = mf2`Later`\nexport { farewell }\nexport * from './messages'\n",
                    &[("mf2`Later`", 6)],
                ),
            ),
            (
                "src/page.ts",
                script(
                    "import { farewell, default as other } from './index'\n",
                    &[],
                    &[],
                ),
            ),
        ]);
        assert_eq!(bound(&units, "src/page.ts"), [("farewell".to_owned(), 6)]);
    }

    #[test]
    fn a_name_a_unit_exports_itself_shadows_export_all_whatever_it_holds() {
        let units = linked(&[
            ("src/messages.ts", declared()),
            (
                "src/index.ts",
                script(
                    "export const greeting = 'plain'\nexport * as farewell from './messages'\nexport * from './messages'\n",
                    &[],
                    &[],
                ),
            ),
            (
                "src/page.ts",
                script(
                    "import { greeting, farewell } from './index'\n",
                    &[],
                    &[],
                ),
            ),
        ]);
        // Neither the plain greeting nor the namespace is a declaration.
        assert!(bound(&units, "src/page.ts").is_empty());
    }

    #[test]
    fn export_all_that_passes_on_two_declarations_by_one_name_binds_neither() {
        let units = linked(&[
            ("src/x.ts", message("X", 1)),
            ("src/y.ts", message("Y", 2)),
            (
                "src/index.ts",
                script("export * from './x'\nexport * from './y'\n", &[], &[]),
            ),
            (
                "src/page.ts",
                script(
                    "import { msg } from './index'\nimport { msg as fromX } from './x'\n",
                    &[],
                    &[],
                ),
            ),
        ]);
        assert_eq!(bound(&units, "src/page.ts"), [("fromX".to_owned(), 1)]);
    }

    #[test]
    fn export_all_that_reaches_one_declaration_two_ways_binds_it() {
        let units = linked(&[
            ("src/x.ts", message("X", 1)),
            ("src/y.ts", script("export * from './x'\n", &[], &[])),
            (
                "src/index.ts",
                script("export * from './x'\nexport * from './y'\n", &[], &[]),
            ),
            (
                "src/page.ts",
                script("import { msg } from './index'\n", &[], &[]),
            ),
        ]);
        assert_eq!(bound(&units, "src/page.ts"), [("msg".to_owned(), 1)]);
    }

    #[test]
    fn export_all_that_reaches_one_declaration_by_two_names_binds_it() {
        let x = declaring(
            "export const msg = mf2`X`\nexport { msg as other }\n",
            &[("mf2`X`", 1)],
        );
        let units = linked(&[
            ("src/x.ts", x),
            (
                "src/y.ts",
                script("export { other as msg } from './x'\n", &[], &[]),
            ),
            ("src/z.ts", script("export * from './x'\n", &[], &[])),
            (
                "src/index.ts",
                script("export * from './y'\nexport * from './z'\n", &[], &[]),
            ),
            (
                "src/page.ts",
                script("import { msg } from './index'\n", &[], &[]),
            ),
        ]);
        assert_eq!(bound(&units, "src/page.ts"), [("msg".to_owned(), 1)]);
    }

    #[test]
    fn a_default_import_passed_on_by_an_export_list_keeps_its_handle() {
        let units = linked(&[
            ("src/messages.ts", declared()),
            (
                "src/index.ts",
                script(
                    "import thanks from './messages'\nexport { thanks }\n",
                    &[],
                    &[],
                ),
            ),
            (
                "src/page.ts",
                script("import { thanks } from './index'\n", &[], &[]),
            ),
        ]);
        assert_eq!(bound(&units, "src/page.ts"), [("thanks".to_owned(), 5)]);
    }

    #[test]
    fn units_whose_export_all_forms_a_cycle_over_one_name_link() {
        let units = linked(&[
            (
                "src/a.ts",
                script(
                    "export * from './b'\nexport * from './d'\nexport const ok = 1\n",
                    &[],
                    &[],
                ),
            ),
            (
                "src/b.ts",
                script("export * from './c'\nexport * from './e'\n", &[], &[]),
            ),
            (
                "src/c.ts",
                script("export * from './a'\nexport * from './f'\n", &[], &[]),
            ),
            ("src/d.ts", message("D", 1)),
            ("src/e.ts", message("E", 2)),
            ("src/f.ts", message("F", 3)),
            (
                "src/page.ts",
                script(
                    "import { ok, msg } from './a'\nimport { msg as own } from './d'\n",
                    &[],
                    &[],
                ),
            ),
        ]);
        assert_eq!(bound(&units, "src/page.ts"), [("own".to_owned(), 1)]);
    }

    #[test]
    fn a_need_for_a_localizer_follows_the_imports_between_units() {
        let units = linked(&[
            (
                "src/inbox.ts",
                script(INBOX, &["mf2`{$n} unread`"], &["intent(unread, { n })"]),
            ),
            (
                "src/app.ts",
                script(
                    "import { unreadLabel, LIMIT } from './inbox'\n\
                     export class App { render() { return unreadLabel(LIMIT) } }\n\
                     export const size = LIMIT\n",
                    &[],
                    &[],
                ),
            ),
            (
                "src/main.ts",
                script("import * as app from './app'\nconsole.log(app)\n", &[], &[]),
            ),
            (
                "src/clamp.ts",
                script("export function clamp(n: number) { return n }\n", &[], &[]),
            ),
        ]);
        assert_eq!(needing(&units, "src/app.ts", "./inbox"), ["unreadLabel"]);
        assert_eq!(needing(&units, "src/main.ts", "./app"), ["App"]);
        // Each unit that has a site, or imports from one with such names, is
        // rewritten; one that does neither is left as it is.
        assert!(units["src/inbox.ts"].lowered);
        assert!(units["src/app.ts"].lowered);
        assert!(units["src/main.ts"].lowered);
        assert!(!units["src/clamp.ts"].lowered);
    }

    #[test]
    fn a_need_settles_across_imports_that_form_a_cycle() {
        let units = linked(&[
            (
                "src/a.ts",
                script(
                    "import { f } from './b'\n\
                     const message = mf2`Hi`\n\
                     export function g() { return intent(message) }\n\
                     export function h() { return f() }\n",
                    &["mf2`Hi`"],
                    &["intent(message)"],
                ),
            ),
            (
                "src/b.ts",
                script(
                    "import { g } from './a'\nexport function f() { return g() }\nexport function k() { return 1 }\n",
                    &[],
                    &[],
                ),
            ),
        ]);
        assert_eq!(needing(&units, "src/b.ts", "./a"), ["g", "h"]);
        assert_eq!(needing(&units, "src/a.ts", "./b"), ["f"]);
    }

    #[test]
    fn re_exports_pass_a_need_on() {
        let units = linked(&[
            ("src/inbox.ts", script(INBOX, &["mf2`{$n} unread`"], &["intent(unread, { n })"])),
            (
                "src/index.ts",
                script(
                    "export { unreadLabel as label, LIMIT } from './inbox'\nexport * from './inbox'\n",
                    &[],
                    &[],
                ),
            ),
            (
                "src/app.ts",
                script(
                    "import { label, unreadLabel, LIMIT } from './index'\nexport function show() { return [label, unreadLabel, LIMIT] }\n",
                    &[],
                    &[],
                ),
            ),
        ]);
        assert_eq!(
            needing(&units, "src/app.ts", "./index"),
            ["label", "unreadLabel"]
        );
        assert!(units["src/index.ts"].lowered);
        assert!(units["src/app.ts"].lowered);
    }

    #[test]
    fn a_specifier_that_names_no_unit_gives_no_need() {
        let units = linked(&[(
            "src/app.ts",
            script(
                "import { debounce } from 'lodash'\nimport { tool } from './missing'\nexport function run() { return debounce(tool) }\n",
                &[],
                &[],
            ),
        )]);
        assert!(units["src/app.ts"].links.needing.is_empty());
        assert!(!units["src/app.ts"].lowered);
    }
}
