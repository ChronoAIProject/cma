use super::*;
use layer2_core::trigger_domain::ServiceRequirementState;

#[tokio::test]
async fn catalog_collision_recovery_accepts_official_connection_at_a_different_slug() {
    let catalog_id = "fixture-catalog-id";
    let rows = colliding_user_services(catalog_id);
    let other = json!({"id":"fixture-other","slug":"lean4human-1","is_active":true,
        "catalog_service_slug":"lean4human","catalog_service_id":"other-catalog-id"});
    let (catalog, requirement) = listed_catalog(catalog_id, json!([other, rows[1]])).await;
    let scope = [ServiceId::new("lean4human")];
    let bindings = catalog.bind_missing(&scope, &[]).unwrap();
    assert_eq!(bindings[0].slug, scope[0]);
    assert_eq!(bindings[0].catalog_id, catalog_id);
    assert_eq!(catalog.verify_bindings(&bindings), Ok(()));
    assert_eq!(
        catalog.connection_checks(&bindings, &scope),
        Some(vec![ServiceId::new("fixture-official")])
    );
    let lookup = CatalogLookup::Slug {
        slug: scope[0].to_string(),
    };
    let result = serde_json::to_value(catalog.lookup(&lookup, &scope).unwrap()).unwrap();
    assert_eq!(result["items"][0]["slug"], "lean4human");
    assert_eq!(result["items"][0]["granted"], true);
    assert_eq!(result["items"][0]["requestable"], true);
    assert_eq!(requirement, ServiceRequirementState::Satisfied);
}
