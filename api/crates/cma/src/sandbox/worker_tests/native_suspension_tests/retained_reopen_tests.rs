//! Drive the admitted state through the existing retained-home worker suffix.
use super::*;

pub(super) async fn restored_reopen() -> (Fixture, Sandbox, layer2_core::sandbox::Agent, SystemTime)
{
    restored_reopen_after_pause(false).await
}

pub(super) async fn restored_reopen_after_pause(
    inactivity: bool,
) -> (Fixture, Sandbox, layer2_core::sandbox::Agent, SystemTime) {
    restored_reopen_with_settings(inactivity, None).await
}

pub(super) async fn restored_reopen_with_settings(
    inactivity: bool,
    settings: Option<layer2_core::sandbox::AgentSettings>,
) -> (Fixture, Sandbox, layer2_core::sandbox::Agent, SystemTime) {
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
    // Peer reopen tests switch to wall time for their leases. Keep the initial
    // Agent receipt and its logs at or before that clock.
    let opened_at = now.min(SystemTime::now());
    // Native history proof requires the provider's UUID conversation format.
    let agent = lifecycle_recovery_tests::prepare_agent_with_conversation(
        &fixture.harness,
        &active,
        opened_at,
        1,
        Some(uuid::Uuid::new_v4().to_string()),
        settings,
    )
    .await;
    fixture
        .harness
        .store
        .create_workspace(lifecycle_recovery_tests::workspace_for(&agent, opened_at))
        .await
        .unwrap();
    let paused = if inactivity {
        use layer2_core::sandbox::store::{
            InactivityPauseCause, SandboxInactivityPauseRequest, SandboxMaintenanceOutcome,
            SandboxMaintenanceStore,
        };
        now += Duration::from_secs(15 * 60 + 1);
        let admitted_at = now;
        let wall_clock = std::time::Instant::now();
        assert_eq!(
            fixture
                .harness
                .store
                .schedule_inactivity_pause(SandboxInactivityPauseRequest {
                    sandbox_id: active.id.clone(),
                    requested_at: rfc3339_at(now),
                    pause_after_seconds: 15 * 60,
                    auto_pause_enabled: true,
                    expected_policy_revision: None,
                    cause: InactivityPauseCause::Inactivity,
                })
                .await
                .unwrap(),
            SandboxMaintenanceOutcome::Scheduled,
        );
        assert_eq!(
            fixture.harness.stored(&active.id).await.status,
            SandboxStatus::Pausing
        );
        let paused = fixture
            .drive(
                &active.id,
                &mut now,
                SandboxStatus::Paused,
                &runtime_image(),
            )
            .await;
        assert_eq!(paused.lifecycle.home, active.lifecycle.home);
        eprintln!(
            "idle=901s; Pausing -> Paused logical={}s wall={}ms",
            now.duration_since(admitted_at).unwrap().as_secs(),
            wall_clock.elapsed().as_millis()
        );
        paused
    } else {
        fixture.pause(&active, &mut now).await
    };
    let revive_at = now;
    let wall_clock = std::time::Instant::now();
    fixture
        .harness
        .store
        .schedule_sandbox_lifecycle(SandboxLifecycleCommand::revive(
            paused.id.clone(),
            paused.owner.clone(),
            rfc3339_at(now),
            SandboxReviveCause::ExplicitRequest,
        ))
        .await
        .unwrap();
    for _ in 0..10 {
        let current = fixture.harness.stored(&active.id).await;
        if matches!(
            current.lifecycle.operation,
            Some(SandboxLifecycleOperation::Revive {
                phase: SandboxRevivePhase::ConversationReopen,
                ..
            })
        ) {
            break;
        }
        now += Duration::from_secs(6);
        fixture.step(&active.id, now, &runtime_image()).await;
    }
    let current = fixture.harness.stored(&active.id).await;
    assert!(matches!(
        current.lifecycle.operation,
        Some(SandboxLifecycleOperation::Revive {
            phase: SandboxRevivePhase::ConversationReopen,
            ..
        })
    ));
    if inactivity {
        eprintln!(
            "Reviving -> ConversationReopen logical={}s wall={}ms",
            now.duration_since(revive_at).unwrap().as_secs(),
            wall_clock.elapsed().as_millis()
        );
    }
    let child = fixture
        .harness
        .store
        .get_agent(&agent.id)
        .await
        .unwrap()
        .unwrap();
    (fixture, current, child, now)
}

#[tokio::test]
async fn retained_batch_result_from_a_replaced_process_is_refused() {
    let original = SandboxWorker::retained_reopen_agent_fixture().await;
    SandboxWorker::verify_retained_batch_retry_fixture(&original, true).await;
}
