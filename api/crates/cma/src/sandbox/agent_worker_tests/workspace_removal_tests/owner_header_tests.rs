//! Workspace initialization and removal, driven through the worker, present
//! the confirmed Sandbox owner, and send nothing when that owner is unconfirmed.
use super::*;
use crate::agent_manager::shard_router::{DispatchFixture, DispatchRouting};
use crate::agent_manager::takeover::{
    ConfirmedSandboxReceiver, PinnedForTest, RenewableSandboxReceiver,
};
use crate::sandbox::worker::credential_rotation::tests::sent_owners;
use crate::sandbox::worker::WorkspaceReceiverCustody;
use layer2_core::agent_ownership::WorkScope;
use layer3_adapter::owner_protocol::{
    SandboxOwnerAcknowledgement, SandboxTransportOwner, OWNER_PROTOCOL_VERSION,
};

#[derive(Clone, Copy)]
enum Confirmation {
    /// The runtime acknowledged this member as the Sandbox owner.
    Owner,
    /// The confirmation names another receiver.
    Foreign,
    /// Custody could not be confirmed.
    Unavailable,
}

/// Receiver custody that confirms the parent's own runtime as configured.
struct ParentCustody {
    runtime: RuntimeHandle,
    confirmation: Confirmation,
    confirmed: AtomicUsize,
}

impl ParentCustody {
    fn new(harness: &Harness, confirmation: Confirmation) -> Arc<Self> {
        Arc::new(Self {
            runtime: harness.runtime.clone(),
            confirmation,
            confirmed: AtomicUsize::new(0),
        })
    }
}

/// The owner the parent's runtime acknowledges for `member`.
fn acknowledged_owner(parent: &Sandbox, member: &str) -> SandboxTransportOwner {
    let binding = parent.runtime.as_ref().unwrap();
    SandboxTransportOwner {
        protocol: OWNER_PROTOCOL_VERSION,
        runtime: RuntimeIdentity {
            sandbox_id: parent.id.to_string(),
            generation: binding.provision_generation.unwrap(),
            home_identity: parent
                .lifecycle
                .home
                .as_ref()
                .and_then(|home| home.attachment())
                .unwrap()
                .identity()
                .unwrap(),
            boot_id: binding.boot_id.clone().unwrap(),
        },
        instance_id: member.to_owned(),
        epoch: 4,
    }
}

#[async_trait::async_trait]
impl WorkspaceReceiverCustody for ParentCustody {
    async fn confirm_renewable_workspace_receiver(
        &self,
        scope: &WorkScope<'_>,
        sandbox: &Sandbox,
    ) -> Result<Option<RenewableSandboxReceiver>, SandboxStoreError> {
        self.confirmed.fetch_add(1, Ordering::SeqCst);
        let handle = match self.confirmation {
            Confirmation::Owner => self.runtime.clone(),
            Confirmation::Foreign => RuntimeHandle::new("another-runtime"),
            Confirmation::Unavailable => {
                return Err(SandboxStoreError::Unavailable("fixture custody".into()))
            }
        };
        Ok(Some(RenewableSandboxReceiver::pinned_for_tests(
            ConfirmedSandboxReceiver {
                handle,
                acknowledgement: SandboxOwnerAcknowledgement {
                    owner: acknowledged_owner(sandbox, scope.member_instance_id),
                },
                valid_until: tokio::time::Instant::now() + Duration::from_secs(5),
                lease: layer3_adapter::owner_protocol::SandboxReceiverLease::Standard,
            },
            sandbox,
            scope.placement_revision,
        )))
    }

    /// This fixture never renews: a send that reaches its renewal point ends.
    async fn renew_workspace_receiver(
        &self,
        _: &WorkScope<'_>,
        _: &RenewableSandboxReceiver,
        _: tokio::time::Instant,
    ) -> Result<Option<tokio::time::Instant>, SandboxStoreError> {
        Ok(None)
    }
}

fn owned_worker(harness: &Harness, custody: &Arc<ParentCustody>) -> Arc<WorkspaceWorker> {
    let worker = workspace_worker(harness);
    worker
        .install_sandbox_receiver(custody.clone(), DispatchRouting::fixture())
        .unwrap();
    worker
}

async fn created(harness: &Harness, name: &str, at: &str) -> Workspace {
    let target = preparing_workspace(harness, name, at);
    harness
        .store
        .create_workspace(target.clone())
        .await
        .unwrap();
    target
}

/// The owners of the `action` sends after the first `skip`.
fn owners_after(
    harness: &Harness,
    action: &str,
    skip: usize,
) -> Vec<Option<SandboxTransportOwner>> {
    sent_owners(&harness.backend, action).split_off(skip)
}

async fn stored(harness: &Harness, target: &Workspace) -> Workspace {
    harness
        .store
        .get_workspace(&target.id)
        .await
        .unwrap()
        .unwrap()
}

