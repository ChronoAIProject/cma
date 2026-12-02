use std::collections::{BTreeSet, HashSet};

use super::super::contract_operations::{declared_openapi, exported_openapi, operations};
use super::identity::operation_id;
use super::*;

#[test]
fn usage_and_agent_pagination_document_runtime_limits_and_problem_responses() {
    let document = serde_json::to_value(document()).unwrap();
    for (path, default, query_names) in [
        (
            "/api/v1/agents",
            200,
            vec![
                "organization",
                "sandbox",
                "workspace",
                "status",
                "cursor",
                "limit",
            ],
        ),
        (
            "/api/v1/usage/sandboxes",
            50,
            vec!["owner", "cursor", "limit"],
        ),
        (
            "/api/v1/admin/usage/sandboxes",
            50,
            vec!["owner", "cursor", "limit"],
        ),
        (
            "/api/v1/usage/sandboxes/{id}/events",
            50,
            vec!["owner", "cursor", "limit"],
        ),
    ] {
        let operation = operation(&document, "get", path);
        let parameters = operation["parameters"].as_array().unwrap();
        let mut expected: BTreeSet<_> = query_names
            .into_iter()
            .map(|name| (name, "query", false))
            .collect();
        if path.contains("{id}") {
            expected.insert(("id", "path", true));
        }
        assert_eq!(parameters.len(), expected.len(), "{path}");
        assert_eq!(
            parameters
                .iter()
                .map(|param| (
                    param["name"].as_str().unwrap(),
                    param["in"].as_str().unwrap(),
                    param["required"].as_bool().unwrap(),
                ))
                .collect::<BTreeSet<_>>(),
            expected,
            "{path}"
        );
        let schema = &parameters
            .iter()
            .find(|param| param["name"] == "limit")
            .unwrap()["schema"];
        assert_eq!(schema["minimum"].as_f64(), Some(1.0), "{path}");
        assert_eq!(schema["maximum"].as_f64(), Some(200.0), "{path}");
        assert_eq!(schema["default"], default, "{path}");
        assert_eq!(
            operation["responses"]["400"]["content"]["application/problem+json"]["schema"]["$ref"],
            "#/components/schemas/ProblemDocument",
            "{path}"
        );
    }
    let summary = operation(&document, "get", "/api/v1/admin/usage");
    assert!(summary["parameters"]
        .as_array()
        .unwrap()
        .iter()
        .all(|param| param["in"] == "query"));
    assert_eq!(
        summary["responses"]["400"]["content"]["application/problem+json"]["schema"]["$ref"],
        "#/components/schemas/ProblemDocument"
    );
}

#[test]
fn receipt_routes_document_retryable_problem_responses() {
    let document = serde_json::to_value(document()).unwrap();
    for path in [
        "/api/v1/usage/metrics/receipts/sandboxes/{sandbox}",
        "/api/v1/admin/usage/metrics/receipts/sandboxes/{sandbox}",
    ] {
        let responses = &operation(&document, "get", path)["responses"];
        for status in ["429", "503"] {
            assert_eq!(
                responses[status]["headers"]["Retry-After"]["schema"]["type"],
                "integer"
            );
            assert_eq!(
                responses[status]["content"]["application/problem+json"]["schema"]["$ref"],
                "#/components/schemas/ProblemDocument"
            );
        }
    }
}

#[test]
fn event_worker_list_documents_optional_query_parameters() {
    let document = serde_json::to_value(document()).expect("OpenAPI serializes");
    let parameters = operation(&document, "get", "/api/v1/event-worker-profiles")["parameters"]
        .as_array()
        .expect("list parameters");
    assert_eq!(parameters.len(), 2);
    assert_eq!(
        parameters
            .iter()
            .map(|param| (
                param["name"].as_str().unwrap(),
                param["in"].as_str().unwrap(),
                param["required"].as_bool().unwrap(),
            ))
            .collect::<BTreeSet<_>>(),
        BTreeSet::from([("after", "query", false), ("limit", "query", false)])
    );
    let limit = parameters
        .iter()
        .find(|param| param["name"] == "limit")
        .unwrap();
    assert_eq!(limit["schema"]["minimum"].as_f64(), Some(1.0));
    assert_eq!(limit["schema"]["maximum"].as_f64(), Some(200.0));
    assert_eq!(limit["schema"]["default"], 50);
}

