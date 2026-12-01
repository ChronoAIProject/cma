use super::*;
use crate::codex::{CodexAdapter, CodexSandboxSpec};
use crate::wire::FencedRequest;
use crate::{RuntimeCredential, SandboxAdapter, SandboxSpec, WorkspaceSource};
use lifecycle::*;

pub(in crate::hosted) fn bootstrap_request(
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

fn credential() -> CredentialPlan {
    CredentialPlan {
        value: RuntimeCredential::new("fixture-runtime-credential"),
        custody_generation: Some(1),
        github_route: None,
    }
}

fn envelope<T>(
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

pub(in crate::hosted) async fn fixture() -> (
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

pub(super) async fn open(
    adapter: &CodexAdapter,
    handle: &RuntimeHandle,
    receiver: &RuntimeIdentity,
    slot: &str,
) -> (ReopenAgent, AgentResourcePlan) {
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
    let launch = launch();
    let request = envelope(
        receiver,
        Some("workspace-id"),
        1,
        OpenAgentCompletePayload {
            rt_op_id: state::digest(format!("fixture-open-{slot}").as_bytes()),
            resources: resources.clone(),
            launch: launch.clone(),
        },
    );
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
            launch,
        },
        resources,
    )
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

#[tokio::test]
async fn v4_hosted_tombstones_require_the_retained_home_before_removing_a_directory() {
    let (adapter, backend, handle, receiver) = fixture().await;
    let bootstrap = adapter
        .bootstrap_runtime(&handle, &bootstrap_request(&receiver, "fixture-bootstrap"))
        .await
        .unwrap();
    let workspace = bootstrap.receipt.default_workspace;
    let original = RetainedDirectoryTombstone {
        home_identity: receiver.home_identity.clone(),
        incarnation_id: workspace.workspace_id.clone(),
        path: workspace.path,
    };
    let foreign = RetainedDirectoryTombstone {
        home_identity: "foreign-home".into(),
        ..original.clone()
    };
    let request = |fence, key: &[u8], tombstones| {
        envelope(
            &receiver,
            None,
            fence,
            RestoreAndReopenBatchPayload {
                rt_op_id: state::digest(key),
                credential: credential(),
                pending_dir_tombstones: tombstones,
                agents: vec![],
            },
        )
    };
    let before = backend.snapshot(&handle).await.unwrap();
    assert!(matches!(
        adapter
            .restore_and_reopen_batch(
                &handle,
                &request(4, b"foreign-tombstone", vec![original.clone(), foreign]),
            )
            .await,
        Err(AdapterError::Rejected(message)) if message.contains("another retained home")
    ));
    assert_eq!(backend.snapshot(&handle).await.unwrap(), before);
    adapter
        .restore_and_reopen_batch(&handle, &request(5, b"valid-tombstone", vec![original]))
        .await
        .unwrap();
    assert!(backend
        .snapshot(&handle)
        .await
        .unwrap()
        .workspaces
        .is_empty());
}

#[tokio::test]
async fn v4_hosted_prepared_adoption_keeps_the_seeded_conversation() {
    let (adapter, backend, handle, receiver) = fixture().await;
    adapter
        .bootstrap_runtime(&handle, &bootstrap_request(&receiver, "fixture-prime"))
        .await
        .unwrap();
    let (seeded, resources) = open(&adapter, &handle, &receiver, "prepared").await;
    let seeded_stream =
        backend.runtimes.lock().await[&handle].agents[&seeded.agent_id].output_stream_id;
    let mut request = envelope(
        &receiver,
        Some("workspace-id"),
        4,
        PrepareAgentResourcesPayload {
            rt_op_id: state::digest(b"fixture-adopt-prep"),
            credential: credential(),
            resources,
            conversation_id: seeded.conversation_id.clone(),
            launch: seeded.launch,
        },
    );
    let adopted = adapter
        .prepare_agent_resources(&handle, &request)
        .await
        .unwrap();
    assert_eq!(adopted.receipt.conversation_id, seeded.conversation_id);
    assert_eq!(adopted.receipt.resources.worktree_path, seeded.cwd);
    assert_eq!(adopted.receipt.resources.home, seeded.home);
    assert!(!adopted.receipt.output_stream_id.is_nil());
    assert_eq!(adopted.receipt.output_stream_id, seeded_stream);
    request.authority_fence += 1;
    let replay = adapter
        .prepare_agent_resources(&handle, &request)
        .await
        .unwrap();
    assert_eq!(replay.receipt, adopted.receipt);
    assert_eq!(replay.authority_fence, request.authority_fence);

    request.authority_fence += 1;
    request.provenance.as_mut().unwrap().originating_fence = request.authority_fence;
    request.request.rt_op_id = state::digest(b"fixture-other-adoption");
    request.request.conversation_id = ConversationId::new("another-session");
    assert!(matches!(
        adapter.prepare_agent_resources(&handle, &request).await,
        Err(AdapterError::OperationIdentityConflict(_))
    ));
    assert_eq!(
        backend.snapshot(&handle).await.unwrap().agents,
        BTreeMap::from([(seeded.agent_id, seeded.conversation_id)])
    );
}

#[tokio::test]
async fn v4_hosted_workspace_replay_cannot_remove_a_replacement_lineage() {
    let (adapter, backend, handle, receiver) = fixture().await;
    let original = bootstrap_request(&receiver, "fixture-workspace-original");
    adapter.bootstrap_runtime(&handle, &original).await.unwrap();
    let (agent, _) = open(&adapter, &handle, &receiver, "child").await;
    let mut remove = envelope(
        &receiver,
        None,
        2,
        RemoveWorkspacePayload {
            rt_op_id: state::digest(b"fixture-workspace-remove"),
            workspace_id: original.request.default_workspace.workspace_id.clone(),
            name: original.request.default_workspace.name.clone(),
            agent_slots: vec![agent.agent_id],
        },
    );
    let removed = adapter.remove_workspace(&handle, &remove).await.unwrap();
    let snapshot = backend.snapshot(&handle).await.unwrap();
    assert!(snapshot.workspaces.is_empty());
    assert!(snapshot.agents.is_empty());
    assert!(snapshot.worktrees.is_empty());
    assert!(snapshot.homes.is_empty());

    let mut replacement = original.request.default_workspace;
    replacement.workspace_id = "replacement-workspace-id".into();
    let setup = CommandPlan {
        commands: vec![],
        ..original.request.install
    };
    let added = adapter
        .initialize_workspace(
            &handle,
            &envelope(
                &receiver,
                None,
                1,
                InitializeWorkspacePayload {
                    rt_op_id: state::digest(b"fixture-workspace-recreate"),
                    workspace: replacement.clone(),
                    setup,
                },
            ),
        )
        .await
        .unwrap();

    remove.authority_fence += 1;
    assert_eq!(
        adapter
            .remove_workspace(&handle, &remove)
            .await
            .unwrap()
            .receipt,
        removed.receipt
    );
    remove.authority_fence += 1;
    remove.provenance.as_mut().unwrap().originating_fence = remove.authority_fence;
    remove.request.rt_op_id = state::digest(b"fixture-workspace-delayed");
    assert!(matches!(
        adapter.remove_workspace(&handle, &remove).await,
        Err(AdapterError::OperationIdentityConflict(_))
    ));
    assert_eq!(
        backend.snapshot(&handle).await.unwrap().workspaces,
        BTreeMap::from([(replacement.name.clone(), added.receipt.workspace)])
    );
}

#[tokio::test]
async fn profile_upgrade_uses_archive_identity_after_provider_drops_display_name() {
    fn skill(version: &str) -> crate::AgentSkill {
        crate::AgentSkill {
            id: "research".into(),
            name: Some("Research".into()),
            version: Some(version.into()),
            archive_sha256: "a".repeat(64),
            source_url: "https://skills.example/archive".into(),
        }
    }

    for mismatch in [None, Some("id"), Some("version"), Some("digest")] {
        let (adapter, backend, handle, receiver) = fixture().await;
        adapter
            .bootstrap_runtime(
                &handle,
                &bootstrap_request(&receiver, "fixture-skill-bootstrap"),
            )
            .await
            .unwrap();
        let (opened, _) = open(&adapter, &handle, &receiver, "skill-slot").await;
        let mut installed = skill("1.0");
        installed.name = None;
        let home = {
            let mut runtimes = backend.runtimes.lock().await;
            let home = runtimes
                .get_mut(&handle)
                .unwrap()
                .homes
                .get_mut(&opened.agent_id)
                .unwrap();
            home.skills = vec![installed];
            home.clone()
        };
        let mut previous = skill("1.0");
        match mismatch {
            Some("id") => previous.id = "different".into(),
            Some("version") => previous.version = Some("9.0".into()),
            Some("digest") => previous.archive_sha256 = "c".repeat(64),
            None => {}
            _ => unreachable!(),
        }
        let install = crate::AgentSkillInstallRequest::upgrade(
            opened.agent_id.clone(),
            skill("1.1"),
            previous,
            None,
            1,
        );
        let mut request = envelope(
            &receiver,
            Some("workspace-id"),
            2,
            InstallSkillPayload {
                rt_op_id: state::digest(b"fixture-upgrade"),
                install,
            },
        );
        let original = request.clone();
        backend.record_install_skill_requests();
        backend.lose_next_lifecycle_response(&handle, &request.request.rt_op_id);
        let result = adapter.install_skill(&handle, &request).await;
        assert_eq!(
            backend.install_skill_requests(),
            [(handle.clone(), original.clone())]
        );
        if mismatch.is_some() {
            assert!(matches!(
                result,
                Err(AdapterError::OperationIdentityConflict(_))
            ));
            assert_eq!(
                backend.snapshot(&handle).await.unwrap().homes[&opened.agent_id],
                home
            );
        } else {
            assert!(matches!(result, Err(AdapterError::Unavailable(_))));
            assert_eq!(
                backend.snapshot(&handle).await.unwrap().homes[&opened.agent_id].skills,
                vec![skill("1.1")]
            );
            request.authority_fence = 3;
            let replay = adapter.install_skill(&handle, &request).await.unwrap();
            assert_eq!(replay.authority_fence, 3);
            assert_eq!(replay.receipt.rt_op_id, original.request.rt_op_id);
            assert_eq!(
                replay.receipt.installed,
                crate::AgentSkillInstallReceipt::from_request(&original.request.install)
            );
            assert_eq!(
                backend.install_skill_requests(),
                [(handle.clone(), original), (handle.clone(), request)],
            );
            assert_eq!(
                backend.snapshot(&handle).await.unwrap().homes[&opened.agent_id].skills,
                vec![skill("1.1")]
            );
        }
    }
}
