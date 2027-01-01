use super::*;
use crate::codex::{CodexAdapter, CodexSandboxSpec};
use crate::wire::FencedRequest;
use crate::{RuntimeCredential, SandboxAdapter, SandboxSpec, WorkspaceSource};
use lifecycle::*;

pub(in crate::hosted::live) fn bootstrap_request(
    receiver: &RuntimeIdentity,
    rt_op_id: &str,
) -> BootstrapRuntimeRequest {
    envelope(
        receiver,
        None,
        3,
        BootstrapRuntimePayload {
            rt_op_id: state::digest(rt_op_id.as_bytes()),
            credential: credential(),
            install: CommandPlan {
                commands: vec!["true".into()],
                timeout_seconds: 10,
                total_timeout_seconds: 10,
                output_limit_bytes: 1024,
            },
            default_workspace: WorkspacePlan {
                workspace_id: "workspace-id".into(),
                name: "main".into(),
                source: WorkspaceSource::Init,
                clone_depth: 1,
                repository_connection_id: None,
            },
        },
    )
}

pub(in crate::hosted::live) fn credential() -> CredentialPlan {
    CredentialPlan {
        value: RuntimeCredential::new("fixture-runtime-credential"),
        custody_generation: Some(1),
        github_route: None,
    }
}

pub(in crate::hosted::live) fn envelope<T>(
    receiver: &RuntimeIdentity,
    workspace_id: Option<&str>,
    fence: u64,
    payload: T,
) -> FencedRequest<T> {
    FencedRequest::new_v4(
        fence,
        payload,
        MutationProvenance {
            originating_fence: fence,
            runtime: receiver.clone(),
            workspace_id: workspace_id.map(str::to_owned),
        },
    )
}

pub(in crate::hosted::live) async fn fixture() -> (
    CodexAdapter,
    InMemoryHostedBackend,
    RuntimeHandle,
    RuntimeIdentity,
) {
    let (adapter, backend) = CodexAdapter::in_memory(CodexSandboxSpec::default());
    let handle = adapter
        .provision(&SandboxSpec {
            sandbox_id: "lifecycle-fixture".into(),
            ..SandboxSpec::default()
        })
        .await
        .unwrap();
    let receiver = state::runtime_identity(&backend.runtimes.lock().await[&handle]).unwrap();
    (adapter, backend, handle, receiver)
}

#[tokio::test]
async fn v4_hosted_lower_fence_refuses_cached_receipt() {
    let (adapter, backend, handle, receiver) = fixture().await;
    let mut request = bootstrap_request(&receiver, "fixture-bootstrap");
    let first = adapter.bootstrap_runtime(&handle, &request).await.unwrap();

    request.authority_fence = 5;
    let accepted = adapter.bootstrap_runtime(&handle, &request).await.unwrap();
    assert_eq!(accepted.authority_fence, 5);
    assert_eq!(accepted.receipt, first.receipt);

    // The runtime must still consult the current owner before replaying a receipt.
    use crate::owner_protocol::{scope, test_support::TestAuthority, TransportAuthority as _};
    let revoked = TestAuthority::new(9);
    revoked.revoke();
    assert!(scope(revoked, adapter.bootstrap_runtime(&handle, &request))
        .await
        .is_err());

    request.authority_fence = 4;
    assert_eq!(
        adapter.bootstrap_runtime(&handle, &request).await,
        Err(AdapterError::StaleFence { current_fence: 5 })
    );
    request.request.install.commands.push("false".into());
    assert_eq!(
        adapter.bootstrap_runtime(&handle, &request).await,
        Err(AdapterError::StaleFence { current_fence: 5 })
    );

    request.authority_fence = 5;
    assert!(matches!(
        adapter.bootstrap_runtime(&handle, &request).await,
        Err(AdapterError::OperationIdentityConflict(_))
    ));
    let snapshot = backend.snapshot(&handle).await.unwrap();
    assert_eq!(snapshot.workspaces.len(), 1);
    assert!(snapshot.credential_delivered);
}

