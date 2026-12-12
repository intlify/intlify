// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Draft 7 generation and stable formatting for the JSON Schema files that
//! several crates commit beside their representations.
//!
//! A generated schema is representation data and admits nothing on its own.
//! This module reads and writes no file: each crate's generator decides where
//! its committed schema lives and how a check compares it.

use schemars::{generate::SchemaSettings, JsonSchema};
use serde_json::Value;

/// One committed schema: its generator and where it lives in its crate.
pub struct CommittedSchema {
    /// The path of the committed artifact, relative to the crate root.
    pub path: &'static str,
    /// Generate the schema the committed artifact must equal.
    pub generate: fn() -> Result<Value, serde_json::Error>,
}

/// Generate one model's Draft 7 schema without the generator-only root `$id`.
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

/// Produce stable bytes for a committed schema.
///
/// Members are sorted by unsigned UTF-8 bytes so regeneration is deterministic.
/// Freshness is checked by comparing decoded values rather than bytes, because
/// the repository formatter also owns the committed file's layout and the two
/// must not fight over it.
pub fn format_schema(mut value: Value) -> Result<String, serde_json::Error> {
    sort_object_members(&mut value);
    let mut output = serde_json::to_string_pretty(&value)?;
    output.push('\n');
    Ok(output)
}

/// Sort the members of every object in `value` by unsigned UTF-8 bytes.
pub fn sort_object_members(value: &mut Value) {
    match value {
        Value::Object(object) => {
            for member in object.values_mut() {
                sort_object_members(member);
            }
            let mut members = std::mem::take(object).into_iter().collect::<Vec<_>>();
            members.sort_by(|(left, _), (right, _)| left.as_bytes().cmp(right.as_bytes()));
            object.extend(members);
        }
        Value::Array(values) => {
            for member in values {
                sort_object_members(member);
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
    }
}

#[cfg(test)]
mod tests {
    use serde::Serialize;
    use serde_json::json;

    use super::*;

    #[derive(Serialize, JsonSchema)]
    #[allow(dead_code, reason = "only its schema is generated")]
    struct Sample {
        name: String,
    }

    #[test]
    fn draft7_schema_names_draft_7_and_drops_the_generator_id() {
        let schema = draft7_schema::<Sample>().unwrap();
        assert_eq!(schema["$schema"], "http://json-schema.org/draft-07/schema#");
        assert!(schema.get("$id").is_none());
        assert_eq!(schema["title"], "Sample");
        assert_eq!(schema["properties"]["name"]["type"], "string");
    }

    #[test]
    fn sorting_orders_members_by_bytes_at_every_depth() {
        let mut value = json!({"b": [{"z": 1, "a": 2}], "a": {"y": 1, "B": 2}});
        sort_object_members(&mut value);
        assert_eq!(
            serde_json::to_string(&value).unwrap(),
            r#"{"a":{"B":2,"y":1},"b":[{"a":2,"z":1}]}"#
        );
    }

    #[test]
    fn a_formatted_schema_is_sorted_pretty_and_ends_with_one_newline() {
        let text = format_schema(json!({"b": 1, "a": [true]})).unwrap();
        assert_eq!(text, "{\n  \"a\": [\n    true\n  ],\n  \"b\": 1\n}\n");
    }
}
