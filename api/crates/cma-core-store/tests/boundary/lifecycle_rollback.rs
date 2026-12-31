use super::retained_decisions::sandbox;
use cma_core_store::lifecycle_rollback::store_rollback_start;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::Sandbox;
use mongodb::bson::{doc, Document};

fn holding(lease: Option<ActiveOpLease>) -> Sandbox {
    let mut sandbox = sandbox();
    sandbox.hydrate_operation_lease(lease);
    sandbox
}

fn update() -> ActiveOpLease {
    let kind = MajorOpKind::UpdateSandboxImage;
    ActiveOpLease::successor(None, "update".into(), kind, "member-a".into(), 1_000).unwrap()
}

fn rollback(mut lease: ActiveOpLease) -> ActiveOpLease {
    lease.phase = OpExecPhase::FencingRollback;
    lease
}

fn store(
    current: Option<ActiveOpLease>,
    next: Option<ActiveOpLease>,
) -> Result<(Document, Document), SandboxStoreError> {
    let mut fields = doc! {"record": "next"};
    let filter = store_rollback_start(
        &holding(current),
        &holding(next),
        "effect_refused".into(),
        doc! {"revision": 7_i64},
        &mut fields,
    )?;
    Ok((filter, fields))
}

#[test]
fn the_phase_and_its_cause_are_stored_with_the_failure() {
    let (filter, fields) = store(Some(update()), Some(rollback(update()))).unwrap();
    assert_eq!(
        filter,
        doc! {"$and": [{"revision": 7_i64}, {
            "op_lease.op_id": "update",
            "op_lease.op_fence": 1_i64,
            "op_lease.phase": "executing",
        }]}
    );
    assert_eq!(
        fields,
        doc! {
            "record": "next",
            "op_lease.phase": "fencing_rollback",
            "op_rollback_cause": "effect_refused",
        }
    );

    // A write that starts no rollback of the stored operation is not changed.
    let mut taken = rollback(update());
    taken.op_fence += 1;
    for (current, next) in [
        (Some(update()), Some(update())),
        (Some(update()), Some(taken)),
        (Some(rollback(update())), Some(rollback(update()))),
        (Some(rollback(update())), Some(update())),
        (Some(update()), None),
        (None, Some(rollback(update()))),
        (None, None),
    ] {
        let unchanged = (doc! {"revision": 7_i64}, doc! {"record": "next"});
        assert_eq!(store(current, next).unwrap(), unchanged);
    }

    // A fence without a stored form names no row.
    let mut unstored = update();
    unstored.op_fence = u64::MAX;
    assert_eq!(
        store(Some(unstored.clone()), Some(rollback(unstored))),
        Err(SandboxStoreError::Conflict)
    );
}
