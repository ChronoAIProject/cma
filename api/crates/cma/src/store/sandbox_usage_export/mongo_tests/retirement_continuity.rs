use super::*;
use crate::sandbox::native_retire::{
    RetireRequest, RetireTarget, RetirementOutcome, RetirementPublication,
};
use crate::store::sandbox_mongo_integration_tests::ready_workspace;
use layer2_core::sandbox::store::WorkspaceStore;
use layer2_core::sandbox_usage::{timestamp, UsageEventKind};
use std::time::Duration;

fn retirement_request(parent: &Sandbox) -> RetireRequest<'_> {
    RetireRequest {
        sandbox_id: &parent.id,
        owner: &parent.owner,
        op_id: "fixture-retirement",
        member: "fixture-retirement-worker",
        now_ms: i64::try_from(timestamp(MINUTE).unwrap() * 1000).unwrap(),
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retirement_preserves_usage_across_workspace_removal_and_completion() {
    let mut fixture = allocated_fixture().await;
    let mut capture_config = config();
    capture_config.completeness_enabled = true;
    fixture.store = fixture
        .store
        .clone()
        .with_usage_capture(Some(capture_config))
        .await
        .unwrap();
    let mut parent = fixture.parent(FIXTURE_OWNER).await;
    fixture
        .store
        .create_workspace(ready_workspace(&parent, "wsp_retirement", "fixture"))
        .await
        .unwrap();
    // The provider has confirmed shutdown by the time the owner seals retirement.
    parent.runtime = None;
    parent.credential.current = None;
    parent.credential.delivered = false;
    parent.revision += 1;
    parent.updated_at = MINUTE.into();
    fixture.store.save_sandbox(1, parent.clone()).await.unwrap();

    let request = retirement_request(&parent);
    let RetirementOutcome::Sealed(receipt) = fixture
        .store
        .seal_retirement_with_wake(&request, |_, _| {})
        .await
        .unwrap()
    else {
        panic!("expected a new retirement seal");
    };
    let target = RetireTarget {
        sandbox_id: request.sandbox_id,
        owner: request.owner,
        op_id: &receipt.op_id,
        write_fence: receipt.op_fence,
    };
    assert!(matches!(
        fixture
            .store
            .publish_retirement(&target, request.now_ms + 30_000, Duration::ZERO)
            .await
            .unwrap(),
        RetirementPublication::Retired { .. }
    ));
    let retired = fixture
        .store
        .get_sandbox(&parent.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(retired.status, SandboxStatus::Retired);
    let usage = fixture.store.usage(&parent.id).await.unwrap().unwrap();
    assert_eq!(usage.revision, 5);
    assert_eq!(usage.totals.uptime_seconds, 60);
    assert!(
        usage.complete_lifecycle,
        "retirement must retain complete lifecycle evidence"
    );

    let capture = fixture.capture();
    for revision in 1..=usage.revision {
        assert!(capture
            .project_one(&source_id(&parent, revision), now())
            .await
            .unwrap());
    }
    let frozen = events(&fixture, parent.id.as_str()).await;
    let wire = allocated_events(&fixture, &parent).await;
    assert_eq!(
        wire.iter().map(source_revisions).collect::<Vec<_>>(),
        [vec![1], vec![2], vec![3, 4, 5]]
    );
    let statements = continuity::allocated_statements(&capture, &frozen[0].stream_id).await;
    assert_eq!(statements.len(), 2);
    assert!(statements
        .iter()
        .all(|(statement, _)| statement.projected_revision.0 == 5));
    assert_eq!(
        statements[1].0.end_boundary,
        crate::sandbox_usage_export::completeness_contract::Boundary::Retirement
    );
    continuity::write_allocated_fixture("normal-end", &frozen, &statements);
    fixture.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retirement_keeps_a_real_usage_watermark_gap_held() {
    let fixture = allocated_fixture().await;
    let mut parent = fixture.parent(FIXTURE_OWNER).await;
    let capture = fixture.capture();
    assert!(capture
        .project_one(&source_id(&parent, 1), now())
        .await
        .unwrap());

    parent.runtime = None;
    parent.credential.current = None;
    parent.credential.delivered = false;
    parent.revision += 1;
    parent.updated_at = MINUTE.into();
    let updated = fixture
        .store
        .sandboxes
        .update_one(
            doc! {"_id": parent.id.as_str(), "revision": 1_i64},
            doc! {"$set": crate::store::sandboxes::sandbox_replacement_fields(&parent).unwrap()},
        )
        .await
        .unwrap();
    assert_eq!(updated.modified_count, 1);

    let request = retirement_request(&parent);
    assert!(matches!(
        fixture
            .store
            .seal_retirement_with_wake(&request, |_, _| {})
            .await
            .unwrap(),
        RetirementOutcome::Sealed(_)
    ));
    let id = source_id(&parent, 2);
    assert!(!capture.project_one(&id, now()).await.unwrap());
    let held = fixture
        .db
        .collection::<Document>(CAPTURES)
        .find_one(doc! {"_id": id})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(held.get_str("projection_hold").unwrap(), "source_gap");
    let retained = super::super::project::read_capture(&held).unwrap();
    assert!(retained.source_gap);
    assert_eq!(retained.source.kind, UsageEventKind::Baseline);
    assert_eq!(fixture.count(OUTBOX).await, 1);
    fixture.db.drop().await.unwrap();
}
