use super::*;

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

#[test]
fn agent_shard_projection_validates_stored_bucket_and_type() {
    assert!(valid_shard_projection(&doc! {}, 37));
    assert!(valid_shard_projection(&doc! {"shard_id": 37_i32}, 37));
    assert!(valid_shard_projection(&doc! {"shard_id": 37_i64}, 37));
    assert!(!valid_shard_projection(&doc! {"shard_id": 38_i32}, 37));
    assert!(!valid_shard_projection(&doc! {"shard_id": "37"}, 37));
}
