use super::*;
use crate::sandbox::worker_tests::lifecycle_queue_tests::b3_mongo_contracts::complete_c1b_retained_revive;
use crate::store::sandbox_maintenance::mongo_integration_tests::database;
use crate::store::MongoSandboxStore;
use layer2_core::sandbox::lifecycle::OpExecPhase;

#[path = "runtime_update_reopen_refusal_tests.rs"]
mod reopen_refusal;
pub(crate) use reopen_refusal::exercise_runtime_update_reopen_http;

#[path = "runtime_update_reopen_release_race.rs"]
mod release_race;
#[path = "runtime_update_worker_tests.rs"]
mod worker_fixture;

mod b4_mongo_contracts {
    use super::worker_fixture;

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn runtime_update_worker_reopens_original_conversation_on_same_pvc_after_lost_ack() {
        worker_fixture::run(false, false).await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn managed_desktop_update_reopens_original_conversation_on_same_pvc_after_lost_ack() {
        worker_fixture::run(true, false).await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn runtime_update_rejects_a_moved_cursor_and_fences_terminal_refusal_after_release_promotion(
    ) {
        worker_fixture::run(false, true).await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn image_update_replays_exact_launch_before_or_after_provider_application() {
        worker_fixture::replay_launch_after_takeover().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn expired_rollback_anchor_without_permit_parks_the_stopped_target() {
        worker_fixture::run_expired_anchor(false).await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn expired_rollback_anchor_with_unapplied_permit_parks_the_stopped_target() {
        worker_fixture::run_expired_anchor(true).await;
    }
}

/// Paused -> Op 7 -> automatic Op 8 through the production publication path.
mod followup_mongo_contracts {
    use super::worker_fixture;

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn paused_update_revives_original_image_then_publishes_target_without_owner_retry() {
        worker_fixture::run_paused_followup(false).await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn paused_update_target_refusal_restores_the_revived_rollback_image() {
        worker_fixture::run_paused_followup(true).await;
    }
}

const TARGET: &str = "registry.example/runtime@sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

async fn active() -> (Fixture, Sandbox, SystemTime) {
    let mut fixture = Fixture::native().await;
    let created = fixture.harness.create().await;
    let mut now = start_time(&created);
    let active = fixture
        .drive(
            &created.id,
            &mut now,
            SandboxStatus::Active,
            &runtime_image(),
        )
        .await;
    fixture.harness.adapter = fixture.adapter(&runtime_image());
    crate::sandbox::runtime_attachment::adopt_bound_runtime(
        fixture.harness.adapter.as_ref(),
        &active,
        "test",
    )
    .await
    .unwrap();
    (fixture, active, now)
}

#[tokio::test]
async fn retained_transition_worker_never_suspends_a_restarted_predecessor() {
    use layer3_adapter::hosted::HostedBackend;

    let (f, active, mut now) = active().await;
    let paused = f.pause(&active, &mut now).await;
    let binding = paused.lifecycle.suspended_runtime.as_deref().unwrap();
    let request =
        crate::sandbox::runtime_attachment::retained_runtime_request(&paused, binding, "test")
            .unwrap();
    let predecessor = f
        .adapter(&runtime_image())
        .retained_startup_policy()
        .unwrap()
        .inspect_retained_startup_policy(&request)
        .await
        .unwrap();
    let mut admitted = paused.clone();
    let lease = ActiveOpLease::successor(
        paused.operation_lease(),
        "retained-restarted-predecessor".into(),
        MajorOpKind::ReviveSandbox,
        "fixture-member".into(),
        i64::try_from(
            now.duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_millis(),
        )
        .unwrap(),
    )
    .unwrap();
    let receipt = admitted
        .begin_retained_runtime_transition(
            layer2_core::sandbox::RetainedRuntimeTransitionRequest {
                sandbox_id: paused.id.clone(),
                owner: paused.owner.clone(),
                expected_revision: paused.revision,
                grant_id: "retained-restarted-predecessor".into(),
                policy_revision: 1,
                target_image: predecessor.image.clone(),
                target_config_digest: format!("sha256:{}", "c".repeat(64)),
                journal_recovery: true,
                predecessor,
            },
            &[],
            rfc3339_at(now),
            lease.clone(),
        )
        .unwrap();
    f.harness
        .store
        .save_sandbox(paused.revision, admitted)
        .await
        .unwrap();

    let previous = f.backend.request().await;
    f.backend
        .resume(&request.handle, &previous, &previous)
        .await
        .unwrap();
    let before = f.backend.calls.snapshot().len();
    now += Duration::from_secs(6);
    f.step(&paused.id, now, &runtime_image()).await;

    let calls = f.backend.calls.snapshot();
    assert!(calls[before..]
        .iter()
        .any(|call| call == "inspect-retained-predecessor"));
    assert!(!calls[before..]
        .iter()
        .any(|call| matches!(call.as_str(), "suspend" | "upgrade" | "resume")));
    assert_eq!(f.backend.snapshot().await.request, previous);
    let pending = f.harness.stored(&paused.id).await;
    assert_eq!(
        pending.admitted_retained_runtime_transition(),
        Some(&receipt)
    );
    assert_eq!(pending.in_flight_operation(), Some(&lease));
    assert!(pending.runtime.is_none());
    assert!(pending.lifecycle.runtime_provision.is_none());
    assert_eq!(pending.lifecycle.home, paused.lifecycle.home);
    assert_eq!(
        pending.lifecycle.suspended_runtime,
        paused.lifecycle.suspended_runtime
    );
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn explicit_update_from_paused_revives_the_original_image_before_admitting_the_target() {
    let (client, name, store) = database().await;
    let store = Arc::new(store);
    let (paused, reviving, revive) = store.seed_paused_image_update_fixture(TARGET).await;
    let original = paused.retained_runtime_binding().unwrap();
    assert_eq!(revive.lease.op_kind, MajorOpKind::ReviveSandbox);
    assert_eq!(revive.lease.phase, OpExecPhase::Executing);
    assert_eq!(reviving.pending_followup_update(), Some(TARGET));
    assert_eq!(reviving.lifecycle.home, paused.lifecycle.home);
    assert_eq!(reviving.retained_runtime_binding(), Some(original));
    assert!(reviving.runtime.is_none());

    // Publishing Op 7 commits Active and then admits Op 8 in its own
    // transaction; the owner never has to request the target again.
    let rotating = complete_c1b_retained_revive(store.clone(), &revive, &reviving).await;
    let shard = layer2_core::sandbox_shard_id(paused.id.as_str());
    let update = store
        .read_admitted_sandbox_operation(&paused.id, shard)
        .await
        .unwrap()
        .expect("Op 7 publication must admit the retained target");
    assert_eq!(update.lease.op_kind, MajorOpKind::UpdateSandboxImage);
    assert_eq!(update.lease.phase, OpExecPhase::Executing);
    assert_eq!(update.lease.owner_member, revive.lease.owner_member);
    assert_ne!(update.lease.op_id, revive.lease.op_id);
    assert_eq!(update.lease.op_fence, revive.lease.op_fence + 1);
    let (persisted, target) = store
        .read_image_update_target(&update)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(persisted, rotating);
    assert_eq!(rotating.status, SandboxStatus::Rotating);
    assert_eq!(rotating.in_flight_operation(), Some(&update.lease));
    assert_eq!(rotating.lifecycle.home, paused.lifecycle.home);
    assert_eq!(rotating.profile, paused.profile);
    assert_eq!(rotating.pending_followup_update(), None);
    assert_eq!(rotating.admitted_runtime_update_target(), Some(TARGET));
    assert_eq!(target.target_image, TARGET);
    let revived = &target.original;
    assert_eq!(rotating.runtime.as_ref(), Some(revived));
    assert_eq!(revived.runtime_version, original.runtime_version);
    assert_eq!(revived.runtime_id, original.runtime_id);
    assert_ne!(revived.boot_id, original.boot_id);
    assert_eq!(
        revived.provision_generation,
        Some(revive.runtime_generation)
    );
    assert_eq!(target.generation, revive.runtime_generation + 1);
    assert_eq!(
        rotating.lifecycle.rollback_image.as_deref(),
        Some(original.runtime_version.as_str())
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn explicit_update_revive_timeout_discards_followup_and_preserves_the_retained_home() {
    MongoSandboxStore::exercise_first_image_update_leg_timeout().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn explicit_update_refusal_fences_target_before_restoring_original_image_authority() {
    MongoSandboxStore::exercise_image_update_late_target_callback().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn explicit_update_takeover_preserves_target_and_original_home() {
    let (client, name, store) = database().await;
    let (active, admitted) = store.seed_active_image_update_fixture(TARGET).await;
    let (before, target) = store
        .read_image_update_target(&admitted)
        .await
        .unwrap()
        .unwrap();
    let agent = store
        .seed_parked_image_update_agent(&before, &admitted)
        .await;
    let successor = store.take_over_image_update_fixture(&admitted).await;
    assert_eq!(successor.keys(), admitted.keys());
    assert_eq!(successor.lease.op_id, admitted.lease.op_id);
    assert_eq!(successor.lease.phase, OpExecPhase::Executing);
    assert_eq!(
        successor.lease.deadline_at_ms,
        admitted.lease.deadline_at_ms
    );
    assert_eq!(successor.runtime_generation, admitted.runtime_generation);
    assert!(store
        .read_image_update_target(&admitted)
        .await
        .unwrap()
        .is_none());
    let (after, pinned) = store
        .read_image_update_target(&successor)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(pinned, target);
    assert_eq!(pinned.target_image, TARGET);
    assert_eq!(Some(&pinned.original), active.runtime.as_ref());
    assert_eq!(after.status, SandboxStatus::Rotating);
    assert_eq!(after.runtime, before.runtime);
    assert_eq!(after.lifecycle.home, active.lifecycle.home);
    assert_eq!(after.profile, active.profile);
    assert_eq!(
        after.lifecycle.runtime_image_origin,
        active.lifecycle.runtime_image_origin
    );
    assert_eq!(store.get_agent(&agent.id).await.unwrap(), Some(agent));
    assert!(store
        .read_settled_image_update(&after)
        .await
        .unwrap()
        .is_none());
    client.database(&name).drop().await.unwrap();
}
