//! A platform spend stop pauses keep-alive and agentless Sandboxes inside the
//! maintenance transaction (decision 26), leaves the owner's preference alone
//! and never pauses busy work.
use super::*;
use layer2_core::budget::{
    BudgetSettings, CloudObservationInput, CloudSpendPolicy, PlatformBudgetPolicy,
    PlatformSpendLedger,
};
use layer2_core::sandbox::store::{InactivityPauseCause, SandboxSessionStore};
use layer2_core::sandbox::PLATFORM_SPEND_PAUSE_NOTICE;

pub(super) async fn install_stop(store: &MongoSandboxStore) {
    let settings = layer2_core::PlatformSettings {
        model_budget: BudgetSettings {
            enabled: true,
            owners: vec![layer2_core::budget::OwnerBudgetPolicy {
                owner: layer2_core::SubjectId::new("unrelated-budget-owner"),
                policy: layer2_core::budget::BudgetPolicy {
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
        },
        ..Default::default()
    };
    settings.model_budget.validate().unwrap();
    store
        .budget_settings
        .update_one(
            doc! {"_id": "platform"},
            doc! {
                "$set": {"settings": mongodb::bson::serialize_to_bson(&settings).unwrap()},
                "$inc": {"revision": 1_i64},
            },
        )
        .await
        .unwrap();
    let now = layer2_core::seconds_from_rfc3339(LATER).unwrap();
    store
        .record_cloud_observation(
            CloudObservationInput {
                observed_through: now,
                units: 1000,
            },
            now,
        )
        .await
        .unwrap();
    store.evaluate_period(now).await.unwrap();
}

fn platform_stop(id: &SandboxId) -> SandboxInactivityPauseRequest {
    SandboxInactivityPauseRequest {
        sandbox_id: id.clone(),
        requested_at: LATER.into(),
        pause_after_seconds: 0,
        auto_pause_enabled: true,
        expected_policy_revision: None,
        cause: InactivityPauseCause::PlatformSpendStop,
    }
}

pub(super) fn workspace(sandbox: &Sandbox) -> Workspace {
    Workspace {
        id: WorkspaceId(format!("wks_{}", sandbox.id)),
        sandbox_id: sandbox.id.clone(),
        owner: sandbox.owner.clone(),
        origin: WorkspaceOrigin::Manual,
        profile: WorkspaceProfileSnapshot {
            id: WorkspaceProfileId("wkp_platform_stop".into()),
            revision: 1,
            digest: "d".repeat(64),
            content: WorkspaceProfileContent {
                location: WorkspaceLocation::Directory {
                    name: "stop".into(),
                },
                name: "stop".into(),
                setup_commands: vec![],
                agent_profiles: vec![],
            },
        },
        name: "stop".into(),
        path: "/home/cma/stop".into(),
        source: WorkspaceSource::Empty,
        resolved_commit: Some("a".repeat(40)),
        status: WorkspaceStatus::Ready,
        work: WorkspaceWorkState::new(IDLE_AT.into()),
        next_worktree_number: 1,
        created_at: IDLE_AT.into(),
        ready_at: Some(IDLE_AT.into()),
        failed: None,
        removed_at: None,
        revision: 1,
    }
}

/// Pin one exact Agent Profile revision on a quiet Ready Workspace. The manual
/// Ready Agent supplies activity evidence but never fills the pinned slot; the
/// complete fixture adds the quiet settled Agent admitted for that slot.
pub(super) async fn pinned_roster(
    store: &MongoSandboxStore,
    id: &str,
    complete: bool,
) -> (Sandbox, Vec<Agent>) {
    // The route admits Pause for the placement owner of the Sandbox's shard.
    store.install_sandbox_admission_routing_fixture().unwrap();
    // A numbered Pause needs the parent's native home and its pooled runtime,
    // as the lifecycle Pause fixture records them.
    let mut parent = active_sandbox(id);
    let home =
        crate::store::sandbox_mongo_integration_tests::native_home_fixture::native_home(&parent.id);
    let image = home
        .native_pool
        .as_ref()
        .unwrap()
        .request
        .pool
        .spec
        .image
        .uri
        .clone();
    parent.runtime = Some(RuntimeBinding {
        boot_id: Some("a".repeat(32)),
        runtime_id: "agent-sandbox:member:controller-fixture".into(),
        runtime_version: image,
        provision_generation: Some(1),
        bound_at: IDLE_AT.into(),
    });
    if let Some(current) = parent.credential.current.as_mut() {
        current.expires_at = "2099-01-01T00:00:00Z".into();
    }
    parent.lifecycle.home = Some(Box::new(home));
    parent.work = layer2_core::sandbox::SandboxWorkState::settled(IDLE_AT.into());
    store.create_sandbox(parent.clone()).await.unwrap();
    let manual = ready_agent(&parent, &format!("agt_{id}_manual"));
    let mut slot = ready_agent(&parent, &format!("agt_{id}_slot"));
    let mut pinned = workspace(&parent);
    let pin = layer2_core::profiles::AgentProfileRef {
        id: slot.profile.id.clone(),
        revision: slot.profile.revision,
    };
    pinned.profile.content.agent_profiles.push(pin);
    let digest = layer2_core::profiles::content_digest(&pinned.profile.content);
    pinned.profile.digest = digest.unwrap();
    slot.origin = AgentOrigin::WorkspaceProfile { index: 0 };
    slot.creation_key = format!("workspace-profile:{}:0", pinned.id);
    store.create_workspace(pinned).await.unwrap();
    insert_agent(store, &manual, IDLE_AT).await;
    let mut agents = vec![manual];
    if complete {
        insert_agent(store, &slot, IDLE_AT).await;
        agents.push(slot);
    }
    (parent, agents)
}

/// Read every row a Pause publication touches at majority read concern.
pub(super) async fn majority_rows(
    store: &MongoSandboxStore,
) -> Vec<(String, Vec<mongodb::bson::Document>)> {
    let mut rows = Vec::new();
    for collection in [
        &store.sandboxes,
        &store.lifecycle_operations,
        &store.workspaces,
        &store.worktrees,
        &store.agents,
        &store.agent_log,
        &store.sandbox_events,
    ] {
        let documents: Vec<mongodb::bson::Document> = collection
            .find(doc! {})
            .sort(doc! {"_id": 1})
            .read_concern(mongodb::options::ReadConcern::majority())
            .await
            .unwrap()
            .try_collect()
            .await
            .unwrap();
        rows.push((collection.name().to_owned(), documents));
    }
    rows
}

pub(super) fn preparing_workspace(sandbox: &Sandbox) -> Workspace {
    let mut workspace = workspace(sandbox);
    workspace.status = WorkspaceStatus::Preparing;
    workspace.work = WorkspaceWorkState::new(IDLE_AT.into());
    workspace.resolved_commit = None;
    workspace.ready_at = None;
    workspace
}

async fn assert_platform_pause(store: &MongoSandboxStore, before: &Sandbox) {
    assert_eq!(
        store
            .schedule_inactivity_pause(platform_stop(&before.id))
            .await
            .unwrap(),
        SandboxMaintenanceOutcome::Scheduled
    );
    let paused = store.get_sandbox(&before.id).await.unwrap().unwrap();
    assert_eq!(paused.status, SandboxStatus::Pausing);
    assert_eq!(
        paused.lifecycle.paused_notice.as_deref(),
        Some(PLATFORM_SPEND_PAUSE_NOTICE)
    );
    assert_eq!(
        paused.profile, before.profile,
        "the preference is unchanged"
    );
}

async fn assert_not_paused(store: &MongoSandboxStore, sandbox: &Sandbox) {
    assert_eq!(
        store
            .schedule_inactivity_pause(platform_stop(&sandbox.id))
            .await
            .unwrap(),
        SandboxMaintenanceOutcome::NotEligible,
        "{}",
        sandbox.id
    );
    assert_eq!(
        store
            .get_sandbox(&sandbox.id)
            .await
            .unwrap()
            .unwrap()
            .status,
        SandboxStatus::Active
    );
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn a_platform_stop_pauses_a_keep_alive_sandbox_and_keeps_its_preference() {
    let (client, name, store) = database().await;
    store.install_sandbox_admission_routing_fixture().unwrap();
    install_stop(&store).await;
    let (sandbox, _) = fixture(&store, "sbx_stop_always_on").await;
    let always_on = store
        .set_sandbox_always_on(sandbox.id.clone(), sandbox.revision, true)
        .await
        .unwrap();
    let mut inactivity = pause(&always_on.id);
    inactivity.auto_pause_enabled = true;
    assert_eq!(
        store.schedule_inactivity_pause(inactivity).await.unwrap(),
        SandboxMaintenanceOutcome::NotEligible
    );
    assert_platform_pause(&store, &always_on).await;
    assert_eq!(
        store
            .get_sandbox(&always_on.id)
            .await
            .unwrap()
            .unwrap()
            .profile
            .always_on,
        Some(true)
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn a_platform_stop_pauses_an_agentless_sandbox_unless_a_workspace_or_session_is_busy() {
    let (client, name, store) = database().await;
    install_stop(&store).await;
    let agentless = active_sandbox("sbx_stop_agentless");
    store.create_sandbox(agentless.clone()).await.unwrap();
    assert_eq!(
        store
            .preview_inactivity_pause(pause(&agentless.id))
            .await
            .unwrap(),
        SandboxMaintenanceOutcome::Scheduled
    );
    assert_platform_pause(&store, &agentless).await;

    let preparing = active_sandbox("sbx_stop_preparing");
    store.create_sandbox(preparing.clone()).await.unwrap();
    store
        .create_workspace(preparing_workspace(&preparing))
        .await
        .unwrap();
    assert_not_paused(&store, &preparing).await;

    let watched = active_sandbox("sbx_stop_session");
    store.create_sandbox(watched.clone()).await.unwrap();
    store
        .open_sandbox_session(&watched.id, "session-a", "2026-09-05T01:00:00Z")
        .await
        .unwrap();
    assert_not_paused(&store, &watched).await;

    // Quiet Agents do not make pending Workspace work interruptible either.
    let (setting_up, _) = fixture(&store, "sbx_stop_setup").await;
    let mut checked_out = preparing_workspace(&setting_up);
    checked_out.resolved_commit = Some("a".repeat(40));
    store.create_workspace(checked_out).await.unwrap();
    assert_not_paused(&store, &setting_up).await;
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn stale_stop_pause_request_cannot_pause_without_current_authority() {
    let (client, name, store) = database().await;
    let sandbox = active_sandbox("sbx_stale_stop");
    store.create_sandbox(sandbox.clone()).await.unwrap();
    assert_not_paused(&store, &sandbox).await;
    install_stop(&store).await;
    store
        .budget_settings
        .update_one(
            doc! {"_id": "platform"},
            doc! {
                "$set": {"settings.model_budget.platform.period_cap": 2000_i64},
                "$inc": {"revision": 1_i64},
            },
        )
        .await
        .unwrap();
    store
        .evaluate_period(layer2_core::seconds_from_rfc3339(LATER).unwrap())
        .await
        .unwrap();
    assert_not_paused(&store, &sandbox).await;
    client.database(&name).drop().await.unwrap();
}

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
fn platform_spend_stop_pause_requires_complete_pinned_roster() {
    crate::dependency_test_support::on_test_stack(|| async {
        use crate::store::sandbox_mongo_integration_tests::sandbox_lifecycle_tests;
        use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
        for complete in [false, true] {
            let (client, name, store) = database().await;
            install_stop(&store).await;
            let (parent, agents) = pinned_roster(&store, "sbx_stop_roster", complete).await;
            let current = store.get_sandbox(&parent.id).await.unwrap().unwrap();
            let always_on = store
                .set_sandbox_always_on(current.id.clone(), current.revision, true)
                .await
                .unwrap();
            let id = always_on.id.clone();
            // Keep-alive refuses ordinary inactivity, so only the stop branch remains.
            let mut inactivity = pause(&id);
            inactivity.auto_pause_enabled = true;
            assert_eq!(
                store.schedule_inactivity_pause(inactivity).await.unwrap(),
                SandboxMaintenanceOutcome::NotEligible
            );
            let before = majority_rows(&store).await;
            let result = store.schedule_inactivity_pause(platform_stop(&id)).await;
            let rows = majority_rows(&store).await;
            let reopened = MongoSandboxStore::open(&client, &name).await.unwrap();
            let after = reopened.get_sandbox(&id).await.unwrap().unwrap();
            let events = reopened.sandbox_events(&id, 0, 100).await.unwrap();
            if complete {
                assert_eq!(result, Ok(SandboxMaintenanceOutcome::Scheduled));
                assert_eq!(after.status, SandboxStatus::Pausing);
                assert_eq!(
                    after.lifecycle.paused_notice.as_deref(),
                    Some(PLATFORM_SPEND_PAUSE_NOTICE)
                );
                assert_eq!(
                    after.profile, always_on.profile,
                    "the preference is unchanged"
                );
                assert_eq!(after.profile.always_on, Some(true));
                let lease = after.in_flight_operation().unwrap();
                assert_eq!(lease.op_kind, MajorOpKind::PauseSandbox);
                assert_eq!(lease.phase, OpExecPhase::Executing);
                assert!(lease.op_fence > 0);
                assert_eq!(events.len(), 1);
                assert_eq!(
                    events[0].kind,
                    SandboxEventKind::StatusChanged {
                        from: SandboxStatus::Active,
                        to: SandboxStatus::Pausing,
                    }
                );
                assert_eq!(events[0].appended_at, LATER);
                sandbox_lifecycle_tests::assert_parked_cohort(&reopened, &agents, lease).await;
            } else {
                // The roster refusal rolls back the whole Pause publication.
                assert_eq!(result, Err(SandboxStoreError::Conflict));
                assert_eq!(rows, before);
                assert_eq!(after, always_on);
                assert_eq!(after.status, SandboxStatus::Active);
                assert!(after.in_flight_operation().is_none());
                assert!(events.is_empty());
            }
            client.database(&name).drop().await.unwrap();
        }
    });
}