#[tokio::test]
async fn workspace_worker_presents_the_confirmed_sandbox_owner() {
    let harness = Harness::with_upgrade_support(Arc::new(EmptyAgentSkillResolver)).await;
    let now = SystemTime::now();
    let at = rfc3339_at(now);
    let target = created(&harness, "owner-header", &at).await;
    let initialized = sent_owners(&harness.backend, "initialize_workspace").len();
    let removed = sent_owners(&harness.backend, "remove_workspace").len();
    let custody = ParentCustody::new(&harness, Confirmation::Owner);
    let worker = owned_worker(&harness, &custody);

    assert!(worker.run_one(&target.id, now).await.unwrap());
    assert_eq!(
        stored(&harness, &target).await.status,
        WorkspaceStatus::Ready
    );
    harness
        .store
        .begin_workspace_removal(&target.id, &target.owner, at)
        .await
        .unwrap();
    assert!(worker.run_one(&target.id, now).await.unwrap());
    assert!(!worker.run_one(&target.id, now).await.unwrap());
    assert_eq!(
        stored(&harness, &target).await.status,
        WorkspaceStatus::Removed
    );

    let parent = harness
        .store
        .get_sandbox(&target.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let owner = acknowledged_owner(&parent, "fixture-member");
    assert_eq!(
        owners_after(&harness, "initialize_workspace", initialized),
        vec![Some(owner.clone())]
    );
    assert_eq!(
        owners_after(&harness, "remove_workspace", removed),
        vec![Some(owner)]
    );
    assert_eq!(custody.confirmed.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn workspace_worker_without_a_confirmed_owner_sends_nothing_and_retries() {
    let harness = Harness::with_upgrade_support(Arc::new(EmptyAgentSkillResolver)).await;
    let now = SystemTime::now();
    let at = rfc3339_at(now);
    let config = WorkspaceWorkerConfig::new("retry", DEPLOYMENT_ID);
    assert!(config.custody_retry_delay < config.retry_delay);
    let retry_at = rfc3339_at(now + config.custody_retry_delay);
    let initialized = sent_owners(&harness.backend, "initialize_workspace").len();
    let removed = sent_owners(&harness.backend, "remove_workspace").len();
    for (case, confirmation) in [
        ("foreign", Confirmation::Foreign),
        ("unavailable", Confirmation::Unavailable),
    ] {
        // Initialization: confirmation fails before anything is sent.
        let preparing = created(&harness, &format!("init-{case}"), &at).await;
        let custody = ParentCustody::new(&harness, confirmation);
        let sent = harness.backend.sandbox_mutations().len();
        assert!(owned_worker(&harness, &custody)
            .run_one(&preparing.id, now)
            .await
            .unwrap());
        assert_eq!(harness.backend.sandbox_mutations().len(), sent, "{case}");
        assert_eq!(custody.confirmed.load(Ordering::SeqCst), 1, "{case}");
        let retried = stored(&harness, &preparing).await;
        assert_eq!(retried.status, WorkspaceStatus::Preparing, "{case}");
        assert!(retried.work.lease.is_none(), "{case}");
        assert_eq!(retried.work.ready_at, retry_at, "{case}");

        // Removal of a Workspace a single-replica worker prepared unowned.
        let ready = created(&harness, &format!("remove-{case}"), &at).await;
        assert!(workspace_worker(&harness)
            .run_one(&ready.id, now)
            .await
            .unwrap());
        assert_eq!(
            stored(&harness, &ready).await.status,
            WorkspaceStatus::Ready
        );
        harness
            .store
            .begin_workspace_removal(&ready.id, &ready.owner, at.clone())
            .await
            .unwrap();
        let custody = ParentCustody::new(&harness, confirmation);
        let sent = harness.backend.sandbox_mutations().len();
        assert!(owned_worker(&harness, &custody)
            .run_one(&ready.id, now)
            .await
            .unwrap());
        assert_eq!(harness.backend.sandbox_mutations().len(), sent, "{case}");
        assert_eq!(custody.confirmed.load(Ordering::SeqCst), 1, "{case}");
        let retried = stored(&harness, &ready).await;
        assert_eq!(retried.status, WorkspaceStatus::Removing, "{case}");
        assert!(retried.work.lease.is_none(), "{case}");
        assert_eq!(retried.work.ready_at, retry_at, "{case}");
        let runtime = harness.backend.snapshot(&harness.runtime).await.unwrap();
        assert!(runtime.workspaces.contains_key(&ready.name), "{case}");
    }
    assert!(owners_after(&harness, "remove_workspace", removed).is_empty());
    // Only the single-replica preparations were sent, and they were unowned.
    assert_eq!(
        owners_after(&harness, "initialize_workspace", initialized),
        vec![None, None]
    );
}