#[test]
fn event_worker_retire_documents_required_revision_query_and_id_path() {
    let document = serde_json::to_value(document()).expect("OpenAPI serializes");
    let parameters = operation(&document, "delete", "/api/v1/event-worker-profiles/{id}")
        ["parameters"]
        .as_array()
        .expect("retire parameters");
    assert_eq!(parameters.len(), 2);
    assert_eq!(
        parameters
            .iter()
            .map(|param| (
                param["name"].as_str().unwrap(),
                param["in"].as_str().unwrap(),
                param["required"].as_bool().unwrap(),
            ))
            .collect::<BTreeSet<_>>(),
        BTreeSet::from([("expected_revision", "query", true), ("id", "path", true)])
    );
}

#[test]
fn every_exported_operation_appears_in_the_rest_documentation_inventory() {
    // The loader requires an authored documentation row for every OpenAPI declaration.
    let document = serde_json::to_value(document()).expect("OpenAPI serializes");
    assert_eq!(exported_openapi(&document), declared_openapi(operations()));
}

#[test]
fn detects_an_exported_operation_without_a_declaration() {
    let mut document = serde_json::to_value(document()).unwrap();
    document["paths"]["/example"] = serde_json::json!({"options": {}});
    let declared = declared_openapi(operations());
    let exported = exported_openapi(&document);
    assert_eq!(
        exported
            .difference(&declared)
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["OPTIONS /example"]
    );
}

fn assert_authenticated_inventory_subset(
    document: &serde_json::Value,
    in_scope: impl Fn(&str) -> bool,
) {
    let scoped = |key: &String| in_scope(key.split_once(' ').unwrap().1);
    let documented: BTreeSet<_> = exported_openapi(document)
        .into_iter()
        .filter(scoped)
        .collect();
    let declared: BTreeSet<_> = declared_openapi(operations())
        .into_iter()
        .filter(scoped)
        .collect();
    assert!(!documented.is_empty());
    assert_eq!(documented, declared);

    let mut operation_ids = HashSet::new();
    for key in documented {
        let (method, path) = key.split_once(' ').unwrap();
        let entry = operation(document, &method.to_ascii_lowercase(), path);
        assert!(operation_ids.insert(entry["operationId"].as_str().expect("operation ID")));
        assert_eq!(
            entry["security"],
            serde_json::json!([{"bearerAuth": []}, {"sessionCookie": []}]),
            "{key}"
        );
    }
}

#[test]
fn every_profile_and_marketplace_route_is_documented_and_authenticated() {
    let document = document();
    assert_authenticated_inventory_subset(&serde_json::to_value(&document).unwrap(), |path| {
        [
            "/api/v1/agent-profiles",
            "/api/v1/workspace-profiles",
            "/api/v1/sandbox-profiles",
            "/api/v1/marketplace",
        ]
        .iter()
        .any(|prefix| path.starts_with(prefix))
    });
    for path in [
        "/api/v1/agent-profiles",
        "/api/v1/workspace-profiles/{id}/revisions/{revision}",
        "/api/v1/sandbox-profiles/{id}/visibility",
        "/api/v1/marketplace/{kind}/{id}/fork",
    ] {
        assert!(document.paths.paths.contains_key(path), "missing {path}");
    }
    assert_eq!(
        operation_id("post", "/api/v1/marketplace/{kind}/{id}/fork"),
        "post_api_v1_marketplace_by_kind_by_id_fork"
    );
}

