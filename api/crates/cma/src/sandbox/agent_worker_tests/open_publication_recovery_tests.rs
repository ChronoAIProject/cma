//! Publication of a completed Open is conditional on the original startup custody.
use super::cleanup_scheduling_tests::ScopedDeleteFixture;
use super::connection_recovery_cases::{settled_agent_fence, RetainedConnectionFixture};
use super::ledger_hold_tests::expire_custody_for_takeover;
use super::lifecycle_connection_tests::admit_fixture_pause;
use super::startup_failure_tests::pending_startup_command;
use super::*;
use crate::sandbox::agent_worker::ScheduleOutcome;
use layer2_core::sandbox::agent_io::{AgentCommandStore as _, AgentResponseStatus};
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::{AgentTitle, AgentTitleStore, SetAgentTitleOutcome};
use mongodb::{
    bson::{doc, Document},
    options::ClientOptions,
    Client,
};

#[test]
fn open_reply_refuses_changed_evidence_before_ready() {
    use crate::sandbox::agent_worker::support::effects::AgentOperationClaim;
    use crate::sandbox::worker::fenced_timeout::{
        OperationContext, OperationResource, PhaseBError, QuiescenceTarget,
    };
    use layer2_core::sandbox::lifecycle::MajorOpKind;
    use layer3_adapter::wire::v4::{
        OpenAgentCompleteReceipt, OpenAgentCompleteResponse, PreparedAgentResources, WorktreeTarget,
    };
    use layer3_adapter::ConversationId;

    let lease = ActiveOpLease::successor(
        None,
        "start-operation".into(),
        MajorOpKind::StartAgent,
        "member".into(),
        1_000,
    )
    .unwrap();
    let fence = lease.op_fence;
    let claim = AgentOperationClaim {
        startup: None,
        context: OperationContext {
            sandbox_id: SandboxId("sandbox".into()),
            resource: OperationResource::Agent("agent".into()),
            lease,
            owner_epoch: 3,
            runtime_generation: 4,
            attempt: 1,
            quiescence_target: QuiescenceTarget::AgentSlot {
                runtime_id: "runtime".into(),
                boot_id: "boot".into(),
                slot: "agent".into(),
                authority_fence: fence,
            },
        },
        status: AgentStatus::Starting,
        owner: SubjectId("owner".into()),
        workspace_id: WorkspaceId("workspace".into()),
        worktree_id: WorktreeId("worktree".into()),
        worktree: WorktreeTarget {
            workspace: "workspace".into(),
            name: "worktree".into(),
        },
        home_identity: "runtime-home".into(),
    };
    let expected = PreparedAgentResources {
        agent_id: AgentSlot::new("agent"),
        worktree_path: "/worktree".into(),
        branch: "branch".into(),
        base_commit: "base".into(),
        home: "/agent-home".into(),
    };
    let key = claim
        .context
        .keys()
        .supervisor_operation_key("open_agent_complete");
    let reply = OpenAgentCompleteResponse::new(
        fence,
        OpenAgentCompleteReceipt {
            rt_op_id: key.to_string(),
            resources: expected.clone(),
            conversation_id: ConversationId::new("conversation"),
        },
    );
    let verified = claim
        .verify_open_reply(reply.clone(), &expected, 5, "original-request")
        .unwrap();
    let ready = verified.proof();
    assert_eq!(ready.agent_id.as_str(), "agent");
    assert_eq!(ready.effect_key, key.as_str());
    assert_eq!(ready.open_request_sha256, "original-request");
    assert_eq!(ready.authority_fence, fence);
    assert_eq!(ready.runtime_generation, 5);
    assert_eq!(ready.conversation_id, "conversation");
    assert_eq!(ready.worktree_path, "/worktree");
    assert_eq!(ready.worktree_branch, "branch");
    assert_eq!(ready.worktree_base_commit, "base");

    type ReplyEdit = fn(&mut OpenAgentCompleteResponse);
    let edits: [(&str, ReplyEdit); 8] = [
        ("fence", |reply| reply.authority_fence -= 1),
        ("key", |reply| reply.receipt.rt_op_id.push('x')),
        ("slot", |reply| {
            reply.receipt.resources.agent_id = AgentSlot::new("other")
        }),
        ("path", |reply| {
            reply.receipt.resources.worktree_path.push('x')
        }),
        ("branch", |reply| reply.receipt.resources.branch.push('x')),
        ("base", |reply| {
            reply.receipt.resources.base_commit.push('x')
        }),
        ("home", |reply| reply.receipt.resources.home.push('x')),
        ("conversation", |reply| {
            reply.receipt.conversation_id = ConversationId::new(" leading")
        }),
    ];
    for (field, edit) in edits {
        let mut changed = reply.clone();
        edit(&mut changed);
        assert!(
            matches!(
                claim.verify_open_reply(changed, &expected, 5, "original-request"),
                Err(PhaseBError::Fatal)
            ),
            "a changed Open {field} must not reach Ready"
        );
    }
}

