use super::*;
use crate::sandbox::worker::SandboxWorker;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::Agent;
use layer2_core::{AgentId, SubjectId, WorkspaceId, WorktreeId};
use layer3_adapter::wire::v4::{
    AgentProcessPlan, AgentReopenOutcome, CredentialPlan, ReopenAgent, Reopened,
    RestoreAndReopenBatchReceipt, RestoreAndReopenBatchRequest, RetainedDirectoryTombstone,
    RuntimeIdentity,
};
use layer3_adapter::{
    AdapterCapabilities, AgentOpenRequest, AgentSlot, ConversationChannel, ConversationId,
    ConversationUpdate, ResourceReading, RuntimeCredential, RuntimeStatus, SandboxSpec,
};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use crate::sandbox::worker::lifecycle::reopen_owned::{ReopenAttempt, ReopenAuthority};

pub(in crate::sandbox) struct ReplayRuntime {
    runtime: RuntimeIdentity,
    lose_reply: AtomicBool,
    replace_boot: AtomicBool,
    calls: AtomicUsize,
    executions: AtomicUsize,
    status_reads: AtomicUsize,
    reply_status: Option<RuntimeStatus>,
    recorded: std::sync::Mutex<Option<RestoreAndReopenBatchReceipt>>,
    held_reply: Option<(tokio::sync::Notify, tokio::sync::Notify)>,
}

impl ReplayRuntime {
    fn new(runtime: RuntimeIdentity, lose_reply: bool) -> Self {
        Self {
            runtime,
            lose_reply: AtomicBool::new(lose_reply),
            replace_boot: AtomicBool::new(false),
            calls: AtomicUsize::new(0),
            executions: AtomicUsize::new(0),
            status_reads: AtomicUsize::new(0),
            reply_status: None,
            recorded: std::sync::Mutex::new(None),
            held_reply: None,
        }
    }

    pub(in crate::sandbox) fn executions(&self) -> usize {
        self.executions.load(Ordering::SeqCst)
    }

    pub(in crate::sandbox) async fn before_releasing_reply<T>(
        &self,
        change: impl std::future::Future<Output = T>,
    ) -> T {
        let (received, release) = self.held_reply.as_ref().unwrap();
        received.notified().await;
        let value = change.await;
        release.notify_one();
        value
    }

    fn reopen(
        &self,
        request: &RestoreAndReopenBatchRequest,
    ) -> Result<RestoreAndReopenBatchResponse> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let mut ledger = self.recorded.lock().unwrap();
        let receipt = ledger.get_or_insert_with(|| {
            self.executions.fetch_add(1, Ordering::SeqCst);
            RestoreAndReopenBatchReceipt {
                rt_op_id: request.request.rt_op_id.clone(),
                agents: request
                    .request
                    .agents
                    .iter()
                    .map(|agent| {
                        AgentReopenOutcome::Reopened(Reopened {
                            agent_id: agent.agent_id.clone(),
                            conversation_id: agent.conversation_id.clone(),
                        })
                    })
                    .collect(),
            }
        });
        if self.lose_reply.swap(false, Ordering::SeqCst) {
            return Err(AdapterError::Unavailable(
                "fixture lost the batch response".into(),
            ));
        }
        let reply = RestoreAndReopenBatchResponse::new(request.authority_fence, receipt.clone());
        Ok(match &self.reply_status {
            Some(status) => reply.with_runtime_status(status.clone()),
            None => reply,
        })
    }

    pub(in crate::sandbox) fn status(&self) -> Result<RuntimeStatus> {
        Ok(serde_json::from_value(serde_json::json!({
            "sandbox_id": self.runtime.sandbox_id,
            "generation": self.runtime.generation,
            "home_identity": self.runtime.home_identity,
            "boot_id": if self.replace_boot.load(Ordering::SeqCst) { "c".repeat(32) } else { self.runtime.boot_id.clone() },
            "installation_ready": true,
            "credential_ready": true,
            "restore_pending": false,
            "agent_processes": 1,
        })).unwrap())
    }
}

#[async_trait::async_trait]
impl SandboxAdapter for ReplayRuntime {
    fn capabilities(&self) -> AdapterCapabilities {
        AdapterCapabilities::default()
    }

    async fn provision(&self, _: &SandboxSpec) -> Result<RuntimeHandle> {
        panic!("reopen must reuse its retained runtime")
    }

    async fn resources(&self, _: &RuntimeHandle) -> Result<ResourceReading> {
        panic!("reopen must not inspect resource usage")
    }

    async fn teardown(&self, _: &RuntimeHandle) -> Result<()> {
        panic!("reopen must not tear down its retained runtime")
    }

    async fn reconnect_agent(
        &self,
        _: &RuntimeHandle,
        _: u64,
        _: &AgentOpenRequest,
        _retained_settings: layer3_adapter::RetainedAgentSettings,
        _: &str,
        _: tokio::sync::mpsc::Sender<ConversationUpdate>,
    ) -> Result<ConversationChannel> {
        panic!("reopen must not send first input or reopen a slot serially")
    }