#[tokio::test]
async fn v4_hosted_receiver_refuses_bootstrap_workspace_and_replays_the_source_error() {
    let (adapter, backend) = CodexAdapter::in_memory(CodexSandboxSpec::default());
    backend.refuse_next_workspace_initialization("workspace-id", "repository_ref_not_found");
    let handle = adapter
        .provision(&SandboxSpec {
            sandbox_id: "bootstrap-refusal".into(),
            ..SandboxSpec::default()
        })
        .await
        .unwrap();
    let receiver = state::runtime_identity(&backend.runtimes.lock().await[&handle]).unwrap();
    let mut request = bootstrap_request(&receiver, "bootstrap-source-refusal");
    let first = adapter.bootstrap_runtime(&handle, &request).await;
    assert_eq!(
        first,
        Err(AdapterError::Rejected("repository_ref_not_found".into()))
    );
    request.authority_fence = 4;
    assert_eq!(adapter.bootstrap_runtime(&handle, &request).await, first);
    let snapshot = backend.snapshot(&handle).await.unwrap();
    assert!(snapshot.workspaces.is_empty());
    assert!(!snapshot.credential_delivered);
}

#[tokio::test]
async fn v4_hosted_invalid_bootstrap_publishes_no_workspace_or_credential() {
    let (adapter, backend, handle, receiver) = fixture().await;
    let mut request = bootstrap_request(&receiver, "fixture-invalid-bootstrap");
    request.request.default_workspace.name = "../invalid".into();
    assert!(matches!(
        adapter.bootstrap_runtime(&handle, &request).await,
        Err(AdapterError::Rejected(_))
    ));
    let snapshot = backend.snapshot(&handle).await.unwrap();
    assert!(snapshot.workspaces.is_empty());
    assert!(!snapshot.credential_delivered);
}

fn launch() -> AgentProcessPlan {
    AgentProcessPlan {
        program: "fixture-agent".into(),
        args: vec![],
        env: BTreeMap::new(),
    }
}

pub(in crate::hosted::live) fn open_request(
    receiver: &RuntimeIdentity,
    slot: &str,
) -> OpenAgentCompleteRequest {
    let resources = AgentResourcePlan {
        agent_id: AgentSlot::new(slot),
        worktree: WorktreeTarget {
            workspace: "main".into(),
            name: slot.into(),
        },
        base: "HEAD".into(),
        files: vec![],
        symlinks: vec![],
        skills: vec![],
    };
    envelope(
        receiver,
        Some("workspace-id"),
        1,
        OpenAgentCompletePayload {
            rt_op_id: state::digest(format!("fixture-open-{slot}").as_bytes()),
            resources,
            launch: launch(),
        },
    )
}

pub(in crate::hosted::live) async fn open(
    adapter: &CodexAdapter,
    handle: &RuntimeHandle,
    receiver: &RuntimeIdentity,
    slot: &str,
) -> (ReopenAgent, AgentResourcePlan) {
    let request = open_request(receiver, slot);
    let opened = adapter.open_agent_complete(handle, &request).await.unwrap();
    assert_eq!(
        opened,
        adapter.open_agent_complete(handle, &request).await.unwrap()
    );
    (
        ReopenAgent {
            agent_id: opened.receipt.resources.agent_id,
            conversation_id: opened.receipt.conversation_id,
            cwd: opened.receipt.resources.worktree_path,
            home: opened.receipt.resources.home,
            launch: request.request.launch,
        },
        request.request.resources,
    )
}

