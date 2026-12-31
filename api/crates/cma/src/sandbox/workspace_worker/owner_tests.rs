use super::*;
use crate::agent_manager::shard_router::DispatchFixture;
use crate::agent_manager::takeover::{ConfirmedSandboxReceiver, PinnedForTest};
use crate::sandbox::worker::credential_rotation::tests::sent_owners;
use crate::sandbox::worker::credential_rotation::tests::{
    acknowledged_receiver, bootstrapped_runtime,
};
use layer2_core::agent_ownership::WorkScope;
use layer2_core::SandboxId;
use layer3_adapter::owner_protocol::{
    SandboxOwnerAcknowledgement, SandboxTransportOwner, OWNER_PROTOCOL_VERSION,
};
use layer3_adapter::wire::v4::{
    CommandPlan, InitializeWorkspacePayload, InitializeWorkspaceRequest, MutationProvenance,
    RuntimeIdentity, WorkspacePlan,
};
use layer3_adapter::wire::FencedRequest;
use layer3_adapter::SandboxAdapter;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

const MEMBER: &str = "fixture-member";

/// Confirms one receiver, or fails, and records each confirmation it gave.
/// It refuses every renewal and counts them.
struct FixtureCustody {
    handle: RuntimeHandle,
    acknowledgement: SandboxOwnerAcknowledgement,
    unavailable: bool,
    confirmed: Mutex<Vec<(String, SandboxId)>>,
    renewals: AtomicUsize,
}

impl FixtureCustody {
    fn new(handle: RuntimeHandle, acknowledgement: SandboxOwnerAcknowledgement) -> Self {
        Self {
            handle,
            acknowledgement,
            unavailable: false,
            confirmed: Mutex::default(),
            renewals: AtomicUsize::new(0),
        }
    }
}

