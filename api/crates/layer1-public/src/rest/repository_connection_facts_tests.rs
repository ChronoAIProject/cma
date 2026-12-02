#[test]
fn full_openapi_describes_the_optional_browser_projection() {
    let document = serde_json::to_value(crate::rest::openapi::document()).unwrap();
    let schemas = &document["components"]["schemas"];
    let report = &schemas["RepositoryAccessProjection"];
    assert_eq!(
        report["properties"]["ux_v1"]["$ref"],
        "#/components/schemas/GitHubConnectionFacts"
    );
    assert_eq!(
        document["x-cma-browser-repository-access-projection"]["schema"]["$ref"],
        "#/components/schemas/RepositoryAccessProjection"
    );
    assert!(report["required"].as_array().is_none_or(Vec::is_empty));
    assert_eq!(
        schemas["GitHubConnectionFacts"]["properties"]["target"]["$ref"],
        "#/components/schemas/ConnectionTarget"
    );
    assert_eq!(
        schemas["GitHubInventoryStatus"]["enum"],
        serde_json::json!(["complete", "unavailable", "limit_exceeded"])
    );
    assert!(schemas["ConnectionTarget"]["oneOf"]
        .as_array()
        .is_some_and(|targets| targets.len() == 7));
}
