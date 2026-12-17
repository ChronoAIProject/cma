//! The remaining Pause entry points admit a cold-created Sandbox whose default
//! Workspace pins an Agent. The Create published that slot, so once an entry
//! point's own eligibility holds, none is refused for a missing roster.
use super::super::native_pool_tests::NATIVE_POOL_FIXTURE_IMAGE;
use super::super::native_suspension_tests::FencedNativeFixture;
use super::ready_slot::start_slot_agents;
use super::*;
use crate::store::settings::MongoPlatformSettingsStore;
use layer2_core::budget::{
    BudgetPolicy, BudgetSettings, CloudObservationInput, CloudSpendPolicy, OwnerBudgetPolicy,
    PlatformBudgetPolicy, PlatformSpendLedger,
};
use layer2_core::sandbox::store::{
    AgentStore, InactivityPauseCause, PageRequest, SandboxInactivityPauseRequest,
    SandboxLifecycleAgentScope, SandboxLifecycleCommand, SandboxLifecycleCommandStore,
    SandboxLifecycleExecutionStore, SandboxLifecycleMutation, SandboxMaintenanceOutcome,
    SandboxMaintenanceStore, SandboxMutationGuard,
};
use layer2_core::sandbox::{AgentOrigin, AgentStatus};
use layer2_core::{PlatformSettingsStore, SubjectId, DEFAULT_AGENT_PROFILE_ID};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// A real cold Create of the default Workspace, driven Active, whose slot
/// Agents then start Ready through their own admission.
async fn ready_roster(fixture: &FencedNativeFixture) -> (Sandbox, usize) {
    let created = fixture.create_with_default_profile_agent().await;
    let active = fixture
        .drive(
            &created.id,
            SandboxStatus::Active,
            NATIVE_POOL_FIXTURE_IMAGE,
        )
        .await;
    let started = start_slot_agents(fixture, &active).await;
    (fixture.stored(&active.id).await, started)
}

/// The Create's slot Agent, started once, is the one Agent of the Sandbox.
async fn assert_published_slot(
    fixture: &FencedNativeFixture,
    sandbox: &Sandbox,
    started: usize,
    status: AgentStatus,
) {
    assert_eq!(started, 1, "the Create publishes one startable slot Agent");
    let agents = fixture
        .store
        .list_agents(&sandbox.owner, &PageRequest::default())
        .await
        .unwrap()
        .items
        .into_iter()
        .filter(|agent| agent.sandbox_id == sandbox.id)
        .collect::<Vec<_>>();
    let [agent] = agents.as_slice() else {
        panic!("exactly the pinned slot Agent: {agents:?}");
    };
    assert_eq!(agent.origin, AgentOrigin::WorkspaceProfile { index: 0 });
    assert_eq!(agent.profile.id.as_str(), DEFAULT_AGENT_PROFILE_ID);
    assert_eq!(agent.status, status);
}

/// A logical instant past every quiet threshold of the fresh Sandbox.
fn quiet_after(seconds: u64) -> String {
    layer2_core::rfc3339_at(SystemTime::now() + Duration::from_secs(seconds))
}

async fn settings(fixture: &FencedNativeFixture) -> MongoPlatformSettingsStore {
    let database = fixture.database();
    MongoPlatformSettingsStore::open(database.client(), database.name())
        .await
        .unwrap()
}

