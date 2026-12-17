//! The live inactivity policy scenario in sequential phases.
//!
//! Each phase and its large child is allocated by a synchronous constructor.
//! An async caller that boxes a child still reserves the child's construction
//! temporary in its own debug poll frame, so the provisioning poll frame has
//! returned before either policy sweep runs.
use super::*;

use crate::sandbox::worker_tests::native_suspension_tests::FencedNativeFixture;
use futures_util::future::LocalBoxFuture;

pub(super) fn open_fixture() -> LocalBoxFuture<'static, FencedNativeFixture> {
    Box::pin(FencedNativeFixture::new())
}

/// Create and drive a Sandbox Active, then seed its Ready Agent.
pub(super) fn provision_active<'a>(
    fixture: &'a FencedNativeFixture,
    image: &'a str,
) -> LocalBoxFuture<'a, (Sandbox, SystemTime)> {
    Box::pin(provision_active_phase(fixture, image))
}

/// Sweep under the 900 s and then the 600 s live policy.
pub(super) fn sweep_live_policy<'a>(
    fixture: &'a FencedNativeFixture,
    image: &'a str,
    active: &'a Sandbox,
    now: SystemTime,
) -> LocalBoxFuture<'a, ()> {
    Box::pin(sweep_live_policy_phase(fixture, image, active, now))
}

fn create_sandbox(fixture: &FencedNativeFixture) -> LocalBoxFuture<'_, Sandbox> {
    Box::pin(fixture.create_without_bootstrap_agents())
}

fn drive_active<'a>(
    fixture: &'a FencedNativeFixture,
    id: &'a SandboxId,
    image: &'a str,
) -> LocalBoxFuture<'a, Sandbox> {
    Box::pin(fixture.drive(id, SandboxStatus::Active, image))
}

fn sweep_at(
    reconciler: &SandboxReconciler,
    now: SystemTime,
) -> LocalBoxFuture<'_, Result<bool, layer2_core::sandbox::store::SandboxStoreError>> {
    Box::pin(reconciler.run_due(now))
}

async fn provision_active_phase(
    fixture: &FencedNativeFixture,
    image: &str,
) -> (Sandbox, SystemTime) {
    use layer2_core::sandbox::store::{AgentLogStore, AgentStore};
    use layer2_core::sandbox::AgentLogKind;

    let created = create_sandbox(fixture).await;
    let active = drive_active(fixture, &created.id, image).await;
    let now = SystemTime::now();
    assert!(active
        .lifecycle
        .home
        .as_ref()
        .unwrap()
        .native_pool
        .as_ref()
        .unwrap()
        .claim
        .is_some());
    let mut agent = lifecycle_queue_tests::ready_agent(&active, now);
    agent.conversation.runtime_generation = active.runtime.as_ref().unwrap().provision_generation;
    fixture.store.create_agent(agent.clone()).await.unwrap();
    fixture
        .store
        .append_agent_log(
            &agent.id,
            rfc3339_at(now),
            AgentLogKind::ConversationOpened {
                conversation_id: agent.conversation.conversation_id.clone().unwrap(),
                runtime_generation: agent.conversation.runtime_generation.unwrap(),
            },
        )
        .await
        .unwrap();
    assert_eq!(
        fixture
            .store
            .get_agent(&agent.id)
            .await
            .unwrap()
            .unwrap()
            .conversation
            .last_seq,
        1
    );
    (active, now)
}

async fn sweep_live_policy_phase(
    fixture: &FencedNativeFixture,
    image: &str,
    active: &Sandbox,
    now: SystemTime,
) {
    use layer2_core::{ActivityService, PlatformSettingsService, PlatformSettingsStore};

    let database = fixture.database();
    let config = crate::config::configured_fixture(&[("CHRONO_SANDBOX_IMAGE", image)]).unwrap();
    let stores = crate::store::MongoStores::open(
        database.client().clone(),
        database.name(),
        &config.deployment_id,
        &config.auth_encryption_key,
        config.activity_retention,
        Arc::new(crate::store::RetiredCheckpointStorage),
        (&config.runtime.sandbox_image, None),
    )
    .await
    .unwrap();
    let initial = stores.settings.read().await.unwrap();
    let mut settings = initial.settings;
    settings.inactivity.auto_pause_enabled = true;
    settings.inactivity.pause_after_seconds = 900;
    settings.inactivity.grace_started_at = Some(rfc3339_at(now - Duration::from_secs(3600)));
    let initial = stores
        .settings
        .replace(initial.revision, &settings)
        .await
        .unwrap();
    let policy = Arc::new(crate::sandbox::LiveSandboxPolicy::new(
        Arc::new(PlatformSettingsService::new(
            stores.settings.clone(),
            ActivityService::new(stores.activity.clone()),
        )),
        fixture.policy().baseline_services,
    ));
    assert_eq!(
        policy
            .current_sandbox_policy()
            .await
            .unwrap()
            .inactivity_pause_after_seconds,
        900
    );
    let reconciler = SandboxReconciler::new(
        fixture.store.clone(),
        fixture.adapter(image),
        policy.clone(),
        "test".into(),
    );
    assert!(sweep_at(&reconciler, now + Duration::from_secs(800))
        .await
        .unwrap());
    assert_eq!(
        fixture.stored(&active.id).await.status,
        SandboxStatus::Active
    );
    settings.inactivity.pause_after_seconds = 600;
    let updated = stores
        .settings
        .replace(initial.revision, &settings)
        .await
        .unwrap();
    assert_eq!(updated.revision, initial.revision + 1);
    assert_eq!(
        policy
            .current_sandbox_policy()
            .await
            .unwrap()
            .inactivity_pause_after_seconds,
        600
    );
    assert!(sweep_at(&reconciler, now + Duration::from_secs(800))
        .await
        .unwrap());
    let pausing = fixture.stored(&active.id).await;
    assert_eq!(pausing.status, SandboxStatus::Pausing);
    assert!(pausing
        .lifecycle
        .paused_notice
        .unwrap()
        .contains("10 minutes"));
    fixture.finish().await;
}
