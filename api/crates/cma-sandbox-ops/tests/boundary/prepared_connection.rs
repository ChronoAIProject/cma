use cma_sandbox_ops::agent_worker::prepared_connection::prepared_ready_targets;
use layer2_core::{
    sandbox::{WarmAgent, WarmWorkspace},
    AgentId, WorkspaceId, WorktreeId,
};

#[test]
fn prepared_targets_keep_exact_order_and_conversation() {
    let member = |id: &str, conversation: Option<&str>| WarmAgent {
        id: AgentId(id.into()),
        worktree_id: WorktreeId(format!("tree-{id}")),
        skills: None,
        conversation_id: conversation.map(str::to_owned),
    };
    let roster = [
        WarmWorkspace {
            id: WorkspaceId("workspace-one".into()),
            resolved_commit: None,
            setup_ready: false,
            agents: vec![
                member("a", Some("recorded")),
                member("omit", Some("")),
                member("b", None),
            ],
        },
        WarmWorkspace {
            id: WorkspaceId("workspace-two".into()),
            resolved_commit: None,
            setup_ready: false,
            agents: vec![member("a", Some("duplicate")), member("c", None)],
        },
    ];
    let actual = |fallback| {
        prepared_ready_targets(&roster, fallback, 73)
            .into_iter()
            .map(|target| {
                (
                    target.agent_id.0,
                    target.conversation_id,
                    target.runtime_generation,
                )
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        actual("receipt"),
        [
            ("a".into(), "recorded".into(), 73),
            ("b".into(), "receipt".into(), 73),
            ("a".into(), "duplicate".into(), 73),
            ("c".into(), "receipt".into(), 73),
        ]
    );
    assert_eq!(
        actual(""),
        [
            ("a".into(), "recorded".into(), 73),
            ("a".into(), "duplicate".into(), 73),
        ]
    );
}

#[test]
fn prepared_connection_checks_original_identity_and_fence() {
    use cma_sandbox_ops::agent_worker::prepared_connection_rules::{
        prepared_connection_fenced, prepared_connection_identity_matches,
        PreparedConnectionIdentity,
    };
    let target = PreparedConnectionIdentity {
        sandbox: "sandbox-one",
        conversation: "conversation-one",
        generation: 15,
    };
    assert!(prepared_connection_identity_matches(target, target));
    for observed in [
        PreparedConnectionIdentity {
            sandbox: "other",
            ..target
        },
        PreparedConnectionIdentity {
            conversation: "other",
            ..target
        },
        PreparedConnectionIdentity {
            generation: 16,
            ..target
        },
    ] {
        assert!(!prepared_connection_identity_matches(observed, target));
    }
    assert!(!prepared_connection_fenced(None, 7));
    assert!(!prepared_connection_fenced(Some(6), 7));
    assert!(!prepared_connection_fenced(Some(7), 7));
    assert!(prepared_connection_fenced(Some(8), 7));
}
#[test]
fn prepared_readback_keeps_attachment_and_worktree_fields() {
    use cma_sandbox_domain::status::WorktreeStatus;
    use cma_sandbox_ops::agent_worker::prepared_readback_rules::{
        prepared_attachment_unchanged, prepared_worktree_unchanged, PreparedAttachmentFrame,
        PreparedWorktreeFrame,
    };

    let attachment = || PreparedAttachmentFrame {
        version: 1,
        runtime: "runtime",
        generation: 7,
        boot: "boot",
        operation: "operation",
        fence: 4,
        conversation: "original",
        conversation_generation: 5,
        stream: Some(13),
    };
    assert!(prepared_attachment_unchanged(&attachment(), &attachment()));
    for actual in [
        PreparedAttachmentFrame {
            version: 2,
            ..attachment()
        },
        PreparedAttachmentFrame {
            runtime: "other",
            ..attachment()
        },
        PreparedAttachmentFrame {
            generation: 8,
            ..attachment()
        },
        PreparedAttachmentFrame {
            boot: "other",
            ..attachment()
        },
        PreparedAttachmentFrame {
            operation: "other",
            ..attachment()
        },
        PreparedAttachmentFrame {
            fence: 5,
            ..attachment()
        },
        PreparedAttachmentFrame {
            conversation: "other",
            ..attachment()
        },
        PreparedAttachmentFrame {
            conversation_generation: 6,
            ..attachment()
        },
        PreparedAttachmentFrame {
            stream: Some(14),
            ..attachment()
        },
        PreparedAttachmentFrame {
            stream: None,
            ..attachment()
        },
    ] {
        assert!(!prepared_attachment_unchanged(&attachment(), &actual));
    }
    let worktree = || PreparedWorktreeFrame {
        id: "tree",
        workspace: "workspace",
        sandbox: "sandbox",
        owner: "owner",
        name: "wt-1",
        path: "home/tree",
        branch: "branch",
        base_commit: "commit",
        status: WorktreeStatus::Ready,
        agent: Some("agent"),
        revision: 7,
    };
    assert!(prepared_worktree_unchanged(&worktree(), &worktree()));
    for actual in [
        PreparedWorktreeFrame {
            id: "other",
            ..worktree()
        },
        PreparedWorktreeFrame {
            workspace: "other",
            ..worktree()
        },
        PreparedWorktreeFrame {
            sandbox: "other",
            ..worktree()
        },
        PreparedWorktreeFrame {
            owner: "other",
            ..worktree()
        },
        PreparedWorktreeFrame {
            name: "other",
            ..worktree()
        },
        PreparedWorktreeFrame {
            path: "other",
            ..worktree()
        },
        PreparedWorktreeFrame {
            branch: "other",
            ..worktree()
        },
        PreparedWorktreeFrame {
            base_commit: "other",
            ..worktree()
        },
        PreparedWorktreeFrame {
            status: WorktreeStatus::Removing,
            ..worktree()
        },
        PreparedWorktreeFrame {
            agent: None,
            ..worktree()
        },
        PreparedWorktreeFrame {
            agent: Some("other"),
            ..worktree()
        },
        PreparedWorktreeFrame {
            revision: 8,
            ..worktree()
        },
    ] {
        assert!(!prepared_worktree_unchanged(&worktree(), &actual));
    }
}
#[tokio::test]
async fn prepared_attachment_records_the_original_effect_order() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;

    use cma_sandbox_ops::agent_worker::{
        prepared_attachment::{attach_prepared_target, PreparedAttachmentPort},
        prepared_connection_rules::PreparedConnectionIdentity,
        prepared_readback_rules::PreparedAttachmentFrame,
    };
    use layer2_core::{
        sandbox::{
            store::SandboxStoreError, Agent, AgentOperationDelivery, AgentOperationIntent,
            AgentOperationRecord, AgentStatus, Worktree, WorktreeStatus,
        },
        SandboxId,
    };
    use layer3_adapter::{
        ConversationChannel, ConversationInputSender, ConversationUpdate, RetainedChoiceRestore,
    };
    use tokio::sync::mpsc;

    #[derive(Clone, Copy)]
    enum Scenario {
        Install,
        Reuse,
        WrongOwner,
        WrongSandbox,
        Settings,
        Managed,
        LaterFence,
        OtherConversation,
        ChangedAttachment,
        ChangedWorktree,
        LaterFenceAfterReconnect,
        LostOwner,
    }
    struct Guard<'a>(&'a Mutex<Vec<&'static str>>);
    impl Drop for Guard<'_> {
        fn drop(&mut self) {
            self.0.lock().unwrap().push("unlock");
        }
    }
    struct Observation {
        agent: Agent,
        tree: Worktree,
        stream: u128,
    }
    struct Recorder<'a> {
        case: Scenario,
        agent_id: AgentId,
        calls: &'a Mutex<Vec<&'static str>>,
        owners: AtomicUsize,
        reads: AtomicUsize,
        fences: AtomicUsize,
        recordings: AtomicUsize,
    }
    impl Recorder<'_> {
        fn record(&self, event: &'static str) {
            self.calls.lock().unwrap().push(event);
        }
    }
    impl<'log> PreparedAttachmentPort for Recorder<'log> {
        type AttachmentLock = Guard<'log>;
        type Observation = Observation;

        fn owner_agent(&self) -> &AgentId {
            &self.agent_id
        }
        fn owner_is_current(&self) -> bool {
            self.record("owner");
            let seen = self.owners.fetch_add(1, Ordering::Relaxed);
            !matches!(self.case, Scenario::LostOwner) || seen < 2
        }
        async fn lock_attachment(&self) -> Self::AttachmentLock {
            self.record("lock");
            Guard(self.calls)
        }
        async fn read_attachment(&self) -> Result<Option<Observation>, SandboxStoreError> {
            self.record("read");
            let readback = self.reads.fetch_add(1, Ordering::Relaxed) != 0;
            let mut agent = super::retained_agent_fixture::agent_fixture();
            agent.status = AgentStatus::Ready;
            agent.conversation.conversation_id = Some("prepared".into());
            agent.conversation.runtime_generation = Some(5);
            if matches!(self.case, Scenario::WrongSandbox) {
                agent.sandbox_id = SandboxId("foreign".into());
            }
            if matches!(self.case, Scenario::Settings | Scenario::Managed) {
                let settings = agent.settings();
                let intent = if matches!(self.case, Scenario::Settings) {
                    AgentOperationIntent::UpdateSettings {
                        settings,
                        previous: None,
                    }
                } else {
                    AgentOperationIntent::RefreshContext {
                        service_origin: None,
                        revision: 1,
                        readiness_receipt: "receipt".into(),
                        guidance: "guidance".into(),
                        previous_guidance: Vec::new(),
                        settings,
                        working_directory: None,
                    }
                };
                agent.conversation.operation = Some(AgentOperationRecord {
                    sequence: 1,
                    runtime_generation: 5,
                    turn_sequence: 1,
                    intent,
                    state: AgentOperationDelivery::DispatchFenced,
                    dispatch_fenced_at: agent.created_at.clone(),
                    write_confirmed_at: None,
                    execution_observed_at: None,
                    failed_at: None,
                    failure: None,
                });
            }
            let tree = Worktree {
                id: agent.worktree_id.clone(),
                workspace_id: agent.workspace_id.clone(),
                sandbox_id: agent.sandbox_id.clone(),
                owner: agent.owner.clone(),
                name: "tree".into(),
                path: "path".into(),
                branch: "branch".into(),
                base_commit: "commit".into(),
                status: WorktreeStatus::Ready,
                agent_id: Some(agent.id.clone()),
                revision: if readback && matches!(self.case, Scenario::ChangedWorktree) {
                    2
                } else {
                    1
                },
            };
            let stream = if readback && matches!(self.case, Scenario::ChangedAttachment) {
                22
            } else {
                11
            };
            Ok(Some(Observation {
                agent,
                tree,
                stream,
            }))
        }
        fn agent<'a>(&self, observation: &'a Observation) -> &'a Agent {
            &observation.agent
        }
        fn sandbox<'a>(&self, observation: &'a Observation) -> &'a SandboxId {
            &observation.agent.sandbox_id
        }
        fn worktree<'a>(&self, observation: &'a Observation) -> &'a Worktree {
            &observation.tree
        }
        fn attachment<'a>(&self, observation: &'a Observation) -> PreparedAttachmentFrame<'a> {
            PreparedAttachmentFrame {
                version: 1,
                runtime: "original",
                generation: 19,
                boot: "boot",
                operation: "operation",
                fence: 4,
                conversation: "prepared",
                conversation_generation: 5,
                stream: Some(observation.stream),
            }
        }
        fn records_attachment(&self, fence: u64) -> bool {
            self.record("recording");
            assert_eq!(fence, 4);
            let prior = self.recordings.fetch_add(1, Ordering::Relaxed);
            matches!(self.case, Scenario::Reuse) || prior > 0
        }
        fn published_fence(&self) -> Option<u64> {
            self.record("fence");
            let prior = self.fences.fetch_add(1, Ordering::Relaxed);
            if matches!(self.case, Scenario::LaterFence)
                || (matches!(self.case, Scenario::LaterFenceAfterReconnect) && prior > 0)
            {
                Some(5)
            } else {
                Some(4)
            }
        }
        async fn reconnect_prepared_receiver(
            &self,
            observation: &Observation,
            _updates: mpsc::Sender<ConversationUpdate>,
        ) -> Result<ConversationChannel, SandboxStoreError> {
            self.record("reconnect");
            assert_eq!(observation.stream, 11);
            let conversation = if matches!(self.case, Scenario::OtherConversation) {
                "foreign"
            } else {
                "prepared"
            };
            Ok(ConversationChannel {
                input: ConversationInputSender::spawn(1, |_| async { Ok(()) }),
                conversation_id: Some(conversation.into()),
            })
        }
        fn install(
            &self,
            observation: &Observation,
            _input: ConversationInputSender,
            _updates: mpsc::Receiver<ConversationUpdate>,
        ) -> Result<(), SandboxStoreError> {
            self.record("install");
            assert_eq!(observation.stream, 11);
            assert_eq!(self.reads.load(Ordering::Relaxed), 2);
            Ok(())
        }
        async fn record_restored_choices(
            &self,
            observation: &Observation,
            restored: RetainedChoiceRestore,
        ) {
            self.record("choices");
            assert_eq!(observation.tree.revision, 1);
            assert_eq!(restored, RetainedChoiceRestore::NotAttempted);
        }
    }

    let agent = AgentId("agent-original".into());
    let target = PreparedConnectionIdentity {
        sandbox: "sbx_retained",
        conversation: "prepared",
        generation: 5,
    };
    for (case, expected, events) in [
        (
            Scenario::Install,
            Ok(true),
            &[
                "owner",
                "lock",
                "read",
                "owner",
                "recording",
                "fence",
                "reconnect",
                "read",
                "owner",
                "fence",
                "install",
                "choices",
                "owner",
                "recording",
                "unlock",
            ][..],
        ),
        (
            Scenario::Reuse,
            Ok(false),
            &[
                "owner",
                "lock",
                "read",
                "owner",
                "recording",
                "owner",
                "recording",
                "unlock",
            ][..],
        ),
        (
            Scenario::WrongOwner,
            Err(SandboxStoreError::Conflict),
            &[][..],
        ),
        (
            Scenario::WrongSandbox,
            Err(SandboxStoreError::Conflict),
            &["owner", "lock", "read", "unlock"][..],
        ),
        (
            Scenario::Settings,
            Ok(false),
            &["owner", "lock", "read", "unlock"][..],
        ),
        (
            Scenario::Managed,
            Ok(false),
            &["owner", "lock", "read", "unlock"][..],
        ),
        (
            Scenario::LaterFence,
            Err(SandboxStoreError::Conflict),
            &[
                "owner",
                "lock",
                "read",
                "owner",
                "recording",
                "fence",
                "unlock",
            ][..],
        ),
        (
            Scenario::OtherConversation,
            Err(SandboxStoreError::Conflict),
            &[
                "owner",
                "lock",
                "read",
                "owner",
                "recording",
                "fence",
                "reconnect",
                "unlock",
            ][..],
        ),
        (
            Scenario::ChangedAttachment,
            Err(SandboxStoreError::Conflict),
            &[
                "owner",
                "lock",
                "read",
                "owner",
                "recording",
                "fence",
                "reconnect",
                "read",
                "owner",
                "unlock",
            ][..],
        ),
        (
            Scenario::ChangedWorktree,
            Err(SandboxStoreError::Conflict),
            &[
                "owner",
                "lock",
                "read",
                "owner",
                "recording",
                "fence",
                "reconnect",
                "read",
                "owner",
                "unlock",
            ][..],
        ),
        (
            Scenario::LaterFenceAfterReconnect,
            Err(SandboxStoreError::Conflict),
            &[
                "owner",
                "lock",
                "read",
                "owner",
                "recording",
                "fence",
                "reconnect",
                "read",
                "owner",
                "fence",
                "unlock",
            ][..],
        ),
        (
            Scenario::LostOwner,
            Err(SandboxStoreError::Conflict),
            &[
                "owner",
                "lock",
                "read",
                "owner",
                "recording",
                "fence",
                "reconnect",
                "read",
                "owner",
                "unlock",
            ][..],
        ),
    ] {
        let calls = Mutex::new(Vec::new());
        let owner = if matches!(case, Scenario::WrongOwner) {
            AgentId("other-agent".into())
        } else {
            agent.clone()
        };
        let port = Recorder {
            case,
            agent_id: owner,
            calls: &calls,
            owners: AtomicUsize::new(0),
            reads: AtomicUsize::new(0),
            fences: AtomicUsize::new(0),
            recordings: AtomicUsize::new(0),
        };
        assert_eq!(
            attach_prepared_target(&port, &agent, target, 256).await,
            expected
        );
        assert_eq!(calls.into_inner().unwrap(), events);
    }
}
#[tokio::test(start_paused = true)]
async fn prepared_ready_wakes_after_confirmed_ownership() {
    use std::sync::{Arc, Mutex};

    use cma_sandbox_ops::agent_worker::{
        prepared_connection::PreparedConnectionTarget,
        prepared_placement_rules::prepared_placement_matches,
        prepared_ready::{attach_prepared_ready, PreparedReadyPort},
    };
    use layer2_core::{
        agent_ownership::{
            execution_authority, test_support::MemoryOwnershipStore, Authority, Member,
            OwnershipCoordinator, PROTOCOL_VERSION,
        },
        sandbox::store::SandboxStoreError,
        SandboxId,
    };

    #[derive(Default)]
    struct Recorder(Mutex<Vec<String>>);

    impl PreparedReadyPort for Recorder {
        async fn attach(
            &self,
            authority: &Authority,
            target: &PreparedConnectionTarget,
            sandbox: &SandboxId,
        ) -> Result<bool, SandboxStoreError> {
            let installed = execution_authority().unwrap();
            assert_eq!(installed.token, authority.token);
            assert_eq!(installed.token.agent_id, target.agent_id);
            assert_eq!(installed.placement_target().unwrap().sandbox_id, *sandbox);
            self.0
                .lock()
                .unwrap()
                .push(format!("attach {}", target.agent_id));
            if target.conversation_id == "refused" {
                Err(SandboxStoreError::Conflict)
            } else {
                Ok(false)
            }
        }

        fn wake_agent(&self, agent: &AgentId) {
            self.0.lock().unwrap().push(format!("wake {agent}"));
        }

        fn notify_sandbox(&self, sandbox: &SandboxId) {
            self.0.lock().unwrap().push(format!("notify {sandbox}"));
        }
    }

    assert!(prepared_placement_matches(
        Some(("agent", "sandbox")),
        "agent",
        "sandbox"
    ));
    assert!(!prepared_placement_matches(
        Some(("agent", "other")),
        "agent",
        "sandbox"
    ));
    assert!(!prepared_placement_matches(
        Some(("other", "sandbox")),
        "agent",
        "sandbox"
    ));
    assert!(!prepared_placement_matches(None, "agent", "sandbox"));

    let sandbox = SandboxId("original".into());
    let original_targets =
        ["reused", "refused", "displaced"].map(|name| PreparedConnectionTarget {
            agent_id: AgentId(name.into()),
            conversation_id: name.into(),
            runtime_generation: 12,
        });
    let recorder = Recorder::default();
    attach_prepared_ready(&recorder, None, &sandbox, &original_targets).await;
    assert_eq!(*recorder.0.lock().unwrap(), ["notify original"]);

    let store = Arc::new(MemoryOwnershipStore::default());
    store.set_parent(original_targets[0].agent_id.clone(), sandbox.clone());
    store.set_parent(original_targets[1].agent_id.clone(), sandbox.clone());
    store.set_parent(
        original_targets[2].agent_id.clone(),
        SandboxId("other".into()),
    );
    let coordinator = OwnershipCoordinator::register(
        store,
        Member {
            instance_id: "prepared-worker".into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "http://fixture.invalid".into(),
            expires_at_ms: 0,
            draining: false,
            owned_agents: 0,
            max_owned_agents: 4,
        },
    )
    .await
    .unwrap();
    recorder.0.lock().unwrap().clear();
    attach_prepared_ready(&recorder, Some(&coordinator), &sandbox, &original_targets).await;
    assert_eq!(
        recorder.0.into_inner().unwrap(),
        [
            "attach reused",
            "wake reused",
            "attach refused",
            "notify original"
        ],
    );
}
#[test]
fn prepared_recording_requires_same_publication() {
    use cma_sandbox_ops::agent_worker::prepared_recording_rules::{
        prepared_recording_fence_matches, prepared_recording_unchanged, PreparedRecording,
    };

    let original = PreparedRecording {
        agent: "agent",
        conversation: "conversation",
        generation: 5,
        fence: 7,
        nonce: 2,
        inserted: false,
    };
    assert!(prepared_recording_fence_matches(&original, 7));
    assert!(!prepared_recording_fence_matches(&original, 6));
    assert!(!prepared_recording_fence_matches(&original, 8));
    assert!(prepared_recording_unchanged(&original, Some(original)));
    assert!(!prepared_recording_unchanged(&original, None));
    for different in [
        PreparedRecording {
            agent: "other",
            ..original
        },
        PreparedRecording {
            conversation: "other",
            ..original
        },
        PreparedRecording {
            generation: 6,
            ..original
        },
        PreparedRecording {
            fence: 8,
            ..original
        },
        PreparedRecording {
            nonce: 3,
            ..original
        },
        PreparedRecording {
            inserted: true,
            ..original
        },
    ] {
        assert!(!prepared_recording_unchanged(&original, Some(different)));
    }
}