struct Opening {
    agent: Agent,
    lease: ActiveOpLease,
    conversation: String,
    release: tokio::sync::oneshot::Sender<()>,
    duplicate_open: tokio::sync::oneshot::Receiver<()>,
    attempt: tokio::task::JoinHandle<
        Result<ScheduleOutcome, crate::sandbox::lifecycle_failure::LifecycleTaskFailure>,
    >,
}

impl Opening {
    async fn hold(fixture: &Arc<ScopedDeleteFixture>, agent: Agent) -> Self {
        let harness = &fixture.harness;
        harness.backend.record_receiver_observations();
        let lease = fixture.lease(&agent.id).await;
        let key = lease
            .effect_keys(agent.id.as_str())
            .supervisor_operation_key("open_agent_complete");
        let (opened, release) = harness
            .backend
            .pause_open_agent_complete_reply(&harness.runtime, key.as_str());
        let candidate = fixture.candidate(&agent.id).await;
        let mut attempt = tokio::spawn({
            let fixture = fixture.clone();
            async move { fixture.try_run(&candidate).await }
        });
        tokio::time::timeout(Duration::from_secs(5), async {
            tokio::select! {
                result = opened => result.expect("receiver committed the original Open"),
                result = &mut attempt => panic!("startup exited before the original Open: {result:?}"),
            }
        })
        .await
        .expect("receiver settled within startup custody");
        // This hook fires in the receiver's apply closure. Arm it again before
        // releasing the original reply, then pre-release any duplicate reply
        // so a duplicate effect reports an assertion failure instead of hanging.
        let (duplicate_open, release_duplicate) = harness
            .backend
            .pause_open_agent_complete_reply(&harness.runtime, key.as_str());
        release_duplicate.send(()).unwrap();
        let pending = harness.stored(&agent.id).await;
        assert_eq!(pending.status, AgentStatus::Starting);
        assert!(pending.conversation.conversation_id.is_none());
        let snapshot = harness.backend.snapshot(&harness.runtime).await.unwrap();
        let slot = layer3_adapter::AgentSlot::new(agent.id.as_str());
        let conversation = snapshot.agents[&slot].to_string();
        assert_eq!(snapshot.agents.len(), 1);
        assert_eq!(snapshot.worktrees.len(), 1);
        Self {
            agent,
            lease,
            conversation,
            release,
            duplicate_open,
            attempt,
        }
    }
}

async fn mongo() -> Client {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set");
    Client::with_uri_str(&uri).await.unwrap()
}

fn assert_original_open(
    fixture: &ScopedDeleteFixture,
    agent: &Agent,
    lease: &ActiveOpLease,
    duplicate_open: &mut tokio::sync::oneshot::Receiver<()>,
) {
    let backend = &fixture.harness.backend;
    let opened = backend.open_agent_complete_observations();
    let first = opened
        .first()
        .expect("the original Open reached the receiver");
    let key = lease
        .effect_keys(agent.id.as_str())
        .supervisor_operation_key("open_agent_complete");
    assert_eq!(first.request.request.rt_op_id, key.as_str());
    assert!(opened.iter().all(|call| {
        call.handle == first.handle
            && call.request.request == first.request.request
            && call.request.provenance == first.request.provenance
    }));
    assert_eq!(
        duplicate_open.try_recv(),
        Err(tokio::sync::oneshot::error::TryRecvError::Empty),
        "recovery must not apply a second physical Open",
    );
}

