use cmaeg_tools::mcp::{describe, envelope, rewrite_refs, ToolSpec};
use serde_json::{json, Value};

#[test]
fn nested_refs_are_rewritten_without_changing_external_refs() {
    let mut document = json!({"items": [
        {"$ref": "#/components/schemas/A"}, {"$ref": "https://example.invalid/schema"},
        {"$ref": 1}, {"nested": {"$ref": "#/components/schemas/B"}}
    ]});
    rewrite_refs(&mut document);
    assert_eq!(document["items"][0]["$ref"], "#/$defs/A");
    assert_eq!(
        document["items"][1]["$ref"],
        "https://example.invalid/schema"
    );
    assert_eq!(document["items"][2]["$ref"], 1);
    assert_eq!(document["items"][3]["nested"]["$ref"], "#/$defs/B");
}

#[test]
fn description_copies_definitions_and_each_hint_independently() {
    let tool = ToolSpec {
        name: "example",
        description: "Synthetic tool",
        schema: "A",
        read_only: true,
        destructive: true,
        idempotent: false,
        open_world: false,
    };
    let definitions = json!({"A": {"type": "object"}});
    let result = describe(&tool, &definitions);
    assert_eq!(result["inputSchema"]["$defs"], definitions);
    assert_eq!(
        result["annotations"],
        json!({"readOnlyHint":true,"destructiveHint":true,
        "idempotentHint":false,"openWorldHint":false})
    );
    assert_eq!(definitions, json!({"A": {"type": "object"}}));
}

#[test]
fn envelope_text_is_the_same_value_as_structured_content() {
    for value in [Value::Null, json!({"text":"hello 😀"}), json!([1, false])] {
        let result = envelope(value.clone());
        assert_eq!(result["structuredContent"], value);
        assert_eq!(
            serde_json::from_str::<Value>(result["content"][0]["text"].as_str().unwrap()).unwrap(),
            value
        );
        assert_eq!(result["isError"], false);
    }
}
