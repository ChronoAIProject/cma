use super::*;
use crate::sandbox::agent_process_proof::DurableAgentControlReceipt;
use cma_am_mongo_primitives::guarded::TransitionOutcome;
use layer2_core::agent_ownership::ScopedCandidate;
use layer2_core::sandbox::store::{
    AgentControlStore, AgentControlTarget, AgentStopRequest, AgentWorkPublicationLineage,
    AgentWorkPublicationParents, WorktreeStore,
};
use layer2_core::sandbox::{Agent, AgentStopReason, Worktree, WorktreeStatus};
use layer3_adapter::wire::{
    v4::{MutationProvenance, RuntimeIdentity, StopAgentPayload, StopAgentReceipt},
    FencedReceipt, FencedRequest,
};
use layer3_adapter::AgentSlot;

pub(super) struct AdmittedStop {
    agent: Agent,
    lease: ActiveOpLease,
    parents: AgentWorkPublicationParents,
    receipt: DurableAgentControlReceipt,
}

pub(super) async fn admit(
    store: &MongoSandboxStore,
    parent: &Sandbox,
    agent: &Agent,
    native: &fixture::NativeFixture,
) -> AdmittedStop {
    let at = SystemTime::now();
    let workspace = lifecycle_recovery_tests::workspace_for(agent, at);
    let worktree = Worktree {
        id: agent.worktree_id.clone(),
        workspace_id: workspace.id.clone(),
        sandbox_id: parent.id.clone(),
        owner: parent.owner.clone(),
        name: "wt-1".into(),
        path: format!("{}/.worktrees/wt-1", workspace.path),
        branch: "fixture-original".into(),
        base_commit: workspace.resolved_commit.clone(),
        status: WorktreeStatus::Ready,
        agent_id: Some(agent.id.clone()),
        revision: 1,
    };
    store.create_workspace(workspace.clone()).await.unwrap();
    store.create_worktree(worktree.clone()).await.unwrap();
    store
        .append_agent_log(
            &agent.id,
            rfc3339_at(at),
            AgentLogKind::Created {
                workspace_id: workspace.id,
                worktree_id: worktree.id,
            },
        )
        .await
        .unwrap();
    store
        .append_agent_log(
            &agent.id,
            rfc3339_at(at),
            AgentLogKind::ConversationOpened {
                conversation_id: agent.conversation.conversation_id.clone().unwrap(),
                runtime_generation: agent.conversation.runtime_generation.unwrap(),
            },
        )
        .await
        .unwrap();
    let ready = store.get_agent(&agent.id).await.unwrap().unwrap();
    let stopping = store
        .schedule_agent_stop(AgentStopRequest {
            target: AgentControlTarget::from(&ready),
            reason: AgentStopReason::Owner,
            requested_at: rfc3339_at(at),
        })
        .await
        .unwrap()
        .into_agent();
    assert_eq!(stopping.status, AgentStatus::Stopping);
    let admitted = stopping.operation_lease().unwrap().clone();
    let lease = store
        .claim_before_local_settlement_for_test(
            &ScopedCandidate {
                id: agent.id.clone(),
                sandbox_id: parent.id.clone(),
                shard_id: sandbox_shard_id(parent.id.as_str()),
                placement_revision: 1,
            },
            "fixture-owner-stop",
        )
        .await;
    assert_eq!(lease.op_kind, MajorOpKind::StopAgent);
    assert_eq!(lease.op_id, admitted.op_id);
    assert_eq!(lease.originating_fence(), admitted.originating_fence());
    let agent = store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(agent.operation_lease(), Some(&lease));

    // The fixture receiver answers on the original running Pod. Its reply
    // stays in flight while the independent Sandbox Suspend reaches the provider.
    let binding = parent.runtime.as_ref().unwrap();
    {
        let state = native.api.state.lock().unwrap();
        assert_eq!(state.rows[api::MEMBER]["spec"]["operatingMode"], "Running");
        assert_eq!(state.rows[api::POD]["metadata"]["uid"], "original-pod");
    }
    let home = parent
        .lifecycle
        .home
        .as_ref()
        .unwrap()
        .attachment()
        .unwrap();
    let slot = AgentSlot::new(agent.id.as_str());
    let operation = lease
        .effect_keys(agent.id.as_str())
        .supervisor_operation_key("stop_agent");
    let request = FencedRequest::new_v4(
        lease.op_fence,
        StopAgentPayload {
            rt_op_id: operation.to_string(),
            slot: slot.clone(),
        },
        MutationProvenance {
            originating_fence: lease.originating_fence(),
            runtime: RuntimeIdentity {
                sandbox_id: parent.id.to_string(),
                generation: binding.provision_generation.unwrap(),
                home_identity: home.identity().unwrap(),
                boot_id: binding.boot_id.clone().unwrap(),
            },
            workspace_id: Some(agent.workspace_id.to_string()),
        },
    );
    let receipt = DurableAgentControlReceipt::stop(
        &request,
        FencedReceipt::new(
            lease.op_fence,
            StopAgentReceipt {
                rt_op_id: operation.to_string(),
                slot,
                live_processes: 0,
            },
        ),
    )
    .unwrap();
    AdmittedStop {
        agent,
        lease,
        parents: AgentWorkPublicationParents {
            sandbox_revision: parent.revision,
            workspace_revision: workspace.revision,
            worktree_revision: worktree.revision,
            lineage: AgentWorkPublicationLineage::Authorized,
        },
        receipt,
    }
}

impl AdmittedStop {
    pub(super) async fn publish(mut self, store: &MongoSandboxStore) -> Agent {
        let parent = store
            .get_sandbox(&self.agent.sandbox_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(parent.status, SandboxStatus::Pausing);
        assert!(parent.runtime.is_some());
        self.parents.sandbox_revision = parent.revision;
        assert_eq!(
            store
                .settle_scoped_owner_stop(
                    &self.agent,
                    &self.lease,
                    &self.receipt,
                    &self.parents,
                    layer2_core::now_rfc3339(),
                )
                .await
                .unwrap(),
            TransitionOutcome::Applied,
        );
        let stopped = store.get_agent(&self.agent.id).await.unwrap().unwrap();
        assert_eq!(stopped.status, AgentStatus::Stopped);
        assert_eq!(stopped.stop_reason, Some(AgentStopReason::Owner));
        assert!(stopped.stopped_at.is_some());
        assert!(stopped.operation_lease().is_none());
        let acknowledgement = store
            .read_owner_stop_acknowledgement(&stopped)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(acknowledgement.stop.operation_id, self.lease.op_id);
        assert_eq!(
            acknowledgement.stop.originating_fence,
            self.lease.originating_fence()
        );
        stopped
    }
}
