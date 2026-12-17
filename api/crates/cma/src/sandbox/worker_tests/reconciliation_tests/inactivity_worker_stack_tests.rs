//! Production inactivity test on Tokio workers with a requested stack of 2 MiB
//! for `continuous_reconciliation_uses_live_inactivity_policy`. The selector's
//! fixture provisions the Sandbox Active with a Ready Agent and writes the
//! live platform policy on a joined large-stack thread against the setup
//! runtime. The measured workers run only the supervised reconciler's batch
//! task body: `BackgroundWork::run_resumable` over a boxed
//! `run_due_supervised`, entered through the test-built `run_due` shim with
//! the selector's clock and no placement. Each sweep walks `Sweep::step` into
//! `step_maintenance`. Under the 900 s policy the Sandbox is not eligible;
//! under the live 600 s policy `schedule_inactivity_pause` reaches
//! `schedule_receipt` and persists the Pause admission. The sweep's own pause
//! decision events are the debugger-free markers.
use super::*;
use crate::background::{BackgroundBudget, BackgroundWork};
use crate::dependency_test_support::worker_stack::{
    on_workers, record_environment, setup_runtime, Capture, Site, Workers, TWO_MIB,
};
use crate::sandbox::worker_tests::native_suspension_tests::{runtime_image, FencedNativeFixture};
use layer2_core::sandbox::lifecycle::MajorOpKind;
use layer2_core::sandbox::store::{AgentLogStore, AgentStore, SandboxStoreError};
use layer2_core::sandbox::AgentLogKind;
use layer2_core::{ActivityService, PlatformSettingsService, PlatformSettingsStore};

const FIXTURE_STACK: usize = 64 * 1024 * 1024;
const DECISION: &str = "automatic sandbox pause decision";

/// Runs the witness body on a joined large-stack thread. Fixture futures are
/// polled there with `Runtime::block_on` on the setup runtime; only the
/// production batch body is spawned onto the measured workers.
fn on_fixture_thread(body: fn()) {
    std::thread::Builder::new()
        .name("worker-stack-fixture-thread".into())
        .stack_size(FIXTURE_STACK)
        .spawn(body)
        .unwrap()
        .join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
}

/// The selector's provisioned Active Sandbox with one Ready Agent whose
/// conversation opened at the returned instant.
async fn provision_active(fixture: &FencedNativeFixture, image: &str) -> (Sandbox, SystemTime) {
    let created = fixture.create_without_bootstrap_agents().await;
    let active = fixture
        .drive(&created.id, SandboxStatus::Active, image)
        .await;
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

/// One reconciliation batch as `spawn_supervised` spawns it: the batch task
/// awaits `BackgroundWork::run_resumable` over a boxed sweep.
fn sweep(
    workers: &Workers,
    what: &'static str,
    reconciler: Arc<SandboxReconciler>,
    at: SystemTime,
) -> (Result<Option<bool>, SandboxStoreError>, (String, Site)) {
    let work = BackgroundWork::new(
        BackgroundBudget::new(),
        "sandbox_reconciliation",
        Duration::from_secs(30),
        Duration::from_secs(15),
    );
    on_workers(
        workers,
        what,
        Box::pin(async move {
            work.run_resumable(|| Box::pin(reconciler.run_due(at)))
                .await
        }),
    )
}

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
fn live_inactivity_policy_admits_pause_on_two_mib_reconciliation_workers() {
    record_environment("sandbox-inactivity");
    on_fixture_thread(inactivity_witness);
}

fn inactivity_witness() {
    let setup = setup_runtime();
    let image = runtime_image();
    let fixture = setup.block_on(FencedNativeFixture::new());
    let (active, now) = setup.block_on(provision_active(&fixture, &image));
    let (stores, mut settings, initial, policy) = setup.block_on(async {
        let database = fixture.database();
        let config =
            crate::config::configured_fixture(&[("CHRONO_SANDBOX_IMAGE", &image)]).unwrap();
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
        (stores, settings, initial, policy)
    });
    let reconciler = Arc::new(SandboxReconciler::new(
        fixture.store.clone(),
        fixture.adapter(&image),
        policy.clone(),
        "test".into(),
    ));
    let capture = Capture::install();
    let workers = Workers::new(TWO_MIB);
    let id = active.id.to_string();
    let at = now + Duration::from_secs(800);

    let (first, entry) = sweep(&workers, "sandbox-inactivity-900", reconciler.clone(), at);
    assert_eq!(first.unwrap(), Some(true));
    let mut sites = vec![entry];
    sites.extend(capture.sites(
        "sandbox-inactivity-900",
        DECISION,
        &[
            ("sandbox_id", id.as_str()),
            ("threshold_seconds", "900"),
            ("outcome", "NotEligible"),
        ],
    ));
    setup.block_on(async {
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
    });

    let (second, entry) = sweep(&workers, "sandbox-inactivity-600", reconciler, at);
    assert_eq!(second.unwrap(), Some(true));
    sites.push(entry);
    sites.extend(capture.sites(
        "sandbox-inactivity-600",
        DECISION,
        &[
            ("sandbox_id", id.as_str()),
            ("threshold_seconds", "600"),
            ("outcome", "Scheduled"),
        ],
    ));
    setup.block_on(async {
        let pausing = fixture.stored(&active.id).await;
        assert_eq!(pausing.status, SandboxStatus::Pausing);
        assert!(pausing
            .lifecycle
            .paused_notice
            .as_deref()
            .unwrap()
            .contains("10 minutes"));
        let pause = pausing
            .in_flight_operation()
            .expect("the persisted Pause admission");
        assert_eq!(pause.op_kind, MajorOpKind::PauseSandbox);
        eprintln!(
            "worker-stack sandbox-inactivity admitted sandbox={} operation={} revision={}",
            pausing.id, pause.op_id, pausing.revision
        );
        fixture.finish().await;
    });
    workers.verify(sites);
}
