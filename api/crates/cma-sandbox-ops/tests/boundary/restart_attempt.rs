use cma_sandbox_ops::agent_worker::restart_attempt_rules::{
    restart_dispatch_route, RestartDispatch,
};

#[test]
fn pinned_restart_requires_a_clock_before_cutoff() {
    assert!(matches!(
        restart_dispatch_route::<_, &str>(Some("original request"), Ok(10), 11),
        Ok(RestartDispatch::Proceed {
            request: "original request",
            sampled_at_ms: 10
        })
    ));
    assert!(matches!(
        restart_dispatch_route::<&str, &str>(None, Ok(10), 11),
        Ok(RestartDispatch::Superseded)
    ));
    for pin in [None, Some("original request")] {
        for now in [11, 12] {
            assert!(matches!(
                restart_dispatch_route::<_, &str>(pin, Ok(now), 11),
                Ok(RestartDispatch::Rollback)
            ));
        }
        assert!(matches!(
            restart_dispatch_route(pin, Err("clock unavailable"), 11),
            Err("clock unavailable")
        ));
    }
}

#[tokio::test]
async fn restart_observes_timer_custody_and_provider_in_order() {
    use cma_operation_runner::fenced_timeout::restart_agent_rules::CustodyLoss;
    use cma_sandbox_ops::agent_worker::restart_attempt::{select_restart_attempt, RestartAttempt};
    use layer3_adapter::AdapterError;
    use std::future::{pending, poll_fn, ready};

    let first = select_restart_attempt::<u64>(
        ready(()),
        poll_fn(|_| panic!("custody polled after the deadline")),
        poll_fn(|_| panic!("Restart provider polled after the deadline")),
    )
    .await;
    assert!(matches!(first, RestartAttempt::TimerElapsed));

    let second = select_restart_attempt::<u64>(
        pending(),
        ready(CustodyLoss::Withdrawn),
        poll_fn(|_| panic!("Restart provider polled after custody withdrawal")),
    )
    .await;
    assert!(matches!(
        second,
        RestartAttempt::CustodyLost(CustodyLoss::Withdrawn)
    ));

    let provider =
        select_restart_attempt(pending(), pending(), ready(Ok("original receipt"))).await;
    assert!(matches!(
        provider,
        RestartAttempt::Provider(Ok("original receipt"))
    ));

    let error = AdapterError::Rejected("original provider refusal".into());
    let provider =
        select_restart_attempt::<u64>(pending(), pending(), ready(Err(error.clone()))).await;
    assert!(matches!(provider, RestartAttempt::Provider(Err(observed)) if observed == error));
}
#[tokio::test]
async fn restart_runtime_uses_only_a_qualified_original_receiver() {
    use cma_sandbox_ops::agent_worker::{
        restart_runtime::runtime_is_pinned, support::AgentContext,
    };
    use layer2_core::sandbox::{
        store::AgentRuntimeLineage, SandboxStatus, WorkspaceStatus, Worktree, WorktreeStatus,
    };
    use layer3_adapter::{AdapterError, RuntimeHandle};
    use std::{cell::Cell, future::poll_fn};

    let (mut sandbox, status) = super::runtime_authority_fixture();
    sandbox.status = SandboxStatus::Active;
    let mut workspace = super::worker_custody::workspace_fixture(&sandbox);
    workspace.status = WorkspaceStatus::Ready;
    let agent = super::retained_agent_fixture::agent_fixture();
    let pin = AgentRuntimeLineage {
        sandbox_id: sandbox.id.clone(),
        generation: status.generation,
        home_identity: status.home_identity.clone(),
        boot_id: status.boot_id.clone(),
    };
    let mut context = AgentContext {
        worktree: Worktree {
            id: agent.worktree_id.clone(),
            workspace_id: workspace.id.clone(),
            sandbox_id: sandbox.id.clone(),
            owner: agent.owner.clone(),
            name: "tree".into(),
            path: "path".into(),
            branch: "branch".into(),
            base_commit: "base".into(),
            status: WorktreeStatus::Ready,
            agent_id: Some(agent.id),
            revision: 1,
        },
        sandbox,
        workspace,
        runtime: RuntimeHandle::new("original-runtime"),
        runtime_status: None,
    };
    context.workspace.status = WorkspaceStatus::Preparing;
    assert!(
        !runtime_is_pinned(
            &context,
            &pin,
            poll_fn(|_| panic!("provider read before the Workspace is ready")),
        )
        .await
    );
    context.workspace.status = WorkspaceStatus::Ready;
    context.runtime_status = Some(status.clone());
    assert!(
        runtime_is_pinned(
            &context,
            &pin,
            poll_fn(|_| panic!("provider read with a cached original runtime")),
        )
        .await
    );
    context.runtime_status.as_mut().unwrap().boot_id = "b".repeat(32);
    assert!(
        !runtime_is_pinned(
            &context,
            &pin,
            poll_fn(|_| panic!("provider read after a different cached boot")),
        )
        .await
    );
    context.runtime_status.as_mut().unwrap().boot_id = "not-a-boot".into();
    assert!(
        !runtime_is_pinned(
            &context,
            &pin,
            poll_fn(|_| panic!("provider read after an invalid cached status")),
        )
        .await
    );

    context.runtime_status = None;
    let reads = Cell::new(0);
    assert!(
        runtime_is_pinned(&context, &pin, async {
            reads.set(reads.get() + 1);
            Ok(status.clone())
        })
        .await
    );
    let mut foreign_home = pin;
    foreign_home.home_identity = "foreign".into();
    assert!(
        !runtime_is_pinned(&context, &foreign_home, async {
            reads.set(reads.get() + 1);
            Ok(status)
        })
        .await
    );
    assert!(
        !runtime_is_pinned(&context, &foreign_home, async {
            reads.set(reads.get() + 1);
            Err(AdapterError::Unavailable("provider offline".into()))
        })
        .await
    );
    assert_eq!(reads.get(), 3);
}
#[tokio::test(start_paused = true)]
async fn numbered_restart_orders_pin_and_dispatch() {
    use std::{sync::Mutex, time::Duration};

    use cma_operation_runner::fenced_timeout::{
        restart_agent_rules::RestartReadyWrite, Outcome, RollbackCause,
    };
    use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};
    use cma_sandbox_ops::agent_worker::{
        restart::{run_scoped_restart, RestartPort},
        support::AgentContext,
    };
    use layer2_core::{
        agent_ownership::OwnershipCoordinator,
        sandbox::{
            store::{AgentRestartSource, SandboxStoreError},
            Agent, SandboxStatus, WorkspaceStatus, Worktree, WorktreeStatus,
        },
    };
    use layer3_adapter::{
        wire::v4::RestartAgentRequest, AdapterCapabilities, AdapterError, AgentOpenRequest,
        ConversationChannel, ConversationInputSender, ConversationUpdate, RetainedChoiceRestore,
        RuntimeHandle, RuntimeStatus,
    };

    #[derive(Clone, Copy)]
    enum Case {
        Published,
        ActivationLost,
        StaleWrite,
        MissingPin,
        MissingPinPastCutoff,
        Revoked,
        CapabilityRefused,
    }

    struct Recorder {
        calls: Mutex<Vec<&'static str>>,
        case: Case,
        source: AgentRestartSource,
        context: AgentContext,
        original: ActiveOpLease,
    }

    impl Recorder {
        fn note(&self, step: &'static str) {
            self.calls.lock().unwrap().push(step);
        }
    }

    impl RestartPort for Recorder {
        type Dispatch = RestartAgentRequest;
        type Receipt = u64;
        type Attachment = u64;
        type ActivationError = &'static str;

        fn ownership(&self) -> Option<&OwnershipCoordinator> {
            self.note("track");
            None
        }

        async fn source(
            &self,
            _: &Agent,
            lease: &ActiveOpLease,
        ) -> Result<AgentRestartSource, SandboxStoreError> {
            assert_eq!(lease, &self.original);
            self.note("source");
            Ok(self.source.clone())
        }

        async fn context(&self, _: &Agent) -> Result<AgentContext, SandboxStoreError> {
            self.note("context");
            Ok(AgentContext {
                sandbox: self.context.sandbox.clone(),
                workspace: self.context.workspace.clone(),
                worktree: self.context.worktree.clone(),
                runtime: self.context.runtime.clone(),
                runtime_status: self.context.runtime_status.clone(),
            })
        }

        async fn pin(
            &self,
            agent: &Agent,
            lease: &ActiveOpLease,
            request: RestartAgentRequest,
            open: AgentOpenRequest,
        ) -> Result<Option<(RestartAgentRequest, RestartAgentRequest)>, SandboxStoreError> {
            self.note("pin");
            assert_eq!(lease, &self.original);
            assert_eq!(request.authority_fence, lease.op_fence);
            assert_eq!(request.request.agent.agent_id.as_str(), agent.id.as_str());
            assert_eq!(request.request.rt_op_id, open.operation_id);
            assert_eq!(
                open.resume_conversation.as_deref(),
                Some(self.source.conversation_id.as_str())
            );
            if matches!(self.case, Case::MissingPin | Case::MissingPinPastCutoff) {
                return Ok(None);
            }
            Ok(Some((request.clone(), request)))
        }

        async fn reserve_rollback(
            &self,
            _: &Agent,
            lease: &ActiveOpLease,
            cause: RollbackCause,
            context: &AgentContext,
            source: &AgentRestartSource,
        ) -> Result<Outcome, SandboxStoreError> {
            self.note("rollback");
            assert_eq!(lease, &self.original);
            assert_eq!(context.sandbox.id, self.context.sandbox.id);
            assert_eq!(source, &self.source);
            if matches!(self.case, Case::CapabilityRefused) {
                assert_eq!(cause, RollbackCause::EffectRefused);
            } else {
                assert_eq!(cause, RollbackCause::Deadline);
            }
            Ok(Outcome::RolledBack)
        }

        async fn runtime_status(&self, _: &RuntimeHandle) -> Result<RuntimeStatus, AdapterError> {
            panic!("the original cached runtime already qualifies")
        }

        async fn restart_and_attach(
            &self,
            _: &Agent,
            _: &AgentContext,
            request: &RestartAgentRequest,
            pinned: &RestartAgentRequest,
            _: tokio::sync::mpsc::Sender<ConversationUpdate>,
        ) -> Result<(u64, ConversationChannel), AdapterError> {
            self.note("effect");
            assert_eq!(request, pinned);
            if matches!(self.case, Case::Revoked) {
                return Err(AdapterError::AccessRevoked);
            }
            Ok((
                41,
                ConversationChannel {
                    input: ConversationInputSender::spawn(1, |_| async { Ok(()) }),
                    conversation_id: Some(self.source.conversation_id.clone()),
                },
            ))
        }

        fn capabilities(&self) -> AdapterCapabilities {
            self.note("capabilities");
            AdapterCapabilities { conversation: true, ..Default::default() }
        }

        fn attach(
            &self,
            agent: &Agent,
            source: &AgentRestartSource,
            generation: u64,
            fence: u64,
            _: ConversationInputSender,
            _: tokio::sync::mpsc::Receiver<ConversationUpdate>,
        ) -> Result<u64, SandboxStoreError> {
            self.note("stage");
            assert_eq!(agent.id.as_str(), "agent-original");
            assert_eq!(source, &self.source);
            assert_eq!(generation, 18);
            assert_eq!(fence, self.original.op_fence);
            Ok(83)
        }

        async fn publish_ready(
            &self,
            _: &Agent,
            lease: &ActiveOpLease,
            pinned: &RestartAgentRequest,
            receipt: &u64,
            timestamp: &str,
        ) -> Result<RestartReadyWrite, SandboxStoreError> {
            self.note("ready");
            assert_eq!(lease, &self.original);
            assert_eq!(pinned.authority_fence, lease.op_fence);
            assert_eq!(*receipt, 41);
            assert!(!timestamp.is_empty());
            if matches!(self.case, Case::StaleWrite) {
                return Ok(RestartReadyWrite::StaleFence);
            }
            Ok(RestartReadyWrite::Applied)
        }

        fn activate(&self, attachment: &u64) -> Result<(), &'static str> {
            self.note("activate");
            assert_eq!(*attachment, 83);
            if matches!(self.case, Case::ActivationLost) {
                Err("local activation lost")
            } else {
                Ok(())
            }
        }

        async fn recover(&self, attachment: &u64) {
            self.note("recover");
            assert_eq!(*attachment, 83);
        }

        fn release(&self, attachment: &u64) {
            self.note("release");
            assert_eq!(*attachment, 83);
        }

        async fn record_choices(
            &self,
            _: &Agent,
            pinned: &RestartAgentRequest,
            fence: u64,
            result: RetainedChoiceRestore,
        ) {
            self.note("choices");
            assert_eq!(pinned.authority_fence, fence);
            assert_eq!(result, RetainedChoiceRestore::NotAttempted);
        }
    }

    for (case, outcome, order) in [
        (
            Case::Published,
            Outcome::Published,
            &[
                "track",
                "source",
                "context",
                "pin",
                "effect",
                "capabilities",
                "stage",
                "ready",
                "activate",
                "choices",
            ][..],
        ),
        (
            Case::ActivationLost,
            Outcome::Published,
            &[
                "track",
                "source",
                "context",
                "pin",
                "effect",
                "capabilities",
                "stage",
                "ready",
                "activate",
                "recover",
            ][..],
        ),
        (
            Case::StaleWrite,
            Outcome::StaleFence,
            &[
                "track",
                "source",
                "context",
                "pin",
                "effect",
                "capabilities",
                "stage",
                "ready",
                "release",
            ][..],
        ),
        (
            Case::MissingPin,
            Outcome::Superseded,
            &["track", "source", "context", "pin"][..],
        ),
        (
            Case::MissingPinPastCutoff,
            Outcome::RolledBack,
            &["track", "source", "context", "pin", "rollback"][..],
        ),
        (
            Case::CapabilityRefused,
            Outcome::RolledBack,
            &["track", "source", "context", "pin", "effect", "capabilities", "rollback"][..],
        ),
        (
            Case::Revoked,
            Outcome::Superseded,
            &["track", "source", "context", "pin", "effect"][..],
        ),
    ] {
        let (mut sandbox, runtime) = super::runtime_authority_fixture();
        sandbox.status = SandboxStatus::Active;
        let mut agent = super::retained_agent_fixture::agent_fixture();
        agent.sandbox_id = sandbox.id.clone();
        agent.conversation.runtime_generation = Some(17);
        agent.capabilities = if matches!(case, Case::CapabilityRefused) {
            layer2_core::RuntimeCapabilities::new([
                layer2_core::RuntimeCapability::Conversation,
                layer2_core::RuntimeCapability::Snapshot,
            ])
        } else {
            Default::default()
        };
        let mut workspace = super::worker_custody::workspace_fixture(&sandbox);
        workspace.status = WorkspaceStatus::Ready;
        agent.workspace_id = workspace.id.clone();
        let source = super::worker_custody::restart_source(&runtime);
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap();
        let now = i64::try_from(now.as_millis()).unwrap();
        let mut lease = ActiveOpLease::successor(
            None,
            "restart:original".into(),
            MajorOpKind::RestartAgent,
            "member".into(),
            now,
        )
        .unwrap();
        lease.lease_until_ms = now + 90_000;
        if matches!(case, Case::MissingPinPastCutoff) {
            lease.deadline_at_ms = now;
        }
        let context = AgentContext {
            worktree: Worktree {
                id: agent.worktree_id.clone(),
                workspace_id: workspace.id.clone(),
                sandbox_id: sandbox.id.clone(),
                owner: agent.owner.clone(),
                name: "worktree-original".into(),
                path: "/home/cma/project/.worktrees/worktree-original".into(),
                branch: "branch".into(),
                base_commit: "base".into(),
                status: WorktreeStatus::Ready,
                agent_id: Some(agent.id.clone()),
                revision: 1,
            },
            sandbox,
            workspace,
            runtime: RuntimeHandle::new("original-runtime"),
            runtime_status: Some(runtime),
        };
        let port = Recorder {
            calls: Mutex::new(vec![]),
            case,
            source,
            context,
            original: lease.clone(),
        };
        assert_eq!(
            run_scoped_restart(&port, &agent, &lease, Duration::from_secs(5)).await,
            Ok(outcome)
        );
        assert_eq!(port.calls.into_inner().unwrap(), order);
    }
}
#[test]
fn restart_qualification_checks_every_required_capability() {
    use cma_sandbox_ops::agent_worker::restart_capabilities::restart_receiver_supports;
    use layer2_core::{RuntimeCapabilities, RuntimeCapability};
    use layer3_adapter::AdapterCapabilities;

    let all = AdapterCapabilities {
        conversation: true,
        snapshot: true,
        steer: true,
        interrupt: true,
        usage: true,
        resources: true,
        per_agent_home: false,
    };
    let grants = [
        RuntimeCapability::Conversation,
        RuntimeCapability::Snapshot,
        RuntimeCapability::Steer,
        RuntimeCapability::Interrupt,
        RuntimeCapability::Usage,
        RuntimeCapability::Resources,
    ];
    let none = AdapterCapabilities::default();
    assert!(restart_receiver_supports(
        none,
        &RuntimeCapabilities::default()
    ));
    let required = RuntimeCapabilities::new(grants);
    assert!(restart_receiver_supports(all, &required));
    for advertised in [
        AdapterCapabilities {
            conversation: false,
            ..all
        },
        AdapterCapabilities {
            snapshot: false,
            ..all
        },
        AdapterCapabilities {
            steer: false,
            ..all
        },
        AdapterCapabilities {
            interrupt: false,
            ..all
        },
        AdapterCapabilities {
            usage: false,
            ..all
        },
        AdapterCapabilities {
            resources: false,
            ..all
        },
    ] {
        assert!(!restart_receiver_supports(advertised, &required));
    }
}
