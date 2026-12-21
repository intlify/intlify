// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The Release of a production Web build.
//!
//! A production build pins one basis: the configuration it read, the
//! identity registry, the Store, and the sources, each as a digest. Every
//! later step of the same build is prepared from the files again and checks
//! that it read the same basis, so that the modules of one build never mix
//! two states of the project.
//!
//! The definition each requirement selected, the generated locale modules,
//! and the revisions of the specifications give the link identity, which
//! the catalog, each locale module, and each lowered unit carry, for the
//! runtime to refuse a module of another build. It follows only what the
//! modules and the units agree on, so an edit that changes no message keeps
//! it, and the locale modules keep their bytes. The Release manifest records
//! the basis, the selections, and the link identity with the integrity of
//! each output, and the Release identity is the digest of the whole
//! manifest without that identity. Nothing in a manifest names a place on
//! disk or a time, so the same inputs give the same bytes.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::Path;

use intlify_authoring::MessageProjection;
use intlify_shared_json::encoding::{digest_bytes, hash, hash_with_excluded_member, Domain};
use intlify_shared_json::token::IntegrityDigest;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::config::ProjectConfig;
use crate::project::STATE_DIR;
use crate::sources::CapturedUnit;
use crate::sync::STORE_DIR;

/// What a Release manifest is.
pub const FORMAT: &str = "intlify-web-release";

/// The revision of the manifest's form and of the generated modules' form.
/// Both stay at `0` until Intlify works end to end.
pub const REVISION: &str = "0";

/// What a production build read, each part as a `sha256:` digest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Basis {
    /// The members of the configuration the build read.
    pub configuration: String,
    /// The files of the identity registry.
    pub registry: String,
    /// The Store file of each requested locale.
    pub store: String,
    /// The bytes of each source unit.
    pub sources: String,
}

impl Basis {
    /// What changed from `pinned` to `self`, by what a reader calls it:
    /// the first part that differs, or `None` when nothing did.
    #[must_use]
    pub fn changed_from(&self, pinned: &Self) -> Option<&'static str> {
        [
            (&self.configuration, &pinned.configuration, "configuration"),
            (&self.registry, &pinned.registry, "identity registry"),
            (&self.store, &pinned.store, "Store"),
            (&self.sources, &pinned.sources, "sources"),
        ]
        .into_iter()
        .find_map(|(now, then, part)| (now != then).then_some(part))
    }
}

/// The definition one requirement selected.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Selection {
    /// The message's Intent ID.
    pub intent_id: String,
    /// Its revision.
    pub revision: String,
    /// The requested locale.
    pub locale: String,
    /// The locale the selected definition is written in; the requested
    /// locale itself, since the build selects only direct definitions.
    pub definition_locale: String,
    /// The digest of the definition, as the build parsed it.
    pub definition: String,
}

/// What the build's outputs carry and its manifest records.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    /// What the build read.
    pub basis: Basis,
    /// Each requirement's selected definition, by Intent ID and locale.
    pub selections: Vec<Selection>,
    /// The identity every generated module and lowered unit carries.
    pub link: String,
}

/// One file of the build's output, as the build tool names and hashes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Output {
    /// The file's path below the output directory, with `/` separators.
    pub file: String,
    /// What it holds, each once in this order: `catalog`, `locale`,
    /// `services`, `unit`.
    pub roles: Vec<String>,
    /// The locales of the locale modules it holds, if it holds any.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub locales: Vec<String>,
    /// The `sha256:` digest of its bytes.
    pub integrity: String,
}

/// The manifest a production build writes beside its outputs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Manifest {
    /// Always [`FORMAT`].
    pub format: String,
    /// Always [`REVISION`].
    pub revision: String,
    /// The digest of the manifest without this member.
    pub identity: String,
    /// The identity the generated modules and lowered units carry.
    pub link: String,
    /// What the build read.
    pub basis: Basis,
    /// The revisions of what the outputs follow.
    pub specification: Specification,
    /// The locale message text is written in.
    pub source_locale: String,
    /// The requested locales, in the configuration's order.
    pub locales: Vec<String>,
    /// Each requirement's selected definition.
    pub selections: Vec<Selection>,
    /// The outputs that hold generated modules or lowered units.
    pub outputs: Vec<Output>,
}

/// The revisions of what a build's outputs follow.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Specification {
    /// The manifest's form.
    pub release: String,
    /// The form of the generated Web modules.
    pub target_web: String,
    /// The version of the Intlify build that made them.
    pub intlify: String,
}

impl Specification {
    /// The revisions of this build.
    #[must_use]
    pub fn current() -> Self {
        Self {
            release: REVISION.to_owned(),
            target_web: REVISION.to_owned(),
            intlify: env!("CARGO_PKG_VERSION").to_owned(),
        }
    }
}