#[async_trait::async_trait]
impl WorkspaceReceiverCustody for FixtureCustody {
    async fn confirm_renewable_workspace_receiver(
        &self,
        scope: &WorkScope<'_>,
        sandbox: &Sandbox,
    ) -> Result<Option<RenewableSandboxReceiver>, SandboxStoreError> {
        self.confirmed
            .lock()
            .unwrap()
            .push((scope.member_instance_id.to_owned(), sandbox.id.clone()));
        if self.unavailable {
            return Err(SandboxStoreError::Unavailable("fixture custody".into()));
        }
        Ok(Some(RenewableSandboxReceiver::pinned_for_tests(
            ConfirmedSandboxReceiver {
                handle: self.handle.clone(),
                acknowledgement: self.acknowledgement.clone(),
                valid_until: tokio::time::Instant::now() + Duration::from_secs(1),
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
        self.renewals.fetch_add(1, Ordering::SeqCst);
        Ok(None)
    }
}

fn receiver(custody: &Arc<FixtureCustody>) -> WorkspaceSandboxReceiver {
    WorkspaceSandboxReceiver {
        custody: custody.clone(),
        routing: DispatchRouting::fixture(),
    }
}

/// A Workspace initialization for `runtime` with a SHA-256 operation id.
fn initialize(runtime: &RuntimeIdentity, name: &str) -> InitializeWorkspaceRequest {
    use sha2::Digest as _;
    FencedRequest::new_v4(
        2,
        InitializeWorkspacePayload {
            rt_op_id: format!("{:x}", sha2::Sha256::digest(name.as_bytes())),
            workspace: WorkspacePlan {
                workspace_id: format!("owner-header-{name}"),
                name: name.into(),
                source: RuntimeWorkspaceSource::Init,
                clone_depth: 1,
                repository_connection_id: None,
            },
            setup: CommandPlan {
                commands: Vec::new(),
                timeout_seconds: 10,
                total_timeout_seconds: 10,
                output_limit_bytes: 1024,
            },
        },
        MutationProvenance {
            originating_fence: 2,
            runtime: runtime.clone(),
            workspace_id: None,
        },
    )
}

#[tokio::test]
async fn bootstrapped_parents_confirm_and_present_the_sandbox_owner() {
    let fixture = bootstrapped_runtime().await;
    let owner = acknowledged_receiver(&fixture, Duration::from_secs(5)).acknowledgement;
    let custody = Arc::new(FixtureCustody::new(fixture.handle.clone(), owner.clone()));
    let receiver = receiver(&custody);
    let mut parent = crate::sandbox::title_worker::tests::fixtures::sandbox();
    for (status, name) in [
        (SandboxStatus::Active, "active"),
        // A profile Workspace of a Sandbox still being created.
        (SandboxStatus::Provisioning, "provisioning"),
    ] {
        parent.status = status;
        let confirmed = confirm_sandbox_owner(&receiver, &parent, &fixture.handle)
            .await
            .expect("a bootstrapped parent confirms its Sandbox owner");
        let request = initialize(&fixture.runtime, name);
        SandboxOwnerAuthority::Renewing(Box::new(RenewingSandboxOwner {
            receiver: confirmed,
            custody: receiver.custody.clone(),
            routing: receiver.routing.clone(),
        }))
        .send(
            &fixture.handle,
            fixture
                .adapter
                .initialize_workspace(&fixture.handle, &request),
        )
        .await
        .expect("a live owner sends")
        .unwrap();
    }
    assert_eq!(
        sent_owners(&fixture.backend, "initialize_workspace"),
        vec![Some(owner.owner.clone()), Some(owner.owner)]
    );
    assert_eq!(
        *custody.confirmed.lock().unwrap(),
        vec![
            (MEMBER.to_owned(), parent.id.clone()),
            (MEMBER.to_owned(), parent.id.clone()),
        ]
    );
}

#[tokio::test]
async fn unconfirmed_custody_yields_no_owner_to_send_under() {
    let fixture = bootstrapped_runtime().await;
    let owner = acknowledged_receiver(&fixture, Duration::from_secs(5)).acknowledgement;
    let mut parent = crate::sandbox::title_worker::tests::fixtures::sandbox();
    // A confirmation for another receiver is never presented here.
    let foreign = Arc::new(FixtureCustody::new(
        RuntimeHandle::new("another-runtime"),
        owner.clone(),
    ));
    assert!(
        confirm_sandbox_owner(&receiver(&foreign), &parent, &fixture.handle)
            .await
            .is_none()
    );
    // A failed confirmation is not a confirmation.
    let failing = Arc::new(FixtureCustody {
        unavailable: true,
        ..FixtureCustody::new(fixture.handle.clone(), owner)
    });
    assert!(
        confirm_sandbox_owner(&receiver(&failing), &parent, &fixture.handle)
            .await
            .is_none()
    );
    // A paused Sandbox is not bootstrapped for Workspace mutations, so its
    // custody is not even consulted.
    parent.status = SandboxStatus::Paused;
    assert!(
        confirm_sandbox_owner(&receiver(&foreign), &parent, &fixture.handle)
            .await
            .is_none()
    );
    assert_eq!(foreign.confirmed.lock().unwrap().len(), 1);
    assert_eq!(failing.confirmed.lock().unwrap().len(), 1);
    assert!(sent_owners(&fixture.backend, "initialize_workspace").is_empty());
}

#[tokio::test(start_paused = true)]
async fn owner_lease_passing_during_lookup_sends_nothing() {
    let reached = AtomicUsize::new(0);
    let handle = RuntimeHandle::new("runtime-1");
    let acknowledgement = SandboxOwnerAcknowledgement {
        owner: SandboxTransportOwner {
            protocol: OWNER_PROTOCOL_VERSION,
            runtime: RuntimeIdentity {
                sandbox_id: "sandbox-1".into(),
                generation: 1,
                home_identity: "a".repeat(43),
                boot_id: "boot-1".into(),
            },
            instance_id: MEMBER.into(),
            epoch: 1,
        },
    };
    let custody = Arc::new(FixtureCustody::new(handle.clone(), acknowledgement.clone()));
    let routing = DispatchRouting::fixture();
    // The receiver is pinned at the current placement, so its renewal reaches
    // the custody, which refuses it.
    let placement_revision = routing
        .snapshot(tokio::time::Instant::now())
        .and_then(|view| view.work_scope().map(|scope| scope.placement_revision))
        .unwrap();
    let parent = crate::sandbox::title_worker::tests::fixtures::sandbox();
    let owner = SandboxOwnerAuthority::Renewing(Box::new(RenewingSandboxOwner {
        receiver: RenewableSandboxReceiver::pinned_for_tests(
            ConfirmedSandboxReceiver {
                handle: handle.clone(),
                acknowledgement,
                valid_until: tokio::time::Instant::now() + Duration::from_secs(1),
                lease: layer3_adapter::owner_protocol::SandboxReceiverLease::Standard,
            },
            &parent,
            placement_revision,
        ),
        custody: custody.clone(),
        routing,
    }));
    // Binding and endpoint lookup outlast the receiver lease; the HTTP send
    // behind them must never start.
    let started = tokio::time::Instant::now();
    let sent = owner
        .send(&handle, async {
            tokio::time::sleep(Duration::from_secs(2)).await;
            reached.fetch_add(1, Ordering::SeqCst);
        })
        .await;
    assert!(sent.is_none());
    // The attempt ended at its one refused renewal, within the first lease.
    assert_eq!(custody.renewals.load(Ordering::SeqCst), 1);
    assert!(started.elapsed() < Duration::from_secs(1));
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(reached.load(Ordering::SeqCst), 0);
}
