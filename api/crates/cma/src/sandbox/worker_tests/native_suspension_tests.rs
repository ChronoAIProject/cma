use super::*;
use crate::sandbox::reconciliation::SandboxReconciler;
use layer2_core::sandbox::lifecycle::OpExecPhase;
use layer2_core::sandbox::store::{AgentStore, WorkspaceStore};
use layer2_core::sandbox::AgentStatus;
#[path = "native_suspension_tests/binding_authority_api.rs"]
pub(super) mod api;
mod backend;
mod binding_retirement_tests;
mod command_revive;
mod custom_runtime_tests;
mod fenced_retained_retirement;
#[path = "native_suspension_tests/binding_authority_fixture.rs"]
mod fixture;
mod nonexecuting_recovery_tests;
mod recovery_request_tests;
mod recovery_tests;
mod reopen_retirement_tests;
mod reserved_recovery_tests;
mod retained_reopen_tests;
mod retire_action_matrix_tests;
mod retirement_case6;
#[path = "native_suspension_tests/binding_authority_transport.rs"]
mod transport;
pub(crate) use retirement_case6::exercise_native_retirement_finality;
pub(crate) use retirement_case6::faults::RecordingRetirementProvider;
pub(crate) use retirement_case6::sealed_retirement_worker;
mod retirement_credentials_tests;
mod retirement_retry_tests;
mod retirement_tests;
mod reviewer_boundary_retained;
mod runtime_update_tests;
pub(crate) use runtime_update_tests::exercise_runtime_update_reopen_http;
mod scheduling_tests;
mod service_access;
mod status_reuse_tests;
use backend::NativeBackend;
pub(super) use nonexecuting_recovery_tests::fenced_native::FencedNativeFixture;

/// The native pool fixture provisions this digest-pinned image.
pub(in crate::sandbox::worker_tests) fn runtime_image() -> String {
    format!("registry.example/runtime@sha256:{}", "a".repeat(64))
}

fn revive_admitted(sandbox: &Sandbox) -> bool {
    sandbox.status == SandboxStatus::Reviving
        && sandbox.in_flight_operation().is_some_and(|lease| {
            lease.op_kind == MajorOpKind::ReviveSandbox && lease.phase == OpExecPhase::Executing
        })
        && sandbox.retained_runtime_binding().is_some_and(|runtime| {
            sandbox
                .retained_home_recovery()
                .is_some_and(|home| runtime.provision_generation == Some(home.source_generation))
        })
}

struct Fixture {
    harness: Harness,
    homes: Arc<home_tests::Homes>,
    backend: NativeBackend,
    reopen_output_refusal: bool,
    park_runtime_update_sandbox: Option<SandboxId>,
    retry_delay: Duration,
}
impl Fixture {
    async fn new() -> Self {
        let harness = Harness::new(vec![], 0, Duration::from_secs(60)).await;
        let homes = home_tests::Homes::new(&harness);
        let backend = NativeBackend::new(harness.backend.clone());
        backend
            .retirement_records
            .store
            .set(harness.store.clone())
            .ok()
            .unwrap();
        Self {
            harness,
            homes,
            backend,
            reopen_output_refusal: false,
            park_runtime_update_sandbox: None,
            retry_delay: Duration::from_secs(5),
        }
    }

