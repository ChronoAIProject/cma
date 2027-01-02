use cma_pools::{
    decode_pool_claim_lease, encode_pool_claim_lease, plan_predecessor_claim_lease,
    plan_prepared_pool_claim_lease, predecessor_retirement::PredecessorGuard,
    warm_pool::PoolClaimLease, PoolClaimLeaseIdentity, PoolClaimLeaseLookup,
    PredecessorClaimLeaseLookup,
};
use mongodb::bson::doc;

#[test]
fn prepared_pool_claim_filter_preserves_exact_lease_fields() {
    let plan =
        plan_prepared_pool_claim_lease("key", "pool", "sandbox", "claim", "operation", 7).unwrap();
    assert_eq!(
        plan,
        PoolClaimLeaseLookup {
            identity: PoolClaimLeaseIdentity {
                claim_key: "key",
                pool_id: "pool",
                sandbox_id: "sandbox",
                owner_id: "__cma_system_warm_pool__",
                claim_name: "claim",
                op_id: "operation",
            },
            fence: 7,
        }
    );
    for (fence, expected) in [
        (0, Some(0)),
        (i64::MAX as u64, Some(i64::MAX)),
        (1_u64 << 63, None),
    ] {
        assert_eq!(
            plan_prepared_pool_claim_lease("key", "pool", "sandbox", "claim", "operation", fence)
                .map(|plan| plan.fence),
            expected
        );
    }
}

#[test]
fn predecessor_lookup_keeps_the_original_owner_and_fence() {
    let identity = PoolClaimLeaseIdentity {
        claim_key: "key",
        pool_id: "pool",
        sandbox_id: "sandbox",
        owner_id: "retained-owner",
        claim_name: "claim",
        op_id: "operation",
    };
    for (state, expected) in [
        (
            PredecessorGuard::Open,
            PredecessorClaimLeaseLookup::Exact(PoolClaimLeaseLookup { identity, fence: 1 }),
        ),
        (
            PredecessorGuard::Settled,
            PredecessorClaimLeaseLookup::ClaimKey("key"),
        ),
        (PredecessorGuard::Ended, PredecessorClaimLeaseLookup::Skip),
    ] {
        assert_eq!(plan_predecessor_claim_lease(state, identity), expected);
    }
}

#[test]
fn claim_lease_codec_preserves_bson_order_and_refusal_precedence() {
    let lease = PoolClaimLease {
        claim_key: "a".repeat(64),
        pool_id: "pool".into(),
        sandbox_id: "sandbox".into(),
        owner_id: "owner".into(),
        claim_name: "claim".into(),
        op_id: "operation".into(),
        op_fence: 7,
        created_at_ms: 31,
    };
    let bson = encode_pool_claim_lease(&lease).unwrap();
    let expected = doc! {
        "_id": "a".repeat(64),
        "pool_id": "pool",
        "sandbox_id": "sandbox",
        "owner_id": "owner",
        "claim_name": "claim",
        "op_id": "operation",
        "op_fence": 7_i64,
        "created_at_ms": 31_i64,
    };
    assert_eq!(
        mongodb::bson::serialize_to_vec(&bson).unwrap(),
        mongodb::bson::serialize_to_vec(&expected).unwrap()
    );
    let mut historical = expected;
    historical.insert("op_fence", 7_i32);
    historical.insert("created_at_ms", 31_i32);
    assert_eq!(decode_pool_claim_lease(&historical).unwrap(), lease);
    let mut wrong_type = historical.clone();
    wrong_type.insert("owner_id", 1_i32);
    wrong_type.remove("op_id");
    assert_eq!(
        decode_pool_claim_lease(&wrong_type).unwrap_err().0,
        "owner_id"
    );
    historical.insert("op_fence", -1_i64);
    historical.remove("created_at_ms");
    assert_eq!(
        decode_pool_claim_lease(&historical).unwrap_err().0,
        "op_fence"
    );
    let out_of_range = PoolClaimLease {
        op_fence: 1_u64 << 63,
        ..lease
    };
    assert_eq!(
        encode_pool_claim_lease(&out_of_range).unwrap_err().0,
        "pool_claim_lease"
    );
}
