use super::*;

#[test]
fn rejects_a_missing_declaration_in_the_real_openapi_export() {
    let document = serde_json::to_value(super::super::openapi::document()).unwrap();
    let exported = exported_openapi(&document);
    let mut declared = declared_openapi(operations());
    check_openapi_coverage(&exported, &declared).unwrap();

    let operation = "GET /api/v2/responses/{response_id}/output";
    assert!(declared.remove(operation));
    let error = check_openapi_coverage(&exported, &declared).unwrap_err();
    assert!(error.contains(&format!("Missing declarations: [\"{operation}\"]")));
}

#[test]
fn matches_the_shared_loader_examples() {
    let cases: Value = serde_json::from_str(include_str!(
        "../../tests/fixtures/contract-operation-loader-cases.json"
    ))
    .unwrap();
    let raw = &cases["operation"];
    let (key, entry) = parse_operation(&raw.to_string()).unwrap();
    assert_eq!(key, "GET /api/v1/Sample/{item_id}.json");
    assert_eq!(file_name(&entry.method, &entry.path), cases["filename"]);
    for case in cases["invalid"].as_array().unwrap() {
        let mut invalid = raw.clone();
        invalid
            .as_object_mut()
            .unwrap()
            .extend(case["set"].as_object().unwrap().clone());
        let error = parse_operation(&invalid.to_string()).unwrap_err();
        if let Some(message) = case["message"].as_str() {
            assert!(error.contains(message), "{error}");
        }
    }
}

#[test]
fn rejects_missing_and_duplicate_operation_files() {
    let directory =
        std::env::temp_dir().join(format!("cma-contract-operations-{}", std::process::id()));
    std::fs::create_dir(&directory).unwrap();
    let empty = read_operations(&directory).unwrap_err();
    let cases: Value = serde_json::from_str(include_str!(
        "../../tests/fixtures/contract-operation-loader-cases.json"
    ))
    .unwrap();
    let name = cases["filename"].as_str().unwrap();
    let raw = cases["operation"].to_string();
    std::fs::write(directory.join(name), &raw).unwrap();
    let count = read_operations(&directory).unwrap().len();
    std::fs::write(directory.join("z-duplicate.json"), &raw).unwrap();
    let error = read_operations(&directory).unwrap_err();
    std::fs::remove_dir_all(directory).unwrap();
    assert!(empty.contains("no operation files"));
    assert_eq!(count, 1);
    assert!(
        error.contains("z-duplicate.json: duplicate operation GET /api/v1/Sample/{item_id}.json")
    );
}