    async fn native() -> Self {
        let mut fixture = Self::new().await;
        fixture.backend.pools = Some(super::native_pool_tests::pools(&fixture.harness, &[]));
        fixture
    }
    fn home_policy(&self) -> layer3_adapter::HomeVolumePolicy {
        if self.backend.pools.is_some() {
            layer3_adapter::HomeVolumePolicy {
                mode: layer3_adapter::HomeVolumeMode::NativeVctFullHomeV2,
                storage_class: "storage".into(),
                capacity_gib: 64,
                template_name: String::new(),
                template_generation: String::new(),
            }
        } else {
            home_tests::home_policy()
        }
    }
    fn adapter(&self, image: &str) -> Arc<dyn SandboxAdapter> {
        let mut config = CodexSandboxSpec::default();
        config.deployment.image.uri = image.into();
        let homes: Arc<dyn layer3_adapter::HomeVolumeStore> = match &self.backend.pools {
            Some(pool) => pool.clone(),
            None => self.homes.clone(),
        };
        *self.backend.retirement_home.lock().unwrap() = Some(homes.clone());
        Arc::new(CodexAdapter::with_backend(self.backend.clone(), config).with_home_volumes(homes))
    }
    async fn step(&self, sandbox: &SandboxId, now: SystemTime, image: &str) {
        let adapter = self.adapter(image);
        SandboxReconciler::new(
            self.harness.store.clone(),
            adapter.clone(),
            Arc::new(self.harness.policy.clone()),
            "test".into(),
        )
        .initialize(now)
        .await
        .unwrap();
        let mut config =
            SandboxWorkerConfig::new("restarted", "test", image, self.harness.policy.clone())
                .with_home_policy(Some(self.home_policy()));
        config.retry_delay = self.retry_delay;
        config.reopen_output_refusal_enabled = self.reopen_output_refusal;
        config.park_runtime_update_sandbox = self.park_runtime_update_sandbox.clone();
        let worker = SandboxWorker::new(
            SandboxWorkerDependencies {
                store: self.harness.store.clone(),
                adapter: adapter.clone(),
                credentials: self.harness.credentials.clone(),
                workspaces: Arc::new(WorkspaceRecorder {
                    actions: self.harness.actions.clone(),
                }),
                registry: self.harness.registry.clone(),
            },
            config,
        );
        let progressed = worker.run_one(sandbox, now).await.unwrap();
        let stored = self.harness.stored(sandbox).await;
        assert!(
            progressed || stamp_time(&stored.work.ready_at) > now,
            "worker did not claim work at {now:?}: status={:?}, work={:?}, failure={:?}",
            stored.status,
            stored.work,
            stored.failure
        );
    }
    async fn drive(
        &self,
        id: &SandboxId,
        now: &mut SystemTime,
        status: SandboxStatus,
        image: &str,
    ) -> Sandbox {
        for _ in 0..20 {
            let sandbox = self.harness.stored(id).await;
            if sandbox.status == status {
                return sandbox;
            }
            assert_ne!(
                sandbox.status,
                SandboxStatus::Failed,
                "{:?}",
                sandbox.failure
            );
            *now += Duration::from_secs(6);
            *now = (*now).max(stamp_time(&sandbox.work.ready_at));
            self.step(id, *now, image).await;
        }
        let stored = self.harness.stored(id).await;
        panic!(
            "lifecycle did not reach {status:?}: status={:?}, work={:?}, failure={:?}",
            stored.status, stored.work, stored.failure
        );
    }
    async fn pause(&self, active: &Sandbox, now: &mut SystemTime) -> Sandbox {
        self.harness
            .store
            .schedule_sandbox_lifecycle(SandboxLifecycleCommand::pause(
                active.id.clone(),
                active.owner.clone(),
                rfc3339_at(*now),
                None,
            ))
            .await
            .unwrap();
        self.drive(&active.id, now, SandboxStatus::Paused, &runtime_image())
            .await
    }
}

#[path = "native_suspension_tests/fenced_pause_revive.rs"]
mod fenced_pause_revive;

