use super::native_pool_tests::NATIVE_POOL_FIXTURE_IMAGE;
use super::native_suspension_tests::FencedNativeFixture;
use super::*;
use layer2_core::sandbox::lifecycle::MajorOpKind;
use layer3_adapter::RuntimeProvisionRequest;
use std::future::Future;
use std::sync::Mutex;

mod bootstrap_agent;
mod held_abort;
mod phase_c_log;
mod phase_c_probe;
mod profile_roster;
mod public_pause;
pub(in crate::sandbox::worker_tests) mod ready_slot;
mod retained;
mod roster_entry_points;
mod roster_fixtures;
mod settled_lease;

pub(super) enum ColdAllocationInterruption {
    BeforeProviderCall,
    AfterProviderApply,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ColdAllocationAttempt {
    pub(super) sandbox_id: String,
    pub(super) allocation_key: String,
    pub(super) generation: u64,
    pub(super) applied: Option<RuntimeHandle>,
}

pub(super) struct ColdAllocationFault {
    next: Mutex<Option<ColdAllocationInterruption>>,
    attempts: Mutex<Vec<ColdAllocationAttempt>>,
}

impl ColdAllocationFault {
    pub(super) fn new(interruption: ColdAllocationInterruption) -> Self {
        Self {
            next: Mutex::new(Some(interruption)),
            attempts: Mutex::new(Vec::new()),
        }
    }

    // The registered worker commits the allocation marker before calling the adapter.
    pub(super) async fn provision(
        &self,
        request: &RuntimeProvisionRequest,
        effect: impl Future<Output = layer3_adapter::Result<RuntimeHandle>>,
    ) -> layer3_adapter::Result<RuntimeHandle> {
        let mut attempt = ColdAllocationAttempt {
            sandbox_id: request.spec.sandbox_id.clone(),
            allocation_key: request
                .native_allocation_key
                .clone()
                .expect("numbered Create must name its provider allocation"),
            generation: request.generation,
            applied: None,
        };
        let interruption = self.next.lock().unwrap().take();
        if matches!(
            interruption,
            Some(ColdAllocationInterruption::BeforeProviderCall)
        ) {
            self.attempts.lock().unwrap().push(attempt);
            return Err(layer3_adapter::AdapterError::Unavailable(
                "fixture stopped before provider dispatch".into(),
            ));
        }
        let handle = effect.await?;
        attempt.applied = Some(handle.clone());
        self.attempts.lock().unwrap().push(attempt);
        if matches!(
            interruption,
            Some(ColdAllocationInterruption::AfterProviderApply)
        ) {
            return Err(layer3_adapter::AdapterError::Unavailable(
                "fixture dropped the applied provider reply".into(),
            ));
        }
        Ok(handle)
    }

    pub(super) fn attempts(&self) -> Vec<ColdAllocationAttempt> {
        self.attempts.lock().unwrap().clone()
    }
}

/// A numbered cold Create mints credential generation 1, installs the Sandbox
/// software in its one Bootstrap carrying that credential, then publishes its
/// Workspace Profiles in index order before the Sandbox becomes Active.
#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn create_installs_before_credential_then_builds_workspaces_in_order() {
    use crate::sandbox::credential::SandboxCredentialCustody as _;
    use layer2_core::sandbox::store::{SandboxEventStore as _, WorkspaceStore as _};
    use mongodb::event::{command::CommandEvent, EventHandler};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::OnceLock;