    async fn restore_and_reopen_batch(
        &self,
        _: &RuntimeHandle,
        request: &RestoreAndReopenBatchRequest,
    ) -> Result<RestoreAndReopenBatchResponse> {
        let reply = self.reopen(request);
        if let Some((received, release)) = &self.held_reply {
            received.notify_one();
            release.notified().await;
        }
        reply
    }

    async fn runtime_status(&self, _: &RuntimeHandle) -> Result<RuntimeStatus> {
        self.status_reads.fetch_add(1, Ordering::SeqCst);
        self.status()
    }
}

#[tokio::test]
async fn retained_reopen_status_read_runs_only_when_the_receipt_omits_status() {
    let original = SandboxWorker::retained_reopen_agent_fixture().await;
    let runtime = RuntimeIdentity {
        sandbox_id: original.sandbox_id.to_string(),
        generation: 8,
        home_identity: "a".repeat(43),
        boot_id: "b".repeat(32),
    };
    let lease = ActiveOpLease::successor(
        None,
        "fixture-reopen".into(),
        MajorOpKind::ReviveSandbox,
        "member-a".into(),
        1,
    )
    .unwrap();
    let handle = RuntimeHandle::new("retained-runtime");
    let ready = ReplayRuntime::new(runtime.clone(), false).status().unwrap();
    let mut replaced = ready.clone();
    replaced.boot_id = "c".repeat(32);

    for (reply_status, reads, accepted) in [
        (None, 1, true),
        (Some(ready), 0, true),
        (Some(replaced), 0, false),
    ] {
        let mut adapter = ReplayRuntime::new(runtime.clone(), false);
        adapter.reply_status = reply_status;
        let batch = batch(authority(&lease, &runtime), &original, Vec::new());
        let admitted = batch.dispatch_identity(&handle).unwrap();
        let observed = batch.send(&adapter, &handle, &admitted).await;
        if accepted {
            assert!(observed.is_ok());
        } else {
            assert!(matches!(
                observed,
                Err(AdapterError::Unavailable(message))
                    if message == "retained reopen receiver changed before publication"
            ));
        }
        assert_eq!(adapter.calls.load(Ordering::SeqCst), 1);
        assert_eq!(adapter.status_reads.load(Ordering::SeqCst), reads);
    }
}

fn authority<'a>(lease: &'a ActiveOpLease, runtime: &RuntimeIdentity) -> ReopenAuthority<'a> {
    ReopenAuthority {
        lease,
        originating_fence: 1,
        owner_epoch: 5,
        runtime: runtime.clone(),
        attempt: ReopenAttempt::Revive,
        now_ms: 2,
    }
}

fn batch(
    policy: ReopenAuthority<'_>,
    original: &Agent,
    desired: Vec<RetainedDirectoryTombstone>,
) -> RetainedReopenBatch {
    RetainedReopenBatch::new(
        policy,
        CredentialPlan {
            value: RuntimeCredential::new(""),
            custody_generation: None,
            github_route: None,
        },
        desired,
        vec![(
            original,
            ReopenAgent {
                agent_id: AgentSlot::new(original.id.to_string()),
                conversation_id: ConversationId::new(
                    original.conversation.conversation_id.clone().unwrap(),
                ),
                cwd: "/home/test/work".into(),
                home: "/home/test/agent".into(),
                launch: AgentProcessPlan {
                    program: "fixture-agent".into(),
                    args: Vec::new(),
                    env: Default::default(),
                },
            },
        )],
    )
    .unwrap()
}

