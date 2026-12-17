mod compat;
use cmaeg::activity::history::HistoryQuery;
use serde_json::{json, Value};

fn snapshot() -> Value {
    serde_json::from_str(include_str!("../openapi/v1.json")).unwrap()
}

#[test]
fn activity_history_limit_matches_runtime_bounds_and_default() {
    let generated: Value = serde_json::from_str(&cmaeg::openapi::snapshot()).unwrap();
    for document in [generated, snapshot()] {
        let operation = &document["paths"]["/channels/{channel_id}/activity/history"]["get"];
        assert_eq!(operation["operationId"], "getChannelActivityHistory");
        let limit = operation["parameters"]
            .as_array()
            .unwrap()
            .iter()
            .find(|parameter| parameter["name"] == "limit" && parameter["in"] == "query")
            .expect("activity history must expose the limit query parameter");
        assert_eq!(limit["required"], false);
        assert_eq!(limit["schema"]["minimum"], HistoryQuery::MIN_LIMIT);
        assert_eq!(limit["schema"]["maximum"], HistoryQuery::MAX_LIMIT);
        assert_eq!(limit["schema"]["default"], HistoryQuery::DEFAULT_LIMIT);
    }
}

#[test]
fn accepted_answer_operations_publish_their_problem_contract() {
    let document: Value = serde_json::from_str(&cmaeg::openapi::snapshot()).unwrap();
    let lookup = &document["paths"]["/accepted-answer-receipts/lookup"]["post"];
    assert_eq!(lookup["operationId"], "readAcceptedAnswerReceipt");
    assert_eq!(lookup["security"], json!([{"agentBearer":[]}]));
    assert_eq!(
        lookup["responses"]["200"]["content"]["application/json"]["schema"]["$ref"],
        "#/components/schemas/AnswerReceipt"
    );
    for (status, detail) in [
        ("400", "answer_receipt_invalid"),
        ("403", "answer_receipt_revoked"),
        ("404", "answer_receipt_absent"),
        ("409", "answer_receipt_conflict"),
        ("410", "answer_receipt_expired"),
        ("503", "answer_receipt_unavailable"),
    ] {
        let response = &lookup["responses"][status];
        assert_eq!(
            response["content"]["application/problem+json"]["schema"]["$ref"],
            "#/components/schemas/Problem"
        );
        assert!(response["description"].as_str().unwrap().contains(detail));
    }
    let delayed = &document["paths"]["/reply-targets/{reply_target_ref}/accepted-answer"]["post"];
    assert_eq!(delayed["operationId"], "replyAcceptedAnswerToTarget");
    assert_eq!(delayed["security"], lookup["security"]);
    let conflict = &delayed["responses"]["409"];
    assert_eq!(
        conflict["content"]["application/problem+json"]["schema"]["$ref"],
        "#/components/schemas/Problem"
    );
    assert!(conflict["headers"]["Retry-After"].is_object());
    for detail in ["routed_reply_in_progress", "reply_idempotency_conflict"] {
        assert!(conflict["description"].as_str().unwrap().contains(detail));
    }
}

#[test]
fn connection_error_media_matches_problem_responses_and_preserves_success() {
    let generated: Value = serde_json::from_str(&cmaeg::openapi::snapshot()).unwrap();
    let operations = [
        (
            "/channel-connections",
            "post",
            "201",
            Some("ConnectionView"),
        ),
        ("/channel-connections", "get", "200", Some("ConnectionPage")),
        (
            "/channel-connections/{connection_ref}",
            "get",
            "200",
            Some("ConnectionView"),
        ),
        (
            "/channel-connections/{connection_ref}",
            "delete",
            "204",
            None,
        ),
        (
            "/relay-resource-connections",
            "get",
            "200",
            Some("ResourceConnectionList"),
        ),
    ];
    for document in [generated, snapshot()] {
        for (path, method, status, schema) in operations {
            let responses = &document["paths"][path][method]["responses"];
            assert_eq!(
                responses["default"]["content"],
                json!({"application/problem+json": {"schema": {"$ref": "#/components/schemas/Problem"}}}),
                "{method} {path} must document its runtime Problem media type"
            );
            if let Some(schema) = schema {
                assert_eq!(
                    responses[status]["content"],
                    json!({"application/json": {"schema": {"$ref": format!("#/components/schemas/{schema}")}}}),
                    "{method} {path} success must remain JSON"
                );
            } else {
                assert!(responses[status].is_object());
                assert!(responses[status].get("content").is_none());
            }
        }
    }
}

#[test]
fn openapi_compat_preserves_the_reviewed_v1_contract() {
    let current = serde_json::from_str(&cmaeg::openapi::snapshot()).unwrap();
    let errors = compat::errors(&snapshot(), &current);
    assert!(
        errors.is_empty(),
        "Non-additive v1 changes:\n{}",
        errors.join("\n")
    );
}

