//! Secret-safe projection of MongoDB explain plan topology.

use mongodb::bson::{Bson, Document};
use serde_json::{Map, Value};

pub mod rules;
use rules::{index_stage, is_index_direction, is_public_label, needs_label_separator, Stage};

// formal: core — Project the fixed document fields and recurse into driver child nodes. | mongodb BSON and serde_json | Dynamic document traversal calls the verified label and direction checks. | index_plan::rules::is_public_label
pub fn sanitize(plan: &Document, target_index: &str, safe_fields: &[&str]) -> Value {
    let mut output = Map::new();
    if let Some(stage) = plan
        .get_str("stage")
        .ok()
        .or_else(|| plan.get_str("nodeType").ok())
    {
        output.insert("stage".into(), Value::String(label(stage)));
    }
    if let Some(node_id) = integer(plan, "planNodeId") {
        output.insert("plan_node_id".into(), node_id.into());
    }
    if let Ok(index_name) = plan.get_str("indexName") {
        output.insert(
            "index_name".into(),
            Value::String(if index_name == target_index {
                target_index.to_owned()
            } else {
                "<redacted>".to_owned()
            }),
        );
    }
    for key in ["keyPattern", "sortPattern"] {
        if let Ok(pattern) = plan.get_document(key) {
            output.insert(
                key.to_snake_case(),
                Value::Object(key_pattern(pattern, safe_fields)),
            );
        }
    }
    if let Ok(direction) = plan.get_str("direction") {
        output.insert("direction".into(), Value::String(label(direction)));
    }
    for key in [
        "inputStage",
        "outerStage",
        "innerStage",
        "queryPlan",
        "winningPlan",
        "child",
    ] {
        if let Ok(child) = plan.get_document(key) {
            output.insert(
                key.to_snake_case(),
                sanitize(child, target_index, safe_fields),
            );
        } else if plan.contains_key(key) {
            output.insert("incomplete".into(), Value::Bool(true));
        }
    }
    for key in ["inputStages", "children"] {
        if let Ok(children) = plan.get_array(key) {
            let mut incomplete = false;
            let values = children
                .iter()
                .filter_map(|child| match child.as_document() {
                    Some(child) => Some(sanitize(child, target_index, safe_fields)),
                    None => {
                        incomplete = true;
                        None
                    }
                })
                .collect();
            output.insert(key.to_snake_case(), Value::Array(values));
            if incomplete {
                output.insert("incomplete".into(), Value::Bool(true));
            }
        } else if plan.contains_key(key) {
            output.insert("incomplete".into(), Value::Bool(true));
        }
    }
    if let Ok(shards) = plan.get_array("shards") {
        let mut incomplete = false;
        let values = shards
            .iter()
            .filter_map(|shard| match shard.as_document() {
                Some(shard) => Some(sanitize(shard, target_index, safe_fields)),
                None => {
                    incomplete = true;
                    None
                }
            })
            .collect();
        output.insert("shards".into(), Value::Array(values));
        if incomplete {
            output.insert("incomplete".into(), Value::Bool(true));
        }
    } else if let Ok(shards) = plan.get_document("shards") {
        let mut incomplete = false;
        let values = shards
            .values()
            .filter_map(|shard| match shard.as_document() {
                Some(shard) => Some(sanitize(shard, target_index, safe_fields)),
                None => {
                    incomplete = true;
                    None
                }
            })
            .collect();
        output.insert("shards".into(), Value::Array(values));
        if incomplete {
            output.insert("incomplete".into(), Value::Bool(true));
        }
    } else if plan.contains_key("shards") {
        output.insert("incomplete".into(), Value::Bool(true));
    }
    if output.is_empty() {
        output.insert("incomplete".into(), Value::Bool(true));
    }
    Value::Object(output)
}

/// A complete permitted topology must reach the expected index in every branch.
/// Unknown stages, missing children and empty shards cannot certify a clean plan.
// formal: core — Classify the observed stage and check its full child topology. | serde_json | Driver JSON objects and arrays determine child traversal. | index_plan::rules::index_stage
pub fn verifies(plan: &Value, expected: &str) -> bool {
    let Some(node) = plan.as_object() else {
        return false;
    };
    if node.get("incomplete") == Some(&Value::Bool(true)) {
        return false;
    }
    match index_stage(node.get("stage").and_then(Value::as_str)) {
        Stage::Index => {
            return node.get("index_name").and_then(Value::as_str) == Some(expected)
                && ![
                    "input_stage",
                    "outer_stage",
                    "inner_stage",
                    "query_plan",
                    "winning_plan",
                    "child",
                    "input_stages",
                    "children",
                    "shards",
                ]
                .iter()
                .any(|key| node.contains_key(*key));
        }
        Stage::Refuse => return false,
        Stage::Children => (),
    }
    let mut children = Vec::new();
    for key in [
        "input_stage",
        "outer_stage",
        "inner_stage",
        "query_plan",
        "winning_plan",
        "child",
    ] {
        if let Some(child) = node.get(key) {
            children.push(child);
        }
    }
    for key in ["input_stages", "children", "shards"] {
        if let Some(value) = node.get(key) {
            let Some(array) = value.as_array() else {
                return false;
            };
            if array.is_empty() {
                return false;
            }
            children.extend(array);
        }
    }
    !children.is_empty() && children.into_iter().all(|child| verifies(child, expected))
}

