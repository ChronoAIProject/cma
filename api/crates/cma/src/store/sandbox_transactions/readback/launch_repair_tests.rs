use crate::store::sandbox_mongo_integration_tests::{native_home_fixture::native_home, sandbox};
use cma_core_store::sandbox_transactions::launch_repair_readback::launch_repair_target;
use cma_operation_runner::fenced_timeout::QuiescenceTarget;
use layer2_core::sandbox::RuntimeBinding;
use mongodb::bson::doc;

#[test]
fn launch_repair_requires_the_native_claim_receipt_and_generation_to_agree() {
    let mut model = sandbox("sbx_fixture_repair");
    model.runtime = Some(RuntimeBinding {
        runtime_id: "runtime".into(),
        runtime_version: "image".into(),
        bound_at: "2026-09-05T00:00:00Z".into(),
        provision_generation: Some(1),
        boot_id: Some("a".repeat(32)),
    });
    model.lifecycle.home = Some(Box::new(native_home(&model.id)));
    assert!(matches!(launch_repair_target(&doc! {}, &model).unwrap(),
        QuiescenceTarget::Allocation { claim: Some(ref claim), .. } if claim.uid == "claim-uid"));
    let mut wrong_generation = model.clone();
    wrong_generation
        .runtime
        .as_mut()
        .unwrap()
        .provision_generation = Some(2);
    assert!(launch_repair_target(&doc! {}, &wrong_generation).is_err());
    let mut wrong_claim = model;
    let home = wrong_claim.lifecycle.home.as_mut().unwrap();
    home.native_pool
        .as_mut()
        .unwrap()
        .claim
        .as_mut()
        .unwrap()
        .uid = "foreign".into();
    assert!(launch_repair_target(&doc! {}, &wrong_claim).is_err());
}
