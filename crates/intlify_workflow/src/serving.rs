// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! What a dev server serves the modules of a project from.
//!
//! Preparing a build reads and analyzes the whole project, so preparing one
//! for each module would take a time that grows with the square of the
//! project. One build serves every module instead, until the project is no
//! longer as that build read it; the next module then has it prepared again.
//!
//! The server tells of the changes its watcher sees. A watcher may be late,
//! may leave a file out, or may not run, so the server also has the files
//! looked at where a page loads, where it makes a module of what no unit
//! holds, and where the code of a unit is not what the build read. Whenever
//! that finds a change, all it made of the project before is out of date.

use std::collections::BTreeSet;
use std::path::PathBuf;

use crate::build::{prepare_for, project_warnings, Build, BuildFailure, Mode};
use crate::config::{read_config, ConfigFailure, ProjectConfig};
use crate::deferred::{Deferral, Record};
use crate::identity::Warning;

/// What a dev server serves the modules of one project from.
#[derive(Debug)]
pub struct Serving {
    config: PathBuf,
    profile: Option<String>,
    build: Option<Build>,
    /// The texts of what the author put off in the sources, as the last build
    /// that could be prepared has them. They say no more once the sources change,
    /// but a page that is open shows them until it loads what they became.
    texts: BTreeSet<String>,
}

/// Why a dev server has nothing to serve a module from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unserved {
    /// The configuration cannot be read.
    Configuration(ConfigFailure),
    /// No build can be prepared.
    Build(BuildFailure),
}

/// What a dev server warns of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Warned {
    /// The warnings.
    pub warnings: Vec<Warning>,
    /// Whether they are all of a development build. While something keeps
    /// one from being made, only those of the project are known, and none of
    /// how a translation formats a parameter.
    pub whole: bool,
    /// Whether a command that lists them stops too at what keeps one from being
    /// made.
    pub stops_commands: bool,
    /// What the project's author put off, which is not among them.
    pub deferral: Deferral,
}

impl Serving {
    /// Serve the project of the configuration file at `config`, under
    /// `profile`. Nothing is read before a module is asked for.
    #[must_use]
    pub fn new(config: PathBuf, profile: Option<String>) -> Self {
        Self {
            config,
            profile,
            build: None,
            texts: BTreeSet::new(),
        }
    }

    /// The build that serves every module, prepared now when none does.
    ///
    /// # Errors
    ///
    /// Returns [`Unserved`] while the project cannot be built, which the next
    /// call finds out again.
    pub fn build(&mut self) -> Result<&Build, Unserved> {
        let build = if let Some(build) = self.build.take() {
            build
        } else {
            let build = prepare_for(&self.read()?, Mode::Development).map_err(Unserved::Build)?;
            self.texts = build.deferred_texts();
            build
        };
        Ok(self.build.insert(build))
    }

    /// Whether the build that serves the modules read the unit at `path` as
    /// `code`, or none serves them yet. Where it did not, something changed,
    /// or `code` is not what the file holds, and a look tells which.
    #[must_use]
    pub fn holds(&self, path: &str, code: &str) -> bool {
        self.build
            .as_ref()
            .is_none_or(|build| build.holds(path, code))
    }

    /// Have the next module served from a build prepared again, since a file
    /// of the project changed.
    pub fn changed(&mut self) {
        self.build = None;
    }

    /// Look whether the project is still as the build that serves the modules
    /// read it, and have the next one served from a build prepared again when
    /// it is not. The files are read, and nothing is analyzed. Returns
    /// whether something changed.
    pub fn look_again(&mut self) -> bool {
        let Some(build) = &self.build else {
            return false;
        };
        let is_current = self.read().is_ok_and(|config| build.is_current(&config));
        if !is_current {
            self.changed();
        }
        !is_current
    }

    /// What the server warns of, which stops at none of it.
    ///
    /// # Errors
    ///
    /// Returns [`Unserved`] when the project's sources cannot be read either.
    pub fn warnings(&mut self) -> Result<Warned, Unserved> {
        let failure = match self.build() {
            Ok(build) => {
                let (warnings, deferral) = (build.warnings().to_vec(), build.deferral().clone());
                return Ok(Warned {
                    warnings,
                    whole: true,
                    stops_commands: false,
                    // A page that changed has no build made again.
                    deferral: match self.config.parent() {
                        Some(root) => deferral.with_pages(root),
                        None => deferral,
                    },
                });
            }
            Err(failure) => failure,
        };
        let (warnings, deferral) = project_warnings(&self.read()?).map_err(Unserved::Build)?;
        Ok(Warned {
            warnings,
            whole: false,
            stops_commands: match failure {
                Unserved::Configuration(_) => true,
                Unserved::Build(failure) => failure.stops_commands(),
            },
            deferral,
        })
    }

