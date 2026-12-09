//! Dispatch one fenced reopen to the verified retained runtime.

use layer3_adapter::runtime_bootstrap::validate_reopen_batch_receipt;
use layer3_adapter::wire::v4::RestoreAndReopenBatchResponse;
use layer3_adapter::{AdapterError, Result, RuntimeHandle, RuntimeStatusRequest, SandboxAdapter};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::reopen_owned::RetainedReopenBatch;

/// Record this identity with the operation before dispatch. An unchanged retry
/// must match the original payload, even when the receipt body omits part of it.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RetainedReopenDispatch {
    pub(crate) runtime_id: String,
    pub(crate) payload_sha256: String,
}

pub(crate) struct DispatchedRetainedReopen {
    batch: RetainedReopenBatch,
    runtime: RuntimeHandle,
    response: RestoreAndReopenBatchResponse,
}

impl DispatchedRetainedReopen {
    pub(crate) fn receipt(&self) -> &RestoreAndReopenBatchResponse {
        &self.response
    }

    pub(super) fn into_parts(
        self,
    ) -> (
        RetainedReopenBatch,
        RuntimeHandle,
        RestoreAndReopenBatchResponse,
    ) {
        (self.batch, self.runtime, self.response)
    }
}

impl RetainedReopenBatch {
    pub(crate) fn dispatch_identity(
        &self,
        runtime: &RuntimeHandle,
    ) -> Result<RetainedReopenDispatch> {
        let request = self.request();
        let payload = serde_json::to_vec(&(&request.provenance, &request.request, &self.positions))
            .map_err(|_| {
                AdapterError::Rejected("retained reopen payload cannot be encoded".into())
            })?;
        Ok(RetainedReopenDispatch {
            runtime_id: runtime.0.clone(),
            payload_sha256: format!("{:x}", Sha256::digest(payload)),
        })
    }

    pub(crate) async fn send(
        self,
        adapter: &dyn SandboxAdapter,
        runtime: &RuntimeHandle,
        admitted: &RetainedReopenDispatch,
    ) -> Result<DispatchedRetainedReopen> {
        self.require_dispatch(runtime, admitted)?;
        let request = self.request();
        let receiver = &request
            .provenance
            .as_ref()
            .ok_or_else(|| AdapterError::Rejected("retained reopen has no receiver".into()))?
            .runtime;
        let operation = &request.request.rt_op_id;
        tracing::debug!(
            %operation,
            fence = request.authority_fence,
            slots = request.request.agents.len(),
            tombstones = request.request.pending_dir_tombstones.len(),
            "sending retained reopen batch"
        );
        let response = match adapter.restore_and_reopen_batch(runtime, request).await {
            Ok(response) => response,
            Err(error) => {
                tracing::warn!(
                    %operation,
                    fence = request.authority_fence,
                    "retained reopen batch acknowledgement unavailable or refused"
                );
                return Err(error);
            }
        };
        validate_reopen_batch_receipt(request, &response)?;

        // A stable handle may route to a different process while a response
        // is in flight. Observation completes before the publication session.
        let fetched;
        let observed = match response.runtime_status.as_ref() {
            Some(status) => status,
            None => {
                fetched = adapter.runtime_status(runtime).await?;
                &fetched
            }
        };
        observed.validate_for(&RuntimeStatusRequest {
            sandbox_id: receiver.sandbox_id.clone(),
            generation: receiver.generation,
            home_identity: receiver.home_identity.clone(),
        })?;
        if observed.boot_id != receiver.boot_id
            || !observed.installation_ready
            || !observed.credential_ready
            || observed.restore_pending
        {
            return Err(AdapterError::Unavailable(
                "retained reopen receiver changed before publication".into(),
            ));
        }
        Ok(DispatchedRetainedReopen {
            batch: self,
            runtime: runtime.clone(),
            response,
        })
    }

    pub(super) fn require_dispatch(
        &self,
        runtime: &RuntimeHandle,
        admitted: &RetainedReopenDispatch,
    ) -> Result<()> {
        if self.dispatch_identity(runtime)? != *admitted {
            return Err(AdapterError::Rejected(
                "retained reopen differs from its admitted dispatch".into(),
            ));
        }
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn dispatched_fixture(
        self,
        runtime: RuntimeHandle,
        response: RestoreAndReopenBatchResponse,
    ) -> DispatchedRetainedReopen {
        DispatchedRetainedReopen {
            batch: self,
            runtime,
            response,
        }
    }
}

#[cfg(test)]
mod tests {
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
            Ok(RestoreAndReopenBatchResponse::new(
                request.authority_fence,
                receipt.clone(),
            ))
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
            self.status()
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
                    originating_fence: lease.op_fence,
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
                assert!(observed.is_err());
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
}
