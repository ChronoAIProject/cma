use cma_sandbox_adapter::{
    claim_inventory_policy::{claim_inventory_list_allowed, InventoryPageError},
    native_claim_inventory::{parse_claim, ClaimInventory, ClaimInventoryError, PageCursor},
    OWNER_LABEL,
};
use kube::api::{DynamicObject, ObjectList};
use serde_json::{json, Value};

fn item(uid: &str, deployment: &str) -> Value {
    json!({
        "apiVersion": "agents.x-k8s.io/v1beta1", "kind": "SandboxClaim",
        "metadata": {
            "name": uid,
            "uid": uid,
            "deletionTimestamp": "2026-12-31T02:00:00Z",
            "labels": {(OWNER_LABEL): deployment},
            "annotations": {"cma/pool-claim-request": "{\"expected\":7}"}
        },
    })
}

fn page(identities: &[&str], version: &str, token: Option<&str>) -> ObjectList<DynamicObject> {
    serde_json::from_value(json!({
        "apiVersion": "agents.x-k8s.io/v1beta1",
        "kind": "SandboxClaimList",
        "metadata": {"resourceVersion": version, "continue": token},
        "items": identities.iter().map(|uid| item(uid, "owner")).collect::<Vec<_>>(),
    }))
    .unwrap()
}

#[test]
fn claim_fixture_checks_original_request_and_deployment() {
    let foreign: DynamicObject = serde_json::from_value(item("foreign", "elsewhere")).unwrap();
    let result = parse_claim::<Value, (), ()>("owner", &foreign, |_, _| panic!());
    assert!(matches!(result, Ok(None)));

    let exact: DynamicObject = serde_json::from_value(item("recorded", "owner")).unwrap();
    let result = parse_claim("owner", &exact, |request: Value, object| {
        assert_eq!(request, json!({"expected": 7}));
        assert_eq!(object.metadata.uid.as_deref(), Some("recorded"));
        assert!(object.metadata.deletion_timestamp.is_none());
        Ok::<_, ()>(7)
    });
    assert!(matches!(result, Ok(Some(7))));
    assert!(exact.metadata.deletion_timestamp.is_some());

    let mut bad = exact.clone();
    bad.metadata
        .annotations
        .as_mut()
        .unwrap()
        .insert("cma/pool-claim-request".into(), "bad".into());
    assert!(matches!(
        parse_claim::<Value, (), ()>("owner", &bad, |_, _| panic!()),
        Err(ClaimInventoryError::InvalidRequest)
    ));
    bad.metadata.annotations.as_mut().unwrap().insert(
        "cma/pool-claim-request".into(),
        format!("\"{}\"", "é".repeat(65_536)),
    );
    assert!(matches!(
        parse_claim::<Value, (), ()>("owner", &bad, |_, _| panic!()),
        Err(ClaimInventoryError::MissingRequest)
    ));
}

#[test]
fn claim_cursor_retries_bad_later_page_without_advancing() {
    assert!(claim_inventory_list_allowed(false));
    assert!(!claim_inventory_list_allowed(true));

    let mut inventory = ClaimInventory::default();
    let parse = |item: &DynamicObject| Ok::<_, ()>(item.metadata.uid.clone());
    assert!(matches!(
        inventory.accept(&page(&["one"], "7", Some("next")), parse),
        Ok(None)
    ));
    assert_eq!(inventory.params().continue_token.as_deref(), Some("next"));
    assert_eq!(inventory.params().limit, Some(200));
    let duplicate = inventory.accept(&page(&["two", "one"], "7", Some("later")), parse);
    assert!(matches!(
        duplicate,
        Err(ClaimInventoryError::Page(
            InventoryPageError::RepeatedIdentity
        ))
    ));
    assert_eq!(inventory.params().continue_token.as_deref(), Some("next"));
    let changed = inventory.accept(&page(&["two"], "8", Some("elsewhere")), parse);
    assert!(matches!(
        changed,
        Err(ClaimInventoryError::Page(
            InventoryPageError::VersionChanged
        ))
    ));
    let authority_refused = inventory.accept(&page(&["two"], "7", Some("later")), |_| {
        Err("failed validation")
    });
    assert!(matches!(
        authority_refused,
        Err(ClaimInventoryError::Authority("failed validation"))
    ));
    assert_eq!(inventory.params().continue_token.as_deref(), Some("next"));
    let result = inventory.accept(&page(&["two"], "7", Some("")), parse);
    assert!(matches!(result, Ok(Some(items)) if items == ["one", "two"]));

    let mut cursor = PageCursor::default();
    for index in 1..100 {
        let token = index.to_string();
        assert_eq!(cursor.accept(&page(&[], "9", Some(&token))), Ok(false));
    }
    assert_eq!(
        cursor.accept(&page(&[], "9", Some("100"))),
        Err(InventoryPageError::PageLimit)
    );
    assert_eq!(cursor.params().continue_token.as_deref(), Some("99"));
    assert_eq!(cursor.accept(&page(&[], "9", None)), Ok(true));
    assert_eq!(cursor.into_version().as_deref(), Some("9"));
}