    /// The texts of what the project's author put off, as
    /// [`Build::deferred_texts`] gives those of the sources, and as the pages
    /// have theirs now. While no build can be prepared, those of the sources are
    /// as the last one had them.
    #[must_use]
    pub fn deferred_texts(&mut self) -> Vec<String> {
        let puts_some_off = self.record() != Record::default();
        // A project that cannot be built is read again to find that out, so none
        // is prepared where nothing is put off, nor was. While none can be, the
        // texts stay as they are.
        if puts_some_off || !self.texts.is_empty() {
            self.build().ok();
        }
        if !puts_some_off {
            return Vec::new();
        }
        let (record, root) = (self.record(), self.config.parent());
        let pages = root.map(|root| record.page_texts(root)).unwrap_or_default();
        let texts: BTreeSet<String> = self.texts.iter().cloned().chain(pages).collect();
        texts.into_iter().collect()
    }

    /// What the project's author put off, as the build that serves the modules
    /// read it, or as it is now where none does; nothing while that cannot be
    /// read.
    #[must_use]
    pub fn record(&self) -> Record {
        match &self.build {
            Some(build) => build.deferral().record().clone(),
            None => self
                .read()
                .ok()
                .and_then(|config| Record::read(&config.root).ok())
                .unwrap_or_default(),
        }
    }

