use cma_core_store::sandbox_storage::retirement_credential_marker::{
    require_accounted_marker,
    rules::{retirement_mint_payload, retirement_mint_predecessor, retirement_mint_reads_payload,
        retirement_mint_retained_value},
};
use cma_sandbox_domain::{lease::{LeaseObservation, MajorOpKind}, OpExecPhase};
use mongodb::bson::{doc, Bson};

#[test]
fn checks_the_bson_width_and_original_retirement_intent() {
    assert_eq!(require_accounted_marker(&doc! {}, false), Ok(()));
    for marker in [Bson::Int32(0), Bson::Int64(0)] {
        assert_eq!(
            require_accounted_marker(&doc! { "credential_issuance_fence": marker }, false),
            Ok(())
        );
    }
    assert_eq!(
        require_accounted_marker(&doc! { "credential_issuance_fence": i64::MAX }, true),
        Ok(())
    );
    assert_eq!(
        require_accounted_marker(&doc! { "credential_issuance_fence": 1_i64 }, false),
        Err("retirement credential issuance fence has no original intent")
    );
    for marker in [
        Bson::Int32(1),
        Bson::Int32(-1),
        Bson::Int64(-1),
        Bson::Null,
        Bson::String("1".into()),
    ] {
        for accounted in [false, true] {
            assert_eq!(
                require_accounted_marker(
                    &doc! { "credential_issuance_fence": marker.clone() },
                    accounted
                ),
                Err("invalid retirement credential issuance fence")
            );
        }
    }
}


#[test]
fn retirement_mint_uses_original_lease_keys_and_preparation() {
    assert_eq!(retirement_mint_retained_value(Some((false, 53_u64))), Some(53));
    assert_eq!(retirement_mint_retained_value(Some((true, 53_u64))), None);
    let lease = |id, kind, origin| LeaseObservation {
        id, kind, fence: 41, owner: "member", until_ms: 500,
        deadline_ms: 900, phase: OpExecPhase::Executing, origin,
    };
    for (id, kind, origin, fence, prepared) in [
        ("create", MajorOpKind::ClaimPreparedSandbox, 17, 41, true),
        ("create", MajorOpKind::ProvisionSandbox, 19, 41, false),
        ("create", MajorOpKind::ReviveSandbox, 17, 17, false),
        ("foreign", MajorOpKind::ProvisionSandbox, 17, 17, false),
    ] {
        let plan = retirement_mint_predecessor(Some(lease(id, kind, origin)), "create", 17);
        assert_eq!((plan.write_fence, plan.origin_matches), (fence, prepared));
    }
    assert!(retirement_mint_reads_payload("original", "original"));
    assert!(!retirement_mint_reads_payload("original", "foreign"));
    assert_eq!(retirement_mint_payload(Some("original"), "original", true, true), Some(true));
    assert_eq!(retirement_mint_payload(Some("original"), "original", false, true), Some(false));
    assert_eq!(retirement_mint_payload(Some("original"), "original", true, false), Some(false));
    assert_eq!(retirement_mint_payload(Some("foreign"), "original", true, true), None);
    assert_eq!(retirement_mint_payload(None, "original", true, true), None);
}