type AgentPositionChange = (&'static str, fn(&mut Agent));

fn agent_position_changes() -> [AgentPositionChange; 8] {
    [
        ("Agent", |agent| agent.id = AgentId("agt_replaced".into())),
        ("owner", |agent| {
            agent.owner = SubjectId::new("owner-replaced");
        }),
        ("Workspace", |agent| {
            agent.workspace_id = WorkspaceId("wks_replaced".into());
        }),
        ("Worktree", |agent| {
            agent.worktree_id = WorktreeId("wkt_replaced".into());
        }),
        ("revision", |agent| agent.revision += 1),
        ("conversation", |agent| {
            agent.conversation.conversation_id = Some("replacement-conversation".into());
        }),
        ("output sequence", |agent| agent.conversation.last_seq += 1),
        ("runtime generation", |agent| {
            agent.conversation.runtime_generation = agent
                .conversation
                .runtime_generation
                .map(|generation| generation + 1);
        }),
    ]
}

impl SandboxWorker {
    pub(in crate::sandbox) fn retained_reopen_fixture_runtime(
        runtime: RuntimeIdentity,
        lose_reply: bool,
    ) -> ReplayRuntime {
        let mut adapter = ReplayRuntime::new(runtime, lose_reply);
        if !lose_reply {
            adapter.held_reply = Some(Default::default());
        }
        adapter
    }

    pub(in crate::sandbox) fn retained_reopen_fixture_batch(
        lease: &ActiveOpLease,
        runtime: RuntimeIdentity,
        agent: &Agent,
        requested: Vec<RetainedDirectoryTombstone>,
        now_ms: i64,
    ) -> RetainedReopenBatch {
        batch(
            ReopenAuthority {
                lease,
                originating_fence: lease.originating_fence(),
                owner_epoch: 1,
                runtime,
                attempt: ReopenAttempt::Revive,
                now_ms,
            },
            agent,
            requested,
        )
    }

    pub(in crate::sandbox) fn bound_reopen_fixture_batch(
        claim: &crate::sandbox::worker::fenced_timeout::OperationContext,
        runtime: RuntimeIdentity,
        agent: &Agent,
        requested: Vec<RetainedDirectoryTombstone>,
        now_ms: i64,
    ) -> RetainedReopenBatch {
        batch(
            ReopenAuthority {
                lease: &claim.lease,
                originating_fence: claim.lease.originating_fence(),
                owner_epoch: claim.owner_epoch,
                runtime,
                attempt: ReopenAttempt::Revive,
                now_ms,
            },
            agent,
            requested,
        )
    }

    pub(in crate::sandbox) async fn verify_retained_batch_retry_fixture(
        agent: &Agent,
        reject_replacement_boot: bool,
    ) {
        let runtime = RuntimeIdentity {
            sandbox_id: agent.sandbox_id.to_string(),
            generation: 8,
            home_identity: "a".repeat(43),
            boot_id: "b".repeat(32),
        };
        let lease = ActiveOpLease::successor(
            None,
            "fixture-reopen".into(),
            MajorOpKind::ReviveSandbox,
            "member-a".into(),
            1,
        )
        .unwrap();
        let handle = RuntimeHandle::new("retained-runtime");
        let adapter = ReplayRuntime::new(runtime.clone(), true);
        let old = RetainedDirectoryTombstone {
            home_identity: runtime.home_identity.clone(),
            incarnation_id: "wsp_original".into(),
            path: "/home/test/retired".into(),
        };
        let replacement = RetainedDirectoryTombstone {
            incarnation_id: "wsp_replacement".into(),
            ..old.clone()
        };
        let first = batch(authority(&lease, &runtime), agent, vec![old.clone()]);
        let admitted = first.dispatch_identity(&handle).unwrap();
        assert!(first.send(&adapter, &handle, &admitted).await.is_err());

        for (coordinate, change) in agent_position_changes() {
            let mut changed = agent.clone();
            change(&mut changed);
            let retry = batch(authority(&lease, &runtime), &changed, vec![old.clone()]);
            let failure = retry.send(&adapter, &handle, &admitted).await.err();
            assert!(
                matches!(failure, Some(AdapterError::Rejected(_))),
                "the admitted batch must reject a changed {coordinate} before dispatch"
            );
        }

        for changed in [
            vec![],
            vec![replacement.clone()],
            vec![old.clone(), replacement],
        ] {
            let changed = batch(authority(&lease, &runtime), agent, changed);
            assert!(changed.send(&adapter, &handle, &admitted).await.is_err());
        }
        let changed_handle = batch(authority(&lease, &runtime), agent, vec![old.clone()]);
        assert!(changed_handle
            .send(&adapter, &RuntimeHandle::new("replaced-runtime"), &admitted)
            .await
            .is_err());
        assert_eq!(adapter.calls.load(Ordering::SeqCst), 1);

        adapter
            .replace_boot
            .store(reject_replacement_boot, Ordering::SeqCst);
        let retry = batch(authority(&lease, &runtime), agent, vec![old.clone()]);
        let observed = retry.send(&adapter, &handle, &admitted).await;
        assert_eq!(adapter.calls.load(Ordering::SeqCst), 2);
        assert_eq!(adapter.executions.load(Ordering::SeqCst), 1);
        if reject_replacement_boot {
            assert!(matches!(
                observed,
                Err(AdapterError::Unavailable(message))
                    if message == "retained reopen receiver changed before publication"
            ));
            return;
        }

        let accepted = observed
            .unwrap()
            .verify_publication(
                &authority(&lease, &runtime),
                &handle,
                std::slice::from_ref(agent),
            )
            .unwrap();
        assert_eq!(accepted.acknowledged_tombstones(), [old]);
        assert_eq!(
            accepted.outcomes()[0].0.last_seq,
            agent.conversation.last_seq
        );
        let identity = accepted.attachment_identity(&agent.id).unwrap();
        assert_eq!(identity.runtime, handle);
        assert_eq!(
            identity.conversation_id.0.as_ref(),
            agent.conversation.conversation_id.as_deref().unwrap()
        );
    }
}