    /// The configuration, as its file is now.
    fn read(&self) -> Result<ProjectConfig, Unserved> {
        read_config(&self.config, self.profile.as_deref()).map_err(Unserved::Configuration)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use super::*;
    use crate::build::source_messages;
    use crate::defer::defer;
    use crate::deferred::{places_of, Deferrable, RECORD};
    use crate::html::PAGE;
    use crate::identity::{init, update};
    use crate::scope::Scope;
    use crate::test_support::{write_record, CONFIG};

    const APP: &str = "import { intent } from 'intlify'\nexport const save = intent('Save')\n";
    const MENU: &str = "import { intent } from 'intlify'\nexport const open = intent('Open')\n";

    /// A project of the units `src/app.ts` and `src/menu.ts` that requests
    /// Japanese too, with its identity registry up to date, and what a dev
    /// server serves it from.
    fn served() -> (tempfile::TempDir, Serving) {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("intlify.config.json");
        fs::write(&config, CONFIG.replace("[\"en\"]", "[\"en\", \"ja\"]")).unwrap();
        fs::create_dir_all(dir.path().join("src")).unwrap();
        fs::write(dir.path().join("src/app.ts"), APP).unwrap();
        fs::write(dir.path().join("src/menu.ts"), MENU).unwrap();
        let project = read_config(&config, None).unwrap();
        init(&project).unwrap();
        update(&project).unwrap();
        (dir, Serving::new(config, None))
    }

    /// Save `code` as the unit at `path`, and bring the registry up to date.
    fn save(dir: &Path, path: &str, code: &str) {
        fs::write(dir.join(path), code).unwrap();
        update(&read_config(&dir.join("intlify.config.json"), None).unwrap()).unwrap();
    }

    /// Translate every message of the project into Japanese.
    fn translate(dir: &Path) {
        let config = read_config(&dir.join("intlify.config.json"), None).unwrap();
        let translations: Vec<serde_json::Value> = source_messages(&config)
            .unwrap()
            .iter()
            .map(|message| {
                serde_json::json!({
                    "intentId": message.intent_id,
                    "intentRevision": message.revision,
                    "definitionLocale": "ja",
                    "mf2Source": "訳",
                })
            })
            .collect();
        fs::create_dir_all(dir.join(".intlify/store")).unwrap();
        let store = serde_json::json!({
            "format": "intlify-local-store",
            "revision": "0",
            "locale": "ja",
            "translations": translations,
        });
        fs::write(dir.join(".intlify/store/ja.json"), store.to_string()).unwrap();
    }

    /// The code the unit at `path` is lowered to, from the code `code`, once
    /// the files are looked at where the build did not read it so.
    fn lowered(serving: &mut Serving, path: &str, code: &str) -> Option<String> {
        if !serving.holds(path, code) {
            serving.look_again();
        }
        serving.build().unwrap().transform(path, code).unwrap()
    }

    /// Write a page with a text that no code gives, which is warned of.
    fn write_page(dir: &Path) {
        fs::write(dir.join(PAGE), "<h1>Inbox</h1>\n").unwrap();
    }

    /// Have the record hold `texts` of the page at `path`.
    fn put_off(dir: &Path, path: &str, texts: &[&str]) {
        let mut record = Record::read(dir).unwrap();
        let there: Vec<_> = texts.iter().map(|text| Deferrable::of_page(text)).collect();
        record.add(path, &there, |_| true);
        write_record(&record, dir);
    }

    /// Add `src/names.ts`, whose one string is put off.
    fn put_names_off(dir: &Path) {
        let names = "document.body.append(...['Team inbox'])\n";
        save(dir, "src/names.ts", names);
        let config = read_config(&dir.join("intlify.config.json"), None).unwrap();
        defer(&config, &Scope::of(&["src/names.ts"], None), &[]).unwrap();
    }

    #[test]
    fn what_is_put_off_is_counted_beside_the_warnings_whatever_stops_a_build() {
        let (dir, mut serving) = served();
        fs::write(dir.path().join(PAGE), "<h1>Inbox</h1>\n<p>Help</p>\n").unwrap();
        put_off(dir.path(), PAGE, &["Inbox"]);
        let app = "document.body.textContent = String(1)\n";
        for (code, whole) in [(APP, true), (app, false)] {
            fs::write(dir.path().join("src/app.ts"), code).unwrap();
            serving.changed();
            let warned = serving.warnings().unwrap();
            assert_eq!(warned.whole, whole);
            let texts: Vec<_> = warned
                .warnings
                .iter()
                .map(|w| w.place.text.as_str())
                .collect();
            assert_eq!(texts, ["'Help'"]);
            assert_eq!(warned.deferral.places.len(), 1);
            assert_eq!(warned.deferral.places[0].place.text, "'Inbox'");
        }
    }

    #[test]
    fn a_page_the_server_serves_besides_is_counted_as_it_is_now() {
        let (dir, mut serving) = served();
        put_names_off(dir.path());
        let about = dir.path().join("about.html");
        fs::write(&about, "<h1>About</h1>\n<p>Us</p>\n").unwrap();
        put_off(dir.path(), "about.html", &["About", "Us"]);
        let counted = |serving: &mut Serving| {
            let deferral = serving.warnings().unwrap().deferral;
            (deferral.places.len(), places_of(&deferral.gone))
        };
        assert_eq!(counted(&mut serving), (3, 0));
        // No build is made from it, so none is made again.
        fs::write(&about, "<h1>About</h1>\n<p>You</p>\n").unwrap();
        assert!(!serving.look_again());
        assert_eq!(counted(&mut serving), (2, 1));
        // What the sources have stays as the build read it.
        fs::remove_file(&about).unwrap();
        assert_eq!(counted(&mut serving), (1, 2));
    }

    #[test]
    fn the_texts_that_are_put_off_are_those_of_the_last_build_and_of_the_pages() {
        let (dir, mut serving) = served();
        assert!(serving.deferred_texts().is_empty());
        write_page(dir.path());
        put_names_off(dir.path());
        put_off(dir.path(), PAGE, &["Inbox", "Sent"]);
        serving.changed();
        assert_eq!(serving.deferred_texts(), ["Inbox", "Team inbox"]);
        // A page that is open shows them while no build can be made, and each
        // page is read as it is now.
        fs::write(
            dir.path().join("src/app.ts"),
            "document.body.textContent = String(1)\n",
        )
        .unwrap();
        fs::write(dir.path().join(PAGE), "<h1>Sent</h1>\n").unwrap();
        serving.changed();
        assert!(serving.build().is_err());
        assert_eq!(serving.deferred_texts(), ["Sent", "Team inbox"]);
        // Once one can, those of the sources are its own.
        save(dir.path(), "src/app.ts", APP);
        fs::remove_file(dir.path().join("src/names.ts")).unwrap();
        serving.changed();
        assert_eq!(serving.deferred_texts(), ["Sent"]);
        // And a project that puts nothing off any more has none, not even
        // while no build can be made.
        write_record(&Record::default(), dir.path());
        serving.changed();
        assert!(serving.deferred_texts().is_empty());
        put_names_off(dir.path());
        serving.changed();
        assert_eq!(serving.deferred_texts(), ["Team inbox"]);
        write_record(&Record::default(), dir.path());
        fs::write(
            dir.path().join("src/app.ts"),
            "document.body.textContent = String(1)\n",
        )
        .unwrap();
        serving.changed();
        assert!(serving.deferred_texts().is_empty());
    }

    /// Each thing that a server is asked for that it prepares a build for, and
    /// what asks for the texts before that, as a page that loads does, or for
    /// them alone, as one does whose modules the server has made before.
    const ASKED: [fn(&mut Serving); 4] = [
        |serving| {
            serving.build().unwrap();
        },
        |serving| {
            serving.warnings().unwrap();
        },
        |serving| {
            let _ = serving.deferred_texts();
            serving.build().unwrap();
        },
        |serving| {
            let _ = serving.deferred_texts();
        },
    ];

    /// Leave the project with a unit that no build can be made of.
    fn stop(dir: &Path, serving: &mut Serving) {
        let app = "document.body.textContent = String(1)\n";
        fs::write(dir.join("src/app.ts"), app).unwrap();
        serving.changed();
        assert!(serving.build().is_err());
    }

    #[test]
    fn the_texts_of_an_earlier_build_are_gone_once_one_that_has_none_serves() {
        for ask in ASKED {
            let (dir, mut serving) = served();
            put_names_off(dir.path());
            serving.changed();
            assert_eq!(serving.deferred_texts(), ["Team inbox"]);
            fs::remove_file(dir.path().join("src/names.ts")).unwrap();
            write_record(&Record::default(), dir.path());
            serving.changed();
            ask(&mut serving);
            // Of the page alone, while no build can be made any more.
            write_page(dir.path());
            put_off(dir.path(), PAGE, &["Inbox"]);
            stop(dir.path(), &mut serving);
            assert_eq!(serving.deferred_texts(), ["Inbox"]);
        }
    }

    #[test]
    fn the_texts_of_a_build_are_known_though_none_asked_while_it_served() {
        for ask in &ASKED[..2] {
            let (dir, mut serving) = served();
            put_names_off(dir.path());
            serving.changed();
            ask(&mut serving);
            stop(dir.path(), &mut serving);
            assert_eq!(serving.deferred_texts(), ["Team inbox"]);
        }
    }

    #[test]
    fn the_texts_of_the_last_build_last_while_the_record_is_away_and_none_can_be_made() {
        let (dir, mut serving) = served();
        put_names_off(dir.path());
        serving.changed();
        assert_eq!(serving.deferred_texts(), ["Team inbox"]);
        stop(dir.path(), &mut serving);
        let record = Record::read(dir.path()).unwrap();
        for (now, texts) in [(&Record::default(), &[][..]), (&record, &["Team inbox"])] {
            write_record(now, dir.path());
            serving.changed();
            assert!(serving.build().is_err());
            assert_eq!(serving.deferred_texts(), texts);
        }
    }

    #[test]
    fn the_record_is_that_of_the_build_that_serves_or_as_it_is_now() {
        let (dir, mut serving) = served();
        assert_eq!(serving.record(), Record::default());
        put_off(dir.path(), "about.html", &["About"]);
        let now = Record::read(dir.path()).unwrap();
        assert_ne!(now, Record::default());
        assert_eq!(serving.record(), now);
        serving.build().unwrap();
        put_off(dir.path(), "about.html", &["About", "Us"]);
        assert_eq!(serving.record(), now);
        serving.changed();
        assert_eq!(serving.record(), Record::read(dir.path()).unwrap());
        // One that cannot be read puts nothing off, nor does a project whose
        // configuration cannot be.
        fs::write(dir.path().join(RECORD), "<<<<<<<\n").unwrap();
        assert_eq!(serving.record(), Record::default());
        fs::remove_file(dir.path().join(RECORD)).unwrap();
        put_off(dir.path(), "about.html", &["About"]);
        fs::remove_file(dir.path().join("intlify.config.json")).unwrap();
        assert_eq!(serving.record(), Record::default());
    }

    #[test]
    fn one_build_serves_every_module() {
        let (dir, mut serving) = served();
        assert!(lowered(&mut serving, "src/app.ts", APP).is_some());
        // Nothing of the project is read for the others.
        fs::remove_dir_all(dir.path()).unwrap();
        assert!(lowered(&mut serving, "src/menu.ts", MENU).is_some());
        let build = serving.build().unwrap();
        assert!(build.locale_module("ja").is_some());
        assert_eq!(build.untranslated().len(), 2);
        assert!(serving.warnings().unwrap().whole);
    }

    #[test]
    fn the_profile_given_is_the_one_served() {
        let (dir, _) = served();
        let config = dir.path().join("intlify.config.json");
        let mut declared: serde_json::Value =
            serde_json::from_slice(&fs::read(&config).unwrap()).unwrap();
        let mut french = declared["profiles"]["web-app"].clone();
        french["requestedLocales"] = serde_json::json!(["en", "fr"]);
        declared["profiles"]["french"] = french;
        fs::write(&config, declared.to_string()).unwrap();
        for (profile, locale, other) in [("web-app", "ja", "fr"), ("french", "fr", "ja")] {
            let mut serving = Serving::new(config.clone(), Some(profile.to_owned()));
            let build = serving.build().unwrap();
            assert!(build.locale_module(locale).is_some(), "{profile}");
            assert!(build.locale_module(other).is_none(), "{profile}");
        }
    }

    #[test]
    fn a_change_the_server_tells_of_has_the_build_prepared_again() {
        let (dir, mut serving) = served();
        assert_eq!(serving.build().unwrap().untranslated().len(), 2);
        translate(dir.path());
        assert_eq!(serving.build().unwrap().untranslated().len(), 2);
        serving.changed();
        assert_eq!(serving.build().unwrap().untranslated().len(), 0);
    }

    #[test]
    fn a_look_finds_a_change_to_each_file_the_build_read() {
        type Edit = fn(&Path);
        let edits: [(&str, Edit); 8] = [
            ("a unit", |dir| {
                save(dir, "src/app.ts", &APP.replace("Save", "Store"));
            }),
            ("a new unit", |dir| save(dir, "src/new.ts", "export {}\n")),
            ("a deleted unit", |dir| {
                fs::remove_file(dir.join("src/menu.ts")).unwrap();
            }),
            ("the registry", |dir| {
                save(dir, "src/app.ts", &APP.replace("Save", "Store"));
                fs::write(dir.join("src/app.ts"), APP).unwrap();
            }),
            ("the Store", translate),
            ("the configuration", |dir| {
                fs::write(dir.join("intlify.config.json"), CONFIG).unwrap();
            }),
            ("the page", write_page),
            ("the record of what is put off", |dir| {
                put_off(dir, PAGE, &["Inbox"]);
            }),
        ];
        for (what, edit) in edits {
            let (dir, mut serving) = served();
            serving.build().unwrap();
            assert!(!serving.look_again(), "{what}");
            edit(dir.path());
            assert!(serving.look_again(), "{what}");
            // The next look has nothing to compare before a build is asked for.
            assert!(!serving.look_again(), "{what}");
        }
    }

    #[test]
    fn a_look_that_finds_no_change_keeps_the_build() {
        let (dir, mut serving) = served();
        assert!(!serving.look_again());
        write_page(dir.path());
        serving.build().unwrap();
        // Written again as it was, and beside what the build reads.
        fs::write(dir.path().join("src/app.ts"), APP).unwrap();
        fs::write(dir.path().join("README.md"), "# App\n").unwrap();
        assert!(!serving.look_again());
        assert!(serving.build.is_some());
        serving.changed();
        assert!(serving.build.is_none());
    }

    #[test]
    fn a_unit_is_held_as_the_build_read_it() {
        let (_dir, mut serving) = served();
        // No build read any before the first module is asked for.
        assert!(serving.holds("src/app.ts", ""));
        serving.build().unwrap();
        assert!(serving.holds("src/app.ts", APP));
        assert!(!serving.holds("src/app.ts", MENU));
        assert!(!serving.holds("src/none.ts", APP));
    }

    #[test]
    fn a_configuration_that_cannot_be_read_any_more_is_a_change() {
        let (dir, mut serving) = served();
        serving.build().unwrap();
        fs::remove_file(dir.path().join("intlify.config.json")).unwrap();
        assert!(serving.look_again());
        assert!(matches!(
            serving.build(),
            Err(Unserved::Configuration(ConfigFailure::Read(..)))
        ));
    }

    #[test]
    fn a_unit_saved_since_is_lowered_as_its_file_is() {
        let (dir, mut serving) = served();
        assert!(lowered(&mut serving, "src/app.ts", APP).is_some());
        let edited = format!("{APP}export const close = intent('Close')\n");
        save(dir.path(), "src/app.ts", &edited);
        assert!(lowered(&mut serving, "src/app.ts", &edited).is_some());
        assert_eq!(serving.build().unwrap().untranslated().len(), 3);
    }

    #[test]
    fn a_unit_created_since_is_lowered() {
        let (dir, mut serving) = served();
        serving.build().unwrap();
        let created = MENU.replace("Open", "Help");
        save(dir.path(), "src/help.ts", &created);
        assert!(lowered(&mut serving, "src/help.ts", &created).is_some());
    }

    #[test]
    fn code_that_is_not_what_the_file_holds_prepares_nothing_again() {
        let (_dir, mut serving) = served();
        serving.build().unwrap();
        let changed = format!("{APP}// another plugin wrote this\n");
        assert!(!serving.look_again());
        assert_eq!(
            serving.build().unwrap().transform("src/app.ts", &changed),
            Err(BuildFailure::Stale("src/app.ts".to_owned()))
        );
        // A module of a path that no file has is no unit.
        assert_eq!(lowered(&mut serving, "src/made.ts", APP), None);
        assert!(!serving.look_again());
    }

    #[test]
    fn a_project_that_cannot_be_built_is_read_again_for_each_module() {
        let (dir, mut serving) = served();
        let added = format!("{APP}export const close = intent('Close')\n");
        fs::write(dir.path().join("src/app.ts"), &added).unwrap();
        for _ in 0..2 {
            assert!(matches!(
                serving.build(),
                Err(Unserved::Build(BuildFailure::Unresolved(_)))
            ));
        }
        save(dir.path(), "src/app.ts", &added);
        assert!(serving.build().is_ok());
    }

    #[test]
    fn a_failure_leaves_the_warnings_to_the_server() {
        let (dir, mut serving) = served();
        write_page(dir.path());
        let app = "document.body.textContent = String(1)\n";
        fs::write(dir.path().join("src/app.ts"), app).unwrap();
        let Err(Unserved::Build(failure)) = serving.build() else {
            panic!("the build cannot be prepared");
        };
        assert!(failure.place().is_some());
        let told = failure.report(Mode::Development, &[]);
        assert!(told.contains("sink-value-dynamic"), "{told}");
        assert!(!told.contains("page-text"), "{told}");
        let warned = serving.warnings().unwrap();
        assert!(!warned.whole);
        assert_eq!(warned.warnings.len(), 1);
        // A command lists what stops the analysis, and the warnings with it.
        assert!(!warned.stops_commands);
    }

    #[test]
    fn a_command_may_stop_at_what_keeps_a_build_from_being_made() {
        let (dir, mut serving) = served();
        assert!(!serving.warnings().unwrap().stops_commands);
        let added = format!("{APP}export const close = intent('Close')\n");
        fs::write(dir.path().join("src/app.ts"), &added).unwrap();
        serving.changed();
        let warned = serving.warnings().unwrap();
        assert!(!warned.whole);
        assert!(warned.stops_commands);
    }

    #[test]
    fn a_project_that_cannot_be_read_has_no_warnings_to_give() {
        let (dir, mut serving) = served();
        fs::remove_dir_all(dir.path().join("src")).unwrap();
        fs::write(dir.path().join("src"), "").unwrap();
        assert!(matches!(serving.warnings(), Err(Unserved::Build(_))));
        fs::write(dir.path().join("intlify.config.json"), "").unwrap();
        assert!(matches!(
            serving.warnings(),
            Err(Unserved::Configuration(ConfigFailure::NotJson(_)))
        ));
    }
}
