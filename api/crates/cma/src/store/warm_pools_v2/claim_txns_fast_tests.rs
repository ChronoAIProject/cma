use super::*;
use layer2_core::{AgentId, SandboxId, WorkspaceId};
use mongodb::bson::Bson;

#[test]
fn fast_claim_docs_match_outbox_and_lease_schemas() {
    let origin = Origin {
        resource: DebtResource::Sandbox(SandboxId("sbx-fast-1".into())),
        sandbox_id: SandboxId("sbx-fast-1".into()),
        owner_id: SubjectId::new("acct:alice"),
        op_id: "create:sbx-fast-1".into(),
        op_fence: 3,
        write_fence: 4,
    };
    let claim_key = origin.key_tree().pool_claim_lease_key().to_string();
    let params = GuardClaimParams {
        pool_id: "pool-a",
        claim_key: &claim_key,
        claim_name: "claim-name-1",
        origin: &origin,
        is_prepared_refill: false,
        allow_cold_fallback_activation: false,
        now_ms: 1_700_000_000_000,
    };
    let (debt_key, debt_doc, lease_doc) = build_fast_claim_docs(&params).unwrap();
    for claim_name in ["   ", "bad\nkey"] {
        let malformed = GuardClaimParams { claim_name, ..params };
        assert!(build_fast_claim_docs(&malformed).is_none());
    }
    for resource in [
        DebtResource::Sandbox(SandboxId("sbx-fast-other".into())),
        DebtResource::Agent(AgentId("sbx-fast-1".into())),
        DebtResource::Workspace(WorkspaceId("sbx-fast-1".into())),
    ] {
        let foreign_origin = Origin {
            resource,
            ..origin.clone()
        };
        let foreign_params = GuardClaimParams {
            origin: &foreign_origin,
            ..params
        };
        assert!(
            build_fast_claim_docs(&foreign_params).is_none(),
            "{:?} must not produce Claim documents",
            foreign_origin.resource,
        );
    }
    assert_eq!(debt_doc.get_str("_id").unwrap(), debt_key);
    assert_eq!(debt_doc.get_str("debt_key").unwrap(), debt_key);
    assert_eq!(debt_doc.get_str("kind").unwrap(), "pool_claim_cleanup");
    assert_eq!(debt_doc.get_str("resource_kind").unwrap(), "sandbox");
    assert_eq!(debt_doc.get_str("status").unwrap(), "guard_pending");
    let payload = debt_doc.get_document("payload").unwrap();
    for field in [
        "claim_uid",
        "last_known_sandbox_name",
        "last_known_sandbox_uid",
        "last_known_pvc_uid",
    ] {
        assert!(!payload.contains_key(field), "{field}");
    }
    assert_eq!(debt_doc.get("op_fence"), Some(&Bson::Int64(3)));
    assert_eq!(
        debt_doc.get("shard_id"),
        Some(&Bson::Int32(i32::from(origin.shard_id())))
    );
    assert_eq!(debt_doc.get("attempts"), Some(&Bson::Int64(0)));
    assert_eq!(
        debt_doc.get("created_at_ms"),
        Some(&Bson::Int64(1_700_000_000_000))
    );
    assert_eq!(
        debt_doc.get("next_attempt_at_ms"),
        Some(&Bson::Int64(1_700_000_000_000))
    );
    assert_eq!(lease_doc.get_str("_id").unwrap(), claim_key);
    assert_eq!(lease_doc.get_str("pool_id").unwrap(), "pool-a");
    assert_eq!(lease_doc.get("op_fence"), Some(&Bson::Int64(3)));
}

#[test]
fn fast_claim_docs_reject_invalid_origin_or_control_chars_for_slow_fallback() {
    let bad_origin = Origin {
        resource: DebtResource::Sandbox(SandboxId("sbx-fast-1".into())),
        sandbox_id: SandboxId("sbx-fast-1".into()),
        owner_id: SubjectId::new("acct:alice"),
        op_id: "create:sbx-fast-1".into(),
        op_fence: 5,
        write_fence: 4,
    };
    let params = GuardClaimParams {
        pool_id: "pool-a",
        claim_key: "claim-key-1",
        claim_name: "claim-name-1",
        origin: &bad_origin,
        is_prepared_refill: false,
        allow_cold_fallback_activation: false,
        now_ms: 1_000,
    };
    assert!(build_fast_claim_docs(&params).is_none());
    assert!(!is_valid_nonempty("   "));
    assert!(!is_valid_nonempty("bad\nkey"));
}
