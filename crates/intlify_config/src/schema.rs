// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Filesystem-free Draft 7 generation and deterministic artifact formatting.
//!
//! Owners normalize their own field semantics before formatting. This module
//! never removes nullable fields or adds product-specific schema defaults.

use schemars::{generate::SchemaSettings, JsonSchema};
use serde_json::Value;

/// Generate the complete configuration-version-0 structural schema.
///
/// Uses 015's authoring model and 017's formal reference encodings. This helper
/// exposes schema data, not a partial Profile or a resolver construction API.
pub fn project_profile_config_schema() -> Result<Value, serde_json::Error> {
    draft7_schema::<
        crate::model::IntlifyConfig<
            crate::references::PolicyReference,
            crate::references::TargetProfileReference,
        >,
    >()
}

/// Generate the closed Intent Surface-Class Vocabulary Artifact schema that
/// design 017 asks the adopting implementation to materialize.
///
/// This helper exposes schema data, not the artifact's reader or admission.
pub fn intent_surface_class_vocabulary_schema() -> Result<Value, serde_json::Error> {
    draft7_schema::<crate::artifacts::vocabulary::IntentSurfaceClassVocabularyArtifact>()
}

/// Workspace-only schema data for the adopted minimum measurement Run Plan.
/// Does not expose plan issuance, a partial resolver, or measurement samples.
#[cfg(feature = "benchmark")]
pub fn measurement_run_plan_schema() -> Result<Value, serde_json::Error> {
    crate::benchmark::run_plan_schema()
}

/// Complete input representation of the adopted minimum Measurement Case ID.
#[cfg(feature = "benchmark")]
pub fn measurement_case_identity_schema() -> Result<Value, serde_json::Error> {
    crate::benchmark::measurement_case_schema()
}

/// Closed initial-015 Evidence Set representation; not a record constructor.
#[cfg(feature = "benchmark")]
pub fn measurement_evidence_set_schema() -> Result<Value, serde_json::Error> {
    crate::benchmark::evidence_schema()
}

/// Closed initial-015 Run Evaluation representation, including negative cases.
#[cfg(feature = "benchmark")]
pub fn measurement_run_evaluation_schema() -> Result<Value, serde_json::Error> {
    crate::benchmark::evaluation_schema()
}

/// Closed initial-015 observational report representation; no numeric policy.
#[cfg(feature = "benchmark")]
pub fn measurement_structured_report_schema() -> Result<Value, serde_json::Error> {
    crate::benchmark::report_schema()
}

/// Generate an owner model's Draft 7 schema without generator-only root `$id`.
pub fn draft7_schema<T: JsonSchema>() -> Result<Value, serde_json::Error> {
    let root = SchemaSettings::draft07()
        .into_generator()
        .into_root_schema_for::<T>();
    let mut value = serde_json::to_value(root)?;
    if let Some(object) = value.as_object_mut() {
        object.remove("$id");
    }
    Ok(value)
}

/// Each member path of `value` under `start`, and where it first occurs: the
/// holding object's pointer and the member's name. The positions of an array
/// whose items all have the same member paths fold into `*`; an array whose
/// items differ, such as an inventory with an entry of its own kind at each
/// position, keeps every position apart.
#[cfg(all(test, feature = "benchmark"))]
pub(crate) fn member_paths(
    value: &Value,
    start: &str,
) -> std::collections::BTreeMap<String, (String, String)> {
    let mut paths = std::collections::BTreeMap::new();
    let mut pending = vec![(start.to_owned(), start.to_owned())];
    while let Some((pointer, folded)) = pending.pop() {
        match value.pointer(&pointer) {
            Some(Value::Object(members)) => {
                for name in members.keys() {
                    let step = name.replace('~', "~0").replace('/', "~1");
                    let path = format!("{folded}/{step}");
                    paths
                        .entry(path.clone())
                        .or_insert_with(|| (pointer.clone(), name.clone()));
                    pending.push((format!("{pointer}/{step}"), path));
                }
            }
            Some(Value::Array(items)) => {
                let shapes = items
                    .iter()
                    .map(|item| member_paths(item, "").into_keys().collect::<Vec<_>>())
                    .collect::<Vec<_>>();
                let alike = shapes.windows(2).all(|pair| pair[0] == pair[1]);
                pending.extend((0..items.len()).map(|index| {
                    let step = if alike {
                        "*".to_owned()
                    } else {
                        index.to_string()
                    };
                    (format!("{pointer}/{index}"), format!("{folded}/{step}"))
                }));
            }
            _ => {}
        }
    }
    paths
}

/// The member paths of `record` under `start` whose omission `schema` and
/// `decodes` judge differently. Each path is left out once, where it first
/// occurs.
#[cfg(all(
    test,
    feature = "benchmark",
    any(target_os = "linux", target_os = "macos")
))]
pub(crate) fn omission_disagreements(
    record: &Value,
    start: &str,
    schema: &jsonschema::Validator,
    decodes: impl Fn(Value) -> bool,
) -> Vec<String> {
    member_paths(record, start)
        .into_iter()
        .filter(|(_, (pointer, name))| {
            let mut left_out = record.clone();
            if let Some(Value::Object(parent)) = left_out.pointer_mut(pointer) {
                parent.remove(name);
            }
            schema.is_valid(&left_out) != decodes(left_out)
        })
        .map(|(path, _)| path)
        .collect()
}

/// Sort object members by unsigned UTF-8 bytes and produce stable JSON bytes.
///
/// Array order and all field semantics are retained. String arrays use the
/// repository formatter's compact style when they fit its 100-column width,
/// and output has one final newline.
pub fn format_schema(mut value: Value) -> Result<String, serde_json::Error> {
    sort_object_members(&mut value);
    let output = serde_json::to_string_pretty(&value)?;
    let mut output = compact_string_arrays(&output);
    output.push('\n');
    Ok(output)
}