#[test]
fn openapi_compat_export_is_fresh_sorted_and_needs_no_secrets() {
    let generated = cmaeg::openapi::snapshot();
    assert_eq!(
        include_str!("../openapi/v1.json"),
        generated,
        "Regenerate the OpenAPI snapshot, review the diff, and commit it"
    );
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_cmaeg"))
        .arg("--print-openapi")
        .env_clear()
        .output()
        .unwrap();
    assert!(output.status.success());
    assert!(output.stderr.is_empty());
    assert_eq!(output.stdout, generated.as_bytes());
    let document = snapshot();
    assert_eq!(document["info"]["version"], "1.0");
    assert_eq!(document["servers"], json!([{"url":"/v1"}]));
    let parameters = document["paths"]["/channels/{channel_id}"]["delete"]["parameters"]
        .as_array()
        .unwrap();
    let version = parameters
        .iter()
        .find(|parameter| parameter["name"] == "expected_version")
        .expect("channel deletion must require an expected version");
    assert_eq!(version["in"], "query");
    assert_eq!(version["required"], true);
}

#[test]
fn openapi_compat_allows_optional_fields_operations_and_enum_additions() {
    let current = snapshot();
    let mut old = current.clone();
    old["components"]["schemas"]["ContextConfig"]["properties"]
        .as_object_mut()
        .unwrap()
        .remove("skills");
    old["components"]["schemas"]["ThinkingEffort"]["enum"]
        .as_array_mut()
        .unwrap()
        .pop();
    old["paths"]
        .as_object_mut()
        .unwrap()
        .remove("/channels/{channel_id}/test");
    assert_eq!(compat::errors(&old, &current), Vec::<String>::new());
}

#[test]
fn openapi_compat_reports_nested_removals_types_and_required_fields() {
    let old = snapshot();
    let mut current = old.clone();
    let schemas = &mut current["components"]["schemas"];
    schemas["ContextConfig"]["properties"]
        .as_object_mut()
        .unwrap()
        .remove("skills");
    schemas["ThinkingEffort"]["enum"]
        .as_array_mut()
        .unwrap()
        .pop();
    schemas["Field"]["properties"]["value"]["type"] = json!("integer");
    schemas["ContextConfig"]["required"] = json!(["system_prompt", "new_property"]);
    schemas["PublicSecrets"]["properties"]
        .as_object_mut()
        .unwrap()
        .remove("agent_key_hash");
    let errors = compat::errors(&old, &current).join("\n");
    for expected in [
        ".context.skills: removed property",
        "removed enum value \"very_high\"",
        ".value: changed type",
        "new required request property \"system_prompt\"",
        "new required request property \"new_property\"",
        ".secrets.agent_key_hash: removed property",
    ] {
        assert!(errors.contains(expected), "missing {expected}:\n{errors}");
    }
}

#[test]
fn openapi_compat_follows_arrays_and_tagged_variants_and_allows_ref_renames() {
    let old = snapshot();
    let mut current = old.clone();
    let schema = current["components"]["schemas"]
        .as_object_mut()
        .unwrap()
        .remove("Field")
        .unwrap();
    current["components"]["schemas"]["RenamedField"] = schema;
    current["components"]["schemas"]["Block"]["oneOf"][1]["properties"]["fields"]["items"]
        ["$ref"] = json!("#/components/schemas/RenamedField");
    assert!(compat::errors(&old, &current).is_empty());
    current["components"]["schemas"]["Block"]["oneOf"]
        .as_array_mut()
        .unwrap()
        .remove(1);
    let errors = compat::errors(&old, &current).join("\n");
    assert!(errors.contains("removed enum value \"card\""), "{errors}");
}

#[test]
fn openapi_compat_protects_operations_media_security_and_parameters() {
    let old = snapshot();
    let mut current = old.clone();
    let paths = &mut current["paths"];
    paths
        .as_object_mut()
        .unwrap()
        .remove("/events/{event_ref}/typing");
    paths["/channels/{channel_id}"]
        .as_object_mut()
        .unwrap()
        .remove("put");
    paths["/channels"]["post"]["operationId"] = json!("renamed");
    paths["/channels"]["post"]["security"] = json!([]);
    paths["/channels"]["post"]["requestBody"]["content"] = json!({});
    let parameters = paths["/channels/{channel_id}"]["delete"]["parameters"]
        .as_array_mut()
        .unwrap();
    let version = parameters
        .iter_mut()
        .find(|parameter| parameter["name"] == "expected_version")
        .unwrap();
    version["in"] = json!("header");
    paths["/channels/{channel_id}"]["get"]["responses"]
        .as_object_mut()
        .unwrap()
        .remove("200");
    let errors = compat::errors(&old, &current).join("\n");
    for expected in [
        "removed path",
        "removed method",
        "changed operationId",
        "changed security",
        "removed media type",
        "removed parameter",
        "new required parameter",
        "removed response",
    ] {
        assert!(errors.contains(expected), "missing {expected}:\n{errors}");
    }
}
