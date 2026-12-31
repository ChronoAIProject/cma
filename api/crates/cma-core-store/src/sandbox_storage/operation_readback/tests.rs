use super::*;
use cma_operation_runner::fenced_timeout::QuiescenceTarget;

fn persisted(kind: MajorOpKind) -> Result<OperationStatus, SandboxStoreError> {
    match kind {
        MajorOpKind::ReviveSandbox => Ok(OperationStatus::Reviving),
        MajorOpKind::PauseSandbox => Ok(OperationStatus::Pausing),
        _ => panic!("unexpected fixture kind"),
    }
}

fn retained(row: &Document) -> Result<Option<i64>, SandboxStoreError> {
    match row.get("owner_epoch") {
        None | Some(Bson::Null) => Ok(None),
        Some(Bson::Int32(value)) if *value > 0 => Ok(Some(i64::from(*value))),
        Some(Bson::Int64(value)) if *value > 0 => Ok(Some(*value)),
        _ => Err(SandboxStoreError::Corrupt(
            "fixture retained owner epoch".into(),
        )),
    }
}

#[test]
fn admitted_document_keeps_legacy_epoch_and_attempt_without_accepting_bad_fields() {
    let id = SandboxId("sbx-admitted".into());
    let mut row = doc! {
        "status": "reviving",
        "op_lease": {
            "op_id": "op-revive",
            "op_kind": "revive_sandbox",
            "op_fence": 13_i64,
            "owner_member": "member-a",
            "lease_until_ms": 100_i64,
            "deadline_at_ms": 200_i64,
            "phase": "executing",
        },
        "owner_epoch": Bson::Null,
        "runtime_generation": 7_i32,
        "op_quiescence_target": {
            "kind": "retained_runtime", "runtime_id": "runtime-a",
            "boot_id": "boot-a", "home_identity": "home-a",
        },
    };
    let read = |row: &Document| admitted_operation_from_row(&id, row, retained, persisted);
    let parsed = read(&row).unwrap();
    assert_eq!(parsed.sandbox_id, id);
    assert_eq!(parsed.resource, OperationResource::Sandbox);
    assert_eq!(parsed.lease.op_fence, 13);
    assert_eq!(parsed.owner_epoch, 0);
    assert_eq!(parsed.attempt, 0);
    assert_eq!(parsed.runtime_generation, 7);
    assert_eq!(
        parsed.quiescence_target,
        QuiescenceTarget::RetainedRuntime {
            runtime_id: "runtime-a".into(),
            boot_id: "boot-a".into(),
            home_identity: "home-a".into(),
        }
    );

    row.insert("op_attempt", Bson::Null);
    row.insert("owner_epoch", "malformed epoch");
    assert!(matches!(read(&row), Err(SandboxStoreError::Corrupt(error))
        if error == "invalid admitted Sandbox operation"));
    row.insert("op_attempt", 2_i32);
    row.insert("status", "pausing");
    assert!(matches!(read(&row), Err(SandboxStoreError::Corrupt(error))
        if error == "invalid admitted Sandbox operation"));
    row.insert("status", "reviving");
    assert!(matches!(read(&row), Err(SandboxStoreError::Corrupt(error))
        if error == "fixture retained owner epoch"));
    row.insert("owner_epoch", 26_i64);
    row.insert("op_attempt", 4294967296_i64);
    assert!(matches!(read(&row), Err(SandboxStoreError::Corrupt(error))
        if error == "invalid admitted Sandbox operation"));
    row.insert("op_attempt", 4294967295_i64);
    let parsed = read(&row).unwrap();
    assert_eq!(parsed.owner_epoch, 26);
    assert_eq!(parsed.attempt, u32::MAX);
}

