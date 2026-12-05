use super::*;
use crate::store::warm_pools_v2::adapter_contract::DetachedHomeAuthority;

#[test]
fn v2_adoption_persists_a_leasable_reservation_and_preserves_exact_home_custody() {
    let plan = plan();
    let source = ready(Record {
        payload: WarmSandbox::new(plan.warm.clone(), NOW.into()).unwrap(),
        plan: plan.clone(),
        ownership: None,
    });
    let id = &source.payload.id;
    let home = source.payload.home.as_ref().unwrap();
    let attachment = home.attachment().unwrap();
    let origin = attachment.receipt.native_authority.as_ref().unwrap();
    let authority = DetachedHomeAuthority {
        claim_name: origin.claim.name.clone(),
        claim_uid: origin.claim.uid.clone(),
        sandbox_name: origin.claim.sandbox_name.clone().unwrap(),
        sandbox_uid: origin.sandbox_uid.clone(),
        pvc_name: attachment.receipt.storage_reference.clone(),
        pvc_uid: origin.pvc_uid.clone(),
        pool_id: origin.claim.request.pool.config_sha256.clone(),
        image: plan.warm.runtime_version.clone(),
        home_receipt: attachment.receipt.clone(),
        home_attachment: attachment,
    };

    let row = plan.adopted_slot_document(id, &authority, NOW).unwrap();
    let (persisted, proof) = read_with_workspace_proof(&row).unwrap();
    assert_eq!(&persisted.payload.id, id);
    assert_eq!(persisted.plan, plan);
    assert_eq!(persisted.payload.state, WarmSandboxState::Preparing);
    assert_eq!(persisted.payload.home.as_ref(), Some(home));
    assert!(persisted.payload.runtime.is_none());
    assert!(persisted.payload.installed_request_sha256.is_none());
    assert!(proof.is_none());
    assert_eq!(row.get("lease_token"), Some(&Bson::Null));
    assert_eq!(row.get_str("lease_until").unwrap(), NOW);
    assert_eq!(row.get_str("check_after").unwrap(), NOW);

    let mut changed = authority.clone();
    changed.pvc_uid = "different-pvc".into();
    assert!(plan.adopted_slot_document(id, &changed, NOW).is_err());
    changed = authority;
    changed.sandbox_uid = "different-member".into();
    assert!(plan.adopted_slot_document(id, &changed, NOW).is_err());
}
