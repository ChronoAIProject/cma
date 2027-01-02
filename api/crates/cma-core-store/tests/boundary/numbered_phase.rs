use cma_core_store::work_schema::numbered_phase::{
    exact_integer, sandbox_phase_filter, SandboxPhaseContext,
};
use cma_sandbox_domain::{
    lease::{ActiveOpLease, MajorOpKind},
    OpExecPhase,
};
use layer2_core::{sandbox::store::SandboxStoreError, SandboxId};
use mongodb::bson::{doc, Bson};

#[test]
fn exact_integer_keeps_the_supplied_field_and_both_signed_types() {
    assert_eq!(
        exact_integer("$stored_fence"),
        doc! { "$in": [{ "$type": "$stored_fence" }, ["int", "long"]] }
    );
    assert_eq!(
        exact_integer("$op_lease.deadline_at_ms"),
        doc! { "$in": [{ "$type": "$op_lease.deadline_at_ms" }, ["int", "long"]] }
    );
}

#[test]
fn numbered_phase_predicate_keeps_legacy_custody_and_strict_server_time() {
    let id = SandboxId("fixture-sandbox".into());
    let lease = ActiveOpLease::successor(
        None,
        "fixture-operation".into(),
        MajorOpKind::ReviveSandbox,
        "fixture-member".into(),
        1_000,
    )
    .unwrap();
    let target = doc! {"original": "fixture-source"};
    let ctx = SandboxPhaseContext {
        is_sandbox: true,
        sandbox_id: &id,
        lease: &lease,
        owner_epoch: 0,
        runtime_generation: 14,
        attempt: 0,
        quiescence_target: &target,
    };
    let live = sandbox_phase_filter("reviving", &ctx, OpExecPhase::FencingRollback, true).unwrap();
    let expected = doc! {
        "_id": "fixture-sandbox", "shard_id": 412_i32,
        "status": "reviving", "op_lease.op_id": "fixture-operation",
        "op_lease.op_kind": "revive_sandbox", "op_lease.op_fence": 1_i64,
        "op_lease.deadline_at_ms": 481_000_i64, "op_lease.owner_member": "fixture-member",
        "op_lease.phase": "fencing_rollback", "owner_epoch": Bson::Null,
        "runtime_generation": 14_i64, "op_quiescence_target": target.clone(),
        "op_attempt": {"$in": [0_i64, null]},
        "$expr": {"$and": [
            {"$eq": [{"$type": "$op_lease"}, "object"]},
            {"$eq": [{"$type": "$op_quiescence_target"}, "object"]},
            {"$in": [{"$type": "$op_attempt"}, ["int", "long", "missing", "null"]]},
            {"$eq": [{"$type": "$status"}, "string"]},
            {"$eq": [{"$type": "$op_lease.op_id"}, "string"]},
            {"$eq": [{"$type": "$op_lease.op_kind"}, "string"]},
            {"$eq": [{"$type": "$op_lease.owner_member"}, "string"]},
            {"$eq": [{"$type": "$op_lease.phase"}, "string"]},
            {"$in": [{"$type": "$shard_id"}, ["int", "long"]]},
            {"$in": [{"$type": "$op_lease.op_fence"}, ["int", "long"]]},
            {"$in": [{"$type": "$op_lease.deadline_at_ms"}, ["int", "long"]]},
            {"$in": [{"$type": "$op_lease.lease_until_ms"}, ["int", "long"]]},
            {"$in": [{"$type": "$runtime_generation"}, ["int", "long"]]},
            {"$in": [{"$type": "$owner_epoch"}, ["missing", "null"]]},
            {"$gt": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]},
        ]}
    };
    assert!(live.iter().eq(expected.iter()));

    let live_guards = live
        .get_document("$expr")
        .unwrap()
        .get_array("$and")
        .unwrap();
    let mut exact = ctx;
    exact.owner_epoch = 5;
    exact.attempt = u32::MAX;
    let historical =
        sandbox_phase_filter("reviving", &exact, OpExecPhase::FencingRollback, false).unwrap();
    assert_eq!(historical.get_i64("owner_epoch").unwrap(), 5);
    assert_eq!(
        historical.get_document("op_attempt").unwrap(),
        &doc! {"$eq": 4_294_967_295_i64}
    );
    let mut guards = live_guards[..14].to_vec();
    guards[2] = doc! {"$in": [{"$type": "$op_attempt"}, ["int", "long"]]}.into();
    guards[13] = doc! {"$in": [{"$type": "$owner_epoch"}, ["int", "long"]]}.into();
    assert_eq!(
        historical
            .get_document("$expr")
            .unwrap()
            .get_array("$and")
            .unwrap(),
        &guards
    );

    exact.is_sandbox = false;
    exact.owner_epoch = u64::MAX;
    exact.runtime_generation = u64::MAX;
    assert!(matches!(
        sandbox_phase_filter("reviving", &exact, OpExecPhase::Executing, true),
        Err(SandboxStoreError::InvalidTransaction(
            "expected a Sandbox operation"
        ))
    ));
    exact.is_sandbox = true;
    assert!(
        matches!(sandbox_phase_filter("reviving", &exact, OpExecPhase::Executing, true),
        Err(SandboxStoreError::Corrupt(reason)) if reason == "owner_epoch exceeds the BSON integer range")
    );
    let mut out_of_range = lease.clone();
    out_of_range.op_fence = u64::MAX;
    exact.lease = &out_of_range;
    assert!(
        matches!(sandbox_phase_filter("reviving", &exact, OpExecPhase::Executing, true),
        Err(SandboxStoreError::Corrupt(reason)) if reason == "op_fence exceeds the BSON integer range")
    );
    exact.lease = &lease;
    exact.owner_epoch = 0;
    assert!(
        matches!(sandbox_phase_filter("reviving", &exact, OpExecPhase::Executing, true),
        Err(SandboxStoreError::Corrupt(reason)) if reason == "runtime_generation exceeds the BSON integer range")
    );
}

#[test]
fn one_type_is_a_scalar_and_several_types_stay_a_list() {
    use cma_core_store::work_schema::numbered_phase::rules::{accepted_operand, PhaseBsonTypes};

    let scalar = |tag: &'static str| Bson::from(tag);
    let list = |tags: &'static [&'static str]| Bson::from(tags.to_vec());
    for (accepted, expected) in [
        (PhaseBsonTypes::One("object"), Bson::from("object")),
        (PhaseBsonTypes::Any(&["int"]), Bson::from(vec!["int"])),
        (
            PhaseBsonTypes::Any(&["int", "long"]),
            Bson::from(vec!["int", "long"]),
        ),
        (PhaseBsonTypes::Any(&[]), Bson::Array(vec![])),
    ] {
        assert_eq!(accepted_operand(accepted, scalar, list), expected);
    }
}