async fn retire_suspended_member(lost_suspend_response: bool) {
    use crate::sandbox::native_retire::terminal_agent;
    use crate::sandbox::runtime_attachment::retained_runtime_request;
    use crate::store::MongoSandboxStore;
    use layer2_core::sandbox::store::{SandboxStore, SandboxTransactionStore};
    use layer3_adapter::RuntimeTransitionAction;

    let mut parent = MongoSandboxStore::retained_pause_fixture_sandbox();
    let native = fixture::NativeFixture::new(&mut parent).await;
    native.transport.allow_suspend_detach();
    let source = parent.runtime.as_ref().unwrap().clone();
    let home = parent.lifecycle.home.as_ref().unwrap().clone();
    let attachment = home.attachment().unwrap();
    let at = layer2_core::now_rfc3339();
    let mut agent = lifecycle_queue_tests::ready_agent(&parent, SystemTime::now());
    agent.conversation.runtime_generation = source.provision_generation;
    let now_ms = mongodb::bson::DateTime::now().timestamp_millis();
    let pause = retirement_tests::retirement_fixture_lease(
        &parent,
        MajorOpKind::PauseSandbox,
        "fixture-member",
        now_ms,
    );
    parent.begin_pause(at.clone(), None, pause.clone()).unwrap();
    let request = retained_runtime_request(&parent, &source, "test").unwrap();
    let effect = pause
        .effect_keys(parent.id.as_str())
        .supervisor_operation_key("pause.suspend");
    let permit = native
        .adapter
        .prepare_runtime_transition(&request, effect.as_str(), RuntimeTransitionAction::Suspend)
        .await
        .unwrap();
    {
        // The provider can acknowledge the mode patch while the old Pod exists.
        // A worker can publish Paused only after its separate readback completes.
        let send = async {
            native
                .adapter
                .suspend_runtime_with_permit(&request, &permit)
                .await?;
            native.adapter.verify_suspended_runtime(&request).await
        };
        tokio::pin!(send);
        tokio::select! {
            applied = tokio::time::timeout(Duration::from_secs(10), fenced_retained_retirement::wait_for_suspend(&native)) => {
                applied.expect("provider must apply Suspend while the original Pod is held");
            },
            result = &mut send => panic!("Suspend finished before original Pod removal: {result:?}"),
        }
        assert!(native
            .api
            .state
            .lock()
            .unwrap()
            .rows
            .remove(api::POD)
            .is_some());
        if !lost_suspend_response {
            send.await.unwrap();
            parent
                .complete_lifecycle_runtime_suspension(
                    &pause.owner_member,
                    pause.op_fence,
                    at.clone(),
                )
                .unwrap();
        }
    }
    if lost_suspend_response {
        assert_eq!(parent.status, SandboxStatus::Pausing);
        assert_eq!(parent.runtime.as_ref(), Some(&source));
    } else {
        assert_eq!(parent.status, SandboxStatus::Paused);
        assert_eq!(parent.retained_runtime_binding(), Some(&source));
    }

    let store = Arc::new(InMemorySandboxStore::default());
    parent.revision = 1;
    store.create_sandbox(parent.clone()).await.unwrap();
    let retiring = store.admit_operator_retirement(&parent, &at).await.unwrap();
    let seal = retiring.in_flight_operation().unwrap();
    assert_eq!(seal.op_kind, MajorOpKind::RetireSandbox);
    assert!(seal.op_fence > pause.op_fence);
    assert_eq!(retiring.lifecycle.home, Some(home));
    let start = {
        let mut state = native.api.state.lock().unwrap();
        let id = parent.id.clone();
        state.before_delete = Some(Box::new(move || {
            let store = store.clone();
            let id = id.clone();
            Box::pin(async move {
                let current = store.get_sandbox(&id).await.unwrap().unwrap();
                assert_eq!(current.status, SandboxStatus::Retiring);
                assert!(!current.lifecycle.home.unwrap().released);
            })
        }));
        state.calls.len()
    };
    let original = crate::sandbox::home::native_retirement_cleanup(&attachment).unwrap();
    let pools = native
        .adapter
        .native_pools_for_home(&original.request.home)
        .unwrap()
        .unwrap();
    let plan = pools.plan_cleanup(&original).await.unwrap();
    pools.cleanup(&plan).await.unwrap();
    native
        .adapter
        .home_volumes()
        .unwrap()
        .confirm_allocation_absent(&attachment)
        .await
        .unwrap();
    {
        let state = native.api.state.lock().unwrap();
        let deleted: Vec<_> = state.calls[start..]
            .iter()
            .filter(|(method, _)| method == "DELETE")
            .map(|(_, path)| path.as_str())
            .collect();
        assert_eq!(deleted, [native.claim_path.as_str(), api::MEMBER]);
        for path in [api::MEMBER, api::POD, api::VOLUME] {
            assert!(!state.rows.contains_key(path));
        }
    }
    let (terminal, logs) = terminal_agent(&agent, &at).unwrap();
    assert_eq!(terminal.status, AgentStatus::Deleted);
    assert_eq!(
        terminal.conversation.conversation_id,
        agent.conversation.conversation_id
    );
    assert_eq!(terminal.work.receipts, agent.work.receipts);
    assert!(matches!(
        logs.last().unwrap().kind,
        layer2_core::sandbox::AgentLogKind::Deleted
    ));
}

#[tokio::test]
async fn deleting_a_paused_native_sandbox_removes_its_crd_before_releasing_the_home() {
    retire_suspended_member(false).await;
}

#[tokio::test]
async fn retirement_after_lost_suspend_response_deletes_the_stopped_crd_and_settles_agents() {
    retire_suspended_member(true).await;
}