#[test]
fn profile_authoring_documents_read_only_queries_and_exact_response_shapes() {
    let document = serde_json::to_value(document()).expect("OpenAPI serializes");
    for (method, suffix, schema, statuses) in [
        (
            "get",
            "bounds",
            "ProfileCapacityBoundsView",
            vec!["401", "403"],
        ),
        (
            "get",
            "services",
            "AuthoringServiceView",
            vec!["401", "403", "503"],
        ),
        (
            "get",
            "skills",
            "AuthoringSkillPage",
            vec!["400", "401", "403", "503"],
        ),
        (
            "post",
            "repositories/resolve",
            "RepositoryResolutionView",
            vec!["400", "401", "403", "404", "413", "415", "422", "503"],
        ),
    ] {
        let path = format!("/api/v1/profile-authoring/{suffix}");
        let operation = operation(&document, method, &path);
        assert_eq!(operation["security"].as_array().unwrap().len(), 2);
        let success = &operation["responses"]["200"]["content"]["application/json"]["schema"];
        let success = if suffix == "services" {
            &success["items"]
        } else {
            success
        };
        assert_eq!(success["$ref"], format!("#/components/schemas/{schema}"));
        for status in statuses {
            assert_eq!(
                operation["responses"][status]["content"]["application/problem+json"]["schema"]
                    ["$ref"],
                "#/components/schemas/ProblemDocument"
            );
            assert!(!operation["responses"][status]["description"]
                .as_str()
                .unwrap()
                .is_empty());
        }
        assert!(!operation["parameters"]
            .as_array()
            .is_some_and(|parameters| parameters
                .iter()
                .any(|parameter| parameter["name"] == "Idempotency-Key")));
    }
    let skills = operation(&document, "get", "/api/v1/profile-authoring/skills");
    let parameters = skills["parameters"].as_array().unwrap();
    assert_eq!(parameters.len(), 3);
    let limit = parameters
        .iter()
        .find(|parameter| parameter["name"] == "limit")
        .unwrap();
    assert_eq!(limit["schema"]["default"], 20);
    assert_eq!(limit["schema"]["minimum"], 1);
    assert_eq!(limit["schema"]["maximum"], 50);
    for (schema, optional) in [
        ("AuthoringServiceView", "description"),
        ("AuthoringSkillView", "description"),
        ("AuthoringSkillPage", "next"),
        ("RepositoryResolutionView", "reference"),
    ] {
        let schema = &document["components"]["schemas"][schema];
        assert!(!schema["required"]
            .as_array()
            .unwrap()
            .iter()
            .any(|field| field == optional));
        assert_eq!(schema["properties"][optional]["type"], "string");
    }
}

