use super::*;
use crate::agent_manager::takeover::{ConfirmedSandboxReceiver, SandboxOperationAuthority};
use crate::sandbox::worker::credential_rotation::tests::{
    acknowledged_receiver, bootstrapped_runtime,
};
use crate::sandbox::worker::fenced_timeout::OperationContext;
use layer2_core::agent_ownership::{
    ConfirmedMembership, Member, Membership, MembershipUpdate, WorkScope, PROTOCOL_VERSION,
};
use layer2_core::SandboxId;
use layer3_adapter::owner_protocol::SandboxOwnerAcknowledgement;
use layer3_adapter::wire::v4::{
    CommandPlan, InitializeWorkspacePayload, MutationProvenance, RemoveWorkspacePayload,
    WorkspacePlan,
};
use layer3_adapter::wire::FencedRequest;
use layer3_adapter::SandboxAdapter;
use std::sync::Mutex;

const MEMBER: &str = "fixture-member";

/// Confirms one exact Active receiver and records each confirmation it gave.
struct ActiveReceiver {
    handle: RuntimeHandle,
    acknowledgement: SandboxOwnerAcknowledgement,
    confirmed: Mutex<Vec<(String, SandboxId)>>,
}

#[async_trait::async_trait]
impl SandboxReceiverCustody for ActiveReceiver {
    async fn confirm_operation(
        &self,
        _: &WorkScope<'_>,
        _: &OperationContext,
    ) -> Result<Option<SandboxOperationAuthority>, SandboxStoreError> {
        Ok(None)
    }

    async fn confirm_workspace_receiver(
        &self,
        scope: &WorkScope<'_>,
        sandbox: &Sandbox,
    ) -> Result<Option<ConfirmedSandboxReceiver>, SandboxStoreError> {
        self.confirmed
            .lock()
            .unwrap()
            .push((scope.member_instance_id.to_owned(), sandbox.id.clone()));
        Ok(Some(ConfirmedSandboxReceiver {
            handle: self.handle.clone(),
            acknowledgement: self.acknowledgement.clone(),
            valid_until: tokio::time::Instant::now() + Duration::from_secs(5),
        }))
    }
}

/// Routing whose single confirmed member owns every shard.
fn routing() -> DispatchRouting {
    let (router, routing) = DispatchRouting::standalone(MEMBER.to_owned());
    let now = tokio::time::Instant::now();
    let now_ms = i64::try_from(
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_millis(),
    )
    .unwrap();
    router
        .replace_membership(
            &MembershipUpdate::Confirmed(ConfirmedMembership {
                sequence: 1,
                routing_generation: 1,
                membership: Membership {
                    now_ms,
                    members: vec![Member {
                        instance_id: MEMBER.to_owned(),
                        protocol: PROTOCOL_VERSION,
                        relay_address: "http://example.invalid".into(),
                        expires_at_ms: now_ms + 120_000,
                        draining: false,
                        owned_agents: 0,
                        max_owned_agents: 1,
                    }],
                },
                sample_started_at: now,
                valid_until: now + Duration::from_secs(120),
            }),
            now,
        )
        .unwrap();
    routing
}

/// A runtime operation key: the supervisor admits only SHA-256 operation ids.
fn op_id(name: &str) -> String {
    use sha2::Digest as _;
    format!("{:x}", sha2::Sha256::digest(name.as_bytes()))
}

fn provenance(runtime: &layer3_adapter::wire::v4::RuntimeIdentity) -> MutationProvenance {
    MutationProvenance {
        originating_fence: 2,
        runtime: runtime.clone(),
        workspace_id: None,
    }
}