#[tokio::test]
async fn v4_hosted_agent_authority_applies_only_to_its_current_slot() {
    use crate::owner_protocol::{scope, test_support::TestAuthority, TransportAuthority as _};

    let (adapter, backend, handle, receiver) = fixture().await;
    let bootstrap = bootstrap_request(&receiver, "fixture-owner-scope");
    let owner = TestAuthority::new(1);
    assert_eq!(
        scope(
            owner.clone(),
            adapter.bootstrap_runtime(&handle, &bootstrap)
        )
        .await,
        Err(AdapterError::AccessRevoked)
    );
    adapter
        .bootstrap_runtime(&handle, &bootstrap)
        .await
        .unwrap();
    let workspace = envelope(
        &receiver,
        None,
        1,
        InitializeWorkspacePayload {
            rt_op_id: state::digest(b"fixture-owner-workspace"),
            workspace: WorkspacePlan {
                workspace_id: "second-id".into(),
                name: "second".into(),
                ..bootstrap.request.default_workspace.clone()
            },
            setup: bootstrap.request.install,
        },
    );
    assert_eq!(
        scope(
            owner.clone(),
            adapter.initialize_workspace(&handle, &workspace)
        )
        .await,
        Err(AdapterError::AccessRevoked)
    );
    let unrelated = open_request(&receiver, "agent-2");
    assert_eq!(
        scope(
            owner.clone(),
            adapter.open_agent_complete(&handle, &unrelated)
        )
        .await,
        Err(AdapterError::AccessRevoked)
    );

    let mut matching = open_request(&receiver, "agent-1");
    for epoch in [1, 2] {
        let queued_owner = TestAuthority::new(epoch);
        let lock = backend.runtimes.lock().await;
        let mut queued = Box::pin(scope(
            queued_owner.clone(),
            adapter.open_agent_complete(&handle, &matching),
        ));
        assert!(futures_util::poll!(&mut queued).is_pending());
        queued_owner.revoke();
        drop(lock);
        assert_eq!(queued.await, Err(AdapterError::AccessRevoked));
        let before = backend.snapshot(&handle).await.unwrap();
        assert_eq!(before.agents.len(), usize::from(epoch == 2));
        let attached = scope(
            TestAuthority::new(epoch + 1),
            adapter.open_agent_complete(&handle, &matching),
        )
        .await
        .unwrap();
        assert_eq!(attached.authority_fence, matching.authority_fence);
        matching.authority_fence += 1;
    }
}

#[tokio::test]
async fn v4_hosted_purge_requires_the_slots_recorded_worktree() {
    let (adapter, backend, handle, receiver) = fixture().await;
    adapter
        .bootstrap_runtime(&handle, &bootstrap_request(&receiver, "fixture-purge"))
        .await
        .unwrap();
    let (first, resources) = open(&adapter, &handle, &receiver, "first").await;
    let (sibling, sibling_resources) = open(&adapter, &handle, &receiver, "sibling").await;
    let make_purge = |slot, fence, worktree| {
        envelope(
            &receiver,
            Some("workspace-id"),
            fence,
            PurgeAgentSlotPayload {
                rt_op_id: state::digest(&fence.to_be_bytes()),
                slot,
                worktree,
            },
        )
    };
    let before = backend.snapshot(&handle).await.unwrap();
    let nonexistent = WorktreeTarget {
        name: "nonexistent".into(),
        ..resources.worktree.clone()
    };
    for (fence, wrong) in [(2, nonexistent), (3, sibling_resources.worktree)] {
        let request = make_purge(first.agent_id.clone(), fence, Some(wrong));
        assert!(matches!(
            adapter.purge_agent_slot(&handle, &request).await,
            Err(AdapterError::OperationIdentityConflict(_))
        ));
        assert_eq!(backend.snapshot(&handle).await.unwrap(), before);
    }
    let exact = make_purge(first.agent_id.clone(), 4, Some(resources.worktree));
    adapter.purge_agent_slot(&handle, &exact).await.unwrap();
    let without_hint = make_purge(sibling.agent_id.clone(), 5, None);
    adapter
        .purge_agent_slot(&handle, &without_hint)
        .await
        .unwrap();
    let after = backend.snapshot(&handle).await.unwrap();
    assert!(after.worktrees.is_empty() && after.homes.is_empty() && after.agents.is_empty());
    let remove = envelope(
        &receiver,
        None,
        1,
        RemoveWorkspacePayload {
            rt_op_id: state::digest(b"remove-prepurged-workspace"),
            workspace_id: "workspace-id".into(),
            name: "main".into(),
            agent_slots: vec![first.agent_id, sibling.agent_id],
        },
    );
    adapter.remove_workspace(&handle, &remove).await.unwrap();
}

