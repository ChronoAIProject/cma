use layer2_core::{
    agent_ownership::WorkScope,
    sandbox::{
        lifecycle::{ActiveOpLease, MajorOpKind},
        store::SandboxStoreError,
    },
    sandbox_shard_id, SandboxId,
};
use mongodb::bson::{self, doc, Document};

use crate::sandbox::worker::fenced_timeout::{Confirmed, QuiescenceTarget};

use super::mongo_fixture::Fixture;

pub(super) async fn assert_sandbox_lane(scope: &WorkScope<'_>, members: usize) {
    let fixture = Fixture::new().await;
    let collection = fixture.db.collection::<Document>("sandboxes");
    let phases = fixture.store.sandbox_phases("reviving");
    let now = phases.server_time_ms().await.unwrap();

    let local = ["sbx-e2-16", "sbx-e2-47"];
    let mut rows = Vec::new();
    if members > 1 {
        for parent in ["sbx-e2-01", "sbx-e2-03"] {
            assert!(!scope.buckets.contains(&sandbox_shard_id(parent)));
            rows.push(expired_operation(parent, now - 10_000));
        }
    }
    for parent in local {
        assert!(scope.buckets.contains(&sandbox_shard_id(parent)));
        rows.push(expired_operation(parent, now - 7_000));
    }
    collection.insert_many(rows).await.unwrap();
    fixture.take_commands("sandboxes");

    let first = fixture
        .store
        .due_sandbox_operations(scope, now, None, 1)
        .await
        .unwrap();
    assert_eq!(first.candidates.len(), 1);
    let candidate = &first.candidates[0];
    assert_eq!(candidate.id.as_str(), local[0]);
    assert!(scope.accepts(candidate));
    let cursor = first.next.unwrap();
    let last = fixture
        .store
        .due_sandbox_operations(scope, now, Some(&cursor), 1)
        .await
        .unwrap();
    assert_eq!(last.candidates.len(), 1);
    assert_eq!(last.candidates[0].id.as_str(), local[1]);
    assert!(scope.accepts(&last.candidates[0]));
    assert!(last.next.is_none());

    let stale = WorkScope {
        placement_revision: scope.placement_revision + 1,
        ..*scope
    };
    assert!(!stale.accepts(candidate));
    assert!(matches!(
        fixture
            .store
            .due_sandbox_operations(&stale, now, Some(&cursor), 1)
            .await,
        Err(SandboxStoreError::InvalidPage)
    ));
    let empty = WorkScope {
        buckets: &[],
        ..*scope
    };
    assert!(fixture
        .store
        .due_sandbox_operations(&empty, now, None, 1)
        .await
        .unwrap()
        .candidates
        .is_empty());
    assert_eq!(
        fixture
            .assert_scoped_queries("Sandbox", members, "sandboxes", scope.buckets)
            .await,
        4,
        "only the two valid pages discover foreign owners and due operations"
    );

    let (incumbent, observed_ms) = fixture
        .store
        .admitted_sandbox_operation_with_clock(&candidate.id, candidate.shard_id)
        .await
        .unwrap()
        .unwrap();
    assert!(observed_ms >= now && observed_ms >= incumbent.lease.lease_until_ms);
    let reads = fixture.take_commands("sandboxes");
    assert_eq!(reads.len(), 1);
    assert_eq!(
        reads[0]
            .get_document("projection")
            .unwrap()
            .get_document("server_now_ms")
            .unwrap()
            .get_str("$toLong")
            .unwrap(),
        "$$NOW"
    );
    let next_epoch = incumbent.owner_epoch + 1;
    let Confirmed::Applied(successor) = phases
        .claim_expired_operation(&incumbent, scope.member_instance_id, next_epoch)
        .await
        .unwrap()
    else {
        panic!("the local member did not claim the expired operation");
    };
    assert_eq!(successor.sandbox_id, candidate.sandbox_id);
    assert_eq!(successor.owner_epoch, next_epoch);
    assert_eq!(successor.lease.owner_member, scope.member_instance_id);
    assert_eq!(successor.lease.op_id, incumbent.lease.op_id);
    assert_eq!(
        successor.lease.deadline_at_ms,
        incumbent.lease.deadline_at_ms
    );
    assert_eq!(successor.lease.op_fence, incumbent.lease.op_fence + 1);
    assert_eq!(
        phases
            .claim_expired_operation(&incumbent, scope.member_instance_id, next_epoch)
            .await
            .unwrap(),
        Confirmed::StaleFence
    );
    let persisted = fixture
        .store
        .read_admitted_sandbox_operation(&candidate.id, candidate.shard_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(persisted, successor);
    let (current, read_at, held) = fixture
        .store
        .receiver_operation_observation(&incumbent)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(current, successor);
    assert!(read_at >= observed_ms);
    assert!(
        held.is_none(),
        "the predecessor cannot use its successor's grant"
    );
    fixture.db.drop().await.unwrap();
}

fn expired_operation(parent: &str, admitted_ms: i64) -> Document {
    let parent = SandboxId(parent.into());
    let lease = ActiveOpLease::successor(
        None,
        format!("revive-{parent}"),
        MajorOpKind::ReviveSandbox,
        "expired-worker".into(),
        admitted_ms,
    )
    .unwrap();
    let target = QuiescenceTarget::Allocation {
        allocation_id: format!("allocation-{parent}"),
        claim: None,
        controller: None,
    };
    doc! {
        "_id": parent.as_str(),
        "owner": "synthetic-e2-sandbox-owner",
        "name": parent.as_str(),
        "shard_id": i32::from(sandbox_shard_id(parent.as_str())),
        "status": "reviving",
        "owner_epoch": 1_i64,
        "runtime_generation": 5_i64,
        "op_attempt": 0_i64,
        "op_quiescence_target": bson::serialize_to_document(&target).unwrap(),
        "op_lease": bson::serialize_to_document(&lease).unwrap(),
    }
}