async fn retry_original_open(fixture: &ScopedDeleteFixture, agent: &Agent) -> Agent {
    let held = fixture.lease(&agent.id).await;
    expire_custody_for_takeover(fixture, agent, &held).await;
    let candidate = fixture.candidate(&agent.id).await;
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
    let ready = fixture.harness.stored(&agent.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    assert!(settled_agent_fence(fixture, &agent.id).await > held.op_fence);
    ready
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn aborted_prepared_snapshot_keeps_one_open_and_finishes_with_fresh_parents() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").expect("disposable replica set");
    let app = format!("cma-open-publication-{}", uuid::Uuid::new_v4().simple());
    let mut options = ClientOptions::parse(&uri).await.unwrap();
    options.app_name = Some(app.clone());
    let admin = Client::with_uri_str(&uri).await.unwrap().database("admin");
    let fixture = Arc::new(
        ScopedDeleteFixture::with_client(Client::with_options(options).unwrap(), None).await,
    );
    let harness = &fixture.harness;
    let agent = harness.admit("aborted-open-publication", Vec::new()).await;
    let Opening {
        agent,
        lease,
        conversation,
        release,
        mut duplicate_open,
        mut attempt,
    } = Opening::hold(&fixture, agent).await;
    let mut sandbox = harness
        .store
        .get_sandbox(&agent.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let before = sandbox.revision;
    sandbox.revision += 1;
    sandbox.name = "Renamed during startup".into();
    harness
        .store
        .save_sandbox(before, sandbox.clone())
        .await
        .unwrap();

    admin
        .run_command(doc! {
            "configureFailPoint": "failCommand", "mode": {"times": 64_i32},
            "data": {"failCommands": ["update"], "appName": app,
                "errorCode": 112_i32, "errorLabels": ["TransientTransactionError"]},
        })
        .await
        .unwrap();
    let sent = release.send(());
    let rejected = tokio::time::timeout(Duration::from_secs(10), &mut attempt).await;
    if rejected.is_err() {
        attempt.abort();
    }
    admin
        .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
        .await
        .unwrap();
    sent.unwrap();
    assert!(rejected.unwrap().unwrap().is_err());
    let pending = harness.stored(&agent.id).await;
    assert_eq!(pending.status, AgentStatus::Starting);
    assert!(pending.conversation.conversation_id.is_none());
    let retained = fixture.lease(&agent.id).await;
    assert_eq!(retained.op_id, lease.op_id);
    assert_eq!(retained.originating_fence(), lease.originating_fence());
    assert_original_open(&fixture, &agent, &lease, &mut duplicate_open);

    let fixture = Arc::try_unwrap(fixture)
        .ok()
        .expect("original startup exited");
    let fixture = RetainedConnectionFixture::from_scope(fixture);
    let harness = &fixture.scope.harness;
    let ready = retry_original_open(&fixture.scope, &agent).await;
    assert_eq!(
        ready.conversation.conversation_id.as_deref(),
        Some(conversation.as_str())
    );
    assert_eq!(
        harness
            .store
            .get_sandbox(&agent.sandbox_id)
            .await
            .unwrap()
            .unwrap()
            .name,
        sandbox.name
    );
    assert_original_open(&fixture.scope, &agent, &lease, &mut duplicate_open);
    assert_eq!(fixture.reconcile().await.unwrap(), 1);
    assert!(harness.registry.resolve(&Harness::target(&ready)).is_some());
    fixture.scope.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn completed_open_recovery_preserves_first_message_and_owner_title() {
    let fixture = Arc::new(ScopedDeleteFixture::with_client(mongo().await, None).await);
    let harness = &fixture.harness;
    let (agent, command_id) = pending_startup_command(&fixture, "preserve-owner-input").await;
    let command = harness
        .store
        .get_command(&command_id)
        .await
        .unwrap()
        .unwrap();
    let Opening {
        agent,
        lease,
        conversation,
        release,
        mut duplicate_open,
        attempt,
    } = Opening::hold(&fixture, agent).await;
    let title = AgentTitle::new("Owner title").unwrap();
    assert_eq!(
        harness
            .store
            .set_user_agent_title(&agent.id, &title, layer2_core::now_rfc3339())
            .await
            .unwrap(),
        SetAgentTitleOutcome::Set
    );
    let changed = harness.stored(&agent.id).await;
    assert_eq!(changed.title.as_deref(), Some(title.as_str()));
    release.send(()).unwrap();
    let outcome = attempt.await.unwrap();
    let observed = harness.stored(&agent.id).await;
    let ready = if observed.status == AgentStatus::Ready {
        assert!(matches!(outcome, Ok(ScheduleOutcome::Completed)));
        observed
    } else {
        assert_eq!(observed.status, AgentStatus::Starting);
        assert_eq!(
            harness.store.get_command(&command_id).await.unwrap(),
            Some(command.clone())
        );
        retry_original_open(&fixture, &agent).await
    };
    assert_eq!(ready.status, AgentStatus::Ready);
    assert_eq!(ready.title, changed.title);
    assert_eq!(
        ready.conversation.conversation_id.as_deref(),
        Some(conversation.as_str())
    );
    let retained = harness
        .store
        .get_command(&command_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(retained.receipt, command.receipt);
    assert_eq!(retained.status, AgentResponseStatus::Queued);
    assert!(harness.backend.prompt_acceptances().is_empty());
    assert_original_open(&fixture, &agent, &lease, &mut duplicate_open);
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn completed_open_recovery_cannot_use_changed_authority_or_lost_channel() {
    for change in [
        doc! {"$set": {"op_lease.owner_member": "successor"}},
        doc! {"$inc": {"op_lease.op_fence": 1_i64}},
        doc! {"$unset": {"startup_open_payload": ""}},
        doc! {"$set": {"op_lease.phase": "fencing_rollback"}},
        doc! {"$unset": {"startup_receiver_epoch": ""}},
        doc! {"$set": {"op_lease.deadline_at_ms": 0_i64}},
    ] {
        let fixture = Arc::new(ScopedDeleteFixture::with_client(mongo().await, None).await);
        let harness = &fixture.harness;
        let agent = harness
            .admit("superseded-open-publication", Vec::new())
            .await;
        let Opening {
            agent,
            lease,
            release,
            mut duplicate_open,
            attempt,
            ..
        } = Opening::hold(&fixture, agent).await;
        let updated = fixture
            .database
            .collection::<Document>("agents")
            .update_one(doc! {"_id": agent.id.as_str()}, change.clone())
            .await
            .unwrap();
        assert_eq!(updated.modified_count, 1, "{change:?}");
        release.send(()).unwrap();
        assert!(
            !matches!(attempt.await.unwrap(), Ok(ScheduleOutcome::Completed)),
            "{change:?}"
        );
        let retained = harness.stored(&agent.id).await;
        assert_ne!(retained.status, AgentStatus::Ready, "{change:?}");
        assert!(retained.conversation.conversation_id.is_none());
        assert_eq!(fixture.attachments.0.load(Ordering::SeqCst), 0);
        assert_original_open(&fixture, &agent, &lease, &mut duplicate_open);
        fixture.database.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn completed_open_receipt_never_bypasses_a_paused_parents_readiness_check() {
    let fixture = Arc::new(ScopedDeleteFixture::with_runtime_home(None, true).await);
    let harness = &fixture.harness;
    let agent = harness
        .admit("pause-during-open-publication", Vec::new())
        .await;
    let Opening {
        agent,
        lease,
        release,
        mut duplicate_open,
        attempt,
        ..
    } = Opening::hold(&fixture, agent).await;
    let pausing = admit_fixture_pause(&harness.store, &agent).await;
    assert_eq!(pausing.status, SandboxStatus::Pausing);
    release.send(()).unwrap();
    assert!(!matches!(
        attempt.await.unwrap(),
        Ok(ScheduleOutcome::Completed)
    ));
    let retained = harness.stored(&agent.id).await;
    assert_ne!(retained.status, AgentStatus::Ready);
    assert!(retained.conversation.conversation_id.is_none());
    assert_eq!(fixture.attachments.0.load(Ordering::SeqCst), 0);
    assert_original_open(&fixture, &agent, &lease, &mut duplicate_open);
    fixture.database.drop().await.unwrap();
}
