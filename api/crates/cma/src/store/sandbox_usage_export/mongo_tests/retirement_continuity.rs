use super::*;
use crate::sandbox::native_retire::{
    original_native_runtime_id, RetireRequest, RetireTarget, RetirementOutcome,
    RetirementPublication,
};
use crate::store::outbox_debts::{AttemptResult, ClaimOutcome, DebtPayload, WriteDisposition};
use crate::store::sandbox_mongo_integration_tests::{
    native_home_fixture::native_home_with_resources, ready_workspace,
};
use layer2_core::sandbox::store::{SandboxTransactionStore, WorkspaceStore};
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
async fn operator_retirement_preserves_the_usage_watermark() {
    let mut fixture = allocated_fixture().await;
    fixture.store = fixture
        .store
        .clone()
        .enable_agent_ownership("fixture-retirement".into())
        .await
        .unwrap();
    let parent = fixture.parent(FIXTURE_OWNER).await;
    let retiring = fixture
        .store
        .admit_operator_retirement(&parent, MINUTE)
        .await
        .unwrap();
    assert_eq!(retiring.status, SandboxStatus::Retiring);
    let usage = fixture.store.usage(&parent.id).await.unwrap().unwrap();
    assert_eq!(usage.revision, 2);
    assert_eq!(usage.source_revision, retiring.revision);
    assert_eq!(usage.totals.uptime_seconds, 60);
    assert!(usage.complete_lifecycle);

    let capture = fixture.capture();
    for revision in 1..=usage.revision {
        assert!(capture
            .project_one(&source_id(&parent, revision), now())
            .await
            .unwrap());
    }
    let wire = allocated_events(&fixture, &parent).await;
    assert_eq!(
        wire.iter().map(source_revisions).collect::<Vec<_>>(),
        [vec![1], vec![2]]
    );
    fixture.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retirement_closes_partial_minute_before_late_publication() {
    assert_retirement_usage(25, 25, 500, "normal-end-with-disk-partial-minute").await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retirement_closes_compute_before_disk() {
    assert_retirement_usage(25, 40, 575, "normal-end-with-disk-after-compute").await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retirement_projects_both_limits_after_acceptance() {
    assert_retirement_usage(30, 40, 650, "normal-end-with-two-limits-after-acceptance").await;
}

async fn assert_retirement_usage(
    compute_seconds: u64,
    disk_seconds: u64,
    milli_credits: u64,
    case: &str,
) {
    const STOP: &str = "2026-09-05T00:00:25Z";
    let mut fixture = allocated_fixture().await;
    let mut capture_config = config();
    capture_config.completeness_enabled = true;
    fixture.store = fixture
        .store
        .clone()
        .with_usage_capture(Some(capture_config))
        .await
        .unwrap();

    let mut parent = sandbox(&layer2_core::SandboxId::generate().to_string());
    parent.owner = layer2_core::SubjectId::new(FIXTURE_OWNER);
    parent.created_at = NOW.into();
    parent.updated_at = NOW.into();
    parent.last_activity_at = NOW.into();
    parent.credential.current = None;
    parent.credential.delivered = false;
    parent.profile.content.memory_mib = 500;
    let home = native_home_with_resources(&parent.id, 500, 1);
    let original = home
        .receipt
        .as_ref()
        .unwrap()
        .native_authority
        .clone()
        .unwrap();
    parent.runtime = Some(RuntimeBinding {
        runtime_id: original_native_runtime_id(&home).unwrap(),
        runtime_version: home
            .native_pool
            .as_ref()
            .unwrap()
            .request
            .pool
            .spec
            .image
            .uri
            .clone(),
        bound_at: NOW.into(),
        boot_id: None,
        provision_generation: Some(1),
    });
    parent.lifecycle.runtime_generation_high_water = 1;
    parent.lifecycle.home = Some(Box::new(home));
    fixture.store.create_sandbox(parent.clone()).await.unwrap();
    fixture
        .store
        .append_sandbox_event(&parent.id, NOW.into(), SandboxEventKind::Created)
        .await
        .unwrap();

    let stop_ms = i64::try_from(timestamp(STOP).unwrap() * 1000).unwrap();
    let request = RetireRequest {
        now_ms: stop_ms,
        ..retirement_request(&parent)
    };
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
    let sealed = fixture
        .store
        .get_sandbox(&parent.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(sealed.runtime, parent.runtime);
    let during_cleanup = "2026-09-05T00:00:50Z";
    fixture
        .store
        .checkpoint_usage_one(parent.id.as_str(), during_cleanup)
        .await
        .unwrap();
    let held = fixture.store.usage(&parent.id).await.unwrap().unwrap();
    assert_eq!(held.last_observed_at, timestamp(STOP).unwrap());
    assert_eq!(
        held.totals_at(timestamp(during_cleanup).unwrap()).unwrap(),
        held.totals
    );
    assert_eq!(
        fixture
            .store
            .publish_retirement(&target, stop_ms, Duration::ZERO)
            .await
            .unwrap(),
        RetirementPublication::Pending
    );

    let outbox = fixture.store.outbox_debts();
    let bucket = layer2_core::sandbox_shard_id(parent.id.as_str());
    let claim_ms = outbox.server_time_ms().await.unwrap();
    let home_debt = outbox
        .due_in(&[bucket], claim_ms, 10)
        .await
        .unwrap()
        .into_iter()
        .find(|debt| matches!(debt.payload, DebtPayload::Home(_)))
        .unwrap();
    let ClaimOutcome::Claimed(claim) = outbox
        .claim_in(
            &home_debt,
            "fixture-home-worker",
            claim_ms,
            claim_ms + 60_000,
        )
        .await
        .unwrap()
    else {
        panic!("expected the original Home debt to be claimable");
    };
    if compute_seconds > 25 || disk_seconds > 25 {
        let observed_ms = |seconds: u64| stop_ms + i64::try_from((seconds - 25) * 1000).unwrap();
        assert!(outbox
            .retain_retirement_usage_observation(
                &claim,
                &original,
                observed_ms(disk_seconds) + 999,
                false,
                true,
            )
            .await
            .unwrap());
        assert!(outbox
            .retain_retirement_usage_observation(
                &claim,
                &original,
                observed_ms(compute_seconds),
                true,
                compute_seconds <= disk_seconds,
            )
            .await
            .unwrap());
    }
    assert_eq!(
        outbox
            .finish_claim(
                &claim,
                AttemptResult::Settled {
                    evidence_id: "fixture-original-home-finality".into(),
                },
                stop_ms + 20_000,
            )
            .await
            .unwrap(),
        WriteDisposition::Applied(layer2_core::OutboxStatus::Settled)
    );
    assert!(!outbox
        .retain_retirement_usage_observation(&claim, &original, stop_ms + 29_000, true, true,)
        .await
        .unwrap());
    let mut capture_config = config();
    capture_config.completeness_enabled = true;
    fixture.store = MongoSandboxStore::open(&fixture.client, fixture.db.name())
        .await
        .unwrap()
        .with_usage_capture(Some(capture_config))
        .await
        .unwrap();
    assert!(matches!(
        fixture
            .store
            .publish_retirement(&target, stop_ms + 30_000, Duration::ZERO)
            .await
            .unwrap(),
        RetirementPublication::Retired { .. }
    ));

    let usage = fixture.store.usage(&parent.id).await.unwrap().unwrap();
    assert_eq!(usage.totals.uptime_seconds, compute_seconds);
    assert_eq!(usage.totals.cpu_millis_seconds, compute_seconds * 1_000);
    assert_eq!(usage.totals.memory_mib_seconds, compute_seconds * 500);
    assert_eq!(usage.totals.disk_gib_seconds, disk_seconds);
    assert_eq!(usage.allocation, Default::default());
    assert!(usage.complete_lifecycle);
    let capture = fixture.capture();
    for revision in 1..=usage.revision {
        let id = source_id(&parent, revision);
        assert!(
            capture.project_one(&id, now()).await.unwrap(),
            "capture revision {revision} must project"
        );
    }
    assert_eq!(
        fixture
            .db
            .collection::<Document>(CAPTURES)
            .count_documents(doc! {
                "sandbox_id": parent.id.as_str(),
                "projection_hold": { "$exists": true },
            })
            .await
            .unwrap(),
        0
    );
    let frozen = events(&fixture, parent.id.as_str()).await;
    let wire = allocated_events(&fixture, &parent).await;
    let facts: Vec<_> = wire[1..]
        .iter()
        .flat_map(|event| event["facts"].as_array().unwrap())
        .collect();
    let total = |resource: &str| {
        facts
            .iter()
            .map(|fact| {
                fact["quantities"][resource]
                    .as_str()
                    .unwrap()
                    .parse::<u64>()
                    .unwrap()
            })
            .sum::<u64>()
    };
    assert_eq!(total("sandbox_cpu_millis_seconds"), compute_seconds * 1_000);
    assert_eq!(total("sandbox_memory_mib_seconds"), compute_seconds * 500);
    assert_eq!(total("sandbox_disk_gib_seconds"), disk_seconds);
    let credits = (total("sandbox_cpu_millis_seconds") + total("sandbox_memory_mib_seconds")) / 100
        + total("sandbox_disk_gib_seconds") * 5;
    assert_eq!(credits, milli_credits);
    assert!(matches!(
        fixture
            .store
            .publish_retirement(&target, stop_ms + 75_000, Duration::ZERO)
            .await
            .unwrap(),
        RetirementPublication::Retired { .. }
    ));
    assert_eq!(
        fixture.store.usage(&parent.id).await.unwrap(),
        Some(usage.clone())
    );
    for revision in 1..=usage.revision {
        assert!(!capture
            .project_one(&source_id(&parent, revision), now())
            .await
            .unwrap());
    }
    assert_eq!(allocated_events(&fixture, &parent).await, wire);
    let statements = continuity::allocated_statements(&capture, &frozen[0].stream_id).await;
    assert_eq!(statements.len(), 1);
    assert_eq!(
        statements[0].0.end_boundary,
        crate::sandbox_usage_export::completeness_contract::Boundary::Retirement
    );
    continuity::write_allocated_fixture(case, &frozen, &statements);
    fixture.db.drop().await.unwrap();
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
