use super::*;

#[test]
fn document_quota_inventory_requires_complete_bounded_exact_unique_sources() {
    let id = uuid::Uuid::new_v4().to_string();
    let source = source("owner", 1, b"source");
    let mut value = serde_json::json!({"schema_version": 1, "activation_id": id, "complete_storage_inventory": true, "writers_drained": true, "objects": [source]});
    let parse = |value: &serde_json::Value| Inventory::parse(&serde_json::to_vec(value).unwrap());
    assert!(parse(&value).is_ok());
    for field in ["complete_storage_inventory", "writers_drained"] {
        value[field] = false.into();
        assert!(parse(&value).is_err());
        value[field] = true.into();
    }
    value["objects"] = serde_json::json!([source, source]);
    assert!(parse(&value).is_err());
    value["objects"] = serde_json::json!([source]);
    value["objects"][0]["bytes"] = 0.into();
    assert!(parse(&value).is_err());
    value["objects"] = serde_json::json!([source]);
    value["schema_version"] = 2.into();
    assert!(parse(&value).is_err());
}

#[test]
fn inventory_counts_two_digests_for_one_document_and_refuses_duplicate_objects() {
    let first = source("owner", 1, b"first");
    let second = source("owner", 1, b"another digest");
    let other_owner = source("another owner", 1, b"first");
    let accepted = [first.clone(), second.clone(), other_owner.clone()];
    let totals = crate::rules::baseline_accounting(&accepted).unwrap();
    assert_eq!(totals.documents.len(), 2);
    assert_eq!(totals.owners[&first.owner_hash], [1, 19, 2]);
    assert_eq!(totals.owners[&other_owner.owner_hash], [1, 5, 1]);
    let id = "00000000-0000-0000-0000-000000000001";
    let parsed = inventory(id, &accepted);
    assert_eq!(parsed.row_count(), 7);

    let mut duplicate = first;
    duplicate.bytes += 1;
    assert!(matches!(
        crate::rules::baseline_accounting(&[
            accepted[0].clone(),
            second.clone(),
            duplicate.clone()
        ]),
        Err(DocumentError::Invalid)
    ));
    let bytes = serde_json::to_vec(&serde_json::json!({
        "schema_version": 1, "activation_id": id,
        "complete_storage_inventory": true, "writers_drained": true,
        "objects": [accepted[0], second, duplicate],
    }))
    .unwrap();
    assert!(matches!(
        Inventory::parse(&bytes),
        Err(DocumentError::Invalid)
    ));
}
