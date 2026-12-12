// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! How command results and errors spell the contract identities they name:
//! sources, scopes, selectors, reference artifacts, delivery units and artifact
//! paths, and the slash-separated label of a portable path.
//!
//! Every report spells an identity the same way, so each spelling lives here
//! once.

use intlify_contract::{
    ArtifactNamespace, CatalogScopeId, DeliveryUnitId, MessageSelector, PortablePathSegment,
    PortableRelativePath, ReferenceArtifactIdentity, ReferenceArtifactSegment,
    SourceDocumentIdentity,
};
use intlify_export::ExportArtifactPath;
use intlify_linker::ResolvedCatalogScopeId;
use serde_json::{json, Value};

/// A source document: its namespace and its path segments.
pub(super) fn source_value(source: &SourceDocumentIdentity) -> Value {
    json!({
        "namespace": namespace_value(source.namespace()),
        "path": source.path().segments().iter().map(PortablePathSegment::as_str).collect::<Vec<_>>(),
    })
}

/// A reference artifact: its namespace and its logical segments.
pub(super) fn reference_artifact_value(identity: &ReferenceArtifactIdentity) -> Value {
    json!({
        "namespace": namespace_value(identity.namespace()),
        "segments": identity.segments().iter().map(ReferenceArtifactSegment::as_str).collect::<Vec<_>>(),
    })
}

/// A message selector, tagged by its kind.
pub(super) fn selector_value(selector: &MessageSelector) -> Value {
    match selector {
        MessageSelector::Exact(key) => json!({ "kind": "exact", "key": key.as_str() }),
        MessageSelector::Prefix(prefix) => {
            json!({ "kind": "prefix", "prefix": prefix.as_str() })
        }
        MessageSelector::Pattern(pattern) => {
            json!({ "kind": "pattern", "pattern": pattern.as_str() })
        }
        MessageSelector::AllInScope => json!({ "kind": "all-in-scope" }),
        MessageSelector::UnboundedDynamic => json!({ "kind": "unbounded-dynamic" }),
    }
}

/// A resolved catalog scope, spelled as the catalog scope it names.
pub(super) fn resolved_scope_value(scope: &ResolvedCatalogScopeId) -> Value {
    scope_value(scope.as_catalog_scope())
}

/// A catalog scope: its namespace and its name.
pub(super) fn scope_value(scope: &CatalogScopeId) -> Value {
    json!({
        "namespace": namespace_value(scope.namespace()),
        "name": scope.name().as_str(),
    })
}

/// An artifact namespace, as an object that names its kind.
pub(super) fn namespace_value(namespace: ArtifactNamespace) -> Value {
    json!({ "kind": namespace.as_str() })
}

/// A delivery unit, as the array of its segments.
pub(super) fn delivery_unit_value(delivery_unit: &DeliveryUnitId) -> Value {
    Value::Array(
        delivery_unit
            .segments()
            .iter()
            .map(|segment| Value::String(segment.as_str().to_owned()))
            .collect(),
    )
}

/// An exported artifact's logical path, as the array of its segments.
pub(super) fn artifact_path_value(path: &ExportArtifactPath) -> Value {
    Value::Array(
        path.segments()
            .iter()
            .map(|segment| Value::String(segment.as_str().to_owned()))
            .collect(),
    )
}

/// A portable path's segments joined with `/`.
pub(super) fn portable_path_label(path: &PortableRelativePath) -> String {
    path.segments()
        .iter()
        .map(PortablePathSegment::as_str)
        .collect::<Vec<_>>()
        .join("/")
}

/// A source document's path segments joined with `/`.
pub(super) fn source_path_label(source: &SourceDocumentIdentity) -> String {
    portable_path_label(source.path())
}

#[cfg(test)]
mod tests {
    use intlify_contract::{
        ArtifactNamespace, CatalogKey, CatalogKeyDomain, CatalogKeyPattern, CatalogKeyPrefix,
        CatalogScopeId, CatalogScopeName, DeliveryUnitId, DeliveryUnitSegment, MessageSelector,
        PortablePathSegment, PortableRelativePath, ReferenceArtifactIdentity,
        ReferenceArtifactSegment, SourceDocumentIdentity,
    };
    use intlify_export::ExportArtifactPath;
    use serde_json::Value;