/// Why the basis cannot be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unreadable {
    /// The path below the project root of what could not be read.
    pub path: String,
    /// What went wrong.
    pub kind: io::ErrorKind,
}

fn presented(bytes: [u8; 32]) -> String {
    IntegrityDigest::from_hash(bytes).as_str().to_owned()
}

/// `H(D, V)` of `value` in the `domain` of one release record, presented as
/// `sha256:`. The records hold strings, arrays, objects, and `null` only.
fn hashed(domain: &'static str, value: &Value) -> String {
    presented(
        hash(Domain::literal(domain), value)
            .expect("a release record holds no number and nests shallowly"),
    )
}

/// The `sha256:` digest of `bytes`.
#[must_use]
pub fn digest(bytes: &[u8]) -> String {
    presented(digest_bytes(bytes))
}

/// The basis of a build of `config` from `units`, the sources it captured.
///
/// # Errors
///
/// Returns [`Unreadable`] for a file of the registry or the Store that
/// exists but cannot be read.
pub fn basis_of(config: &ProjectConfig, units: &[CapturedUnit]) -> Result<Basis, Unreadable> {
    let configuration = json!({
        "profile": config.profile,
        "projectId": config.owner.identity().as_str(),
        "selectionScope": config.scope.as_str(),
        "requestedLocales": config.requested_locales,
        "defaultRequestedLocale": config.default_requested_locale,
        "defaultSourceLocale": config.default_source_locale,
    });
    let mut registry = Vec::new();
    files_below(&config.root, Path::new(STATE_DIR), &mut registry)?;
    registry.sort_by(|left, right| left.0.cmp(&right.0));
    let registry: Vec<Value> = registry
        .into_iter()
        .map(|(path, digest)| json!({ "path": path, "digest": digest }))
        .collect();
    let store = config
        .requested_locales
        .iter()
        .map(|locale| {
            let path = format!("{STORE_DIR}/{locale}.json");
            let digest = match fs::read(config.root.join(&path)) {
                Ok(bytes) => Value::String(digest(&bytes)),
                Err(error) if error.kind() == io::ErrorKind::NotFound => Value::Null,
                Err(error) => {
                    return Err(Unreadable {
                        path,
                        kind: error.kind(),
                    });
                }
            };
            Ok(json!({ "locale": locale, "digest": digest }))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut sources: Vec<(&str, String)> = units
        .iter()
        .map(|unit| (unit.path.as_str(), digest(&unit.bytes)))
        .collect();
    sources.sort_by(|left, right| left.0.cmp(right.0));
    let sources: Vec<Value> = sources
        .into_iter()
        .map(|(path, digest)| json!({ "path": path, "digest": digest }))
        .collect();
    Ok(Basis {
        configuration: hashed("web-release-configuration", &configuration),
        registry: hashed("web-release-registry", &Value::Array(registry)),
        store: hashed("web-release-store", &Value::Array(store)),
        sources: hashed("web-release-sources", &Value::Array(sources)),
    })
}

/// Each file below `dir`, a path below `root`, with its path below `root`
/// and its digest. A missing directory has none.
fn files_below(
    root: &Path,
    dir: &Path,
    found: &mut Vec<(String, String)>,
) -> Result<(), Unreadable> {
    let unreadable = |path: &Path, error: &io::Error| Unreadable {
        path: slashed(path),
        kind: error.kind(),
    };
    let entries = match fs::read_dir(root.join(dir)) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(unreadable(dir, &error)),
    };
    for entry in entries {
        let entry = entry.map_err(|error| unreadable(dir, &error))?;
        let path = dir.join(entry.file_name());
        let kind = entry
            .file_type()
            .map_err(|error| unreadable(&path, &error))?;
        if kind.is_dir() {
            files_below(root, &path, found)?;
        } else {
            let bytes = fs::read(root.join(&path)).map_err(|error| unreadable(&path, &error))?;
            found.push((slashed(&path), digest(&bytes)));
        }
    }
    Ok(())
}

fn slashed(path: &Path) -> String {
    path.components()
        .map(|component| component.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

/// The digest of `definition`, a selected definition as the build parsed
/// it, so that a definition written differently with the same meaning has
/// the same digest.
#[must_use]
pub fn definition_digest(definition: &MessageProjection) -> String {
    let value = serde_json::to_value(definition).expect("a projection serializes");
    hashed("web-release-definition", &value)
}

/// The link identity of a build that selected `selections` and generated
/// `modules`, each locale's module by locale, before they carry it.
#[must_use]
pub fn link_identity(selections: &[Selection], modules: &BTreeMap<String, String>) -> String {
    let modules: Vec<Value> = modules
        .iter()
        .map(|(locale, module)| json!({ "locale": locale, "digest": digest(module.as_bytes()) }))
        .collect();
    hashed(
        "web-release-link",
        &json!({
            "selections": selections,
            "modules": modules,
            "specification": Specification::current(),
        }),
    )
}

/// The manifest of `release`, the Release of a build of `config`, whose
/// outputs are `outputs`, ordered by file, with its identity.
#[must_use]
pub fn manifest(config: &ProjectConfig, release: &Release, mut outputs: Vec<Output>) -> Manifest {
    for output in &mut outputs {
        output.roles.sort();
        output.roles.dedup();
        output.locales.sort();
        output.locales.dedup();
    }
    outputs.sort_by(|left, right| left.file.cmp(&right.file));
    let mut manifest = Manifest {
        format: FORMAT.to_owned(),
        revision: REVISION.to_owned(),
        identity: String::new(),
        link: release.link.clone(),
        basis: release.basis.clone(),
        specification: Specification::current(),
        source_locale: config.default_source_locale.clone(),
        locales: config.requested_locales.clone(),
        selections: release.selections.clone(),
        outputs,
    };
    manifest.identity = identity_of(&manifest);
    manifest
}

/// The text of `manifest` as a build writes it: indented JSON, its members
/// in a fixed order, with a final line break.
#[must_use]
pub fn manifest_text(manifest: &Manifest) -> String {
    let mut text = serde_json::to_string_pretty(manifest).expect("a manifest serializes");
    text.push('\n');
    text
}

/// The identity of `manifest`: the digest of the manifest without its
/// `identity` member.
#[must_use]
pub fn identity_of(manifest: &Manifest) -> String {
    presented(
        hash_with_excluded_member(
            Domain::literal("web-release-identity"),
            manifest,
            &["identity"],
        )
        .expect("a manifest holds no number and nests shallowly"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::read_config;
    use crate::test_support::CONFIG;

    /// A project that also requests Japanese, with a registry of two files
    /// and no Store file yet.
    fn project() -> (tempfile::TempDir, ProjectConfig) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let config = CONFIG.replace(r#"["en"]"#, r#"["en", "ja"]"#);
        fs::write(root.join("intlify.config.json"), config).unwrap();
        fs::create_dir_all(root.join(STATE_DIR).join("sources")).unwrap();
        fs::write(root.join(STATE_DIR).join("current.json"), "{}").unwrap();
        fs::write(root.join(STATE_DIR).join("sources/src.app.ts"), "app").unwrap();
        let config = read_config(&root.join("intlify.config.json"), None).unwrap();
        assert_eq!(config.requested_locales, ["en", "ja"]);
        (dir, config)
    }

    fn selection(locale: &str, text: &str) -> Selection {
        Selection {
            intent_id: "id-1".to_owned(),
            revision: "rev-1".to_owned(),
            locale: locale.to_owned(),
            definition_locale: locale.to_owned(),
            definition: digest(text.as_bytes()),
        }
    }

    #[test]
    fn the_same_files_give_the_same_basis() {
        let (_root, config) = project();
        assert_eq!(basis_of(&config, &[]), basis_of(&config, &[]));
    }

    #[test]
    fn the_basis_names_no_place_on_disk() {
        let (_one, here) = project();
        let (_other, there) = project();
        assert_ne!(here.root, there.root);
        assert_eq!(basis_of(&here, &[]), basis_of(&there, &[]));
    }

    #[test]
    fn each_member_the_build_reads_is_in_the_configuration_digest() {
        let (dir, config) = project();
        let pinned = basis_of(&config, &[]).unwrap().configuration;
        let base = CONFIG.replace(r#"["en"]"#, r#"["en", "ja"]"#);
        let edits = [
            (r#""web-app""#, r#""web""#),
            (r#""storefront""#, r#""shop""#),
            (r#""storefront.web""#, r#""storefront.app""#),
            (r#"["en", "ja"]"#, r#"["en", "ja", "ru"]"#),
            (
                r#""defaultRequestedLocale": "en""#,
                r#""defaultRequestedLocale": "ja""#,
            ),
            (
                r#""defaultSourceLocale": "en""#,
                r#""defaultSourceLocale": "ja""#,
            ),
        ];
        for (from, to) in edits {
            assert_eq!(base.matches(from).count(), 1, "{from}");
            let path = dir.path().join("edited.config.json");
            fs::write(&path, base.replace(from, to)).unwrap();
            let edited = read_config(&path, None).unwrap();
            let digest = basis_of(&edited, &[]).unwrap().configuration;
            assert_ne!(digest, pinned, "{from} -> {to}");
        }
    }

    #[test]
    fn a_store_file_that_cannot_be_read_is_named() {
        let (dir, config) = project();
        fs::create_dir_all(dir.path().join(STORE_DIR).join("ja.json")).unwrap();
        let unreadable = basis_of(&config, &[]).unwrap_err();
        assert_eq!(unreadable.path, ".intlify/store/ja.json");
    }

    #[test]
    fn each_part_of_the_basis_names_what_changed() {
        let (dir, config) = project();
        let root = dir.path();
        let pinned = basis_of(&config, &[]).unwrap();
        fs::create_dir_all(root.join(STORE_DIR)).unwrap();
        fs::write(root.join(STORE_DIR).join("ja.json"), "{}").unwrap();
        let after_store = basis_of(&config, &[]).unwrap();
        assert_eq!(after_store.changed_from(&pinned), Some("Store"));
        fs::write(root.join(STATE_DIR).join("sources/src.app.ts"), "changed").unwrap();
        let after_registry = basis_of(&config, &[]).unwrap();
        assert_eq!(
            after_registry.changed_from(&after_store),
            Some("identity registry")
        );
        assert_eq!(after_registry.changed_from(&after_registry), None);
    }

    fn modules(code: &str) -> BTreeMap<String, String> {
        BTreeMap::from([("ja".to_owned(), code.to_owned())])
    }

    #[test]
    fn the_link_identity_follows_each_selected_definition_and_module() {
        let one = link_identity(&[selection("ja", "こんにちは")], &modules("a"));
        assert_eq!(
            one,
            link_identity(&[selection("ja", "こんにちは")], &modules("a"))
        );
        assert_ne!(
            one,
            link_identity(&[selection("ja", "やあ")], &modules("a"))
        );
        assert_ne!(
            one,
            link_identity(&[selection("ja", "こんにちは")], &modules("b"))
        );
        assert!(one.starts_with("sha256:"), "{one}");
    }

    #[test]
    fn a_manifest_orders_its_outputs_and_its_identity_excludes_itself() {
        let (_root, config) = project();
        let basis = basis_of(&config, &[]).unwrap();
        let selections = vec![selection("ja", "こんにちは")];
        let release = Release {
            link: link_identity(&selections, &modules("a")),
            basis,
            selections,
        };
        let output = |file: &str| Output {
            file: file.to_owned(),
            roles: vec!["locale".to_owned()],
            locales: vec!["ja".to_owned()],
            integrity: digest(file.as_bytes()),
        };
        let made = manifest(&config, &release, vec![output("b.js"), output("a.js")]);
        let files: Vec<&str> = made.outputs.iter().map(|o| o.file.as_str()).collect();
        assert_eq!(files, ["a.js", "b.js"]);
        assert_eq!(made.identity, identity_of(&made));
        let mut tampered = made.clone();
        tampered.outputs[0].integrity = digest(b"other");
        assert_ne!(identity_of(&tampered), made.identity);
        let mut renamed = made.clone();
        renamed.identity = "sha256:00".to_owned();
        assert_eq!(identity_of(&renamed), made.identity);
    }

    fn release_of(config: &ProjectConfig) -> Release {
        let basis = basis_of(config, &[]).unwrap();
        let selections = vec![selection("ja", "こんにちは")];
        Release {
            link: link_identity(&selections, &modules("a")),
            basis,
            selections,
        }
    }

    #[test]
    fn a_manifest_lists_each_role_and_locale_of_an_output_once_in_order() {
        let (_root, config) = project();
        let output = Output {
            file: "a.js".to_owned(),
            roles: vec!["unit".to_owned(), "catalog".to_owned(), "unit".to_owned()],
            locales: vec!["ru".to_owned(), "en".to_owned(), "ru".to_owned()],
            integrity: digest(b"a"),
        };
        let made = manifest(&config, &release_of(&config), vec![output]);
        assert_eq!(made.outputs[0].roles, ["catalog", "unit"]);
        assert_eq!(made.outputs[0].locales, ["en", "ru"]);
    }

    #[test]
    fn a_manifest_text_reads_back_as_the_manifest() {
        let (_root, config) = project();
        let output = Output {
            file: "a.js".to_owned(),
            roles: vec!["services".to_owned()],
            locales: Vec::new(),
            integrity: digest(b"a"),
        };
        let made = manifest(&config, &release_of(&config), vec![output]);
        let text = manifest_text(&made);
        assert!(text.ends_with("}\n"), "{text}");
        // An output without locales leaves the member out.
        assert!(!text.contains("\"locales\": []"), "{text}");
        let read: Manifest = serde_json::from_str(&text).unwrap();
        assert_eq!(read, made);
        assert_eq!(identity_of(&read), made.identity);
    }
}