    let mint_counter = Arc::new(OnceLock::<Arc<AtomicUsize>>::new());
    let workspace_inserts = Arc::new(Mutex::new(Vec::new()));
    let events = {
        let mint_counter = mint_counter.clone();
        let workspace_inserts = workspace_inserts.clone();
        EventHandler::callback(move |event: CommandEvent| {
            let CommandEvent::Started(event) = event else {
                return;
            };
            if event.command.get_str("insert").ok() != Some("workspaces") {
                return;
            }
            let mints = mint_counter.get().expect("issuer observes Create");
            let mut inserts = workspace_inserts.lock().unwrap();
            for workspace in event.command.get_array("documents").unwrap() {
                let workspace = workspace.as_document().unwrap();
                inserts.push((
                    workspace.get_str("_id").unwrap().to_owned(),
                    mints.load(Ordering::SeqCst),
                ));
            }
        })
    };
    let commands = vec!["apt-get update".into(), "apt-get install -y git".into()];
    let fixture = FencedNativeFixture::new_managed_observed(commands, Some(events)).await;
    let issuer = fixture.managed_provider();
    mint_counter.set(issuer.mint_counter()).unwrap();
    let provider = fixture.runtime_observations();
    provider.record_credential_requests();
    // The original two-Workspace-Profile request.
    let mut request = fixture.harness().create().await;
    let profiles = crate::store::MongoProfileStore::open(
        fixture.database().client(),
        fixture.database().name(),
    )
    .await
    .unwrap();
    request.profile.content.workspace_profiles = vec![
        super::profile_fixtures::seed_empty_workspace_profile(&profiles, 0).await,
        super::profile_fixtures::seed_empty_workspace_profile(&profiles, 1).await,
    ];
    request.profile.digest =
        layer2_core::profiles::content_digest(&request.profile.content).unwrap();
    let created = fixture.admit_create(request).await;
    assert_eq!(created.status, SandboxStatus::Provisioning);
    let admitted = created.operation_lease().unwrap();
    assert_eq!(admitted.op_kind, MajorOpKind::ProvisionSandbox);
    let active = fixture
        .drive(
            &created.id,
            SandboxStatus::Active,
            NATIVE_POOL_FIXTURE_IMAGE,
        )
        .await;

    assert_eq!(active.status, SandboxStatus::Active);
    let completed = active.operation_lease().unwrap();
    assert_eq!(completed.op_id, admitted.op_id);
    assert_eq!(completed.originating_fence(), admitted.originating_fence());
    assert!(active.work.lease.is_none());
    assert!(active.credential.delivered);
    assert_eq!(active.credential.key_generation, 1);
    assert!(active.credential.current.is_some());
    assert!(active.credential.pending.is_none());
    let material = fixture
        .credential_custody()
        .get(&created.id, 1)
        .await
        .unwrap()
        .expect("custody holds the Create's credential generation");
    assert!(
        material.value.expose() == "plaintext-key-1",
        "custody must contain the first key returned by the fixture issuer"
    );
    assert_eq!(issuer.mint_requests().len(), 1);
    let binding = active.runtime.as_ref().unwrap();
    let process = fixture
        .backend()
        .pod(&RuntimeHandle(binding.runtime_id.clone()))
        .await
        .unwrap();
    let bootstraps = provider.bootstrap_requests();
    let [(handle, bootstrap)] = bootstraps.as_slice() else {
        panic!("expected one bootstrap for the created runtime");
    };
    assert_eq!(handle, &process);
    assert_eq!(
        bootstrap.request.install.commands,
        ["apt-get update", "apt-get install -y git"]
    );
    assert_eq!(
        bootstrap.request.credential.value.expose(),
        material.value.expose()
    );
    assert_eq!(bootstrap.request.credential.custody_generation, Some(1));
    // Layer 4's proxy_is_absent_during_install_and_binds_after_credential
    // observes the ordering inside the actual v4 receiver.
    let runtime = provider.snapshot(&process).await.unwrap();
    assert_eq!(runtime.request.env["PROJECT_MODE"], "integration");
    assert_eq!(
        runtime.request.env["NYXID_ACCESS_TOKEN"],
        layer3_adapter::hosted::PLACEHOLDER_CREDENTIAL
    );
    assert!(runtime.credential_delivered);