#[tokio::test]
async fn active_workspace_mutations_present_the_confirmed_sandbox_owner() {
    let fixture = bootstrapped_runtime().await;
    let owner = acknowledged_receiver(&fixture, Duration::from_secs(5)).acknowledgement;
    let custody = Arc::new(ActiveReceiver {
        handle: fixture.handle.clone(),
        acknowledgement: owner.clone(),
        confirmed: Mutex::default(),
    });
    let receiver = WorkspaceSandboxReceiver {
        custody: custody.clone(),
        routing: routing(),
    };
    let parent = crate::sandbox::title_worker::tests::fixtures::sandbox();
    assert_eq!(parent.status, SandboxStatus::Active);

    let initialize = FencedRequest::new_v4(
        2,
        InitializeWorkspacePayload {
            rt_op_id: op_id("owner-header-initialize"),
            workspace: WorkspacePlan {
                workspace_id: "owner-header-second".into(),
                name: "second".into(),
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
        provenance(&fixture.runtime),
    );
    send_as_sandbox_owner(
        Some(&receiver),
        &parent,
        &fixture.handle,
        fixture
            .adapter
            .initialize_workspace(&fixture.handle, &initialize),
    )
    .await
    .unwrap();
    let remove = FencedRequest::new_v4(
        2,
        RemoveWorkspacePayload {
            rt_op_id: op_id("owner-header-remove"),
            workspace_id: "owner-header-second".into(),
            name: "second".into(),
            agent_slots: Vec::new(),
        },
        provenance(&fixture.runtime),
    );
    send_as_sandbox_owner(
        Some(&receiver),
        &parent,
        &fixture.handle,
        fixture.adapter.remove_workspace(&fixture.handle, &remove),
    )
    .await
    .unwrap();

    // Both Workspace mutations carried the exact acknowledged Sandbox owner,
    // each confirmed under the routed member's own work scope.
    assert_eq!(
        fixture.backend.sandbox_owned_mutations(),
        vec![
            ("initialize_workspace", owner.owner.clone()),
            ("remove_workspace", owner.owner.clone()),
        ]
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
async fn workspace_mutations_without_confirmed_custody_send_no_owner() {
    let fixture = bootstrapped_runtime().await;
    let owner = acknowledged_receiver(&fixture, Duration::from_secs(5)).acknowledgement;
    let custody = Arc::new(ActiveReceiver {
        // A confirmation for another receiver must not be presented here.
        handle: RuntimeHandle::new("another-runtime"),
        acknowledgement: owner,
        confirmed: Mutex::default(),
    });
    let receiver = WorkspaceSandboxReceiver {
        custody: custody.clone(),
        routing: routing(),
    };
    let mut parent = crate::sandbox::title_worker::tests::fixtures::sandbox();
    let initialize = |name: &str| {
        FencedRequest::new_v4(
            2,
            InitializeWorkspacePayload {
                rt_op_id: op_id(&format!("owner-header-{name}")),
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
            provenance(&fixture.runtime),
        )
    };
    // Single-node workers have no installed custody.
    let request = initialize("unowned");
    send_as_sandbox_owner(
        None,
        &parent,
        &fixture.handle,
        fixture
            .adapter
            .initialize_workspace(&fixture.handle, &request),
    )
    .await
    .unwrap();
    let request = initialize("foreign");
    send_as_sandbox_owner(
        Some(&receiver),
        &parent,
        &fixture.handle,
        fixture
            .adapter
            .initialize_workspace(&fixture.handle, &request),
    )
    .await
    .unwrap();
    // A paused Sandbox is not bootstrapped for Workspace mutations.
    parent.status = SandboxStatus::Paused;
    let request = initialize("paused");
    send_as_sandbox_owner(
        Some(&receiver),
        &parent,
        &fixture.handle,
        fixture
            .adapter
            .initialize_workspace(&fixture.handle, &request),
    )
    .await
    .unwrap();

    assert!(fixture.backend.sandbox_owned_mutations().is_empty());
    assert_eq!(custody.confirmed.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn provisioning_profile_workspace_initialization_presents_the_create_owner() {
    let fixture = bootstrapped_runtime().await;
    // `bootstrap` already confirmed this owner for the Create operation.
    let owner = acknowledged_receiver(&fixture, Duration::from_secs(5)).acknowledgement;
    let custody = Arc::new(ActiveReceiver {
        handle: fixture.handle.clone(),
        acknowledgement: owner.clone(),
        confirmed: Mutex::default(),
    });
    let receiver = WorkspaceSandboxReceiver {
        custody: custody.clone(),
        routing: routing(),
    };
    let mut parent = crate::sandbox::title_worker::tests::fixtures::sandbox();
    parent.status = SandboxStatus::Provisioning;
    let request = FencedRequest::new_v4(
        2,
        InitializeWorkspacePayload {
            rt_op_id: op_id("owner-header-profile-bootstrap"),
            workspace: WorkspacePlan {
                workspace_id: "owner-header-profile".into(),
                name: "profile".into(),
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
        provenance(&fixture.runtime),
    );
    send_as_sandbox_owner(
        Some(&receiver),
        &parent,
        &fixture.handle,
        fixture
            .adapter
            .initialize_workspace(&fixture.handle, &request),
    )
    .await
    .unwrap();

    assert_eq!(
        fixture.backend.sandbox_owned_mutations(),
        vec![("initialize_workspace", owner.owner)]
    );
    assert_eq!(
        *custody.confirmed.lock().unwrap(),
        vec![(MEMBER.to_owned(), parent.id.clone())]
    );
}
