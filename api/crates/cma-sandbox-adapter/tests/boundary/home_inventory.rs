use cma_sandbox_adapter::home_inventory::{HomeInventory, HomeInventoryError};
use k8s_openapi::api::core::v1::PersistentVolumeClaim;
use kube::{api::ObjectList, ResourceExt};
use serde_json::json;

fn page(names: &[&str], cursor: Option<&str>) -> ObjectList<PersistentVolumeClaim> {
    let claims: Vec<_> = names
        .iter()
        .map(|name| json!({"metadata": {"name": name}}))
        .collect();
    let metadata = cursor.map_or_else(|| json!({}), |token| json!({"continue": token}));
    serde_json::from_value(json!({
        "apiVersion": "v1", "kind": "PersistentVolumeClaimList", "metadata": metadata, "items": claims,
    })).unwrap()
}

fn observed(claim: &PersistentVolumeClaim) -> Result<(String, String), &'static str> {
    let identity = claim.name_any();
    if identity == "unvalidated" {
        return Err("claim refused");
    }
    Ok((identity.clone(), identity))
}

#[test]
fn durable_home_page_refusals_preserve_the_previous_checkpoint() {
    let mut inventory = HomeInventory::new("controller");
    assert_eq!(
        inventory
            .accept_page(page(&["first"], Some("p2")), observed)
            .unwrap(),
        None
    );
    assert!(matches!(
        inventory.accept_page(page(&["candidate", "unvalidated"], Some("p2")), observed),
        Err(HomeInventoryError::Claim("claim refused"))
    ));
    assert!(matches!(
        inventory.accept_page(page(&["candidate", "candidate"], Some("p2")), observed),
        Err(HomeInventoryError::Rejected(
            "durable home inventory repeats an identity"
        ))
    ));
    assert!(matches!(
        inventory.accept_page(page(&["candidate", "first"], Some("p2")), observed),
        Err(HomeInventoryError::Rejected(
            "durable home inventory repeats an identity"
        ))
    ));
    assert!(matches!(
        inventory.accept_page(page(&["candidate"], Some("p2")), observed),
        Err(HomeInventoryError::Rejected(
            "durable home inventory did not advance"
        ))
    ));
    assert_eq!(
        inventory
            .accept_page(page(&["candidate"], None), observed)
            .unwrap(),
        Some(vec!["first".to_owned(), "candidate".to_owned()])
    );
}