#[tokio::test]
async fn v4_hosted_open_reply_can_pause_after_the_effect_settles() {
    let (adapter, backend, handle, receiver) = fixture().await;
    adapter
        .bootstrap_runtime(&handle, &bootstrap_request(&receiver, "fixture-bootstrap"))
        .await
        .unwrap();
    let rt_op_id = state::digest(b"fixture-open-paused");
    let (committed, release) = backend.pause_open_agent_complete_reply(&handle, &rt_op_id);
    let runtime = handle.clone();
    let opening = tokio::spawn(async move { open(&adapter, &runtime, &receiver, "paused").await });
    tokio::time::timeout(std::time::Duration::from_secs(5), committed)
        .await
        .unwrap()
        .unwrap();
    assert!(backend
        .snapshot(&handle)
        .await
        .unwrap()
        .agents
        .contains_key(&AgentSlot::new("paused")));
    assert!(!opening.is_finished());
    release.send(()).unwrap();
    let (opened, _) = opening.await.unwrap();
    assert_eq!(opened.agent_id, AgentSlot::new("paused"));
}

#[tokio::test]
async fn v4_hosted_reopen_keeps_per_agent_results() {
    let (adapter, backend, handle, receiver) = fixture().await;
    let bootstrap = adapter
        .bootstrap_runtime(&handle, &bootstrap_request(&receiver, "fixture-bootstrap"))
        .await
        .unwrap();
    let (first, _) = open(&adapter, &handle, &receiver, "first").await;
    let (mut broken, _) = open(&adapter, &handle, &receiver, "broken").await;
    let (third, _) = open(&adapter, &handle, &receiver, "third").await;
    broken.conversation_id = ConversationId::new("a-different-conversation");

    let successor = {
        let mut runtimes = backend.runtimes.lock().await;
        let runtime = runtimes.get_mut(&handle).unwrap();
        runtime.boot_id = "1".repeat(32);
        runtime.agents.clear();
        runtime.credential_delivered = false;
        state::runtime_identity(runtime).unwrap()
    };
    assert_eq!(receiver.home_identity, successor.home_identity);
    assert_ne!(receiver.boot_id, successor.boot_id);
    assert_eq!(
        adapter
            .bootstrap_runtime(&handle, &bootstrap_request(&receiver, "fixture-bootstrap"))
            .await,
        Err(AdapterError::AccessRevoked),
    );
    let receiver = successor;
    let mut request = envelope(
        &receiver,
        None,
        4,
        RestoreAndReopenBatchPayload {
            rt_op_id: state::digest(b"fixture-reopen"),
            credential: credential(),
            pending_dir_tombstones: vec![
                RetainedDirectoryTombstone {
                    home_identity: receiver.home_identity.clone(),
                    incarnation_id: "retired-workspace-id".into(),
                    path: bootstrap.receipt.default_workspace.path,
                },
                RetainedDirectoryTombstone {
                    home_identity: receiver.home_identity.clone(),
                    incarnation_id: state::digest(b"fixture-old-worktree"),
                    path: first.cwd.clone(),
                },
            ],
            agents: vec![first.clone(), broken.clone(), third.clone()],
        },
    );
    let opened = adapter
        .restore_and_reopen_batch(&handle, &request)
        .await
        .unwrap();
    assert!(matches!(
        opened.receipt.agents.as_slice(),
        [AgentReopenOutcome::Reopened(a), AgentReopenOutcome::AgentFault(b), AgentReopenOutcome::Reopened(c)]
            if a.agent_id == first.agent_id && a.conversation_id == first.conversation_id
                && b.agent_id == broken.agent_id && !b.code.is_empty()
                && c.agent_id == third.agent_id && c.conversation_id == third.conversation_id
    ));
    request.authority_fence += 1;
    let replay = adapter
        .restore_and_reopen_batch(&handle, &request)
        .await
        .unwrap();
    assert_eq!(replay.authority_fence, request.authority_fence);
    assert_eq!(replay.receipt, opened.receipt);
    let snapshot = backend.snapshot(&handle).await.unwrap();
    assert_eq!(snapshot.agents.len(), 2);
    assert_eq!(
        snapshot.agents.get(&first.agent_id),
        Some(&first.conversation_id)
    );
    assert_eq!(
        snapshot.agents.get(&third.agent_id),
        Some(&third.conversation_id)
    );
    assert_eq!(snapshot.homes.len(), 3);
    assert_eq!(snapshot.workspaces["main"].workspace_id, "workspace-id");
    assert_eq!(snapshot.worktrees.len(), 3);
}