    let events = fixture
        .store
        .sandbox_events(&created.id, 0, 20)
        .await
        .unwrap();
    assert_eq!(events[0].kind, SandboxEventKind::Created);
    let default_workspace = &bootstrap.request.default_workspace.workspace_id;
    assert_cold_workspace_publication_order(&events, default_workspace);
    // Generation 1 is minted before the Bootstrap that builds Workspace 0
    // carries it; Workspace 1 is published after Workspace 0, before Active.
    let created_workspaces = events
        .iter()
        .filter_map(|event| match &event.kind {
            SandboxEventKind::WorkspaceCreated { workspace_id } => {
                Some((event.seq, workspace_id.clone()))
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    let [(first_seq, first), (second_seq, second)] = created_workspaces.as_slice() else {
        panic!("both Workspace Profiles are published: {created_workspaces:?}");
    };
    assert_eq!(
        *workspace_inserts.lock().unwrap(),
        [(first.to_string(), 1), (second.to_string(), 1)],
        "the issuer must mint once before either Workspace insert"
    );
    assert_eq!(first.as_str(), default_workspace.as_str());
    assert!(first_seq < second_seq);
    let activated = events
        .iter()
        .find(|event| {
            event.kind
                == SandboxEventKind::StatusChanged {
                    from: SandboxStatus::Provisioning,
                    to: SandboxStatus::Active,
                }
        })
        .unwrap();
    assert!(*second_seq < activated.seq);
    let mut published = Vec::new();
    for id in [first, second] {
        let workspace = fixture.store.get_workspace(id).await.unwrap().unwrap();
        published.push(workspace.profile.id.0);
    }
    assert_eq!(published, ["wkp_worker_0", "wkp_worker_1"]);
    fixture.finish().await;
}

pub(super) fn assert_cold_workspace_publication_order(
    events: &[layer2_core::sandbox::SandboxEvent],
    default_workspace: &str,
) {
    let mut created_workspace = None;
    let mut ready_workspace = None;
    let mut activated = None;
    for event in events {
        match &event.kind {
            SandboxEventKind::WorkspaceCreated { workspace_id }
                if workspace_id.as_str() == default_workspace =>
            {
                assert!(created_workspace.replace(event.seq).is_none());
            }
            SandboxEventKind::WorkspaceReady {
                workspace_id,
                resolved_commit,
            } if workspace_id.as_str() == default_workspace => {
                assert!(!resolved_commit.is_empty());
                assert!(ready_workspace.replace(event.seq).is_none());
            }
            SandboxEventKind::StatusChanged {
                from: SandboxStatus::Provisioning,
                to: SandboxStatus::Active,
            } => assert!(activated.replace(event.seq).is_none()),
            _ => {}
        }
    }
    let created_workspace = created_workspace.expect("Bootstrap workspace was recorded");
    let ready_workspace = ready_workspace.expect("Bootstrap workspace became ready");
    let activated = activated.expect("Sandbox became active");
    assert!(created_workspace < ready_workspace && ready_workspace < activated);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn worker_pauses_and_revives_a_sandbox_from_its_held_checkpoint() {
    retained::worker_pauses_and_revives_a_sandbox_from_its_held_checkpoint().await;
}

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
fn worker_updates_a_retained_image_without_installing_again() {
    crate::dependency_test_support::on_test_stack(|| async {
        retained::worker_updates_a_retained_image_without_installing_again().await;
    });
}

/// The same Op 8 scenario with every worker step spawned as the production
/// scheduler's sweep task on 2 MiB Tokio workers.
#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
fn worker_updates_a_retained_image_on_2mib_production_workers() {
    super::native_suspension_tests::FencedNativeFixture::on_production_workers(
        "retained image update",
        || async {
            retained::worker_updates_a_retained_image_without_installing_again().await;
        },
    );
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn worker_rejects_unpinned_rotation_target_before_bootstrap_restore() {
    use layer2_core::sandbox::{SandboxRuntimeUpdateError, SandboxRuntimeUpdateService};

    let (store, database, harness, active) =
        super::execution_tests::active_workspace_policy_fixture().await;
    harness.backend.record_workspace_recovery_requests();
    let original = active.runtime.as_ref().unwrap();
    let before = harness.adapter.runtime_inventory().await.unwrap();
    let [boot] = before.as_slice() else {
        panic!("the fenced Create must have bound exactly one runtime");
    };
    assert_eq!(boot.handle.as_str(), original.runtime_id);
    let store = Arc::new(store);
    let pinned = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    let service = SandboxRuntimeUpdateService::new(store.clone(), pinned);
    let authority = caller(active.owner.as_str(), [Capability::UseOwnSandboxes]);
    assert!(matches!(
        service.request(&authority, &active.id, "runtime-v3").await,
        Err(SandboxRuntimeUpdateError::TargetChanged)
    ));
    assert_eq!(store.get_sandbox(&active.id).await.unwrap(), Some(active));
    assert_eq!(harness.adapter.runtime_inventory().await.unwrap(), before);
    assert!(harness.backend.workspace_recovery_requests().is_empty());
    database.drop().await.unwrap();
}

/// A Bootstrap refused before it reaches the runtime leaves the allocated
/// runtime bound. A fresh worker under a later claim fence reattaches that
/// runtime and installs once, keyed by the Create's originating fence.
#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn restarted_worker_reattaches_before_install_with_a_fence_independent_identity() {
    use std::sync::atomic::Ordering;

    let fixture = FencedNativeFixture::new_with_commands(vec!["touch installed".into()]).await;
    let provider = fixture.runtime_observations();
    provider.record_credential_requests();
    let created = fixture.create_without_bootstrap_agents().await;
    let admitted = created.operation_lease().unwrap();
    let bootstrap_key = layer2_core::DeterministicKeyTree::new(
        created.id.as_str(),
        &admitted.op_id,
        admitted.originating_fence(),
    )
    .supervisor_operation_key("bootstrap");
    let image = NATIVE_POOL_FIXTURE_IMAGE;
    let unavailable = &fixture.backend().fail_credential_transiently;
    unavailable.store(true, Ordering::SeqCst);
    let attempts = &fixture.backend().credential_delivery_attempts;
    let original = fixture.worker(image);
    for _ in 0..10 {
        if attempts.load(Ordering::SeqCst) > 0 {
            break;
        }
        fixture
            .step_with_worker(&created.id, SystemTime::now(), &original)
            .await;
    }
    drop(original);
    let installing = fixture.stored(&created.id).await;
    assert_eq!(installing.status, SandboxStatus::Provisioning);
    let bound = installing
        .runtime
        .clone()
        .expect("the allocated runtime stays bound before install");
    assert!(provider.bootstrap_requests().is_empty());
    assert!(attempts.load(Ordering::SeqCst) >= 1);
    unavailable.store(false, Ordering::SeqCst);
    // The original worker is gone: its lease expires and a replacement claim
    // takes the Create under a later fence.
    let now = fixture
        .store
        .sandbox_phases("provisioning")
        .server_time_ms()
        .await
        .unwrap();
    let rows = fixture
        .database()
        .collection::<mongodb::bson::Document>("sandboxes");
    let expired = rows
        .update_one(
            mongodb::bson::doc! {"_id": created.id.as_str()},
            mongodb::bson::doc! {"$set": {"op_lease.lease_until_ms": now - 1}},
        )
        .await
        .unwrap();
    assert_eq!(expired.matched_count, 1);

    let wait = fixture
        .retry_at(&created.id)
        .await
        .and_then(|due| due.duration_since(SystemTime::now()).ok());
    if let Some(wait) = wait {
        tokio::time::sleep(wait).await;
    }
    let replacement_adapter = fixture.adapter(image);
    let reconciler = crate::sandbox::reconciliation::SandboxReconciler::new(
        fixture.store.clone(),
        replacement_adapter.clone(),
        Arc::new(fixture.policy()),
        "test".into(),
    );
    Box::pin(reconciler.initialize(SystemTime::now()))
        .await
        .expect("startup reconciliation must succeed before the replacement Create sweep");
    let restarted = fixture.worker_with_default_home_policy(image, replacement_adapter);
    assert!(
        restarted
            .run_one(&created.id, SystemTime::now())
            .await
            .unwrap(),
        "the first eligible replacement sweep must progress Create"
    );
    let installed = fixture.stored(&created.id).await;
    assert_eq!(installed.status, SandboxStatus::Active);
    assert_eq!(
        fixture
            .backend()
            .calls
            .snapshot()
            .iter()
            .filter(|call| call.as_str() == "create")
            .count(),
        1,
        "the original and replacement workers must allocate only once"
    );
    assert_eq!(installed.credential.key_generation, 1);
    assert!(installed.credential.delivered);
    let runtime = installed.runtime.as_ref().unwrap();
    assert_eq!(runtime.runtime_id, bound.runtime_id);
    assert_eq!(runtime.boot_id, bound.boot_id);
    let process = fixture
        .backend()
        .pod(&RuntimeHandle(runtime.runtime_id.clone()))
        .await
        .unwrap();
    let bootstraps = provider.bootstrap_requests();
    let [(handle, bootstrap)] = bootstraps.as_slice() else {
        panic!("expected one bootstrap after reattachment");
    };
    assert_eq!(handle, &process);
    assert_eq!(bootstrap.request.rt_op_id, bootstrap_key.as_str());
    assert!(bootstrap.authority_fence > admitted.originating_fence());
    assert_eq!(bootstrap.request.install.commands, ["touch installed"]);
    let provenance = bootstrap.provenance.as_ref().unwrap();
    assert_eq!(provenance.originating_fence, admitted.originating_fence());
    assert_eq!(provenance.runtime.sandbox_id, created.id.as_str());
    assert_eq!(provenance.runtime.generation, 1);
    assert_eq!(provenance.runtime.boot_id, bound.boot_id.unwrap());
    fixture.finish().await;
}
