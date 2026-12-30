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
fn agent_query_mirrors_allow_historical_missing_routing_fields() {
    use crate::store::sandbox_maintenance::mongo_integration_tests::{active_sandbox, ready_agent};

    let parent = active_sandbox("sbx_agent_mirrors");
    let agent = ready_agent(&parent, "agt_agent_mirrors");
    let mut stored = agent_document(&agent).unwrap();
    let shard = stored.remove("shard_id").unwrap().as_i32().unwrap();
    let generation = stored.remove("runtime_generation").unwrap();

    assert_eq!(read_agent(&stored).unwrap().id, agent.id);
    stored.insert("shard_id", i64::from(shard));
    stored.insert("runtime_generation", generation);
    assert_eq!(read_agent(&stored).unwrap().id, agent.id);

    for (field, value) in [
        ("shard_id", Bson::String(shard.to_string())),
        ("shard_id", Bson::Int32(shard + 1)),
        ("runtime_generation", Bson::Null),
        ("owner", Bson::from("other-owner")),
        ("workspace_id", Bson::from("wks_other")),
    ] {
        let mut mismatched = stored.clone();
        mismatched.insert(field, value);
        assert!(matches!(
            read_agent(&mismatched),
            Err(SandboxStoreError::Corrupt(reason))
                if reason == "agent query fields disagree with its aggregate"
        ));
    }
}

#[test]
fn agent_work_mirrors_require_the_exact_signed_fence_and_custody() {
    use crate::store::sandbox_maintenance::mongo_integration_tests::{active_sandbox, ready_agent};
    use layer2_core::sandbox::AgentWorkLease;

    let parent = active_sandbox("sbx_agent_work_mirrors");
    let mut agent = ready_agent(&parent, "agt_agent_work_mirrors");
    agent.work.lease = Some(AgentWorkLease {
        holder: "member-one".into(),
        fence: 7,
        expires_at: "2026-12-30T02:00:00Z".into(),
    });
    agent.work.next_fence = 8;
    let stored = agent_document(&agent).unwrap();
    assert_eq!(read_agent(&stored).unwrap().work.lease, agent.work.lease);

    for (field, value) in [
        ("work_lease_holder", Bson::from("member-two")),
        ("work_lease_fence", Bson::Int64(6)),
        ("work_lease_fence", Bson::Int32(7)),
        ("work_lease_expires_at", Bson::Null),
        ("work_next_fence", Bson::Int64(7)),
    ] {
        let mut mismatched = stored.clone();
        mismatched.insert(field, value);
        assert!(matches!(
            read_agent(&mismatched),
            Err(SandboxStoreError::Corrupt(reason))
                if reason == "agent query fields disagree with its aggregate"
        ));
    }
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