// formal: core — Emit only the allowlisted fields whose BSON integer gives a valid direction. | mongodb BSON | Iterate the driver document and project Int32 or Int64. | index_plan::rules::is_index_direction
fn key_pattern(pattern: &Document, safe_fields: &[&str]) -> Map<String, Value> {
    pattern
        .iter()
        .filter_map(|(key, value)| {
            if !safe_fields.contains(&key.as_str()) {
                return None;
            }
            let safe_key = key;
            let direction = match value {
                Bson::Int32(value) if is_index_direction(i64::from(*value)) => i64::from(*value),
                Bson::Int64(value) if is_index_direction(*value) => *value,
                _ => return None,
            };
            Some((safe_key.to_owned(), direction.into()))
        })
        .collect()
}

// formal: blocked — Read the exact BSON Int64 or widen Int32 for the given key. | mongodb BSON | Type dispatch and string-key lookup are in the BSON library. | index_plan::public_explain_projection_omits_unreviewed_values
fn integer(document: &Document, key: &str) -> Option<i64> {
    document
        .get_i64(key)
        .ok()
        .or_else(|| document.get_i32(key).ok().map(i64::from))
}

// formal: core — Keep the input text when it satisfies the public label rule. | index_plan::rules::is_public_label
fn label(value: &str) -> String {
    if is_public_label(value.as_bytes()) {
        value.to_owned()
    } else {
        "<redacted>".into()
    }
}

trait SnakeCase {
    fn to_snake_case(&self) -> String;
}

impl SnakeCase for str {
    // formal: core — Prefix every uppercase ASCII letter with underscore and render its lowercase spelling. | iterator collection | The loop collects formatted characters through standard UTF-8 and String APIs. | index_plan::rules::needs_label_separator
    fn to_snake_case(&self) -> String {
        self.chars()
            .map(|character| {
                if needs_label_separator(character) {
                    format!("_{}", character.to_ascii_lowercase())
                } else {
                    character.to_string()
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use mongodb::bson::doc;

    fn sanitize(plan: &mongodb::bson::Document) -> serde_json::Value {
        super::sanitize(
            plan,
            "activity_recorded_at_id_desc",
            &["recorded_at", "_id"],
        )
    }

    #[test]
    fn malformed_array_children_cannot_become_a_verified_leaf() {
        use mongodb::bson::Bson;
        let target = "activity_recorded_at_id_desc";
        let leaf = doc! {"stage":"IXSCAN","indexName":target};
        assert!(super::verifies(&sanitize(&leaf), target));
        for field in ["inputStages", "children"] {
            let mut valid = doc! {"stage":"OR"};
            valid.insert(field, vec![leaf.clone()]);
            assert!(super::verifies(&sanitize(&valid), target));
            for malformed in [
                Bson::Document(doc! {"stage":"COLLSCAN"}),
                Bson::Null,
                Bson::Int32(1),
                Bson::String("private-child-canary".into()),
            ] {
                let mut plan = leaf.clone();
                plan.insert(field, malformed);
                let output = sanitize(&plan);
                assert_eq!(output["incomplete"], true);
                assert!(!super::verifies(&output, target));
                assert!(!output.to_string().contains("private-child-canary"));
            }
        }
    }

    #[test]
    fn explain_projection_omits_shard_identifiers_and_unknown_fields() {
        let plan = doc! {
            "stage":"SHARD_MERGE",
            "connectionString":"mongodb://secret.example",
            "shards": {
                "shard-a": {"winningPlan": {
                    "stage":"IXSCAN",
                    "indexName":"activity_recorded_at_id_desc",
                    "keyPattern":{"recorded_at":-1,"_id":-1,"private":1},
                    "slotBasedPlan":"secret plan text"
                }}
            }
        };
        let output = sanitize(&plan).to_string();
        assert!(output.contains("SHARD_MERGE"));
        assert!(output.contains("activity_recorded_at_id_desc"));
        assert!(!output.contains("shard-a"));
        assert!(!output.contains("secret.example"));
        assert!(!output.contains("secret plan text"));
        assert!(!output.contains("private"));
    }

    #[test]
    fn explain_projection_keeps_array_shard_plans_and_marks_unsupported_shapes() {
        let plan = doc! {
            "stage":"SHARD_MERGE",
            "shards":[
                {"shardName":"shard-a","winningPlan":{
                    "stage":"IXSCAN",
                    "indexName":"activity_recorded_at_id_desc"
                }},
                {"shardName":"shard-b","connectionString":"mongodb://secret.example",
                 "winningPlan":{"stage":"SORT","private":"redact-me"}}
            ],
            "private":"redact-me"
        };
        let output = sanitize(&plan).to_string();
        assert!(output.contains("IXSCAN"));
        assert!(output.contains("SORT"));
        assert!(output.contains("activity_recorded_at_id_desc"));
        assert!(!output.contains("shard-a"));
        assert!(!output.contains("secret.example"));
        assert!(!output.contains("redact-me"));
        assert!(!output.contains("incomplete"));

        let incomplete = sanitize(&doc! {"stage":"SHARD_MERGE","shards":"unknown"});
        assert_eq!(incomplete["incomplete"], true);
    }

    #[test]
    fn unknown_index_names_are_redacted_but_plan_shape_remains() {
        let output = sanitize(&doc! {"stage":"IXSCAN","indexName":"customer-name"});
        assert_eq!(output["stage"], "IXSCAN");
        assert_eq!(output["index_name"], "<redacted>");
    }
}
