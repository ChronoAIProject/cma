use super::*;

#[test]
fn stored_agent_operation_distinguishes_retained_and_live_custody() {
    use crate::store::sandbox_maintenance::mongo_integration_tests::{active_sandbox, ready_agent};

    let parent = active_sandbox("sbx_operation");
    let mut child = ready_agent(&parent, "agt_operation");
    operation::hydrate(&doc! { "op_lease": { "op_fence": 7_i32 } }, &mut child).unwrap();
    assert_eq!(child.operation_fence(), 7);
    assert_eq!(child.operation_lease(), None);
    operation::hydrate(&doc! { "op_lease": Bson::Null }, &mut child).unwrap();
    assert_eq!(child.operation_fence(), 7);

    let mut lease = ActiveOpLease::successor(
        None,
        "revive".into(),
        MajorOpKind::ReviveSandbox,
        "member".into(),
        1_000,
    )
    .unwrap();
    lease.op_fence = 8;
    let stored = mongodb::bson::serialize_to_document(&lease).unwrap();
    let mut row = doc! {
        "op_lease": stored,
        "agent_settled_operation": { "operation_id": "revive", "op_fence": 8_i64 },
    };
    operation::hydrate(&row, &mut child).unwrap();
    assert_eq!(child.operation_fence(), 8);
    assert_eq!(child.operation_lease(), None);

    row.get_document_mut("agent_settled_operation")
        .unwrap()
        .insert("operation_id", "different");
    operation::hydrate(&row, &mut child).unwrap();
    assert_eq!(child.operation_lease(), Some(&lease));
    assert_eq!(
        operation::hydrate(&doc! { "op_lease": { "op_fence": 0_i64 } }, &mut child),
        Err(SandboxStoreError::Corrupt(
            "invalid Agent operation fence".into()
        )),
    );
    assert_eq!(child.operation_lease(), Some(&lease));
}

#[test]
fn agent_indexes_include_the_live_worktree_constraint() {
    let indexes = agent_indexes();
    let named = |name: &str| {
        indexes
            .iter()
            .find(|index| {
                index
                    .options
                    .as_ref()
                    .and_then(|options| options.name.as_deref())
                    == Some(name)
            })
            .expect("required named Agent index")
    };
    assert_eq!(
        named("agents_owner_status_updated").keys,
        doc! { "owner": 1, "status": 1, "updated_at": -1 }
    );
    let creation = named("agents_owner_creation_key");
    assert_eq!(creation.keys, doc! { "owner": 1, "creation_key": 1 });
    let creation_options = creation.options.as_ref().unwrap();
    assert_eq!(creation_options.unique, Some(true));
    assert_eq!(
        creation_options.name.as_deref(),
        Some("agents_owner_creation_key")
    );
    assert_eq!(named("agents_sandbox").keys, doc! { "sandbox_id": 1 });
    assert_eq!(
        named("agents_workspace_status").keys,
        doc! { "workspace_id": 1, "status": 1 }
    );
    assert_eq!(
        named("agents_scoped_startup").keys,
        doc! { "shard_id": 1, "status": 1, "op_lease.op_kind": 1, "work_ready_at": 1, "_id": 1 }
    );
    let due_work = named("agents_due_work");
    assert_eq!(
        due_work.keys,
        doc! {
            "work_pending": 1,
            "work_ready_at": 1,
            "work_lease_expires_at": 1,
            "_id": 1,
        }
    );
    assert_eq!(
        due_work.options.as_ref().unwrap().name.as_deref(),
        Some("agents_due_work")
    );
    let pacing = named("agents_paced_work");
    assert_eq!(
        pacing.keys,
        doc! { "work_pending": 1, "worker_failure_pacing_v1.until": 1,
        "work_lease_expires_at": 1, "_id": 1 }
    );
    assert_eq!(
        pacing.options.as_ref().unwrap().partial_filter_expression,
        Some(doc! { "worker_failure_pacing_v1.until": { "$exists": true } })
    );
    assert_eq!(
        named("agents_live_connections").keys,
        doc! { "status": 1, "_id": 1 }
    );
    let worktree = named("agents_live_worktree");
    assert_eq!(worktree.keys, doc! { "worktree_id": 1 });
    let options = worktree.options.as_ref().unwrap();
    assert_eq!(options.unique, Some(true));
    assert_eq!(
        options.partial_filter_expression,
        Some(doc! { "status": { "$in": LIVE_STATUSES } })
    );
}
