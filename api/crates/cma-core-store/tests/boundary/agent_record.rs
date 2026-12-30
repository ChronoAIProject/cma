use cma_core_store::agent_record::{valid_shard_projection, validate_query_mirrors};
use layer2_core::sandbox::{store::SandboxStoreError, AgentWorkLease};
use mongodb::bson::{doc, Bson, Document};

fn historical_mirrors() -> Document {
    doc! {
        "_id": "agt_fixture",
        "owner": "owner",
        "sandbox_id": "sbx_lifecycle",
        "workspace_id": "wks_fixture",
        "worktree_id": "wkt_fixture",
        "creation_key": "create-fixture",
        "creation_fingerprint": "c".repeat(64),
        "status": "ready",
        "updated_at": "2026-09-05T00:30:01Z",
        "work_pending": false,
        "work_ready_at": "2026-09-05T00:30:01Z",
        "work_lease_holder": Bson::Null,
        "work_lease_fence": Bson::Null,
        "work_lease_expires_at": Bson::Null,
        "work_next_fence": 1_i64,
        "revision": 5_i64,
        "last_seq": 0_i64,
    }
}

#[test]
fn historical_routing_mirrors_keep_their_exact_compatibility() {
    let agent = super::retained_decisions::agent();
    let mut row = historical_mirrors();
    assert_eq!(validate_query_mirrors(&row, &agent), Ok(()));
    let bucket = layer2_core::sandbox_shard_id("sbx_lifecycle");
    row.insert("runtime_generation", 4_i64);
    for shard in [
        Bson::Int32(i32::from(bucket)),
        Bson::Int64(i64::from(bucket)),
    ] {
        row.insert("shard_id", shard);
        assert_eq!(validate_query_mirrors(&row, &agent), Ok(()));
    }
    assert!(!valid_shard_projection(
        &doc! {"shard_id": Bson::Null},
        bucket
    ));
    assert!(!valid_shard_projection(
        &doc! {"shard_id": i64::from(bucket) + 1},
        bucket
    ));
    assert!(!valid_shard_projection(
        &doc! {"shard_id": bucket.to_string()},
        bucket
    ));
    row.insert("runtime_generation", Bson::Null);
    assert!(validate_query_mirrors(&row, &agent).is_err());
}

#[test]
fn query_mirrors_bind_agent_identity_and_work_custody() {
    let mut agent = super::retained_decisions::agent();
    let mut row = historical_mirrors();
    row.remove("work_lease_fence");
    assert!(validate_query_mirrors(&row, &agent).is_err());

    agent.work.lease = Some(AgentWorkLease {
        holder: "member-one".into(),
        fence: 7,
        expires_at: "2026-09-05T00:45:00Z".into(),
    });
    agent.work.next_fence = 8;
    row.insert("work_lease_holder", "member-one");
    row.insert("work_lease_fence", 7_i64);
    row.insert("work_lease_expires_at", "2026-09-05T00:45:00Z");
    row.insert("work_next_fence", 8_i64);
    assert_eq!(validate_query_mirrors(&row, &agent), Ok(()));

    for (field, wrong) in [
        ("_id", Bson::from("agt_other")),
        ("owner", Bson::from("other-owner")),
        ("sandbox_id", Bson::from("sbx_other")),
        ("workspace_id", Bson::from("wks_other")),
        ("worktree_id", Bson::from("wkt_other")),
        ("creation_key", Bson::from("create-other")),
        ("creation_fingerprint", Bson::from("other-fingerprint")),
        ("status", Bson::from("paused")),
        ("updated_at", Bson::from("2026-09-05T00:31:01Z")),
        ("work_pending", Bson::Boolean(true)),
        ("work_ready_at", Bson::from("2026-09-05T00:31:01Z")),
        ("work_lease_holder", Bson::from("member-two")),
        ("work_lease_fence", Bson::Int64(6)),
        ("work_lease_fence", Bson::Int32(7)),
        ("work_lease_expires_at", Bson::Null),
        ("work_next_fence", Bson::Int64(7)),
        ("revision", Bson::Int64(4)),
        ("last_seq", Bson::Int64(1)),
    ] {
        let mut mismatched = row.clone();
        mismatched.insert(field, wrong);
        assert_eq!(
            validate_query_mirrors(&mismatched, &agent),
            Err(SandboxStoreError::Corrupt(
                "agent query fields disagree with its aggregate".into()
            )),
            "unexpected result for {field}"
        );
    }
}