#[test]
fn every_owner_hierarchy_route_is_documented_and_authenticated() {
    let document = document();
    let hierarchy_paths = [
        "/api/v1/sandboxes",
        "/api/v1/sandboxes/{id}",
        "/api/v1/sandboxes/{id}/pause",
        "/api/v1/sandboxes/{id}/revive",
        "/api/v1/sandboxes/{id}/always-on",
        "/api/v1/sandboxes/{id}/events",
        "/api/v1/sandboxes/{id}/workspaces",
        "/api/v1/workspaces/{id}",
        "/api/v1/workspaces/{id}/worktrees",
        "/api/v1/worktrees/{id}",
    ];
    let paths: Vec<_> = hierarchy_paths
        .iter()
        .map(|path| {
            document
                .paths
                .paths
                .get(*path)
                .unwrap_or_else(|| panic!("missing hierarchy path {path}"))
        })
        .collect();
    let mut operations = Vec::new();
    for item in paths {
        operations.extend(
            [item.get.as_ref(), item.post.as_ref(), item.delete.as_ref()]
                .into_iter()
                .flatten(),
        );
    }
    assert_eq!(operations.len(), 14);
    assert!(operations
        .iter()
        .all(|operation| operation.security.as_ref().map(Vec::len) == Some(2)));

    let document = serde_json::to_value(document).expect("OpenAPI serializes");
    for (path, operation_id, conflict) in [
        (
            "/api/v1/sandboxes/{id}/pause",
            "post_api_v1_sandboxes_by_id_pause",
            "sandbox_not_active",
        ),
        (
            "/api/v1/sandboxes/{id}/revive",
            "post_api_v1_sandboxes_by_id_revive",
            "sandbox_not_paused",
        ),
    ] {
        let operation = operation(&document, "post", path);
        assert_eq!(operation["operationId"], operation_id);
        assert!(operation.get("requestBody").is_none());
        assert!(operation["parameters"]
            .as_array()
            .is_some_and(|parameters| {
                parameters.iter().any(|parameter| {
                    parameter["name"] == "Idempotency-Key"
                        && parameter["in"] == "header"
                        && parameter["required"] == true
                })
            }));
        assert_eq!(
            operation["responses"]["202"]["content"]["application/json"]["schema"]["$ref"],
            "#/components/schemas/SandboxView"
        );
        assert_eq!(
            operation["responses"]["401"]["description"],
            "not_authenticated"
        );
        for status in ["400", "401", "403", "404", "409", "422", "503"] {
            assert_eq!(
                operation["responses"][status]["content"]["application/problem+json"]["schema"]
                    ["$ref"],
                "#/components/schemas/ProblemDocument",
                "problem schema for {status} on {path}"
            );
        }
        assert!(operation["responses"]["409"]["description"]
            .as_str()
            .is_some_and(|description| description.contains(conflict)));
    }
}

fn schema_ref(value: &serde_json::Value) -> &str {
    value["$ref"]
        .as_str()
        .or_else(|| {
            value["oneOf"]
                .as_array()
                .and_then(|variants| variants.iter().find_map(|variant| variant["$ref"].as_str()))
        })
        .expect("schema contains a component reference")
}

#[test]
fn manual_projections_preserve_signup_shape_and_stream_media_types() {
    let document = serde_json::to_value(document()).expect("OpenAPI serializes");
    let signup = &document["components"]["schemas"]["SignupOptions"];
    let fields: BTreeSet<_> = signup["properties"]
        .as_object()
        .expect("signup properties")
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        fields,
        BTreeSet::from([
            "email_signup",
            "invite_code_required",
            "register_available",
            "social_providers",
        ])
    );
    assert!(
        operation(&document, "get", "/auth/signup-options")["responses"]["200"]["content"]
            ["application/json"]
            .is_object()
    );
    assert!(operation(
        &document,
        "get",
        "/api/v1/triggers/public/{public_id}/badge.svg",
    )["responses"]["200"]["content"]["image/svg+xml"]
        .is_object());
    assert!(
        operation(&document, "get", "/api/v1/agui/launches/{id}/events",)["responses"]["200"]
            ["content"]["text/event-stream"]
            .is_object()
    );
}

fn operation<'a>(
    document: &'a serde_json::Value,
    method: &str,
    path: &str,
) -> &'a serde_json::Value {
    &document["paths"][path][method]
}

#[test]
fn usage_presentation_settings_have_a_strict_boolean_admin_contract() {
    let document = serde_json::to_value(document()).unwrap();
    let schemas = &document["components"]["schemas"];
    let section = &schemas["UsageReportingSettingsBody"];
    assert_eq!(section["properties"]["measured_visible"]["type"], "boolean");
    assert_eq!(section["required"], serde_json::json!(["measured_visible"]));
    assert_eq!(section["additionalProperties"], false);
    for name in ["PlatformSettingsBody", "PatchRequest"] {
        assert_eq!(
            schemas[name]["properties"]["usage_reporting"]["$ref"],
            "#/components/schemas/UsageReportingSettingsBody"
        );
    }
}

#[path = "tests/trigger_routes.rs"]
mod trigger_routes;

#[path = "tests/trigger_schemas.rs"]
mod trigger_schemas;

#[path = "tests/access_contract.rs"]
mod access_contract;