#[test]
fn admitted_clock_uses_the_same_document_and_preserves_decode_precedence() {
    let id = SandboxId("sbx-admitted".into());
    let mut row = doc! {
        "status": "reviving", "owner_epoch": 17_i64, "runtime_generation": 7_i64,
        "op_lease": {
            "op_id": "op-revive", "op_kind": "revive_sandbox", "op_fence": 13_i64,
            "owner_member": "member-a", "lease_until_ms": 100_i64,
            "deadline_at_ms": 200_i64, "phase": "executing",
        },
        "op_quiescence_target": {
            "kind": "retained_runtime", "runtime_id": "runtime-a",
            "boot_id": "boot-a", "home_identity": "home-a",
        },
        "server_now_ms": 103_i64,
    };
    let read = |row: &Document| admitted_operation_and_clock(&id, row, retained, persisted);
    let (context, clock) = read(&row).unwrap();
    assert_eq!(context.lease.op_id, "op-revive");
    assert_eq!(clock, 103);
    row.insert("server_now_ms", 103_i32);
    assert!(matches!(read(&row), Err(SandboxStoreError::Corrupt(_))));
    row.insert("owner_epoch", "invalid retained owner");
    assert!(matches!(read(&row), Err(SandboxStoreError::Corrupt(error))
        if error == "fixture retained owner epoch"));
}

#[test]
fn live_filter_forwards_the_observed_sandbox_context() {
    use cma_sandbox_domain::OpExecPhase;

    let id = SandboxId("sbx-live".into());
    let mut context = OperationContext {
        sandbox_id: id,
        resource: OperationResource::Sandbox,
        lease: cma_sandbox_domain::lease::ActiveOpLease::successor(
            None,
            "held-op".into(),
            MajorOpKind::ReviveSandbox,
            "member-c".into(),
            1_000,
        )
        .unwrap(),
        owner_epoch: 19,
        runtime_generation: 23,
        attempt: 5,
        quiescence_target: QuiescenceTarget::RetainedRuntime {
            runtime_id: "runtime-c".into(),
            boot_id: "boot-c".into(),
            home_identity: "home-c".into(),
        },
    };
    context.lease.phase = OpExecPhase::FencingRollback;
    let filter = live_sandbox_phase_filter("reviving", &context).unwrap();
    for (field, value) in doc! {
        "_id": "sbx-live",
        "status": "reviving",
        "op_lease.op_id": "held-op",
        "op_lease.op_kind": "revive_sandbox",
        "op_lease.op_fence": 1_i64,
        "op_lease.owner_member": "member-c",
        "op_lease.deadline_at_ms": 481_000_i64,
        "op_lease.phase": "fencing_rollback",
        "owner_epoch": 19_i64,
        "runtime_generation": 23_i64,
        "op_attempt": {"$eq": 5_i64},
        "op_quiescence_target": {
            "kind": "retained_runtime", "runtime_id": "runtime-c",
            "boot_id": "boot-c", "home_identity": "home-c",
        },
    } {
        assert_eq!(filter.get(&field), Some(&value), "{field}");
    }
    assert_eq!(
        filter
            .get_document("$expr")
            .unwrap()
            .get_array("$and")
            .unwrap()
            .last(),
        Some(&Bson::Document(doc! {
            "$gt": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]
        })),
    );

    context.resource = OperationResource::Workspace("ws-other".into());
    assert!(matches!(
        live_sandbox_phase_filter("reviving", &context),
        Err(SandboxStoreError::InvalidTransaction(
            "expected a Sandbox operation"
        ))
    ));
}

#[test]
fn admitted_filter_renders_the_original_retry_window_and_phase() {
    let id = SandboxId("sbx_admitted".into());
    let filter = admitted_filter(&id, 65_535);
    let expected = doc! {
        "_id": "sbx_admitted",
        "shard_id": 65_535_i32,
        "status": { "$in": ["provisioning", "pausing", "reviving", "rotating"] },
        "op_lease.phase": { "$in": ["executing", "fencing_rollback"] },
        "$or": [
            { "op_retry_at_ms": null },
            { "$expr": { "$lte": ["$op_retry_at_ms", { "$toLong": "$$NOW" }] } },
        ],
    };
    assert!(filter.iter().eq(expected.iter()));
}