async fn assert_pausing(fixture: &FencedNativeFixture, sandbox: &Sandbox, started: usize) {
    assert_eq!(
        fixture.stored(&sandbox.id).await.status,
        SandboxStatus::Pausing
    );
    assert_published_slot(fixture, sandbox, started, AgentStatus::Paused).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn prepaid_funding_pause_admits_the_published_roster() {
    let fixture = FencedNativeFixture::new_managed(Vec::new()).await;
    let (active, started) = ready_roster(&fixture).await;
    fixture
        .store
        .schedule_sandbox_lifecycle(SandboxLifecycleCommand::pause_for_prepaid_funding(
            active.id.clone(),
            active.owner.clone(),
            layer2_core::now_rfc3339(),
            Some("funding unavailable".into()),
            active.revision,
        ))
        .await
        .unwrap();
    assert_pausing(&fixture, &active, started).await;
    fixture.finish().await;
}

/// Install an exhausted platform budget, as a metering sweep records it.
async fn install_spend_stop(fixture: &FencedNativeFixture) {
    let settings = settings(fixture).await;
    let current = settings.read().await.unwrap();
    let mut stopped = current.settings;
    stopped.model_budget = BudgetSettings {
        enabled: true,
        owners: vec![OwnerBudgetPolicy {
            owner: SubjectId::new("unrelated-budget-owner"),
            policy: BudgetPolicy {
                owner_day_limit: 1000,
                turn_limit: 100,
                max_calls_per_turn: 10,
                day_timezone: "UTC".into(),
                input_token_units: 1,
                output_token_units: 1,
                max_unobserved_units: 1,
                usage_timeout_seconds: 60,
            },
        }],
        platform: Some(PlatformBudgetPolicy {
            period_cap: 1000,
            period_start: "2026-01-01T00:00:00Z".into(),
            period_end: "2100-01-01T00:00:00Z".into(),
            warning_percent: 80,
            stop_percent: 100,
            protected_reserve: 0,
            lag_allowance: 0,
            cloud: Some(CloudSpendPolicy {
                run_rate_units_per_day: 1,
                max_observation_age_seconds: 3600,
            }),
        }),
        ..Default::default()
    };
    settings.replace(current.revision, &stopped).await.unwrap();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    fixture
        .store
        .record_cloud_observation(
            CloudObservationInput {
                observed_through: now,
                units: 1000,
            },
            now,
        )
        .await
        .unwrap();
    fixture.store.evaluate_period(now).await.unwrap();
}

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
fn platform_spend_stop_admits_the_published_roster() {
    crate::dependency_test_support::on_test_stack(|| async {
        let fixture = FencedNativeFixture::new_managed(Vec::new()).await;
        let (active, started) = ready_roster(&fixture).await;
        install_spend_stop(&fixture).await;
        let outcome = fixture
            .store
            .schedule_inactivity_pause(SandboxInactivityPauseRequest {
                sandbox_id: active.id.clone(),
                requested_at: quiet_after(120),
                pause_after_seconds: 0,
                auto_pause_enabled: true,
                expected_policy_revision: None,
                cause: InactivityPauseCause::PlatformSpendStop,
            })
            .await
            .unwrap();
        assert_eq!(outcome, SandboxMaintenanceOutcome::Scheduled);
        assert_pausing(&fixture, &active, started).await;
        fixture.finish().await;
    });
}

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
fn operator_pause_idle_now_admits_the_published_roster() {
    crate::dependency_test_support::on_test_stack(|| async {
        let fixture = FencedNativeFixture::new_managed(Vec::new()).await;
        let (active, started) = ready_roster(&fixture).await;
        let settings = settings(&fixture).await;
        let current = settings.read().await.unwrap();
        let mut enabled = current.settings;
        enabled.inactivity.auto_pause_enabled = true;
        enabled.inactivity.grace_started_at = Some(layer2_core::now_rfc3339());
        let stored = settings.replace(current.revision, &enabled).await.unwrap();
        let threshold = stored.settings.inactivity.pause_after_seconds;
        // The operator request skips the enablement grace, never the threshold.
        let outcome = fixture
            .store
            .schedule_inactivity_pause(SandboxInactivityPauseRequest {
                sandbox_id: active.id.clone(),
                requested_at: quiet_after(threshold + 120),
                pause_after_seconds: threshold,
                auto_pause_enabled: true,
                expected_policy_revision: Some(stored.revision),
                cause: InactivityPauseCause::OperatorInactivity,
            })
            .await
            .unwrap();
        assert_eq!(outcome, SandboxMaintenanceOutcome::Scheduled);
        assert_pausing(&fixture, &active, started).await;
        fixture.finish().await;
    });
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn checkpoint_capture_begin_admits_the_published_roster() {
    let fixture = FencedNativeFixture::new_managed(Vec::new()).await;
    let (active, started) = ready_roster(&fixture).await;
    let at = quiet_after(300);
    let mut next = active.clone();
    next.begin_checkpoint_capture(at.clone()).unwrap();
    fixture
        .store
        .commit_sandbox_lifecycle(SandboxLifecycleMutation {
            guard: SandboxMutationGuard::capture(&active),
            sandbox: next,
            agents: vec![],
            agent_scope: SandboxLifecycleAgentScope::Touched,
            appended_at: at,
            events: vec![],
        })
        .await
        .unwrap();
    let begun = fixture.stored(&active.id).await;
    assert!(begun.lifecycle.checkpoint_capture.is_some());
    assert_published_slot(&fixture, &active, started, AgentStatus::Ready).await;
    fixture.finish().await;
}