fn sort_object_members(value: &mut Value) {
    match value {
        Value::Object(object) => {
            for value in object.values_mut() {
                sort_object_members(value);
            }
            let mut members = std::mem::take(object).into_iter().collect::<Vec<_>>();
            members.sort_by(|(left, _), (right, _)| left.as_bytes().cmp(right.as_bytes()));
            object.extend(members);
        }
        Value::Array(values) => {
            for value in values {
                sort_object_members(value);
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
    }
}

fn compact_string_arrays(output: &str) -> String {
    let lines = output.lines().collect::<Vec<_>>();
    let mut compacted = Vec::with_capacity(lines.len());
    let mut index = 0;

    while let Some(line) = lines.get(index) {
        let trimmed = line.trim_start();
        if trimmed.starts_with('"') && trimmed.ends_with(": [") {
            if let Some((next_index, compacted_line)) = compact_string_array_lines(&lines, index) {
                compacted.push(compacted_line);
                index = next_index;
                continue;
            }
        }

        compacted.push((*line).to_owned());
        index += 1;
    }

    compacted.join("\n")
}

fn compact_string_array_lines(lines: &[&str], start: usize) -> Option<(usize, String)> {
    let line = lines[start];
    let trimmed = line.trim_start();
    let indent = &line[..line.len() - trimmed.len()];
    let property = trimmed.strip_suffix(" [")?;
    let mut values = Vec::new();
    let mut cursor = start + 1;

    while let Some(line) = lines.get(cursor) {
        let trimmed = line.trim();
        let trailing_comma = trimmed.ends_with(',');
        let value = trimmed.strip_suffix(',').unwrap_or(trimmed);

        if value == "]" {
            if values.is_empty() {
                return None;
            }
            let joined = values
                .iter()
                .map(|value| {
                    serde_json::to_string(value).expect("string enum value is serializable")
                })
                .collect::<Vec<_>>()
                .join(", ");
            let comma = if trailing_comma { "," } else { "" };
            let compacted = format!("{indent}{property} [{joined}]{comma}");
            // Keep serde's multiline representation for long required/enum
            // lists, so regeneration and the repository formatter agree.
            return (compacted.chars().count() <= 100).then_some((cursor + 1, compacted));
        }

        match serde_json::from_str::<String>(value) {
            Ok(value) => values.push(value),
            Err(_) => return None,
        }
        cursor += 1;
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[derive(JsonSchema)]
    #[allow(dead_code)]
    struct Fixture {
        nullable: Option<String>,
        count: u32,
    }

    #[test]
    fn draft7_generation_does_not_change_nullable_fields() {
        let schema = draft7_schema::<Fixture>().unwrap();
        assert_eq!(schema["$schema"], "http://json-schema.org/draft-07/schema#");
        assert!(schema.get("$id").is_none());
        assert_eq!(
            schema["properties"]["nullable"]["type"],
            json!(["string", "null"])
        );
    }

    /// The positions of an array fold together only when its items have the
    /// same member paths, so each position of an inventory whose entries are
    /// of different kinds is tried apart.
    #[cfg(feature = "benchmark")]
    #[test]
    fn only_the_positions_of_items_alike_are_folded() {
        let paths = |value: &Value| member_paths(value, "").into_keys().collect::<Vec<_>>();
        assert_eq!(
            paths(&json!({"list": [{"a": 1}, {"a": 2}]})),
            ["/list", "/list/*/a"]
        );
        assert_eq!(
            paths(&json!({"fields": [{"value": {"commit": null}}, {"value": {"identity": "x"}}]})),
            [
                "/fields",
                "/fields/0/value",
                "/fields/0/value/commit",
                "/fields/1/value",
                "/fields/1/value/identity"
            ]
        );
    }

    #[test]
    fn formatting_is_deterministic_and_semantics_preserving() {
        let first: Value = serde_json::from_str(
            r#"{"z":{"β":null,"A":false},"a":[{"z":2,"a":1}],"type":["string","null"]}"#,
        )
        .unwrap();
        let second: Value = serde_json::from_str(
            r#"{"type":["string","null"],"a":[{"a":1,"z":2}],"z":{"A":false,"β":null}}"#,
        )
        .unwrap();
        let output = format_schema(first.clone()).unwrap();
        assert_eq!(output, format_schema(second).unwrap());
        assert_eq!(serde_json::from_str::<Value>(&output).unwrap(), first);
        assert!(output.ends_with('\n'));
        assert!(!output.ends_with("\n\n"));
        assert!(output.contains(r#""type": ["string", "null"]"#));
    }

    #[test]
    fn arrays_keep_order_escaping_and_non_string_elements() {
        let value = json!({"enum": ["z", "a", "a\"b", "a\\b", "\n"], "items": [1, null, true]});
        let output = format_schema(value.clone()).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&output).unwrap(), value);
        assert_eq!(
            output,
            format_schema(serde_json::from_str(&output).unwrap()).unwrap()
        );
    }

    #[test]
    fn long_string_arrays_keep_the_multiline_form_without_changing_values() {
        let value = json!({"required": ["a".repeat(60), "b".repeat(60)]});
        let output = format_schema(value.clone()).unwrap();
        assert!(output.contains("\"required\": [\n"));
        assert_eq!(serde_json::from_str::<Value>(&output).unwrap(), value);
        assert_eq!(
            output,
            format_schema(serde_json::from_str(&output).unwrap()).unwrap()
        );
    }
}