    use super::*;

    fn spelled(value: &Value) -> String {
        serde_json::to_string(value).unwrap()
    }

    fn source(segments: &[&str]) -> SourceDocumentIdentity {
        let segments = segments
            .iter()
            .map(|segment| PortablePathSegment::try_new(*segment).unwrap())
            .collect();
        SourceDocumentIdentity::new(
            ArtifactNamespace::Project,
            PortableRelativePath::try_new(segments).unwrap(),
        )
    }

    #[test]
    fn a_source_names_its_namespace_then_its_path() {
        assert_eq!(
            spelled(&source_value(&source(&["locales", "en.json"]))),
            r#"{"namespace":{"kind":"project"},"path":["locales","en.json"]}"#
        );
    }

    #[test]
    fn a_source_label_joins_its_path_with_slashes() {
        assert_eq!(
            source_path_label(&source(&["locales", "en.json"])),
            "locales/en.json"
        );
        assert_eq!(source_path_label(&source(&["en.json"])), "en.json");
    }

    #[test]
    fn a_reference_artifact_names_its_namespace_then_its_segments() {
        let identity = ReferenceArtifactIdentity::try_new(
            ArtifactNamespace::Project,
            vec![
                ReferenceArtifactSegment::try_new("src").unwrap(),
                ReferenceArtifactSegment::try_new("app.ts").unwrap(),
            ],
        )
        .unwrap();
        assert_eq!(
            spelled(&reference_artifact_value(&identity)),
            r#"{"namespace":{"kind":"project"},"segments":["src","app.ts"]}"#
        );
    }

    #[test]
    fn each_selector_is_tagged_by_its_kind() {
        let domain = CatalogKeyDomain::JsonPointer;
        let cases = [
            (
                MessageSelector::Exact(CatalogKey::try_new(domain, "/checkout/title").unwrap()),
                r#"{"kind":"exact","key":"/checkout/title"}"#,
            ),
            (
                MessageSelector::Prefix(CatalogKeyPrefix::try_new(domain, "/checkout").unwrap()),
                r#"{"kind":"prefix","prefix":"/checkout"}"#,
            ),
            (
                MessageSelector::Pattern(
                    CatalogKeyPattern::try_new(domain, "/checkout/*").unwrap(),
                ),
                r#"{"kind":"pattern","pattern":"/checkout/*"}"#,
            ),
            (MessageSelector::AllInScope, r#"{"kind":"all-in-scope"}"#),
            (
                MessageSelector::UnboundedDynamic,
                r#"{"kind":"unbounded-dynamic"}"#,
            ),
        ];
        for (selector, expected) in cases {
            assert_eq!(spelled(&selector_value(&selector)), expected);
        }
    }

    #[test]
    fn a_scope_names_its_namespace_then_its_name() {
        let scope = CatalogScopeId::new(
            ArtifactNamespace::Project,
            CatalogScopeName::try_new("checkout").unwrap(),
        );
        assert_eq!(
            spelled(&scope_value(&scope)),
            r#"{"namespace":{"kind":"project"},"name":"checkout"}"#
        );
    }

    #[test]
    fn delivery_units_and_artifact_paths_are_arrays_of_segments() {
        let unit = DeliveryUnitId::try_new(vec![
            DeliveryUnitSegment::try_new("routes").unwrap(),
            DeliveryUnitSegment::try_new("checkout").unwrap(),
        ])
        .unwrap();
        assert_eq!(
            spelled(&delivery_unit_value(&unit)),
            r#"["routes","checkout"]"#
        );

        let path = ExportArtifactPath::try_new(["messages", "en.mjs"]).unwrap();
        assert_eq!(
            spelled(&artifact_path_value(&path)),
            r#"["messages","en.mjs"]"#
        );
    }
}
